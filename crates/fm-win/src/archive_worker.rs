//! 啟動解壓工作行程（`fm.exe --archive-worker`）、跟它往來。
//!
//! - 只拿到兩個管道；檔案總管不管怎麼結束，管道都會跟著關，工作行程就自己收尾。
//! - 放進有記憶體上限的 Job Object：惡意壓縮檔吃不垮整台電腦。

use fm_core::t;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use fm_archive::protocol::{FromWorker, Stop, ToWorker, WORKER_ARG};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, ResumeThread, TerminateProcess, WaitForSingleObject,
};
use windows::core::PCWSTR;

use crate::child::{self, Started};

/// 工作行程最多用這麼多記憶體（壓縮「最小」、大字典的 7z 與 RAR 要一 GB 多）。
const MEMORY_LIMIT: usize = 5 << 29;
/// 要它停之後，多久還沒停就直接結束它。
const PATIENCE: Duration = Duration::from_secs(20);
/// 工作行程送來的一行、與整段對話最多這麼多位元組：它會碰惡意檔案，不能全信。
const LONGEST_LINE: usize = 64 << 20;
const MOST_BYTES: u64 = 512 << 20;

pub(crate) struct Session {
    input: std::fs::File,
    messages: Receiver<FromWorker>,
    process: OwnedHandle,
    /// 工作行程與它開的行程（`Rar.exe`）。關掉這個控制代碼它們就一起結束。
    job: OwnedHandle,
    pid: u32,
    cancelled_at: Option<Instant>,
}

pub(crate) enum Next {
    Message(FromWorker),
    /// 這段時間沒有消息。
    Nothing,
    /// 工作行程不在了。
    Gone,
}

pub(crate) fn limited_job() -> io::Result<OwnedHandle> {
    // SAFETY: 不帶安全屬性與名稱；成功時控制代碼由 OwnedHandle 擁有。
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
    // SAFETY: 剛建立的控制代碼。
    let job = unsafe { OwnedHandle::from_raw_handle(job.0) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    limits.ProcessMemoryLimit = MEMORY_LIMIT;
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

/// 讀一行；超過 `most` 位元組回錯誤。`Ok(false)` 是讀完了。
fn read_bounded(input: &mut impl BufRead, line: &mut Vec<u8>, most: usize) -> io::Result<bool> {
    line.clear();
    io::Read::take(&mut *input, most as u64 + 1).read_until(b'\n', line)?;
    if line.len() > most {
        return Err(io::Error::other(t!(archive::line_too_long)));
    }
    Ok(!line.is_empty())
}

/// 工作行程的一行。認不得的（它比這個視窗新）當成失敗，第二個值是 `true`。
fn decode(line: &[u8]) -> (FromWorker, bool) {
    match serde_json::from_slice(line) {
        Ok(message) => (message, false),
        Err(_) => (
            FromWorker::Error(Stop::Failed(fm_core::stale().to_owned())),
            true,
        ),
    }
}

fn terminate(job: &OwnedHandle) {
    // SAFETY: 只結束自己建的 Job 裡的行程。
    let _ = unsafe { TerminateJobObject(HANDLE(job.as_raw_handle()), 1) };
}

impl Session {
    /// `program` 是 `None` 時用自己這個 exe。
    pub(crate) fn start(program: Option<PathBuf>, job: &ToWorker) -> io::Result<Session> {
        let program = match program {
            Some(program) => program,
            None => std::env::current_exe()?,
        };
        let limit = limited_job()?;
        let started: Started =
            child::launch(&program, &[OsStr::new(WORKER_ARG)], CREATE_SUSPENDED)?;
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
        let (send, messages) = mpsc::sync_channel(64);
        let output = started.output;
        thread::Builder::new()
            .name("fm-archive-reader".into())
            .spawn(move || {
                let mut lines = BufReader::new(output);
                let mut line = Vec::new();
                let mut total = 0u64;
                while read_bounded(&mut lines, &mut line, LONGEST_LINE).unwrap_or(false) {
                    total += line.len() as u64;
                    if total > MOST_BYTES {
                        break;
                    }
                    let (message, unknown) = decode(&line);
                    if send.send(message).is_err() || unknown {
                        break;
                    }
                }
            })?;
        let mut session = Session {
            input: started.input,
            messages,
            process: started.process,
            job: limit,
            pid: started.pid,
            cancelled_at: None,
        };
        session.send(job);
        Ok(session)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    /// 送不到就算了：之後讀到 `Gone`。
    pub(crate) fn send(&mut self, message: &ToWorker) {
        let Ok(mut line) = serde_json::to_vec(message) else {
            return;
        };
        line.push(b'\n');
        let _ = self.input.write_all(&line);
    }

    /// 要它停。只送一次。
    pub(crate) fn cancel(&mut self) {
        if self.cancelled_at.is_none() {
            self.cancelled_at = Some(Instant::now());
            self.send(&ToWorker::Cancel);
        }
    }

    /// 不等它收尾，立刻結束並等到它不在了（它開著的檔案才放得掉）。
    pub(crate) fn stop_now(&mut self) {
        self.kill();
        // SAFETY: 控制代碼有效。
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 3000) };
    }

    pub(crate) fn next(&mut self, wait: Duration) -> Next {
        match self.messages.recv_timeout(wait) {
            Ok(message) => Next::Message(message),
            Err(RecvTimeoutError::Disconnected) => Next::Gone,
            Err(RecvTimeoutError::Timeout) => {
                if self.cancelled_at.is_some_and(|at| at.elapsed() > PATIENCE) {
                    self.kill();
                }
                Next::Nothing
            }
        }
    }

    fn kill(&self) {
        terminate(&self.job);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let process = HANDLE(self.process.as_raw_handle());
        // SAFETY: 控制代碼在這裡有效。
        if unsafe { WaitForSingleObject(process, 0) } == WAIT_OBJECT_0 {
            return;
        }
        // 做完的會自己結束；沒做完的（畫面不要結果了）先要它停。
        self.cancel();
        // SAFETY: 同上。
        if unsafe { WaitForSingleObject(process, 3000) } != WAIT_OBJECT_0 {
            self.kill();
            // SAFETY: 同上。
            unsafe { WaitForSingleObject(process, 3000) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use windows::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        QueryInformationJobObject,
    };

    use super::*;

    #[test]
    fn total_pipe_limit_is_512_mib() {
        assert_eq!(MOST_BYTES, 512 * 1024 * 1024);
    }

    /// 放進 Job 的行程，加上它再開的行程。
    fn family(job: &OwnedHandle) -> std::process::Child {
        let parent = Command::new("cmd")
            .args(["/D", "/C", "ping -n 60 127.0.0.1 >NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        // SAFETY: 兩個控制代碼都有效。
        unsafe {
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(parent.as_raw_handle()))
        }
        .unwrap();
        let started = Instant::now();
        while active(job) < 2 {
            assert!(started.elapsed() < Duration::from_secs(10), "子行程沒起來");
            thread::sleep(Duration::from_millis(20));
        }
        parent
    }

    fn active(job: &OwnedHandle) -> u32 {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: 結構大小相符。
        unsafe {
            QueryInformationJobObject(
                Some(HANDLE(job.as_raw_handle())),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                None,
            )
        }
        .unwrap();
        info.ActiveProcesses
    }

    #[test]
    fn killing_takes_the_grandchildren_too() {
        let job = limited_job().unwrap();
        let mut parent = family(&job);
        terminate(&job);
        parent.wait().unwrap();
        let started = Instant::now();
        while active(&job) > 0 {
            assert!(started.elapsed() < Duration::from_secs(5), "子行程還在");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn closing_the_job_ends_everything() {
        let job = limited_job().unwrap();
        let mut parent = family(&job);
        drop(job);
        let started = Instant::now();
        while parent.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(5), "行程還在");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn an_unknown_message_fails_that_job_with_the_reopen_text() {
        let (message, unknown) = decode(br#"{"SomethingNew":{}}"#);
        assert!(unknown);
        assert!(matches!(message, FromWorker::Error(Stop::Failed(why)) if fm_core::is_stale(&why)));
    }

    #[test]
    fn a_line_longer_than_the_limit_is_refused() {
        let mut input = io::Cursor::new(b"short\n0123456789\n".to_vec());
        let mut line = Vec::new();
        assert!(read_bounded(&mut input, &mut line, 6).unwrap());
        assert_eq!(line, b"short\n");
        assert!(read_bounded(&mut input, &mut line, 6).is_err());
        assert!(!read_bounded(&mut io::empty(), &mut line, 6).unwrap());
    }
}
