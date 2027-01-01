//! 列目錄、磁碟機、共用資料夾。

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use fm_core::api::{
    Entry, EntryFlags, EntryKind, ErrorKind, FileId, FmError, ListEvent, Location, NameNow,
};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_FILES, HANDLE,
};
use windows::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FIND_FIRST_EX_LARGE_FETCH, FileIdExtdDirectoryInfo, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetFileInformationByHandleEx,
    NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::meta::{TypeNames, sort_key};
use crate::ops::identity;
use crate::path::{self, from_wide, wide};
use crate::sched::{Job, Key, Priority, Scheduler, Verdict};
use crate::{Timing, error, places};

const FIRST_BATCH: usize = 200;
const FIRST_DELAY: Duration = Duration::from_millis(50);
const LATER_BATCH: usize = 1000;
const LATER_DELAY: Duration = Duration::from_millis(100);
const TICK: Duration = Duration::from_millis(10);

enum Message {
    Entry(Box<Entry>),
    End(Result<(), FmError>),
}

/// 工作端的輸出口。
pub(crate) struct Sink {
    messages: mpsc::Sender<Message>,
    cancel: Arc<AtomicBool>,
}

impl Sink {
    /// 回傳 false 表示沒人要了，停手。
    pub(crate) fn push(&self, entry: Entry) -> bool {
        !self.cancel.load(Ordering::Relaxed)
            && self.messages.send(Message::Entry(Box::new(entry))).is_ok()
    }
}

pub(crate) fn start(
    scheduler: &Arc<Scheduler>,
    types: &Arc<TypeNames>,
    location: Location,
    timing: Timing,
) -> Receiver<ListEvent> {
    // 判定排哪個佇列要問 Windows 這個磁碟代號是什麼，離線的網路磁碟可能卡住：
    // 不在呼叫端（畫面）的執行緒做。
    let routed = location.clone();
    let route = move || match &routed {
        Location::ThisPc => Key::Local,
        Location::Server(name) => Key::server(OsStr::new(name.trim_matches('\\'))),
        Location::Folder(folder) => path::server_key(folder),
        Location::Site { .. } | Location::Recent | Location::RecycleBin => Key::Local,
    };
    let types = types.clone();
    run(scheduler, route, timing, move |sink| match &location {
        Location::ThisPc => places::list_drives(sink),
        Location::Server(name) => shares(name.trim_matches('\\'), &types, sink),
        Location::Folder(folder) => directory(folder, &types, sink),
        // 遠端資料夾由畫面向 `net::Servers` 要，不會走到這裡。
        Location::Site { .. } => Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::list::no_remote),
        )),
        Location::RecycleBin => crate::recycled::list(&types, sink),
        // 「最近」由畫面自己組。
        Location::Recent => Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::list::no_recent),
        )),
    })
}

/// 排進佇列並管批次、「等待回應」與逾時。`work` 可換成假工作來測。
fn run(
    scheduler: &Arc<Scheduler>,
    route: impl FnOnce() -> Key + Send + 'static,
    timing: Timing,
    work: impl FnOnce(&Sink) -> Result<(), FmError> + Send + 'static,
) -> Receiver<ListEvent> {
    let (events, receiver) = async_channel::unbounded();
    let (messages, incoming) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let sink = Sink {
        messages,
        cancel: cancel.clone(),
    };
    let watched = cancel.clone();
    let job = Job {
        run: Box::new(move |verdict| {
            let result = match verdict {
                Verdict::Run => work(&sink),
                Verdict::Busy => Err(error::busy()),
            };
            let _ = sink.messages.send(Message::End(result));
        }),
        cancelled: Box::new(move || watched.load(Ordering::Relaxed)),
    };
    let relay_events = events.clone();
    let scheduler = scheduler.clone();
    let spawned = thread::Builder::new()
        .name("fm-list".into())
        .spawn(move || {
            let key = route();
            let timeout = key.is_network().then_some(timing.network_timeout);
            scheduler.submit(&key, Priority::High, job);
            relay(&incoming, &relay_events, timing.slow, timeout);
            cancel.store(true, Ordering::Relaxed);
        });
    if let Err(failure) = spawned {
        let _ = events.try_send(ListEvent::Failed(error::from_io(&failure)));
    }
    receiver
}

struct Batch {
    entries: Vec<Entry>,
    since: Instant,
    first: bool,
}

impl Batch {
    fn due(&self) -> bool {
        let (size, delay) = if self.first {
            (FIRST_BATCH, FIRST_DELAY)
        } else {
            (LATER_BATCH, LATER_DELAY)
        };
        !self.entries.is_empty() && (self.entries.len() >= size || self.since.elapsed() >= delay)
    }

    fn flush(&mut self, events: &Sender<ListEvent>) {
        if !self.entries.is_empty() {
            let entries = std::mem::take(&mut self.entries);
            let _ = events.try_send(ListEvent::Batch(entries));
            self.first = false;
        }
    }
}

fn relay(
    incoming: &mpsc::Receiver<Message>,
    events: &Sender<ListEvent>,
    slow: Duration,
    timeout: Option<Duration>,
) {
    let mut batch = Batch {
        entries: Vec::new(),
        since: Instant::now(),
        first: true,
    };
    let mut heard = Instant::now();
    let mut said_slow = false;
    while !events.is_closed() {
        match incoming.recv_timeout(TICK) {
            Ok(Message::Entry(entry)) => {
                heard = Instant::now();
                if batch.entries.is_empty() {
                    batch.since = heard;
                }
                batch.entries.push(*entry);
            }
            Ok(Message::End(result)) => {
                batch.flush(events);
                let _ = events.try_send(match result {
                    Ok(()) => ListEvent::Done,
                    Err(failure) => ListEvent::Failed(failure),
                });
                return;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                batch.flush(events);
                let failure = error::new(ErrorKind::Other, fm_core::t!(win::list::crashed));
                let _ = events.try_send(ListEvent::Failed(failure));
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if batch.due() {
            batch.flush(events);
        }
        let quiet = heard.elapsed();
        if !said_slow && quiet >= slow {
            said_slow = true;
            let _ = events.try_send(ListEvent::Slow);
        }
        if timeout.is_some_and(|limit| quiet >= limit) {
            batch.flush(events);
            let _ = events.try_send(ListEvent::Failed(error::timed_out()));
            return;
        }
    }
}

struct FindHandle(windows::Win32::Foundation::HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        // SAFETY: handle 來自成功的 FindFirstFileExW，只關這一次。
        let _ = unsafe { FindClose(self.0) };
    }
}

fn directory(folder: &Path, types: &TypeNames, sink: &Sink) -> Result<(), FmError> {
    let absolute = path::absolute(folder)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?;
    let base = absolute.plain();
    match by_handle(&absolute.verbatim(), &base, types, sink) {
        Some(listed) => listed,
        None => by_find(&absolute.verbatim(), &base, types, sink),
    }
}

/// 列出時順便拿檔案 ID（`FileIdExtdDirectoryInfo`），不多開任何檔案。
/// 開不起來或磁碟／伺服器不支援回 `None`，改用原本的做法（錯誤訊息也由它給）。
fn by_handle(
    folder: &Path,
    base: &Path,
    types: &TypeNames,
    sink: &Sink,
) -> Option<Result<(), FmError>> {
    let handle = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode(identity::SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(folder)
        .ok()?;
    let volume = identity::id_of(&handle).map(|id| id.volume);
    // u64 保證對齊。
    let mut buffer = vec![0u64; 8 * 1024];
    let mut first = true;
    loop {
        // SAFETY: handle 有效；緩衝區大小照傳。
        let read = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(handle.as_raw_handle()),
                FileIdExtdDirectoryInfo,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
            )
        };
        match read {
            Ok(()) => {}
            Err(failure) if failure.code() == ERROR_NO_MORE_FILES.to_hresult() => {
                return Some(Ok(()));
            }
            Err(_) if first => return None,
            Err(failure) => return Some(Err(error::from_windows(&failure))),
        }
        first = false;
        if !records(&buffer, volume, base, types, sink) {
            return Some(Ok(()));
        }
    }
}

/// 走訪一個緩衝區裡的紀錄；回傳 false 表示沒人要了。
fn records(
    buffer: &[u64],
    volume: Option<u64>,
    base: &Path,
    types: &TypeNames,
    sink: &Sink,
) -> bool {
    let mut offset = 0usize;
    loop {
        // SAFETY: 系統填的紀錄鏈，每筆起點 8 位元組對齊且在緩衝區內；
        // 名稱緊接在固定欄位後，長度（位元組）由 FileNameLength 給。
        let (info, name) = unsafe {
            let record = buffer.as_ptr().cast::<u8>().add(offset);
            let info = record.cast::<FILE_ID_EXTD_DIR_INFO>();
            let name = record.add(std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileName));
            let length = (*info).FileNameLength as usize / 2;
            (
                &*info,
                std::slice::from_raw_parts(name.cast::<u16>(), length),
            )
        };
        let file = info.FileId.Identifier;
        let found = Found {
            name: OsString::from_wide(name),
            attributes: info.FileAttributes,
            reparse_tag: info.ReparsePointTag,
            size: info.EndOfFile as u64,
            ticks: info.LastWriteTime as u64,
            created: info.CreationTime as u64,
            id: volume
                .filter(|_| file != [0; 16] && file != [0xFF; 16])
                .map(|volume| FileId { volume, file }),
        };
        if let Some(entry) = entry(found, base, types)
            && !sink.push(entry)
        {
            return false;
        }
        match info.NextEntryOffset {
            0 => return true,
            next => offset += next as usize,
        }
    }
}

fn by_find(folder: &Path, base: &Path, types: &TypeNames, sink: &Sink) -> Result<(), FmError> {
    let pattern = wide(folder.join("*"));
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: pattern 以 0 結尾；data 是 FindExInfoBasic 要求的 WIN32_FIND_DATAW。
    let found = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let handle = match found {
        Ok(handle) => FindHandle(handle),
        // 空的磁碟根目錄沒有 "." 與 ".."。
        Err(failure) if failure.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(()),
        Err(failure) => return Err(error::from_windows(&failure)),
    };
    loop {
        if let Some(entry) = entry(Found::from(&data), base, types)
            && !sink.push(entry)
        {
            return Ok(());
        }
        // SAFETY: handle 有效；data 可寫。
        match unsafe { FindNextFileW(handle.0, &mut data) } {
            Ok(()) => {}
            Err(failure) if failure.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(()),
            Err(failure) => return Err(error::from_windows(&failure)),
        }
    }
}

/// 監看到有變的幾個名稱現在的樣子。任何一個問不清楚就整批回錯誤，畫面改成整個重列。
pub(crate) fn stat_names(
    folder: &Path,
    names: Vec<OsString>,
    types: &TypeNames,
) -> Result<Vec<NameNow>, FmError> {
    let absolute = path::absolute(folder)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?;
    let (base, verbatim) = (absolute.plain(), absolute.verbatim());
    names
        .into_iter()
        .map(|name| {
            let file = verbatim.join(&name);
            let now = stat_one(&file, &name, &base, types)?;
            Ok((name, now))
        })
        .collect()
}

fn stat_one(
    file: &Path,
    asked: &OsStr,
    base: &Path,
    types: &TypeNames,
) -> Result<Option<Entry>, FmError> {
    let pattern = wide(file);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: pattern 以 0 結尾；data 是 FindExInfoBasic 要求的 WIN32_FIND_DATAW。
    // 名稱來自系統的變更通知，不含萬用字元。
    let found = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            Default::default(),
        )
    };
    // 通知有時給 8.3 短檔名；清單裡記的是長檔名，對不上就整個重列。
    let short = || asked.as_encoded_bytes().contains(&b'~');
    let unsure = || error::new(ErrorKind::Other, fm_core::t!(win::list::crashed));
    let _handle = match found {
        Ok(handle) => FindHandle(handle),
        Err(failure) if failure.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
            return if short() { Err(unsure()) } else { Ok(None) };
        }
        Err(failure) => return Err(error::from_windows(&failure)),
    };
    let mut found = Found::from(&data);
    let same = found.name == asked
        || found.name.to_string_lossy().to_lowercase() == asked.to_string_lossy().to_lowercase();
    if !same {
        return Err(unsure());
    }
    found.id = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(identity::SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(file)
        .ok()
        .and_then(|opened| identity::id_of(&opened));
    Ok(entry(found, base, types))
}

/// 兩種列法共用的一筆原始資料。
pub(crate) struct Found {
    pub(crate) name: OsString,
    pub(crate) attributes: u32,
    pub(crate) reparse_tag: u32,
    pub(crate) size: u64,
    pub(crate) ticks: u64,
    /// 建立時間（FILETIME）；不知道是 0。
    pub(crate) created: u64,
    pub(crate) id: Option<FileId>,
}

impl From<&WIN32_FIND_DATAW> for Found {
    fn from(data: &WIN32_FIND_DATAW) -> Self {
        Self {
            name: from_wide(&data.cFileName),
            attributes: data.dwFileAttributes,
            reparse_tag: data.dwReserved0,
            size: u64::from(data.nFileSizeHigh) << 32 | u64::from(data.nFileSizeLow),
            ticks: u64::from(data.ftLastWriteTime.dwHighDateTime) << 32
                | u64::from(data.ftLastWriteTime.dwLowDateTime),
            created: u64::from(data.ftCreationTime.dwHighDateTime) << 32
                | u64::from(data.ftCreationTime.dwLowDateTime),
            id: None,
        }
    }
}

pub(crate) fn entry(found: Found, base: &Path, types: &TypeNames) -> Option<Entry> {
    let Found {
        name,
        attributes,
        reparse_tag,
        size,
        ticks,
        created,
        id,
    } = found;
    if name == "." || name == ".." {
        return None;
    }
    let has = |flag: u32| attributes & flag != 0;
    let folder = has(FILE_ATTRIBUTE_DIRECTORY.0);
    // 名稱代理（name surrogate）的重新剖析點＝符號連結、掛接點。
    let link = has(FILE_ATTRIBUTE_REPARSE_POINT.0) && reparse_tag & 0x2000_0000 != 0;
    // 路徑先配剛好的容量：`base.join` 會先照資料夾長度配、再加倍長大，十萬項差好幾 MB。
    let mut location = PathBuf::with_capacity(base.as_os_str().len() + 1 + name.len());
    location.push(base);
    location.push(&name);
    Some(Entry {
        display: Arc::from(name.to_string_lossy().as_ref()),
        location,
        kind: if folder {
            EntryKind::Folder
        } else {
            EntryKind::File
        },
        size: (!folder).then_some(size),
        modified: system_time(ticks),
        type_name: if folder {
            types.folder()
        } else {
            types.file(&name)
        },
        flags: EntryFlags {
            hidden: has(FILE_ATTRIBUTE_HIDDEN.0),
            system: has(FILE_ATTRIBUTE_SYSTEM.0),
            read_only: has(FILE_ATTRIBUTE_READONLY.0),
            link,
            cloud_only: is_cloud_only(attributes),
        },
        sort_key: sort_key(&name),
        id,
        remote: None,
        name,
        created: system_time(created),
        media: None,
        drive: None,
    })
}

pub(crate) fn is_cloud_only(attributes: u32) -> bool {
    let mask = FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    attributes & mask != 0
}

/// FILETIME（1601 起的 100 奈秒）→ `SystemTime`；0 代表沒有。
pub(crate) fn system_time(ticks: u64) -> Option<SystemTime> {
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    let duration =
        |ticks: u64| Duration::new(ticks / 10_000_000, (ticks % 10_000_000) as u32 * 100);
    match ticks {
        0 => None,
        t if t >= UNIX_EPOCH_TICKS => UNIX_EPOCH.checked_add(duration(t - UNIX_EPOCH_TICKS)),
        t => UNIX_EPOCH.checked_sub(duration(UNIX_EPOCH_TICKS - t)),
    }
}

fn shares(server: &str, types: &TypeNames, sink: &Sink) -> Result<(), FmError> {
    if server.is_empty() || server.contains('\\') {
        return Err(error::new(
            ErrorKind::NotFound,
            fm_core::t!(win::list::bad_server),
        ));
    }
    let server_wide = wide(format!(r"\\{server}"));
    let mut resume = 0u32;
    loop {
        let mut buffer: *mut u8 = std::ptr::null_mut();
        let (mut read, mut total) = (0u32, 0u32);
        // SAFETY: server_wide 以 0 結尾；其餘是有效的輸出位置；buffer 由系統配置，下面釋放。
        let status = unsafe {
            NetShareEnum(
                PCWSTR(server_wide.as_ptr()),
                1,
                &mut buffer,
                MAX_PREFERRED_LENGTH,
                &mut read,
                &mut total,
                Some(&mut resume),
            )
        };
        let more = status == ERROR_MORE_DATA.0;
        if (status == 0 || more) && !buffer.is_null() {
            // SAFETY: 成功時 buffer 是 read 個 SHARE_INFO_1。
            let items =
                unsafe { std::slice::from_raw_parts(buffer.cast::<SHARE_INFO_1>(), read as usize) };
            for item in items {
                if let Some(entry) = share(server, item, types)
                    && !sink.push(entry)
                {
                    break;
                }
            }
        }
        if !buffer.is_null() {
            // SAFETY: buffer 來自 NetShareEnum，只釋放一次，之後不再使用。
            unsafe { NetApiBufferFree(Some(buffer.cast_const().cast())) };
        }
        match status {
            0 => return Ok(()),
            _ if more => {}
            code => return Err(error::from_code(code)),
        }
    }
}

/// 只列磁碟類型、名稱結尾不是 `$` 的共用。
fn share(server: &str, item: &SHARE_INFO_1, types: &TypeNames) -> Option<Entry> {
    if item.shi1_type.0 & STYPE_MASK.0 != STYPE_DISKTREE.0 {
        return None;
    }
    // SAFETY: shi1_netname 指到 NetShareEnum 緩衝區內以 0 結尾的字串，緩衝區尚未釋放。
    let name = OsString::from(unsafe { item.shi1_netname.to_string() }.ok()?);
    let text = name.to_string_lossy();
    if text.ends_with('$') {
        return None;
    }
    Some(Entry {
        display: Arc::from(text.as_ref()),
        location: PathBuf::from(format!(r"\\{server}\{text}")),
        kind: EntryKind::Share,
        size: None,
        modified: None,
        type_name: types.folder(),
        flags: EntryFlags::default(),
        sort_key: sort_key(&name),
        id: None,
        remote: None,
        name,
        created: None,
        media: None,
        drive: None,
    })
}

#[cfg(test)]
mod tests {
    use fm_core::api::ErrorKind;

    use super::*;

    const FAST: Timing = Timing {
        slow: Duration::from_millis(100),
        network_timeout: Duration::from_millis(400),
    };

    fn fake_entry(index: usize) -> Entry {
        Entry {
            name: index.to_string().into(),
            display: "x".into(),
            location: PathBuf::new(),
            kind: EntryKind::File,
            size: None,
            modified: None,
            type_name: "x".into(),
            flags: EntryFlags::default(),
            sort_key: Arc::from([]),
            id: None,
            remote: None,
            created: None,
            media: None,
            drive: None,
        }
    }

    fn server() -> Key {
        Key::Server("fake".into())
    }

    #[test]
    fn slow_then_unreachable_and_late_result_dropped() {
        let scheduler = Arc::new(Scheduler::new(Duration::from_secs(60)));
        let (release, hold) = mpsc::channel::<()>();
        let start = Instant::now();
        let events = run(&scheduler, server, FAST, move |sink| {
            let _ = hold.recv();
            sink.push(fake_entry(0));
            Ok(())
        });
        assert!(matches!(events.recv_blocking(), Ok(ListEvent::Slow)));
        assert!(start.elapsed() >= FAST.slow);
        match events.recv_blocking() {
            Ok(ListEvent::Failed(failure)) => assert_eq!(failure.kind, ErrorKind::Unreachable),
            other => panic!("{other:?}"),
        }
        assert!(start.elapsed() >= FAST.network_timeout);
        drop(release);
        assert!(events.recv_blocking().is_err());
    }

    #[test]
    fn first_batch_does_not_wait_for_the_rest() {
        let scheduler = Arc::new(Scheduler::new(Duration::from_secs(60)));
        let (release, hold) = mpsc::channel::<()>();
        let events = run(
            &scheduler,
            || Key::Local,
            FAST,
            move |sink| {
                sink.push(fake_entry(0));
                let _ = hold.recv();
                Ok(())
            },
        );
        assert!(matches!(events.recv_blocking(), Ok(ListEvent::Batch(b)) if b.len() == 1));
        assert!(matches!(events.recv_blocking(), Ok(ListEvent::Slow)));
        drop(release);
        assert!(matches!(events.recv_blocking(), Ok(ListEvent::Done)));
    }

    #[test]
    fn deciding_the_queue_does_not_block_the_caller() {
        let scheduler = Arc::new(Scheduler::new(Duration::from_secs(60)));
        let (release, hold) = mpsc::channel::<()>();
        let began = Instant::now();
        // 判定卡住（離線的網路磁碟）。
        let events = run(
            &scheduler,
            move || {
                let _ = hold.recv();
                Key::Local
            },
            FAST,
            |_| Ok(()),
        );
        assert!(began.elapsed() < Duration::from_secs(1));
        drop(release);
        loop {
            match events.recv_blocking() {
                Ok(ListEvent::Done) => break,
                Ok(ListEvent::Slow) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn full_server_answers_busy() {
        let scheduler = Arc::new(Scheduler::new(Duration::from_secs(60)));
        let gate = Arc::new(std::sync::RwLock::new(()));
        let closed = gate.write().unwrap();
        let waiting: Vec<_> = (0..68)
            .map(|_| {
                let gate = gate.clone();
                let events = run(&scheduler, server, TIMING_LONG, move |_| {
                    drop(gate.read());
                    Ok(())
                });
                // 前 4 個要先被拿走，之後的才算排隊。
                thread::sleep(Duration::from_millis(2));
                events
            })
            .collect();
        let extra = run(&scheduler, server, TIMING_LONG, |_| Ok(()));
        match extra.recv_blocking() {
            Ok(ListEvent::Failed(failure)) => assert_eq!(failure.kind, ErrorKind::Busy),
            other => panic!("{other:?}"),
        }
        drop(closed);
        for events in waiting {
            assert!(matches!(events.recv_blocking(), Ok(ListEvent::Done)));
        }
    }

    const TIMING_LONG: Timing = Timing {
        slow: Duration::from_secs(30),
        network_timeout: Duration::from_secs(60),
    };

    #[test]
    fn dropping_the_receiver_stops_the_worker() {
        let scheduler = Arc::new(Scheduler::new(Duration::from_secs(60)));
        let (stopped, wait) = mpsc::channel();
        let events = run(
            &scheduler,
            || Key::Local,
            FAST,
            move |sink| {
                while sink.push(fake_entry(0)) {
                    thread::sleep(Duration::from_millis(1));
                }
                let _ = stopped.send(());
                Ok(())
            },
        );
        // 先確定工作已經開始；還沒開始就丟掉的話，工作根本不會跑。
        assert!(matches!(events.recv_blocking(), Ok(ListEvent::Batch(_))));
        drop(events);
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
