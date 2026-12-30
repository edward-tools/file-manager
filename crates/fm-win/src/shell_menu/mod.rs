//! 「顯示其他選項」在檔案總管這一側：啟動工作行程（`fm.exe --shell-menu-worker`）、跟它往來。
//!
//! 別人的右鍵外掛只在工作行程裡執行，它當掉或卡住都影響不到這邊。
//! 所有等待都在自己的管理執行緒上，畫面只拿到 `Receiver`。

mod classic;
mod modern;
pub(crate) mod worker;

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuFailure, MenuQuery, MenuReply, ShellEntries, ShellMenu};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HANDLE, HWND, POINT, RECT, WAIT_OBJECT_0};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, GetCurrentProcessId, ResumeThread, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetCursorPos, GetForegroundWindow, GetWindowRect,
    GetWindowThreadProcessId,
};
use windows::core::PCWSTR;

use crate::child::{self, Started};

#[doc(hidden)]
pub use worker::{Provider, run_with};

/// `fm.exe` 的隱藏子指令。
pub const WORKER_ARG: &str = "--shell-menu-worker";

/// 問清單最多等這麼久（第一次要載入所有外掛）。
const QUERY_LIMIT: Duration = Duration::from_secs(10);
/// 工作行程送來的一行最多這麼長。
const LONGEST_LINE: u64 = 32 << 20;

/// 給工作行程的。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum ToWorker {
    Query {
        seq: u64,
        query: MenuQuery,
        keep_ours: bool,
    },
    Invoke {
        token: u64,
        id: u32,
        /// 按下時檔案總管視窗的中心與滑鼠位置（螢幕座標）。
        center: (i32, i32),
        cursor: (i32, i32),
        owner: isize,
    },
    Release,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum FromWorker {
    Entries {
        seq: u64,
        result: Result<ShellEntries, String>,
    },
    Invoked {
        result: Result<(), MenuFailure>,
    },
    /// 只在主程式這邊用：工作行程送了認不得的訊息。
    #[serde(skip)]
    Stale,
}

/// 工作行程的一行。外掛自己印到標準輸出的東西不是我們的訊息（`None`）；
/// 長得像訊息（`{"大寫開頭的名稱":…}`）但認不得的是 `Stale`。
fn decode(line: &[u8]) -> Option<FromWorker> {
    if let Ok(message) = serde_json::from_slice(line) {
        return Some(message);
    }
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    let object = value.as_object().filter(|o| o.len() == 1)?;
    let named = object
        .keys()
        .all(|key| key.starts_with(|c: char| c.is_ascii_uppercase()));
    named.then_some(FromWorker::Stale)
}

/// 一個跑著的工作行程。丟掉就結束它（連同還在它 Job 裡的）。
struct Worker {
    input: std::fs::File,
    messages: Receiver<FromWorker>,
    process: OwnedHandle,
    job: OwnedHandle,
    pid: u32,
    /// 第幾個工作行程；選單編號要帶著它，舊行程的就不會認錯。
    generation: u64,
    /// 啟動時帶給它的畫面語言。
    lang: fm_core::i18n::Lang,
}

fn job() -> io::Result<OwnedHandle> {
    // SAFETY: 不帶安全屬性與名稱；成功時控制代碼由 OwnedHandle 擁有。
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
    // SAFETY: 剛建立的控制代碼。
    let job = unsafe { OwnedHandle::from_raw_handle(job.0) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // 工作行程跟著檔案總管結束；它幫使用者開的程式（SILENT_BREAKAWAY）不受影響。
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    // SAFETY: 結構在呼叫期間有效，大小相符。
    unsafe {
        SetInformationJobObject(
            HANDLE(job.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    }?;
    Ok(job)
}

impl Worker {
    fn start(program: &std::path::Path, generation: u64) -> io::Result<Worker> {
        let limit = job()?;
        let started: Started = child::launch(program, &[OsStr::new(WORKER_ARG)], CREATE_SUSPENDED)?;
        let process = HANDLE(started.process.as_raw_handle());
        // SAFETY: 兩個控制代碼都有效。加不進去就不讓它跑。
        let assigned = unsafe { AssignProcessToJobObject(HANDLE(limit.as_raw_handle()), process) };
        if let Err(failure) = assigned {
            // SAFETY: 自己剛啟動、還沒開始跑的行程。
            let _ = unsafe { TerminateProcess(process, 1) };
            return Err(failure.into());
        }
        // SAFETY: 暫停中的主執行緒。
        unsafe { ResumeThread(HANDLE(started.thread.as_raw_handle())) };
        let (send, messages) = mpsc::channel();
        let output = started.output;
        thread::Builder::new()
            .name("fm-menu-reader".into())
            .spawn(move || {
                let mut lines = BufReader::new(output);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    let read = (&mut lines).take(LONGEST_LINE).read_until(b'\n', &mut line);
                    if !matches!(read, Ok(n) if n > 0) {
                        break;
                    }
                    // 外掛自己印到標準輸出的東西不是我們的訊息，略過。
                    if let Some(message) = decode(&line)
                        && send.send(message).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Worker {
            input: started.input,
            messages,
            process: started.process,
            job: limit,
            pid: started.pid,
            generation,
            lang: fm_core::i18n::screen(),
        })
    }

    fn send(&mut self, message: &ToWorker) -> bool {
        let Ok(mut line) = serde_json::to_vec(message) else {
            return false;
        };
        line.push(b'\n');
        self.input.write_all(&line).is_ok()
    }

    fn exited(&self) -> bool {
        // SAFETY: 控制代碼有效。
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.exited() {
            // SAFETY: 只結束自己建的 Job 裡的行程。
            let _ = unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) };
            // SAFETY: 控制代碼有效。
            unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 2000) };
        }
    }
}

type Answer<T> = async_channel::Sender<Result<T, MenuFailure>>;

enum Command {
    Query(MenuQuery, Answer<ShellEntries>),
    Invoke(u64, u32, Answer<()>),
    Release,
}

/// 按下去那一刻的視窗與滑鼠。
struct Spot {
    center: (i32, i32),
    cursor: (i32, i32),
    owner: isize,
}

fn spot() -> Spot {
    let mut cursor = POINT::default();
    let mut area = RECT::default();
    let mut owner = 0;
    // SAFETY: 輸出變數有效；前景視窗不是我們的就不用它。
    unsafe {
        let _ = GetCursorPos(&mut cursor);
        let front: HWND = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(front, Some(&mut process));
        if process == GetCurrentProcessId() && GetWindowRect(front, &mut area).is_ok() {
            owner = front.0 as isize;
        }
    }
    let center = if owner == 0 {
        (cursor.x, cursor.y)
    } else {
        ((area.left + area.right) / 2, (area.top + area.bottom) / 2)
    };
    Spot {
        center,
        cursor: (cursor.x, cursor.y),
        owner,
    }
}

struct Pending {
    seq: u64,
    query: MenuQuery,
    answer: Answer<ShellEntries>,
    deadline: Instant,
}

struct Manager {
    program: Option<PathBuf>,
    limit: Duration,
    keep_ours: bool,
    worker: Option<Worker>,
    pending: Option<Pending>,
    /// 還在問清單時收到「放掉」：回覆到了馬上放。
    release_after: bool,
    seq: u64,
    generation: u64,
}

/// 工作行程的序號放在選單編號的高位。
const GENERATION_SHIFT: u32 = 32;

impl Manager {
    fn run(mut self, commands: Receiver<Command>) {
        loop {
            let wait = if self.pending.is_some() {
                Duration::from_millis(5)
            } else {
                Duration::from_millis(500)
            };
            match commands.recv_timeout(wait) {
                Ok(Command::Query(query, answer)) => self.query(query, answer),
                Ok(Command::Invoke(token, id, answer)) => self.invoke(token, id, answer),
                Ok(Command::Release) => {
                    if self.pending.is_some() {
                        self.release_after = true;
                    } else {
                        self.release();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.collect();
        }
    }

    fn ensure(&mut self) -> io::Result<()> {
        // 換了語言：開著的工作行程還是舊語言，重開一個。
        let lang = fm_core::i18n::screen();
        if self
            .worker
            .as_ref()
            .is_some_and(|w| w.exited() || w.lang != lang)
        {
            self.worker = None;
        }
        if self.worker.is_none() {
            let program = match &self.program {
                Some(program) => program.clone(),
                None => std::env::current_exe()?,
            };
            self.generation += 1;
            self.worker = Some(Worker::start(&program, self.generation)?);
        }
        Ok(())
    }

    fn release(&mut self) {
        if let Some(worker) = &mut self.worker {
            worker.send(&ToWorker::Release);
        }
    }

    fn query(&mut self, query: MenuQuery, answer: Answer<ShellEntries>) {
        // 又要清單了：之前的「放掉」不算。
        self.release_after = false;
        if let Some(pending) = &mut self.pending {
            if pending.query == query {
                pending.answer = answer;
                return;
            }
            // 上一個還沒回、已經不要了：它可能卡住了，換一個新的。
            self.pending = None;
            self.worker = None;
        }
        self.seq += 1;
        let message = ToWorker::Query {
            seq: self.seq,
            query: query.clone(),
            keep_ours: self.keep_ours,
        };
        // 閒置的行程可能剛好自己結束：送不到就換一個再送一次。
        for _ in 0..2 {
            if let Err(failure) = self.ensure() {
                let why = fm_core::t!(win::menu::no_worker(&failure));
                let _ = answer.try_send(Err(MenuFailure::Failed(why)));
                return;
            }
            if self.worker.as_mut().is_some_and(|w| w.send(&message)) {
                self.pending = Some(Pending {
                    seq: self.seq,
                    query,
                    answer,
                    deadline: Instant::now() + self.limit,
                });
                return;
            }
            self.worker = None;
        }
        let _ = answer.try_send(Err(MenuFailure::Crashed));
    }

    fn collect(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let (seq, deadline) = (pending.seq, pending.deadline);
        let Some(worker) = &self.worker else {
            return;
        };
        let generation = worker.generation;
        let outcome = loop {
            match worker.messages.try_recv() {
                Ok(FromWorker::Entries { seq: got, result }) if got == seq => {
                    break Some(match result {
                        Ok(mut entries) => {
                            entries.token |= generation << GENERATION_SHIFT;
                            Ok(entries)
                        }
                        Err(why) => Err(MenuFailure::Failed(why)),
                    });
                }
                Ok(FromWorker::Stale) => {
                    break Some(Err(MenuFailure::Failed(fm_core::stale().to_owned())));
                }
                Ok(_) => {}
                Err(TryRecvError::Disconnected) => break Some(Err(MenuFailure::Crashed)),
                // 外掛開的子行程可能還握著管道：行程不在了就是不在了。
                Err(TryRecvError::Empty) if worker.exited() => {
                    break Some(
                        match worker.messages.recv_timeout(Duration::from_millis(100)) {
                            Ok(FromWorker::Entries { seq: got, result }) if got == seq => {
                                result.map_err(MenuFailure::Failed)
                            }
                            _ => Err(MenuFailure::Crashed),
                        },
                    );
                }
                Err(TryRecvError::Empty) if Instant::now() >= deadline => {
                    break Some(Err(MenuFailure::Timeout));
                }
                Err(TryRecvError::Empty) => break None,
            }
        };
        let Some(outcome) = outcome else {
            return;
        };
        if matches!(outcome, Err(MenuFailure::Crashed | MenuFailure::Timeout)) {
            self.worker = None;
        }
        if let Some(pending) = self.pending.take() {
            if std::mem::take(&mut self.release_after) {
                self.release();
            }
            let _ = pending.answer.try_send(outcome);
        }
    }

    fn invoke(&mut self, token: u64, id: u32, answer: Answer<()>) {
        let current = self
            .worker
            .as_ref()
            .filter(|w| w.generation == token >> GENERATION_SHIFT && !w.exited());
        if current.is_none() || self.pending.is_some() {
            let _ = answer.try_send(Err(MenuFailure::Changed));
            return;
        }
        // 執行中的行程交給自己的執行緒：它卡住也不影響下一次開選單。
        let Some(mut worker) = self.worker.take() else {
            return;
        };
        let at = spot();
        // SAFETY: 只是允許那個行程把自己的視窗帶到前面。
        let _ = unsafe { AllowSetForegroundWindow(worker.pid) };
        let sent = worker.send(&ToWorker::Invoke {
            token: token & u64::from(u32::MAX),
            id,
            center: at.center,
            cursor: at.cursor,
            owner: at.owner,
        });
        if !sent {
            let _ = answer.try_send(Err(MenuFailure::Crashed));
            return;
        }
        let spare = answer.clone();
        let spawned = thread::Builder::new()
            .name("fm-menu-running".into())
            .spawn(move || attend(worker, answer));
        if spawned.is_err() {
            let _ = spare.try_send(Err(MenuFailure::Crashed));
        }
    }
}

/// 陪著一個正在執行的工作行程，直到它自己結束。
fn attend(worker: Worker, answer: Answer<()>) {
    let mut answered = false;
    loop {
        match worker.messages.recv_timeout(Duration::from_millis(100)) {
            Ok(FromWorker::Invoked { result }) if !answered => {
                answered = true;
                let _ = answer.try_send(result);
            }
            Ok(FromWorker::Stale) if !answered => {
                answered = true;
                let _ = answer.try_send(Err(MenuFailure::Failed(fm_core::stale().to_owned())));
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) if !worker.exited() => {}
            Err(_) => break,
        }
    }
    // 管道可能比行程先關：等它真的結束，不然丟掉時會把它開的對話框一起收掉。
    // SAFETY: 控制代碼有效。
    unsafe { WaitForSingleObject(HANDLE(worker.process.as_raw_handle()), u32::MAX) };
    if !answered {
        let _ = answer.try_send(Err(MenuFailure::Crashed));
    }
}

/// Windows 層的 `ShellMenu`。建立時什麼都不啟動，用到才開工作行程。
pub struct WindowsShellMenu {
    commands: Sender<Command>,
}

impl WindowsShellMenu {
    pub fn new() -> Self {
        Self::with(None, QUERY_LIMIT, false)
    }

    /// 測試與探查用：換工作行程的 exe、時限、是否保留我們已有的項目。
    #[doc(hidden)]
    pub fn with(program: Option<PathBuf>, limit: Duration, keep_ours: bool) -> Self {
        let (commands, received) = mpsc::channel();
        let manager = Manager {
            program,
            limit,
            keep_ours,
            worker: None,
            pending: None,
            release_after: false,
            seq: 0,
            generation: 0,
        };
        // 開不了執行緒的話接收端會丟掉，之後每次都回「工作行程不見了」。
        let _ = thread::Builder::new()
            .name("fm-menu".into())
            .spawn(move || manager.run(received));
        Self { commands }
    }
}

impl Default for WindowsShellMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellMenu for WindowsShellMenu {
    fn query(&self, query: MenuQuery) -> MenuReply<ShellEntries> {
        let (answer, receiver) = async_channel::bounded(1);
        if let Err(mpsc::SendError(Command::Query(_, answer))) =
            self.commands.send(Command::Query(query, answer))
        {
            let _ = answer.try_send(Err(MenuFailure::Crashed));
        }
        receiver
    }

    fn invoke(&self, token: u64, id: u32) -> MenuReply<()> {
        let (answer, receiver) = async_channel::bounded(1);
        if let Err(mpsc::SendError(Command::Invoke(_, _, answer))) =
            self.commands.send(Command::Invoke(token, id, answer))
        {
            let _ = answer.try_send(Err(MenuFailure::Crashed));
        }
        receiver
    }

    fn release(&self) {
        let _ = self.commands.send(Command::Release);
    }
}
