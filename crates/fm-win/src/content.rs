//! 搜尋檔案內容：一層一層走（同 [`crate::under`]），邊走邊把檔案分給讀檔的執行緒。
//!
//! - 文字檔自己讀（UTF-8、UTF-16、Big5，判斷方式同預覽）；二進位檔不算。
//! - Office 與 PDF 的解析在另一個行程（`fm.exe --search-worker`，有記憶體上限）：壞檔讓它
//!   當掉或卡住只賠那一個檔案，下一個檔案換一個新行程。
//! - 雲端未下載的不讀（開檔也帶「不要下載」旗標）；連結不跟。
//! - 丟掉 `Receiver` 就停：每讀一段、每等一下都看一次。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender;
use fm_core::api::{Entry, EntryKind};
use fm_core::preview::{self, RichKind};
use fm_core::search::{
    CONTENT_TEXT_LIMIT, ContentHit, ContentSkips, NO_TEXT, Needle, UnderEvent, UnderQuery,
};
use fm_preview::protocol::{LONGEST_ANSWER, SEARCH_ARG, SearchAnswer, SearchTask};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, TerminateJobObject};
use windows::Win32::System::Threading::{CREATE_SUSPENDED, ResumeThread, TerminateProcess};

use crate::meta::TypeNames;
use crate::{archive_worker, child, link, path, thumbnail, under};

/// 讀文字檔、讀 Office 檔的執行緒各幾個。
const TEXT_READERS: usize = 4;
const OFFICE_READERS: usize = 2;
/// 排隊中的檔案最多幾個（走得比讀得快時停下來等）。
const QUEUE: usize = 256;
/// 一個 Office 檔最多解析這麼久；PDF 頁數多，給久一點。
const PATIENCE: Duration = Duration::from_secs(10);
const PDF_PATIENCE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(30);
/// 一個工作行程做這麼多件就換新的，記憶體不會越積越多。
const JOBS_PER_WORKER: usize = 200;
const PROGRESS: Duration = Duration::from_millis(200);
/// Office、PDF 超過這麼大的一次只讀一個：兩個大檔一起放在記憶體裡要近 1 GB。
const BIG: u64 = 64 << 20;
/// 判斷是不是二進位檔看開頭這麼多。
const HEAD: usize = 8 << 10;

struct Shared<'a> {
    events: &'a Sender<UnderEvent>,
    needle: Needle,
    /// 使用者打的原字串（傳給工作行程）。
    text: &'a str,
    limit: usize,
    found: AtomicUsize,
    too_large: AtomicU64,
    cloud: AtomicU64,
    unreadable: AtomicU64,
    no_text: AtomicU64,
    /// 超過 [`BIG`] 的 Office、PDF 輪流讀。
    big: Mutex<()>,
}

impl Shared<'_> {
    /// 沒人要了，或已經找到太多。
    fn over(&self) -> bool {
        self.events.is_closed() || self.found.load(SeqCst) >= self.limit
    }

    fn hit(&self, entry: Entry, hit: ContentHit) {
        if self.found.fetch_add(1, SeqCst) < self.limit {
            let _ = self.events.try_send(UnderEvent::Hits(vec![(entry, hit)]));
        }
    }

    fn count(counter: &AtomicU64) {
        counter.fetch_add(1, SeqCst);
    }
}

pub(crate) fn search(
    types: &TypeNames,
    query: &UnderQuery,
    events: &Sender<UnderEvent>,
    limit: usize,
    worker: Option<PathBuf>,
) {
    let matches = query.matcher();
    // 什麼都沒打就沒有要找的。
    let Some(needle) = Needle::new(&query.text) else {
        let _ = events.try_send(UnderEvent::Done {
            folders: 0,
            skipped: 0,
            truncated: false,
        });
        return;
    };
    let shared = Shared {
        events,
        needle,
        text: &query.text,
        limit,
        found: AtomicUsize::new(0),
        too_large: AtomicU64::new(0),
        cloud: AtomicU64::new(0),
        unreadable: AtomicU64::new(0),
        no_text: AtomicU64::new(0),
        big: Mutex::new(()),
    };
    let (mut folders, mut skipped) = (0u64, 0u64);
    let mut failed = false;
    thread::scope(|scope| {
        let (texts, text_jobs) = mpsc::sync_channel::<Entry>(QUEUE);
        let (offices, office_jobs) = mpsc::sync_channel::<Entry>(QUEUE);
        let text_jobs = Arc::new(Mutex::new(text_jobs));
        let office_jobs = Arc::new(Mutex::new(office_jobs));
        for _ in 0..TEXT_READERS {
            let (jobs, shared) = (text_jobs.clone(), &shared);
            scope.spawn(move || {
                while let Some(entry) = take(&jobs) {
                    if !shared.over() {
                        text_file(shared, entry);
                    }
                }
            });
        }
        for _ in 0..OFFICE_READERS {
            let (jobs, shared, program) = (office_jobs.clone(), &shared, worker.clone());
            scope.spawn(move || {
                let mut office = Office::new(program);
                while let Some(entry) = take(&jobs) {
                    if !shared.over() {
                        office.file(shared, entry);
                    }
                }
            });
        }
        drop((text_jobs, office_jobs));

        let mut queue = VecDeque::from([query.folder.clone()]);
        let mut said = Instant::now();
        while let Some(folder) = queue.pop_front() {
            if shared.over() {
                break;
            }
            let mut deeper: Vec<PathBuf> = Vec::new();
            let result = under::read(&folder, types, |entry| {
                let hidden = entry.flags.hidden || entry.flags.system;
                if entry.kind == EntryKind::Folder {
                    if !entry.flags.link && (query.show_hidden || !hidden) {
                        deeper.push(entry.location.clone());
                    }
                } else if !entry.flags.link && matches(&entry) {
                    hand_out(&shared, entry, &texts, &offices);
                }
                !shared.over()
            });
            match result {
                Ok(()) => folders += 1,
                Err(failure) if folders == 0 && folder == query.folder => {
                    let _ = events.try_send(UnderEvent::Failed(failure));
                    failed = true;
                    break;
                }
                Err(_) => skipped += 1,
            }
            if said.elapsed() >= PROGRESS {
                said = Instant::now();
                let _ = events.try_send(UnderEvent::Progress(folders));
            }
            queue.extend(deeper);
        }
        // 放掉送的那一端，讀完排著的就結束。
        drop((texts, offices));
    });
    if failed {
        return;
    }
    let _ = events.try_send(UnderEvent::Skipped(ContentSkips {
        too_large: shared.too_large.load(SeqCst),
        cloud: shared.cloud.load(SeqCst),
        unreadable: shared.unreadable.load(SeqCst),
        no_text: shared.no_text.load(SeqCst),
    }));
    let _ = events.try_send(UnderEvent::Done {
        folders,
        skipped,
        truncated: shared.found.load(SeqCst) > limit,
    });
}

fn take(jobs: &Mutex<Receiver<Entry>>) -> Option<Entry> {
    jobs.lock().ok()?.recv().ok()
}

/// 等到輪到自己；不要結果了就回 `None`。
fn wait_turn(gate: &Mutex<()>, over: impl Fn() -> bool) -> Option<MutexGuard<'_, ()>> {
    loop {
        if over() {
            return None;
        }
        match gate.try_lock() {
            Ok(turn) => return Some(turn),
            Err(TryLockError::Poisoned(broken)) => return Some(broken.into_inner()),
            Err(TryLockError::WouldBlock) => thread::sleep(POLL),
        }
    }
}

/// 一看就是二進位的副檔名不讀。
fn never_text(extension: &str) -> bool {
    matches!(
        extension,
        "exe"
            | "dll"
            | "sys"
            | "msi"
            | "zip"
            | "7z"
            | "rar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "lz4"
            | "apk"
            | "jar"
            | "msix"
            | "appx"
            | "nupkg"
            | "whl"
            | "epub"
            | "odt"
            | "ods"
            | "odp"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "mdb"
            | "accdb"
            | "vhd"
            | "vhdx"
            | "vmdk"
            | "webm"
            | "wmv"
            | "flv"
            | "mpg"
            | "mpeg"
            | "m4v"
            | "ogg"
            | "opus"
            | "aac"
            | "wma"
            | "avif"
            | "psd"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "iso"
            | "cab"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "webp"
            | "heic"
            | "tif"
            | "tiff"
            | "ico"
            | "mp3"
            | "mp4"
            | "mkv"
            | "avi"
            | "mov"
            | "wav"
            | "flac"
            | "m4a"
    )
}

fn office_kind(file: &Path) -> bool {
    matches!(
        preview::rich_kind(file),
        Some(RichKind::Word | RichKind::Excel | RichKind::Slides | RichKind::Pdf)
    )
}

fn hand_out(
    shared: &Shared<'_>,
    entry: Entry,
    texts: &SyncSender<Entry>,
    offices: &SyncSender<Entry>,
) {
    let office = office_kind(&entry.location);
    if !office && never_text(&preview::extension(&entry.location)) {
        return;
    }
    if entry.flags.cloud_only {
        return Shared::count(&shared.cloud);
    }
    let queue = if office { offices } else { texts };
    // 讀的那邊都沒了（不會發生）就算了。
    let _ = queue.send(entry);
}

/// 打開來讀；清單之後才變成雲端檔案的也不讀。`None` 時已經記到該記的數目裡。
fn open(shared: &Shared<'_>, file: &Path) -> Option<(File, u64)> {
    let Ok(stat) = thumbnail::stat(file) else {
        Shared::count(&shared.unreadable);
        return None;
    };
    if stat.cloud_only {
        Shared::count(&shared.cloud);
        return None;
    }
    let opened = path::absolute(file).and_then(|p| link::open(&p.verbatim()).ok());
    if opened.is_none() {
        Shared::count(&shared.unreadable);
    }
    Some((opened?, stat.size))
}

/// 讀到最後（最多 `most`）；沒人要了回 `None`。
fn read_all(shared: &Shared<'_>, file: &mut File, data: &mut Vec<u8>, most: u64) -> Option<()> {
    let mut part = vec![0; 1 << 17];
    loop {
        if shared.over() {
            return None;
        }
        match file.read(&mut part) {
            Ok(0) => return Some(()),
            Ok(got) => data.extend_from_slice(&part[..got]),
            Err(_) => {
                Shared::count(&shared.unreadable);
                return None;
            }
        }
        if data.len() as u64 > most {
            Shared::count(&shared.too_large);
            return None;
        }
    }
}

fn text_file(shared: &Shared<'_>, entry: Entry) {
    let Some((mut file, size)) = open(shared, &entry.location) else {
        return;
    };
    let mut data = Vec::new();
    if (&mut file)
        .take(HEAD as u64)
        .read_to_end(&mut data)
        .is_err()
    {
        return Shared::count(&shared.unreadable);
    }
    // 開頭就看得出不是文字的：到此為止，不搜，也不算「略過」。
    if crate::preview::decode(&data, size > data.len() as u64).is_none() {
        return;
    }
    if size > CONTENT_TEXT_LIMIT {
        return Shared::count(&shared.too_large);
    }
    data.reserve(usize::try_from(size).unwrap_or_default());
    if read_all(shared, &mut file, &mut data, CONTENT_TEXT_LIMIT).is_none() {
        return;
    }
    drop(file);
    let Some((text, _)) = crate::preview::decode(&data, false) else {
        return;
    };
    drop(data);
    if let Some(hit) = shared.needle.text(&text) {
        shared.hit(entry, hit);
    }
}

/// 一條讀 Office 檔的執行緒，和它的工作行程。
struct Office {
    program: Option<PathBuf>,
    worker: Option<Worker>,
}

impl Office {
    fn new(program: Option<PathBuf>) -> Office {
        Office {
            program,
            worker: None,
        }
    }

    fn file(&mut self, shared: &Shared<'_>, entry: Entry) {
        let Some((mut file, size)) = open(shared, &entry.location) else {
            return;
        };
        if size > fm_preview::FILE_LIMIT {
            return Shared::count(&shared.too_large);
        }
        // 拿到的要留到解析完。
        let _turn = match size > BIG {
            true => match wait_turn(&shared.big, || shared.over()) {
                Some(turn) => Some(turn),
                None => return,
            },
            false => None,
        };
        let mut data = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
        if read_all(shared, &mut file, &mut data, fm_preview::FILE_LIMIT).is_none() {
            return;
        }
        drop(file);
        // 副檔名是舊版 Office、內容其實是網頁或文字的照文字找。
        if preview::actual(&entry.location, &data).is_some() {
            let found =
                crate::preview::decode(&data, false).and_then(|(t, _)| shared.needle.text(&t));
            if let Some(hit) = found {
                shared.hit(entry, hit);
            }
            return;
        }
        match self.ask(shared, &entry.location, data) {
            Some(Ok(Some(hit))) => shared.hit(entry, hit),
            Some(Ok(None)) => {}
            Some(Err(why)) if why == NO_TEXT => Shared::count(&shared.no_text),
            Some(Err(_)) => Shared::count(&shared.unreadable),
            // 不要了。
            None => {}
        }
    }

    /// `None` 是不要結果了；工作行程當掉、逾時算讀不懂。
    fn ask(&mut self, shared: &Shared<'_>, file: &Path, data: Vec<u8>) -> Option<SearchAnswer> {
        let broken = || Some(Err(String::new()));
        if self
            .worker
            .as_ref()
            .is_some_and(|w| w.done >= JOBS_PER_WORKER)
        {
            self.worker = None;
        }
        if self.worker.is_none() {
            self.worker = Worker::start(self.program.clone()).ok();
        }
        let Some(worker) = self.worker.as_mut() else {
            return broken();
        };
        let task = SearchTask {
            path: file.as_os_str().encode_wide().collect(),
            text: shared.text.to_owned(),
            size: data.len() as u64,
        };
        let Ok(mut line) = serde_json::to_vec(&task) else {
            return broken();
        };
        line.push(b'\n');
        worker.done += 1;
        if worker.jobs.send((line, data)).is_err() {
            self.worker = None;
            return broken();
        }
        let patience = match preview::rich_kind(file) {
            Some(RichKind::Pdf) => PDF_PATIENCE,
            _ => PATIENCE,
        };
        let started = Instant::now();
        loop {
            if shared.over() {
                self.worker = None;
                return None;
            }
            match worker.answers.recv_timeout(POLL) {
                Ok(answer) => return Some(answer),
                Err(RecvTimeoutError::Timeout) if started.elapsed() <= patience => {}
                Err(_) => {
                    self.worker = None;
                    return broken();
                }
            }
        }
    }
}

struct Worker {
    job: OwnedHandle,
    /// 寫工作進去的執行緒：工作行程不讀的話也不會卡住計時。
    jobs: mpsc::Sender<(Vec<u8>, Vec<u8>)>,
    answers: Receiver<SearchAnswer>,
    done: usize,
}

impl Worker {
    fn start(program: Option<PathBuf>) -> std::io::Result<Worker> {
        let program = match program {
            Some(program) => program,
            None => std::env::current_exe()?,
        };
        let job = archive_worker::limited_job()?;
        let started = child::launch(&program, &[OsStr::new(SEARCH_ARG)], CREATE_SUSPENDED)?;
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
        let (jobs, queued) = mpsc::channel::<(Vec<u8>, Vec<u8>)>();
        let mut input = started.input;
        thread::Builder::new()
            .name("fm-search-writer".into())
            .spawn(move || {
                for (line, data) in queued {
                    let sent = input.write_all(&line).and_then(|()| input.write_all(&data));
                    if sent.is_err() {
                        break;
                    }
                }
            })?;
        let (send, answers) = mpsc::channel();
        let mut output = BufReader::new(started.output);
        thread::Builder::new()
            .name("fm-search-reader".into())
            .spawn(move || {
                loop {
                    let mut line = Vec::new();
                    let got = (&mut output)
                        .take(LONGEST_ANSWER)
                        .read_until(b'\n', &mut line);
                    let answer = got
                        .ok()
                        .and_then(|_| serde_json::from_slice::<SearchAnswer>(&line).ok());
                    // 工作行程不在了或回了看不懂的：放掉送的那端，等的那邊就知道。
                    let Some(answer) = answer else { break };
                    if send.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Worker {
            job,
            jobs,
            answers,
            done: 0,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: 只結束自己建的 Job 裡的行程。
        let _ = unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) };
    }
}

#[cfg(test)]
mod big_tests {
    use super::*;

    #[test]
    fn big_files_take_turns_and_waiting_can_be_cancelled() {
        let gate = Mutex::new(());
        let first = wait_turn(&gate, || false).unwrap();
        let asked = AtomicUsize::new(0);
        // 有人拿著：等到不要了就走。
        assert!(wait_turn(&gate, || asked.fetch_add(1, SeqCst) > 2).is_none());
        thread::scope(|scope| {
            let second = scope.spawn(|| wait_turn(&gate, || false).is_some());
            thread::sleep(POLL * 3);
            assert!(!second.is_finished());
            drop(first);
            assert!(second.join().unwrap());
        });
    }
}
