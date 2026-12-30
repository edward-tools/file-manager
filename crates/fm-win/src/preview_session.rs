//! PDF、Office、網頁的預覽：每一次都另外啟動一個 `fm.exe --preview-worker`。
//!
//! - 主程式這邊只把檔案讀進記憶體（翻頁、換工作表不必重讀），完全不解析：
//!   解析、畫圖都在工作行程，卡住或當掉只賠這一次。
//! - 不要結果了（換檔、關預覽）或超過 10 秒，整個 Job（含 WebView2 的行程）一起結束。

use std::ffi::OsStr;
use std::io::{BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{Document, DocumentBody, DocumentRequest, ErrorKind, FmError, Reply};
use fm_core::preview::{self, RichKind};
use fm_preview::protocol::{self, Task, WORKER_ARG};
use windows::Win32::Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::IO::CancelSynchronousIo;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, JOB_OBJECT_LIMIT_JOB_MEMORY, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateMutexW, ReleaseMutex, ResumeThread, TerminateProcess,
    WaitForSingleObject,
};
use windows::core::HSTRING;

use crate::{archive_worker, child, error, link, path, preview_cleanup, thumbnail};

/// 快速按上下鍵時，停不到這麼久的檔案不啟動行程。
const SETTLE: Duration = Duration::from_millis(100);
const POLL: Duration = Duration::from_millis(30);
/// 一次預覽最多這麼久。
const PATIENCE: Duration = Duration::from_secs(10);
/// WebView2 的資料夾最多同時用幾個（多個視窗一起開著網頁預覽）。
const SLOTS: usize = 8;
/// 網路上的檔案這麼久沒有任何進度就不等了。
const STALLED: Duration = Duration::from_secs(10);
/// 讀網路檔的執行緒最多同時幾個（卡住的那些放不掉時不再增加）。
const MOST_READERS: usize = 4;

/// 用哪個執行檔當工作行程、WebView2 的資料放哪裡。
#[derive(Clone, Default)]
pub(crate) struct Setup {
    /// `None` 是自己這個 exe。
    pub(crate) program: Option<PathBuf>,
    pub(crate) data_dir: Option<PathBuf>,
    /// 測試用：把每個檔案都當成在網路上。
    pub(crate) pretend_network: bool,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    /// 正在預覽的那個檔案的內容。
    file: Mutex<Option<Loaded>>,
    closing: AtomicBool,
    /// 佔著 WebView2 資料夾的預覽有幾個。
    drawing: AtomicUsize,
    /// 正在讀網路檔的執行緒。
    readers: Arc<AtomicUsize>,
}

/// 讀檔的那一邊回報進度、等的那一邊叫停。
#[derive(Default)]
struct Pulse {
    beats: AtomicUsize,
    stop: AtomicBool,
}

enum Watched<T> {
    Done(T),
    Cancelled,
    Stalled,
}

/// 在另一條執行緒做 `work`：`patience` 這麼久沒有進度就不等了（慢但有在前進的不算）。
/// 放棄的那條會被取消讀取；取消不掉的留在 `readers` 裡占一格，不會越開越多。
fn watched<T: Send + 'static>(
    patience: Duration,
    readers: &Arc<AtomicUsize>,
    cancelled: impl Fn() -> bool,
    work: impl FnOnce(&Pulse) -> T + Send + 'static,
) -> Watched<T> {
    struct Seat(Arc<AtomicUsize>);
    impl Drop for Seat {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let waiting = Instant::now();
    let seat = loop {
        let taken = readers.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < MOST_READERS).then_some(n + 1)
        });
        if taken.is_ok() {
            break Seat(readers.clone());
        }
        if cancelled() {
            return Watched::Cancelled;
        }
        if waiting.elapsed() > patience {
            return Watched::Stalled;
        }
        thread::sleep(POLL);
    };
    let pulse = Arc::new(Pulse::default());
    let (send, done) = mpsc::channel();
    let theirs = pulse.clone();
    let spawned = thread::Builder::new()
        .name("fm-preview-read".into())
        .spawn(move || {
            let _seat = seat;
            let _ = send.send(work(&theirs));
        });
    let Ok(reader) = spawned else {
        return Watched::Stalled;
    };
    let (mut seen, mut since) = (0, Instant::now());
    let gave_up = loop {
        match done.recv_timeout(POLL) {
            Ok(result) => return Watched::Done(result),
            Err(RecvTimeoutError::Disconnected) => return Watched::Stalled,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancelled() {
            break Watched::Cancelled;
        }
        let beats = pulse.beats.load(Ordering::SeqCst);
        if beats != seen {
            (seen, since) = (beats, Instant::now());
        } else if since.elapsed() > patience {
            break Watched::Stalled;
        }
    };
    pulse.stop.store(true, Ordering::SeqCst);
    // SAFETY: `reader` 還拿著那條執行緒的控制代碼。沒有在做的讀取就什麼都不做。
    let _ = unsafe { CancelSynchronousIo(HANDLE(reader.as_raw_handle())) };
    gave_up
}

#[derive(Clone)]
struct Loaded {
    path: PathBuf,
    size: u64,
    modified: u64,
    data: Arc<Vec<u8>>,
}

impl Setup {
    pub(crate) fn forget(&self) {
        if let Ok(mut file) = self.shared.file.lock() {
            *file = None;
        }
    }

    /// 停掉還在畫的網頁，再清掉 WebView2 的資料夾。
    pub(crate) fn shutdown(&self) {
        self.forget();
        self.shared.closing.store(true, Ordering::SeqCst);
        let started = Instant::now();
        while self.shared.drawing.load(Ordering::SeqCst) > 0
            && started.elapsed() < Duration::from_secs(4)
        {
            thread::sleep(POLL);
        }
        if let Some(data) = &self.data_dir {
            clean(data);
        }
    }

    fn cancelled(&self, reply: &Sender) -> bool {
        reply.is_closed() || self.shared.closing.load(Ordering::SeqCst)
    }

    /// 檔案內容。網路上的另開執行緒讀，伺服器卡住時不會一直停在載入中。
    fn fetch(
        &self,
        file: &Path,
        network: bool,
        request: DocumentRequest,
        reply: &Sender,
    ) -> Result<Option<Arc<Vec<u8>>>, FmError> {
        let network = network || self.pretend_network;
        if !network {
            return self.contents(file, false, request, &Pulse::default(), reply);
        }
        let (setup, file, sender) = (self.clone(), file.to_owned(), reply.clone());
        let read = watched(
            STALLED,
            &self.shared.readers,
            || self.cancelled(reply),
            move |pulse| setup.contents(&file, true, request, pulse, &sender),
        );
        match read {
            Watched::Done(result) => result,
            Watched::Cancelled => Ok(None),
            Watched::Stalled => Err(failed(fm_core::t!(win::preview::stalled))),
        }
    }

    /// 同一個檔案沒改過就用上次讀的。`None` 是不要結果了。
    fn contents(
        &self,
        file: &Path,
        network: bool,
        request: DocumentRequest,
        pulse: &Pulse,
        reply: &Sender,
    ) -> Result<Option<Arc<Vec<u8>>>, FmError> {
        let stat = thumbnail::stat(file)?;
        if stat.cloud_only {
            return Err(failed(fm_core::t!(win::preview::cloud_only_session)));
        }
        let too_large = || failed(fm_core::t!(win::preview::too_large));
        if stat.size > fm_preview::FILE_LIMIT {
            return Err(too_large());
        }
        let cached = self.shared.file.lock().ok().and_then(|f| f.clone());
        if let Some(loaded) = cached
            && loaded.path == file
            && (loaded.size, loaded.modified) == (stat.size, stat.modified)
        {
            return Ok(Some(loaded.data));
        }
        // 跟縮圖同一個規矩；使用者按了「載入預覽」才讀。
        if network && stat.size > thumbnail::NETWORK_LIMIT && !request.load_large {
            return Err(error::new(
                ErrorKind::TooLarge,
                fm_core::t!(win::preview::network_large),
            ));
        }
        let absolute = path::absolute(file).filter(|_| !stat.directory);
        let absolute = absolute.ok_or_else(|| failed(fm_core::t!(win::preview::unsupported)))?;
        // 連結在這裡被拒絕；三種分享模式全開，讀完就關，不擋別人改名、刪除。
        let mut opened = link::open(&absolute.verbatim())?;
        let mut data = Vec::with_capacity(usize::try_from(stat.size).unwrap_or_default());
        // 一段一段讀：換檔了就停。
        let mut part = vec![0; 1 << 16];
        loop {
            pulse.beats.fetch_add(1, Ordering::SeqCst);
            if self.cancelled(reply) || pulse.stop.load(Ordering::SeqCst) {
                return Ok(None);
            }
            let got = opened
                .read(&mut part)
                .map_err(|_| failed(fm_core::t!(win::preview::unreadable)))?;
            data.extend_from_slice(&part[..got]);
            if data.len() as u64 > fm_preview::FILE_LIMIT {
                return Err(too_large());
            }
            if got == 0 {
                break;
            }
        }
        let data = Arc::new(data);
        if let Ok(mut slot) = self.shared.file.lock()
            && !self.cancelled(reply)
        {
            *slot = Some(Loaded {
                path: file.to_owned(),
                size: stat.size,
                modified: stat.modified,
                data: data.clone(),
            });
        }
        Ok(Some(data))
    }
}

/// 清掉沒有人在用的 WebView2 資料夾（上次沒清到的、或要結束了）。
/// 別的視窗正在用的那個它拿著鎖，不會動到。
pub(crate) fn clean(data_dir: &Path) {
    let folder = data_dir.join("webview2");
    for number in 0..SLOTS {
        let own = folder.join(number.to_string());
        if !own.exists() {
            continue;
        }
        if let Some(_slot) = Slot::try_take(number) {
            // 瀏覽器行程剛結束時檔案可能還沒放開。
            for _ in 0..20 {
                if preview_cleanup::remove(data_dir, number) {
                    break;
                }
                thread::sleep(POLL);
            }
        }
    }
    preview_cleanup::remove_empty(data_dir);
}

pub(crate) fn start(
    setup: &Setup,
    file: &Path,
    kind: RichKind,
    request: DocumentRequest,
) -> Reply<Document> {
    let (reply, receiver) = async_channel::bounded(1);
    let setup = setup.clone();
    let file = file.to_owned();
    let network = path::server_key(&file).is_network();
    let spawned = thread::Builder::new()
        .name("fm-preview".into())
        .spawn(move || run(&setup, &file, network, kind, request, &reply));
    // 開不了執行緒時 `reply` 已經丟掉，畫面讀到通道關閉。
    drop(spawned);
    receiver
}

fn failed(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::Unsupported, message.into())
}

type Sender = async_channel::Sender<Result<Document, FmError>>;

fn run(
    setup: &Setup,
    file: &Path,
    network: bool,
    kind: RichKind,
    request: DocumentRequest,
    reply: &Sender,
) {
    thread::sleep(SETTLE);
    if setup.cancelled(reply) {
        return;
    }
    let data = match setup.fetch(file, network, request, reply) {
        Ok(Some(data)) => data,
        Ok(None) => return,
        Err(failure) => {
            let _ = reply.try_send(Err(failure));
            return;
        }
    };
    // 副檔名跟內容不一樣的先告訴畫面，它再照實際的內容要一次。
    let kind = if request.web {
        RichKind::Html
    } else if let Some(actual) = preview::actual(file, &data) {
        let _ = reply.try_send(Ok(Document {
            body: DocumentBody::Disguised(actual),
            pictures: Vec::new(),
            page: 0,
            pages: 0,
            sheets: Vec::new(),
            truncated: false,
        }));
        return;
    } else {
        kind
    };
    let mut task = Task {
        path: file.as_os_str().encode_wide().collect(),
        kind,
        request,
        size: data.len() as u64,
        data_dir: None,
    };
    let mut slot = None;
    if kind == RichKind::Html {
        let Some(folder) = setup.data_dir.as_deref() else {
            let _ = reply.try_send(Err(failed(fm_core::t!(win::preview::web_failed))));
            return;
        };
        slot = Slot::take(setup, reply);
        let Some(slot) = &slot else {
            return;
        };
        task.data_dir = Some(folder.join("webview2").join(slot.number.to_string()));
    }
    match Worker::start(setup.program.clone(), &task, data) {
        Ok(worker) => worker.wait(setup, reply),
        Err(_) => {
            let _ = reply.try_send(Err(failed(fm_core::t!(win::preview::cannot_start))));
        }
    }
    // 工作行程與它開的行程都結束了才放掉資料夾。
    drop(slot);
}

/// 解壓工作行程的同一種 Job，但上限另外管到整個 Job 加起來：
/// WebView2 會開好幾個行程。
fn preview_job() -> std::io::Result<OwnedHandle> {
    let job = archive_worker::limited_job()?;
    let mut limits = job_limits(&job)?;
    limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
    limits.JobMemoryLimit = limits.ProcessMemoryLimit;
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

fn job_limits(job: &OwnedHandle) -> std::io::Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: 結構大小相符。
    unsafe {
        QueryInformationJobObject(
            Some(HANDLE(job.as_raw_handle())),
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of_val(&limits) as u32,
            None,
        )
    }?;
    Ok(limits)
}

struct Worker {
    process: OwnedHandle,
    job: OwnedHandle,
    answers: mpsc::Receiver<Option<Result<Document, String>>>,
    /// 開著到工作行程結束。
    _input: Arc<std::fs::File>,
}

impl Worker {
    fn start(program: Option<PathBuf>, task: &Task, data: Arc<Vec<u8>>) -> std::io::Result<Worker> {
        let program = match program {
            Some(program) => program,
            None => std::env::current_exe()?,
        };
        let job = preview_job()?;
        let started = child::launch(&program, &[OsStr::new(WORKER_ARG)], CREATE_SUSPENDED)?;
        let process = HANDLE(started.process.as_raw_handle());
        // SAFETY: 兩個控制代碼都有效。加不進去就不讓它跑。
        if let Err(failure) =
            unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), process) }
        {
            // SAFETY: 自己剛啟動、還沒開始跑的行程。
            let _ = unsafe { TerminateProcess(process, 1) };
            return Err(failure.into());
        }
        // SAFETY: 暫停中的主執行緒。
        unsafe { ResumeThread(HANDLE(started.thread.as_raw_handle())) };
        let input = Arc::new(started.input);
        let mut line = serde_json::to_vec(task)?;
        line.push(b'\n');
        // 另一條執行緒寫：工作行程不讀的話也不會卡住這裡的計時。
        let pipe = input.clone();
        thread::Builder::new()
            .name("fm-preview-writer".into())
            .spawn(move || {
                let mut pipe = &*pipe;
                // 寫不進去就是工作行程沒了，等結果的那邊會知道。
                let _ = pipe.write_all(&line).and_then(|()| pipe.write_all(&data));
            })?;
        let (send, answers) = mpsc::channel();
        let output = started.output;
        thread::Builder::new()
            .name("fm-preview-reader".into())
            .spawn(move || {
                let _ = send.send(protocol::read_answer(&mut BufReader::new(output)).ok());
            })?;
        Ok(Worker {
            process: started.process,
            job,
            answers,
            _input: input,
        })
    }

    fn wait(self, setup: &Setup, reply: &Sender) {
        let started = Instant::now();
        let result = loop {
            if setup.cancelled(reply) {
                // 不要結果了：直接結束（`Drop`）。
                return;
            }
            if started.elapsed() > PATIENCE {
                break Err(fm_core::t!(win::preview::timed_out).to_owned());
            }
            match self.answers.recv_timeout(POLL) {
                Ok(Some(answer)) => {
                    let _ = reply.try_send(answer.map_err(failed));
                    // 讓它自己收尾（WebView2 關得比較乾淨）。
                    // SAFETY: 控制代碼有效。
                    unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 2000) };
                    return;
                }
                Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                    break Err(fm_core::t!(win::preview::cannot_show).to_owned());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let _ = reply.try_send(result.map_err(failed));
    }

    fn running(&self) -> u32 {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: 結構大小相符。
        let queried = unsafe {
            QueryInformationJobObject(
                Some(HANDLE(self.job.as_raw_handle())),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                None,
            )
        };
        if queried.is_ok() {
            info.ActiveProcesses
        } else {
            0
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: 只結束自己建的 Job 裡的行程。
        let _ = unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) };
        let started = Instant::now();
        while self.running() > 0 && started.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// WebView2 的一個資料夾同時只給一個工作行程：共用的話它們會共用瀏覽器行程，
/// 結束其中一個會把另一個的也帶走。
struct Slot {
    number: usize,
    mutex: OwnedHandle,
    /// 預覽佔用的才算進 `drawing`（清理用的不算）。
    counted: Option<Arc<Shared>>,
}

impl Slot {
    /// 沒有人在用才拿得到。
    fn try_take(number: usize) -> Option<Slot> {
        let name = HSTRING::from(format!("Local\\fm-preview-web-{number}"));
        // SAFETY: 名稱有效；成功時控制代碼由 OwnedHandle 擁有。
        let mutex = unsafe { CreateMutexW(None, false, &name) }.ok()?;
        // SAFETY: 剛取得的控制代碼。
        let mutex = unsafe { OwnedHandle::from_raw_handle(mutex.0) };
        // SAFETY: 控制代碼有效。
        let got = unsafe { WaitForSingleObject(HANDLE(mutex.as_raw_handle()), 0) };
        (got == WAIT_OBJECT_0 || got == WAIT_ABANDONED).then_some(Slot {
            number,
            mutex,
            counted: None,
        })
    }

    fn take(setup: &Setup, reply: &Sender) -> Option<Slot> {
        while !setup.cancelled(reply) {
            if let Some(mut slot) = (0..SLOTS).find_map(Slot::try_take) {
                setup.shared.drawing.fetch_add(1, Ordering::SeqCst);
                slot.counted = Some(setup.shared.clone());
                return Some(slot);
            }
            thread::sleep(POLL);
        }
        None
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // SAFETY: 這條執行緒持有它。
        let _ = unsafe { ReleaseMutex(HANDLE(self.mutex.as_raw_handle())) };
        if let Some(shared) = &self.counted {
            shared.drawing.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning_leaves_folders_another_window_is_using() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/preview-clean-test");
        // 用另一條執行緒拿鎖（同一條執行緒拿兩次會成功）。
        let (taken, wait_taken) = mpsc::channel();
        let (done, wait_done) = mpsc::channel::<()>();
        let other = thread::spawn(move || {
            let slot = loop {
                if let Some(slot) = (0..SLOTS).find_map(Slot::try_take) {
                    break slot;
                }
                thread::sleep(POLL);
            };
            taken.send(slot.number).unwrap();
            let _ = wait_done.recv();
        });
        let used = wait_taken.recv().unwrap();
        let folder = |n: usize| data.join("webview2").join(n.to_string());
        let free = (used + 1) % SLOTS;
        std::fs::create_dir_all(folder(used)).unwrap();
        std::fs::create_dir_all(folder(free)).unwrap();
        clean(&data);
        assert!(folder(used).exists(), "正在用的被刪了");
        assert!(!folder(free).exists(), "沒人用的沒清掉");
        drop(done);
        other.join().unwrap();
        clean(&data);
        assert!(!data.join("webview2").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }
    use windows::Win32::System::JobObjects::{
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };

    #[test]
    fn a_stalled_read_is_given_up_but_a_slow_one_is_not() {
        let readers = Arc::new(AtomicUsize::new(0));
        let patience = Duration::from_millis(300);
        let slow = watched(
            patience,
            &readers,
            || false,
            |pulse| {
                for _ in 0..12 {
                    thread::sleep(Duration::from_millis(100));
                    pulse.beats.fetch_add(1, Ordering::SeqCst);
                }
                7
            },
        );
        assert!(matches!(slow, Watched::Done(7)));
        // 卡住的：照時間放棄，放不掉的最多 `MOST_READERS` 個。
        let (release, held) = async_channel::unbounded::<()>();
        for _ in 0..MOST_READERS + 3 {
            let held = held.clone();
            let started = Instant::now();
            let stuck = watched(
                patience,
                &readers,
                || false,
                move |_| {
                    let _ = held.recv_blocking();
                },
            );
            assert!(matches!(stuck, Watched::Stalled));
            assert!(started.elapsed() < Duration::from_secs(5));
            assert!(readers.load(Ordering::SeqCst) <= MOST_READERS);
        }
        // 換檔了不必等它。
        let started = Instant::now();
        let gone = watched(Duration::from_secs(60), &readers, || true, |_| ());
        assert!(matches!(gone, Watched::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(release);
        while readers.load(Ordering::SeqCst) > 0 {
            thread::sleep(POLL);
        }
    }

    #[test]
    fn the_memory_limit_covers_the_whole_job() {
        let limits = job_limits(&preview_job().unwrap()).unwrap();
        let flags = limits.BasicLimitInformation.LimitFlags;
        assert!(flags.contains(JOB_OBJECT_LIMIT_JOB_MEMORY));
        assert!(flags.contains(JOB_OBJECT_LIMIT_PROCESS_MEMORY));
        assert!(flags.contains(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE));
        assert!(limits.JobMemoryLimit > 0);
    }
}
