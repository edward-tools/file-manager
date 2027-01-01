//! 監看資料夾：`ReadDirectoryChangesW`，200 毫秒合併。
//!
//! 目錄 handle 允許別人讀、寫、刪除，所以監看中的資料夾仍可改名、刪除。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use fm_core::api::WatchEvent;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_FUNCTION, ERROR_IO_INCOMPLETE, ERROR_NOT_SUPPORTED,
    ERROR_NOTIFY_ENUM_DIR, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NAME_NORMALIZED, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFinalPathNameByHandleW, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::PCWSTR;

use crate::path::{self, wide};
use crate::sched::Key;

const MERGE: Duration = Duration::from_millis(200);
const TICK_MS: u32 = 50;
/// 取消後最多等這麼久。
const CANCEL_WAIT_MS: u32 = 2000;
/// 每台伺服器同時最多幾條監看執行緒（卡在開資料夾的也算）。
const PER_SERVER: usize = 32;
/// 一次有變的名稱超過這麼多就整個重列。
const MAX_NAMES: usize = 256;
/// 網路磁碟的緩衝區上限是 64 KB。
const BUFFER_WORDS: usize = 16 * 1024;

/// 監看執行緒的帳：每台伺服器的 `Arc` 被幾條執行緒拿著就是幾條。
#[derive(Default)]
pub(crate) struct Watchers {
    live: Mutex<HashMap<Key, Arc<()>>>,
}

impl Watchers {
    /// `stuck`：這台伺服器已判定卡住。`body` 回 `None` 表示監看中斷。
    pub(crate) fn start(
        &self,
        key: &Key,
        stuck: bool,
        body: impl FnOnce(&Sender<WatchEvent>) -> Option<()> + Send + 'static,
    ) -> Receiver<WatchEvent> {
        let (events, receiver) = async_channel::unbounded();
        let slot = if stuck { None } else { self.slot(key) };
        let spawned = slot.is_some_and(|slot| {
            let sender = events.clone();
            thread::Builder::new()
                .name("fm-watch".into())
                .spawn(move || {
                    let _slot = slot;
                    if body(&sender).is_none() {
                        let _ = sender.try_send(WatchEvent::Lost);
                    }
                })
                .is_ok()
        });
        if !spawned {
            let _ = events.try_send(WatchEvent::Lost);
        }
        receiver
    }

    /// 佔一個名額；網路位置滿了回 `None`。
    fn slot(&self, key: &Key) -> Option<Arc<()>> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let count = live.entry(key.clone()).or_default();
        // 表裡自己拿著一份。
        let full = key.is_network() && Arc::strong_count(count) > PER_SERVER;
        (!full).then(|| count.clone())
    }
}

pub(crate) struct Handle(pub(crate) HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle 是本模組開的，只關這一次。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn open_directory(folder: &Path) -> Option<Handle> {
    let name = wide(path::absolute(folder)?.verbatim());
    // SAFETY: name 以 0 結尾；只要求列目錄的權限。
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    };
    handle.ok().map(Handle)
}

/// 目前實際路徑；資料夾被改名或刪除後會不一樣。
fn final_path(directory: &Handle) -> Vec<u16> {
    let mut buffer = vec![0u16; 32 * 1024];
    // SAFETY: directory 有效；buffer 長度由切片帶入。
    let length =
        unsafe { GetFinalPathNameByHandleW(directory.0, &mut buffer, FILE_NAME_NORMALIZED) };
    buffer.truncate((length as usize).min(buffer.len()));
    buffer
}

/// 一次非同步讀取。丟掉時先取消並等它結束，緩衝區才能釋放。
struct Pending<'a> {
    directory: &'a Handle,
    overlapped: Box<OVERLAPPED>,
    buffer: Vec<u32>,
    active: bool,
}

/// `ReadDirectoryChangesW` 送出的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Issue {
    Waiting,
    /// 變化太多，這次沒有排進去：當成有變化，下一輪重送。
    Overflow,
    /// 這個位置不會通知變更（例如 WSL 的 `\\wsl.localhost`），資料夾本身沒事。
    Unsupported,
    Broken,
}

/// 一次送出或完成之後監看要怎麼走。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Changed,
    /// 結束監看；`lost` 才回報「看不到了」。
    Stop {
        lost: bool,
    },
}

/// `done`：這是非同步完成的結果。WSL 兩種時候都可能回「不支援」。
fn step(issue: Issue, done: bool) -> Step {
    match issue {
        Issue::Waiting if !done => Step::Wait,
        Issue::Waiting | Issue::Overflow => Step::Changed,
        Issue::Unsupported => Step::Stop { lost: false },
        Issue::Broken => Step::Stop { lost: true },
    }
}

fn issue_outcome(result: windows::core::Result<()>) -> Issue {
    match result {
        Ok(()) => Issue::Waiting,
        Err(failure) if failure.code() == ERROR_NOTIFY_ENUM_DIR.to_hresult() => Issue::Overflow,
        Err(failure)
            if failure.code() == ERROR_INVALID_FUNCTION.to_hresult()
                || failure.code() == ERROR_NOT_SUPPORTED.to_hresult() =>
        {
            Issue::Unsupported
        }
        Err(_) => Issue::Broken,
    }
}

impl<'a> Pending<'a> {
    fn new(directory: &'a Handle, event: &Handle) -> Self {
        Pending {
            directory,
            overlapped: Box::new(OVERLAPPED {
                hEvent: event.0,
                ..Default::default()
            }),
            buffer: vec![0u32; BUFFER_WORDS],
            active: false,
        }
    }

    fn issue(&mut self) -> Issue {
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_CREATION;
        // SAFETY: buffer（DWORD 對齊）與 overlapped 都在堆上，位置固定，
        // 而且 Drop 會等這次讀取結束才釋放它們（等不到就不釋放）。
        let result = unsafe {
            ReadDirectoryChangesW(
                self.directory.0,
                self.buffer.as_mut_ptr().cast(),
                (self.buffer.len() * 4) as u32,
                false,
                filter,
                None,
                Some(&mut *self.overlapped),
                None,
            )
        };
        let outcome = issue_outcome(result);
        self.active = outcome == Issue::Waiting;
        outcome
    }

    /// 剛完成的那一次通知了哪些名稱；`None`：不知道（位元組是 0 就是放不下）。
    fn names(&self, bytes: u32) -> Option<Vec<OsString>> {
        let data: &[u32] = &self.buffer;
        names_in(data, (bytes as usize).min(data.len() * 4))
    }

    /// 不等待地回收結果與位元組數。`None` 表示還沒完成。
    fn finish(&mut self) -> Option<(Issue, u32)> {
        let mut bytes = 0u32;
        // SAFETY: overlapped 是目前這一次讀取。
        match unsafe { GetOverlappedResult(self.directory.0, &*self.overlapped, &mut bytes, false) }
        {
            Err(failure) if failure.code() == ERROR_IO_INCOMPLETE.to_hresult() => None,
            result => {
                self.active = false;
                Some((issue_outcome(result), bytes))
            }
        }
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut bytes = 0u32;
        // SAFETY: 取消並等它完成；overlapped 在呼叫期間有效。
        let done = unsafe {
            let _ = CancelIoEx(self.directory.0, Some(&*self.overlapped));
            GetOverlappedResultEx(
                self.directory.0,
                &*self.overlapped,
                &mut bytes,
                CANCEL_WAIT_MS,
                false,
            )
        };
        let unfinished = done.is_err_and(|e| {
            // WAIT_TIMEOUT 或 ERROR_IO_INCOMPLETE。
            e.code() == windows::core::HRESULT::from_win32(WAIT_TIMEOUT.0)
                || e.code() == ERROR_IO_INCOMPLETE.to_hresult()
        });
        if unfinished {
            // 系統之後仍可能寫入，寧可不釋放。
            std::mem::forget(std::mem::take(&mut self.buffer));
            std::mem::forget(std::mem::take(&mut self.overlapped));
        }
    }
}

/// `FILE_NOTIFY_INFORMATION` 的紀錄鏈：下一筆位移、動作、名稱位元組數、名稱（UTF-16）。
fn names_in(data: &[u32], length: usize) -> Option<Vec<OsString>> {
    let mut names = Vec::new();
    let mut at = 0usize;
    loop {
        let head = data.get(at / 4..at / 4 + 3)?;
        let (next, bytes) = (head[0] as usize, head[2] as usize);
        if at + 12 + bytes > length {
            return None;
        }
        let wide: Vec<u16> = (0..bytes / 2)
            .map(|i| {
                let word = data[(at + 12) / 4 + i / 2];
                (word >> (16 * (i % 2))) as u16
            })
            .collect();
        names.push(OsString::from_wide(&wide));
        match next {
            0 => return Some(names),
            next => at += next,
        }
    }
}

/// 累積中的變化。
#[derive(Default)]
struct Changes {
    /// 第一個還沒送出的變化是什麼時候。
    since: Option<Instant>,
    names: HashSet<OsString>,
    /// 不知道改了什麼（漏掉通知或太多）。
    all: bool,
}

impl Changes {
    fn add(&mut self, names: Option<Vec<OsString>>) {
        self.since.get_or_insert_with(Instant::now);
        match names {
            Some(names) if !self.all => {
                self.names.extend(names);
                if self.names.len() > MAX_NAMES {
                    self.everything();
                }
            }
            _ => self.everything(),
        }
    }

    fn everything(&mut self) {
        self.since.get_or_insert_with(Instant::now);
        self.all = true;
        self.names = HashSet::new();
    }

    fn take(&mut self) -> WatchEvent {
        let done = std::mem::take(self);
        match done.all {
            true => WatchEvent::Changed,
            false => WatchEvent::Names(done.names.into_iter().collect()),
        }
    }
}

/// 回傳 `None` 表示監看中斷（要送 `Lost`）；`Some` 表示呼叫端不要了。
pub(crate) fn watch(folder: &Path, events: &Sender<WatchEvent>) -> Option<()> {
    let directory = open_directory(folder)?;
    let original = final_path(&directory);
    // SAFETY: 自動重設、初始未觸發、不具名的事件。
    let event = Handle(unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.ok()?);
    let mut pending = Pending::new(&directory, &event);
    let mut changed = Changes::default();
    let mut checked = Instant::now();
    while !events.is_closed() {
        if !pending.active {
            match step(pending.issue(), false) {
                Step::Wait => {}
                Step::Changed => changed.everything(),
                // 不支援通知的位置：直接結束，不佔著資料夾與名額，手動重新整理照常。
                Step::Stop { lost } => return (!lost).then_some(()),
            }
        }
        // SAFETY: event 有效。沒有送出中的讀取時，這裡就是重送前的間隔。
        if unsafe { WaitForSingleObject(event.0, TICK_MS) } == WAIT_OBJECT_0
            && let Some((issue, bytes)) = pending.finish()
        {
            match step(issue, true) {
                Step::Wait => {}
                Step::Changed => {
                    let done = issue == Issue::Waiting;
                    changed.add(done.then(|| pending.names(bytes)).flatten());
                }
                Step::Stop { lost } => return (!lost).then_some(()),
            }
        }
        // 上一則還沒被取走就先累積著，名稱不會漏。
        if changed.since.is_some_and(|since| since.elapsed() >= MERGE) && events.is_empty() {
            let _ = events.try_send(changed.take());
        }
        // 資料夾自己被改名不會有通知，定期比對實際路徑。
        if checked.elapsed() >= Duration::from_millis(500) {
            checked = Instant::now();
            if final_path(&directory) != original {
                return None;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// 核心回「變化太多」很難穩定重現，只測判斷。
    #[test]
    fn overflow_is_a_change_not_the_end() {
        let failed = |code: windows::Win32::Foundation::WIN32_ERROR| {
            Err(windows::core::Error::from_hresult(code.to_hresult()))
        };
        assert_eq!(issue_outcome(Ok(())), Issue::Waiting);
        assert_eq!(
            issue_outcome(failed(ERROR_NOTIFY_ENUM_DIR)),
            Issue::Overflow
        );
        // WSL 資料夾回的就是這個：不是資料夾不見了。
        assert_eq!(
            issue_outcome(failed(ERROR_INVALID_FUNCTION)),
            Issue::Unsupported
        );
        // 晚一步（非同步完成）才回不支援：不算變化，也不算看不到了。
        for code in [ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED] {
            let done = step(issue_outcome(failed(code)), true);
            assert_eq!(done, Step::Stop { lost: false });
        }
        assert_eq!(step(Issue::Waiting, true), Step::Changed);
        assert_eq!(step(Issue::Broken, true), Step::Stop { lost: true });
        let denied = windows::Win32::Foundation::ERROR_ACCESS_DENIED;
        assert_eq!(issue_outcome(failed(denied)), Issue::Broken);
    }

    #[test]
    fn collecting_an_unfinished_read_does_not_block() {
        let (done, wait) = mpsc::channel();
        thread::spawn(move || {
            let directory = open_directory(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
            // SAFETY: 同 watch。
            let event =
                Handle(unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.unwrap());
            let mut pending = Pending::new(&directory, &event);
            assert_eq!(pending.issue(), Issue::Waiting);
            let _ = done.send((pending.finish(), pending.active));
        });
        let result = wait.recv_timeout(Duration::from_secs(5));
        assert_eq!(result.expect("回收結果卡住了"), (None, true));
    }

    const WAIT: Duration = Duration::from_secs(5);

    /// 一筆通知紀錄：下一筆位移、動作、名稱位元組數、名稱。
    fn record(name: &str, last: bool) -> Vec<u32> {
        let wide: Vec<u16> = name.encode_utf16().collect();
        let words = 3 + wide.len().div_ceil(2);
        let next = if last { 0 } else { words as u32 * 4 };
        let mut out = vec![next, 1, wide.len() as u32 * 2];
        out.resize(words, 0);
        for (i, unit) in wide.iter().enumerate() {
            out[3 + i / 2] |= u32::from(*unit) << (16 * (i % 2));
        }
        out
    }

    #[test]
    fn notification_records_give_the_names() {
        let data: Vec<u32> = [record("a.txt", false), record("報告 2.pdf", true)].concat();
        let names = names_in(&data, data.len() * 4).unwrap();
        assert_eq!(names, ["a.txt", "報告 2.pdf"]);
        // 位元組是 0（放不下）或被切掉：不知道改了什麼。
        assert_eq!(names_in(&data, 0), None);
        assert_eq!(names_in(&data, 14), None);
    }

    #[test]
    fn too_many_or_unknown_names_mean_everything_changed() {
        let many = |from: usize, n: usize| {
            Some(
                (from..from + n)
                    .map(|i| OsString::from(i.to_string()))
                    .collect(),
            )
        };
        let mut changes = Changes::default();
        changes.add(many(0, MAX_NAMES));
        assert!(matches!(changes.take(), WatchEvent::Names(n) if n.len() == MAX_NAMES));
        changes.add(many(0, 200));
        changes.add(many(100, 200));
        assert!(matches!(changes.take(), WatchEvent::Changed));
        changes.add(many(0, 1));
        changes.add(None);
        changes.add(many(5, 1));
        assert!(matches!(changes.take(), WatchEvent::Changed));
        assert!(changes.since.is_none());
    }

    #[test]
    fn stuck_or_full_server_gets_lost_without_a_thread() {
        let watchers = Watchers::default();
        let key = Key::Server("a".into());
        let refused = watchers.start(&key, true, |_| panic!("不該開執行緒"));
        assert!(matches!(refused.try_recv(), Ok(WatchEvent::Lost)));

        let gate = Arc::new(Mutex::new(()));
        let closed = gate.lock().unwrap();
        let (ended, endings) = mpsc::channel();
        let blocked = |key: &Key| {
            let (gate, ended) = (gate.clone(), ended.clone());
            watchers.start(key, false, move |_| {
                drop(gate.lock());
                let _ = ended.send(());
                Some(())
            })
        };
        let held: Vec<_> = (0..PER_SERVER).map(|_| blocked(&key)).collect();
        assert!(held.iter().all(|r| r.try_recv().is_err()));
        let extra = watchers.start(&key, false, |_| panic!("超過上限"));
        assert!(matches!(extra.try_recv(), Ok(WatchEvent::Lost)));
        // 別台伺服器與本機不受影響。
        let other = blocked(&Key::Server("b".into()));
        let local = blocked(&Key::Local);
        assert!(other.try_recv().is_err() && local.try_recv().is_err());

        drop(closed);
        for _ in 0..PER_SERVER + 2 {
            endings.recv_timeout(WAIT).unwrap();
        }
        // 執行緒結束後名額會還回來。
        let start = Instant::now();
        while watchers.slot(&key).is_none() {
            assert!(start.elapsed() < WAIT);
            thread::sleep(Duration::from_millis(5));
        }
    }
}
