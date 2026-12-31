//! 具名管道伺服器。
//!
//! - DACL 只有目前使用者；`PIPE_REJECT_REMOTE_CLIENTS`。
//! - 第一個執行個體帶 `FILE_FLAG_FIRST_PIPE_INSTANCE`：名稱已經被別人開走就不啟動。
//! - 開啟時一次建好 4 個、各一條執行緒，用完接下一個；關閉前名稱一直在自己手上。

use fm_core::t;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use async_channel::Sender;
use fm_ai::wire::{self, Channel, Failure, Handle};
use fm_core::api::{Backend, ErrorKind, FmError};
use fm_core::archive::Archives;
use fm_core::remote::{AiSwitches, Answer, AppCall, Ask, LogLine, Refusal, RemoteEvent};
use fm_core::search::Search;
use fm_core::settings::Store;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::CreateMutexW;

use super::Folders;
use super::answer::{self, Request};
use super::extra::Scanned;
use super::guard::Allowed;
use super::jobs::Jobs;
use super::record::Record;
use super::tools::Listed;
use crate::error;

/// 同時最多幾個連線。
const CONNECTIONS: u32 = 4;
/// 回過話的連線閒多久收掉，把位置讓出來（用戶端會自己重連）。
const IDLE: Duration = Duration::from_secs(60);
/// 卡在沒回應的磁碟上的工作最多累積幾個。
const HANDLERS: usize = 8;
/// 同時最多幾個要求在等工作做完（連線只有 [`CONNECTIONS`] 個）。
const WAITERS: usize = 2;
/// 紀錄一行最多幾個字。
const LOG_LENGTH: usize = 200;

/// 伺服器各執行緒共用。
pub(super) struct Shared {
    pub backend: Arc<dyn Backend>,
    pub search: Arc<dyn Search>,
    pub calls: Sender<AppCall>,
    events: Sender<RemoteEvent>,
    /// 目前的白名單與它是第幾版。
    folders: RwLock<(u64, Folders, AiSwitches)>,
    generation: AtomicU64,
    stopping: AtomicBool,
    clients: AtomicUsize,
    handlers: AtomicUsize,
    waiting: AtomicUsize,
    /// 共用設定檔所在的資料夾（見 `WindowsRemote::follow`）。
    pub(super) follow: OnceLock<PathBuf>,
    /// 設定檔最後一次讀到的（總開關、資料夾、四個開關）；讀不到時用它。
    seen: Mutex<Option<(bool, Folders, AiSwitches)>>,
    pub jobs: Jobs,
    /// 看壓縮檔內容的；沒有另外給就用系統的。
    pub(super) archives: OnceLock<Arc<dyn Archives>>,
    pub listed: Mutex<Option<Listed>>,
    /// 找重複、比資料夾、Git 狀態最後一次的完整結果，翻頁用。
    pub(super) scanned: Mutex<Option<Scanned>>,
}

impl Shared {
    pub(super) fn new(
        backend: Arc<dyn Backend>,
        search: Arc<dyn Search>,
        calls: Sender<AppCall>,
        events: Sender<RemoteEvent>,
    ) -> Self {
        Self {
            backend,
            search,
            calls,
            events,
            folders: RwLock::default(),
            generation: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            clients: AtomicUsize::new(0),
            handlers: AtomicUsize::new(0),
            waiting: AtomicUsize::new(0),
            follow: OnceLock::new(),
            seen: Mutex::default(),
            jobs: Jobs::default(),
            archives: OnceLock::new(),
            scanned: Mutex::default(),
            listed: Mutex::default(),
        }
    }

    pub(super) fn configure(&self, folders: Folders, allow: AiSwitches) {
        let removed = {
            let mut current = self.folders.write().unwrap_or_else(PoisonError::into_inner);
            let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            let removed = current.1.iter().any(|f| !folders.contains(f));
            *current = (generation, folders.clone(), allow);
            // 畫面剛套用的比記著的新。
            *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = None;
            removed
        };
        if removed {
            self.cancel_outside(&folders);
        }
        self.cancel_switched_off(allow);
    }

    /// 關掉的那幾類，還沒做完的工作停掉（排隊、等確認的也是）。
    fn cancel_switched_off(&self, allow: AiSwitches) {
        self.jobs.cancel_tools(|tool| allow.refusal(tool).is_some());
    }

    /// 停掉碰到這些資料夾（加上還讀得到的光碟）以外的工作。
    fn cancel_outside(&self, folders: &[PathBuf]) {
        let allowed = Allowed::new(folders);
        let mut roots = folders.to_vec();
        roots.extend(self.jobs.discs(|iso| allowed.covers(iso)));
        let allowed = Allowed::new(&roots);
        self.jobs.cancel_outside(|path| allowed.covers(path));
    }

    /// 別的視窗改了設定檔、這邊沒有任何要求進來時，也要把做到一半的停掉。
    pub(super) fn sweep(&self) {
        if self.follow.get().is_none() || !self.jobs.busy() {
            return;
        }
        let configured = self
            .folders
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone();
        match applied(self).1 {
            None => self.jobs.revoke_all(),
            Some((now, allow)) => {
                if configured.iter().any(|f| !now.contains(f)) {
                    self.cancel_outside(&now);
                }
                self.cancel_switched_off(allow);
            }
        }
    }

    pub(super) fn archives(&self) -> Arc<dyn Archives> {
        self.archives
            .get_or_init(|| Arc::new(crate::WindowsArchives::new()))
            .clone()
    }

    pub(super) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// 這一版設定還有效。
    /// 現在套用的開關。
    pub(super) fn switches(&self) -> AiSwitches {
        self.folders
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .2
    }

    pub(super) fn current(&self, generation: u64) -> bool {
        !self.stopping.load(Ordering::SeqCst)
            && self.generation.load(Ordering::SeqCst) == generation
    }

    fn event(&self, event: RemoteEvent) {
        let _ = self.events.force_send(event);
    }

    fn log(&self, what: String, answer: &Answer) {
        let refused = match answer {
            Answer::Error { message, .. } => Some(message.clone()),
            _ => None,
        };
        self.event(RemoteEvent::Log(LogLine {
            at: SystemTime::now(),
            what: what.chars().take(LOG_LENGTH).collect(),
            refused,
        }));
    }
}

/// 開著的管道。丟掉就關閉、斷掉所有連線。
pub(super) struct Server {
    shared: Arc<Shared>,
    stop: Arc<Handle>,
    workers: Vec<JoinHandle<()>>,
    /// 「這個名稱有視窗在服務」的記號；管道都關掉之後才放掉。
    _claim: Handle,
}

/// 用具名 mutex 分辨「另一個檔案總管占著」（安靜等）和「別的程式占走名稱」（要說）。
/// `None`：已經有視窗在服務。行程結束時系統自己放掉。
fn claim(name: &str) -> Result<Option<Handle>, FmError> {
    let short = name.strip_prefix(wire::PIPE_PREFIX).unwrap_or(name);
    let mutex = wire::pipe_path(&format!(r"Global\{short}"));
    // SAFETY: 名稱以 0 結尾；不取得擁有權，只看它在不在。
    let handle = unsafe { CreateMutexW(None, false, wire::pcwstr(&mutex)) }
        .map_err(|_| failed(t!(win_ai::no_mark)))?;
    // SAFETY: 緊接在 CreateMutexW 之後讀。
    let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let handle = Handle(handle);
    Ok((!taken).then_some(handle))
}

fn failed(what: &str) -> FmError {
    error::new(ErrorKind::Other, t!(win_ai::cannot_start_because(what)))
}

impl Server {
    /// `None`：另一個視窗正在服務。
    pub(super) fn start(shared: &Arc<Shared>, name: Option<&str>) -> Result<Option<Self>, FmError> {
        let name = match name {
            Some(name) if wire::is_pipe_name(name) => name.to_string(),
            Some(_) => return Err(failed(t!(win_ai::bad_pipe_name))),
            None => wire::pipe_name().map_err(|_| failed(t!(win_ai::no_user)))?,
        };
        let Some(claim) = claim(&name)? else {
            return Ok(None);
        };
        let pipes = (0..CONNECTIONS)
            .map(|index| create(&name, index == 0))
            .collect::<Result<Vec<_>, _>>()?;
        let stop = Arc::new(wire::event().map_err(|_| failed(t!(win_ai::no_event)))?);
        shared.stopping.store(false, Ordering::SeqCst);
        let mut server = Server {
            shared: shared.clone(),
            stop: stop.clone(),
            workers: Vec::new(),
            _claim: claim,
        };
        for pipe in pipes {
            let (shared, stop) = (shared.clone(), stop.clone());
            let worker = thread::Builder::new()
                .name("fm-pipe".into())
                .spawn(move || work(&shared, pipe, &stop))
                .map_err(|_| failed(t!(win_ai::no_thread)))?;
            server.workers.push(worker);
        }
        Ok(Some(server))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        wire::signal(&self.stop);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// 只讓目前使用者開的一個管道執行個體。
fn create(name: &str, first: bool) -> Result<Handle, FmError> {
    let sid = wire::current_sid().map_err(|_| failed(t!(win_ai::no_user)))?;
    // `P`：不繼承任何東西；整個 DACL 只有這一條。
    let sddl = wire::pipe_path(&format!("O:{sid}D:P(A;;GA;;;{sid})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: sddl 以 0 結尾；descriptor 是可寫的變數。
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wire::pcwstr(&sddl),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(|e| error::from_windows(&e))?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let mut open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let path = wire::pipe_path(name);
    // SAFETY: path 以 0 結尾；attributes 與 descriptor 在呼叫期間有效。
    let pipe = unsafe {
        CreateNamedPipeW(
            wire::pcwstr(&path),
            open,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            CONNECTIONS,
            wire::REQUEST_LIMIT as u32,
            wire::REQUEST_LIMIT as u32,
            0,
            Some(&attributes),
        )
    };
    let error = windows::core::Error::from_thread();
    // SAFETY: descriptor 是上面配置的，只釋放這一次。
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    if pipe.is_invalid() {
        let reason = error::from_windows(&error).message;
        return Err(failed(&t!(win_ai::name_taken(&reason))));
    }
    Ok(Handle(pipe))
}

fn work(shared: &Arc<Shared>, pipe: Handle, stop: &Handle) {
    let Ok(mut channel) = Channel::new(pipe, Some(stop)) else {
        return;
    };
    while !shared.stopping.load(Ordering::SeqCst) {
        channel.clear();
        match channel.accept() {
            Ok(()) => {
                count(shared, 1);
                converse(shared, &mut channel);
                disconnect(&channel);
                count(shared, -1);
            }
            Err(Failure::Stopped) => break,
            // 用戶端連上又馬上走了。
            Err(_) => {
                disconnect(&channel);
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn disconnect(channel: &Channel) {
    // SAFETY: handle 由 channel 持有。
    let _ = unsafe { DisconnectNamedPipe(channel.handle()) };
}

fn count(shared: &Shared, change: isize) {
    let before = if change > 0 {
        shared.clients.fetch_add(1, Ordering::SeqCst)
    } else {
        shared.clients.fetch_sub(1, Ordering::SeqCst)
    };
    shared.event(RemoteEvent::Clients(before.saturating_add_signed(change)));
}

/// 一條連線：一問一答，直到對方關掉、太久沒講話或功能關閉。
fn converse(shared: &Arc<Shared>, channel: &mut Channel) {
    let mut idle = wire::TIMEOUT;
    loop {
        match channel.read_line(wire::REQUEST_LIMIT, idle) {
            Ok(line) => {
                let Some(answer) = respond(shared, &line) else {
                    return;
                };
                if send(channel, &answer).is_err() {
                    return;
                }
                idle = IDLE;
            }
            Err(Failure::TooLong) => {
                let answer = bad(t!(win_ai::request_too_big));
                shared.log(t!(win_ai::log_too_big).to_string(), &answer);
                if send(channel, &answer).is_ok() {
                    channel.drain(Duration::from_secs(1));
                }
                return;
            }
            Err(_) => return,
        }
    }
}

fn send(channel: &Channel, answer: &Answer) -> Result<(), Failure> {
    let line = serde_json::to_vec(answer).map_err(|_| Failure::Closed)?;
    channel.write_line(&line, wire::TIMEOUT)
}

fn bad(message: &str) -> Answer {
    Answer::Error {
        code: Refusal::BadRequest,
        message: message.into(),
    }
}

/// 共用設定檔裡現在還准哪些：把 `folders`、`allow` 收緊，功能被關掉回 `false`。
/// 讀不了就用最後一次讀到的；下一次要求會再讀。
pub(super) fn still_allowed(
    shared: &Shared,
    folders: &mut Folders,
    allow: &mut AiSwitches,
) -> bool {
    let Some(dir) = shared.follow.get() else {
        return true;
    };
    let store = Store::new(dir);
    let mut read = None;
    for attempt in 0.. {
        match store.read() {
            Ok(now) => {
                read = now.map(|s| (s.remote.enabled, s.remote.folders, s.remote.allow));
                break;
            }
            // 剛好在換檔。
            Err(_) if attempt < 3 => thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let mut seen = shared.seen.lock().unwrap_or_else(PoisonError::into_inner);
    if read.is_some() {
        *seen = read;
    }
    match &*seen {
        Some((enabled, now, switches)) => {
            folders.retain(|folder| now.contains(folder));
            *allow = allow.narrowed(*switches);
            *enabled
        }
        None => true,
    }
}

/// 現在套用的資料夾與開關（畫面給的，再用設定檔收緊）；功能關掉了回 `None`。
fn applied(shared: &Shared) -> (u64, Option<(Folders, AiSwitches)>) {
    let (generation, mut folders, mut allow) = shared
        .folders
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let enabled = still_allowed(shared, &mut folders, &mut allow);
    (generation, enabled.then_some((folders, allow)))
}

/// `None`：功能關掉了或正在收掉，什麼都不回。
fn respond(shared: &Arc<Shared>, line: &[u8]) -> Option<Answer> {
    let (generation, current) = applied(shared);
    let (folders, allow) = current?;
    let mut again = false;
    let (what, answer) = match request(line) {
        Ok((ask, task)) => {
            again = matches!(ask, Ask::Job { again: true, .. });
            let what = answer::describe(&ask);
            let created = Cell::new(None);
            let tool = ask.tool();
            let record = Record::of(shared, &ask, task.as_deref());
            let answer = match allow.refusal(tool) {
                Some(why) => Answer::error(Refusal::NotAllowed, why),
                None => handle(
                    shared,
                    (ask, task),
                    generation,
                    (folders.clone(), allow),
                    &created,
                ),
            };
            // 回覆前再核對一次：做的途中（這個或別的視窗）撤掉了就不給。
            let revoked = match applied(shared).1 {
                None => Some(Answer::error(Refusal::AiOff, t!(win_ai::just_turned_off))),
                Some((now, _)) if folders.iter().any(|f| !now.contains(f)) => Some(Answer::error(
                    Refusal::NotAllowed,
                    t!(win_ai::folders_changed),
                )),
                // 做的途中把這一類關掉了。
                Some((_, now)) => now
                    .refusal(tool)
                    .filter(|_| allow.refusal(tool).is_none())
                    .map(|why| Answer::error(Refusal::NotAllowed, why)),
            };
            if let Some(record) = record {
                match created.get().and_then(|id| shared.jobs.get(id)) {
                    Some(job) => record.follow(shared, &job),
                    None => record.answered(shared, revoked.as_ref().unwrap_or(&answer)),
                }
            }
            if revoked.is_some()
                && let Some(job) = created.get().and_then(|id| shared.jobs.get(id))
            {
                job.cancel();
            }
            (what, revoked.unwrap_or(answer))
        }
        Err(why) => (t!(win_ai::log_unknown).to_string(), bad(why)),
    };
    if shared.stopping() {
        return None;
    }
    if !again {
        shared.log(what, &answer);
    }
    Some(answer)
}

/// 一行要求：`Ask`，外加每個工具都可以帶的 `task`。
fn request(line: &[u8]) -> Result<(Ask, Option<String>), &'static str> {
    if let Ok(ask) = serde_json::from_slice::<Ask>(line) {
        return Ok((ask, None));
    }
    let unknown = || t!(win_ai::unknown_request);
    let mut value: serde_json::Value = serde_json::from_slice(line).map_err(|_| unknown())?;
    let task = match value.as_object_mut().and_then(|map| map.remove("task")) {
        Some(serde_json::Value::String(task)) if fm_core::ai_log::valid_task(&task) => task,
        Some(_) => return Err(t!(win_ai::bad_task)),
        None => return Err(unknown()),
    };
    let ask = serde_json::from_value(value).map_err(|_| unknown())?;
    Ok((ask, Some(task)))
}

/// 在另一條執行緒做：磁碟沒回應時，連線照樣在期限內得到答覆。
fn handle(
    shared: &Arc<Shared>,
    (ask, task): (Ask, Option<String>),
    generation: u64,
    (mut folders, allow): (Folders, AiSwitches),
    created: &Cell<Option<u64>>,
) -> Answer {
    let busy = |message: &str| Answer::Error {
        code: Refusal::Busy,
        message: message.into(),
    };
    // 只是在等工作做完的不算進「卡在磁碟上」的額度，另外限量，不占掉別人的連線。
    let waiting = ask.waits();
    let counter = match waiting {
        Some(_) => &shared.waiting,
        None => &shared.handlers,
    };
    let taken = counter.fetch_add(1, Ordering::SeqCst);
    if waiting.is_none() && taken >= HANDLERS {
        counter.fetch_sub(1, Ordering::SeqCst);
        return busy(t!(win_ai::disk_waiting));
    }
    // 要做事的等久一點：做得完就直接回結果，做不完由那一邊回工作編號。
    let long = ask.takes_long();
    let wait = match waiting {
        // 等的人太多：這一個馬上回目前進度。
        Some(_) if taken >= WAITERS => Duration::ZERO,
        Some(seconds) => Duration::from_secs(u64::from(seconds)),
        None if long => wire::JOB_WAIT,
        None => wire::TIMEOUT,
    };
    let deadline = Instant::now() + wait;
    let limit = deadline + if long { wire::TIMEOUT } else { Duration::ZERO };
    let (done, result) = mpsc::channel();
    let worker = shared.clone();
    let spawned = thread::Builder::new().name("fm-ask".into()).spawn(move || {
        let allowed = Allowed::new(&folders);
        folders.extend(worker.jobs.discs(|iso| allowed.covers(iso)));
        let cell = Cell::new(None);
        let request = Request {
            shared: &worker,
            generation,
            folders: &folders,
            allow,
            deadline,
            created: &cell,
            task: task.as_deref(),
        };
        let answer = request.answer(&ask);
        match waiting {
            Some(_) => &worker.waiting,
            None => &worker.handlers,
        }
        .fetch_sub(1, Ordering::SeqCst);
        let _ = done.send((answer, cell.get()));
    });
    if spawned.is_err() {
        counter.fetch_sub(1, Ordering::SeqCst);
        return busy(t!(win_ai::no_thread));
    }
    loop {
        match result.recv_timeout(Duration::from_millis(20)) {
            Ok((answer, job)) => {
                created.set(job);
                return answer;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return busy(t!(win_ai::processing_interrupted));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        // 要做事的不因為設定換版就丟下：回覆前另外核對。
        if Instant::now() >= limit || shared.stopping() || (!long && !shared.current(generation)) {
            return busy(t!(win_ai::timed_out));
        }
    }
}
