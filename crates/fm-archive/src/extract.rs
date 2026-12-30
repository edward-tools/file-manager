//! 逐項寫檔。只寫進 `job.staging`（呼叫端剛建好、空的資料夾）。
//!
//! 每個檔先寫成暫存名，寫完、套件驗過檢查碼，才蓋上來源標記與時間、改成正式名。
//! 小檔讀進記憶體後交給多條執行緒寫（1 萬個小檔的時間主要花在建檔與關檔）。

use fm_core::t;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fm_core::archive::Need;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
};

use crate::protocol::{ExtractJob, ExtractReport};
use crate::read::{Fault, Halt, Sink, Source};
use crate::{long_path, staging, suspicious, zone};

/// 不超過這個大小的檔交給寫檔執行緒。
const SMALL: usize = 1 << 20;
const REPARSE_POINT: u32 = 0x400;

/// 跟呼叫端的往來。
pub struct Hooks {
    pub cancel: Arc<AtomicBool>,
    /// 解到一半超過上限：`true` 是繼續。
    pub ask: Box<dyn FnMut(Need) -> bool>,
    /// （已解出的位元組、已完成的檔案數）。
    pub progress: Box<dyn FnMut(u64, u64)>,
}

/// 寫檔執行緒與主執行緒共用。
struct Common {
    zone: Option<Vec<u8>>,
    zone_lost: AtomicBool,
    files: AtomicU64,
    failed: Mutex<Vec<(String, String)>>,
    /// 寫不下去、整件工作要停的原因。
    fatal: Mutex<Option<String>>,
}

impl Common {
    fn record(&self, name: &str, error: &io::Error) {
        if let Some(reason) = fatal_reason(error) {
            self.fatal.lock().unwrap().get_or_insert(reason);
        } else {
            self.failed.lock().unwrap().push((
                name.to_string(),
                t!(archive::cannot_write(&error.to_string())),
            ));
        }
    }

    fn fatal(&self) -> Option<Halt> {
        self.fatal.lock().unwrap().clone().map(Halt::Failed)
    }
}

/// 磁碟滿了：再試下一個也沒用。
fn fatal_reason(error: &io::Error) -> Option<String> {
    matches!(error.raw_os_error(), Some(39 | 112)).then(|| t!(archive::disk_full).to_string())
}

/// 一個寫到一半的檔。
struct Pending {
    name: String,
    part: PathBuf,
    target: PathBuf,
    modified: Option<SystemTime>,
}

/// 建暫存檔。多要 `DELETE` 權限，寫完直接用這個控制代碼改名，不用重開。
fn create_part(path: &Path) -> io::Result<File> {
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | DELETE)
        .open(path)
}

fn open_part(
    slot: &mut Option<File>,
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    write(slot.insert(create_part(path)?))
}

/// 改名，不取代同名的。`to` 是完整路徑。
fn rename_open(file: &File, to: &Path) -> io::Result<()> {
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2 + 2;
    // u64 保證對齊；多出的部分是 0，名稱因此有結尾。
    let mut buffer = vec![0u64; size.max(size_of::<FILE_RENAME_INFO>()).div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: buffer 夠大且對齊；全 0 是合法的 FILE_RENAME_INFO（不取代、沒有根目錄）。
    let renamed = unsafe {
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
    };
    if renamed == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// 蓋來源標記與時間、改成正式名。
fn commit(common: &Common, file: File, pending: &Pending) -> io::Result<()> {
    if let Some(mark) = &common.zone {
        // 要在設時間之前：寫資料流會改修改時間。FAT32 之類存不了。
        if fs::write(zone::stream(&pending.part), mark).is_err() {
            common.zone_lost.store(true, Ordering::Release);
        }
    }
    if let Some(time) = pending.modified {
        // 超出 NTFS 範圍的時間就不設。
        let _ = file.set_modified(time);
    }
    let mut tries = 0;
    loop {
        match rename_open(&file, &pending.target) {
            Ok(()) => break,
            // 同名或短檔名別名：不蓋掉。
            Err(e) if matches!(e.raw_os_error(), Some(80 | 183)) => {
                return Err(io::Error::other(t!(archive::same_place_taken)));
            }
            // 防毒軟體剛好開著。
            Err(e) if tries < 40 && matches!(e.raw_os_error(), Some(5 | 32)) => {
                tries += 1;
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e),
        }
    }
    common.files.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

fn discard_part(pending: &Pending) {
    let _ = fs::remove_file(&pending.part);
}

fn write_small(common: &Common, pending: Pending, data: &[u8]) {
    let mut file = None;
    let written = open_part(&mut file, &pending.part, |file| file.write_all(data));
    let Some(file) = file else {
        common.record(&pending.name, &written.unwrap_err());
        return;
    };
    let done = written.and_then(|()| commit(common, file, &pending));
    if let Err(error) = done {
        discard_part(&pending);
        common.record(&pending.name, &error);
    }
}

enum Work {
    File(Pending, Vec<u8>),
    /// 回報「前面的都寫完了」。
    Barrier(Arc<std::sync::Barrier>),
}

struct Pool {
    send: Option<SyncSender<Work>>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl Pool {
    fn new(common: &Arc<Common>) -> Self {
        let count = thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 16));
        let (send, receive) = mpsc::sync_channel::<Work>(count * 4);
        let receive: Arc<Mutex<Receiver<Work>>> = Arc::new(Mutex::new(receive));
        let workers = (0..count)
            .map(|_| {
                let (receive, common) = (receive.clone(), common.clone());
                thread::spawn(move || {
                    loop {
                        let work = receive.lock().unwrap().recv();
                        match work {
                            Ok(Work::File(pending, data)) => write_small(&common, pending, &data),
                            Ok(Work::Barrier(barrier)) => {
                                barrier.wait();
                            }
                            Err(_) => break,
                        }
                    }
                })
            })
            .collect();
        Self {
            send: Some(send),
            workers,
        }
    }

    fn push(&self, work: Work) {
        if let Some(send) = &self.send {
            let _ = send.send(work);
        }
    }

    /// 等排隊的都寫完。
    fn drain(&self) {
        let barrier = Arc::new(std::sync::Barrier::new(self.workers.len() + 1));
        for _ in &self.workers {
            self.push(Work::Barrier(barrier.clone()));
        }
        barrier.wait();
    }

    fn finish(&mut self) {
        self.send = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// 目前這一項的狀態，寫入端與 `Sink` 共用。
struct Active {
    buffer: Vec<u8>,
    /// 超過 [`SMALL`] 之後直接寫檔。
    file: Option<File>,
    pending: Option<Pending>,
    declared: Option<u64>,
    written: u64,
}

struct Shared {
    active: Option<Active>,
    total: u64,
    free: u64,
    packed: u64,
    allowed: bool,
    fail_after: Option<u64>,
    halt: Option<Halt>,
    common: Arc<Common>,
    ask: Box<dyn FnMut(Need) -> bool>,
    progress: Box<dyn FnMut(u64, u64)>,
    reported: Instant,
}

impl Shared {
    fn report(&mut self, now: bool) {
        if now || self.reported.elapsed() >= Duration::from_millis(100) {
            self.reported = Instant::now();
            let files = self.common.files.load(Ordering::Acquire);
            (self.progress)(self.total, files);
        }
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Halt> {
        if let Some(halt) = self.common.fatal() {
            return Err(halt);
        }
        let Some(active) = &mut self.active else {
            return Err(Halt::Failed(t!(archive::no_open_file).into()));
        };
        let length = data.len() as u64;
        active.written += length;
        self.total += length;
        if active.declared.is_some_and(|d| active.written > d) {
            return Err(Halt::Failed(t!(archive::more_than_declared).into()));
        }
        if self.total > self.free || self.fail_after.is_some_and(|n| self.total > n) {
            return Err(Halt::Failed(t!(archive::disk_full).into()));
        }
        if !self.allowed && suspicious(self.total, self.packed) {
            let need = Need::HighRatio {
                unpacked: self.total,
                packed: self.packed,
            };
            if !(self.ask)(need) {
                return Err(Halt::Cancelled);
            }
            self.allowed = true;
        }
        let done = match &mut active.file {
            Some(file) => file.write_all(data),
            None if active.buffer.len() + data.len() <= SMALL => {
                active.buffer.extend_from_slice(data);
                Ok(())
            }
            None => {
                let part = &active.pending.as_ref().expect("有暫存名").part; // i18n-ok: 程式錯誤才會看到
                open_part(&mut active.file, part, |file| {
                    file.write_all(&active.buffer)?;
                    file.write_all(data)?;
                    active.buffer = Vec::new();
                    Ok(())
                })
            }
        };
        done.map_err(|e| {
            Halt::Failed(
                fatal_reason(&e).unwrap_or_else(|| t!(archive::cannot_write(&e.to_string()))),
            )
        })?;
        self.report(false);
        Ok(())
    }

    /// 丟掉寫到一半的。
    fn abandon(&mut self) {
        if let Some(mut active) = self.active.take() {
            let had_file = active.file.take().is_some();
            if let Some(pending) = active.pending.take()
                && had_file
            {
                discard_part(&pending);
            }
        }
    }
}

struct Writer(Rc<RefCell<Shared>>);

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut shared = self.0.borrow_mut();
        match shared.write(data) {
            Ok(()) => Ok(data.len()),
            Err(halt) => {
                shared.halt = Some(halt);
                Err(io::Error::other("stopped"))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Files<'a> {
    root: PathBuf,
    parts: PathBuf,
    token: String,
    number: u64,
    wanted: HashMap<usize, &'a crate::plan::Planned>,
    /// 以項目編號查。
    declared: Vec<Option<u64>>,
    modified: Vec<Option<SystemTime>>,
    made: HashSet<PathBuf>,
    /// （路徑、時間）：最後才設，不然之後寫檔又會改到。
    folder_times: Vec<(PathBuf, SystemTime)>,
    shared: Rc<RefCell<Shared>>,
    common: Arc<Common>,
    pool: Pool,
}

impl Files<'_> {
    /// 一層一層建。已經在的必須是真的資料夾，不可以是連結。
    fn folder(&mut self, parts: &[String]) -> io::Result<PathBuf> {
        let mut path = self.root.clone();
        for part in parts {
            path.push(part);
            if self.made.contains(&path) {
                continue;
            }
            if let Err(error) = fs::create_dir(&path) {
                let real = fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0);
                if !real {
                    return Err(error);
                }
            }
            self.made.insert(path.clone());
        }
        Ok(path)
    }

    fn set_folder_times(&mut self) {
        /// 只改屬性的權限；`BACKUP_SEMANTICS` 才開得了資料夾。
        const WRITE_ATTRIBUTES: u32 = 0x100;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        for (path, time) in self.folder_times.iter().rev() {
            if let Ok(folder) = OpenOptions::new()
                .access_mode(WRITE_ATTRIBUTES)
                .custom_flags(BACKUP_SEMANTICS)
                .open(path)
            {
                let _ = folder.set_modified(*time);
            }
        }
    }
}

impl Sink for Files<'_> {
    fn begin(&mut self, index: usize) -> Result<Option<Box<dyn Write>>, Halt> {
        if let Some(halt) = self.common.fatal() {
            return Err(halt);
        }
        let Some(planned) = self.wanted.remove(&index) else {
            return Ok(None);
        };
        let name = planned.parts.join("/");
        let modified = self.modified.get(index).copied().flatten();
        let parents = planned.parts.len() - usize::from(!planned.folder);
        // 名稱含 `~` 可能是別人的短檔名：等排隊的寫完再看。
        let alias = planned.parts.iter().any(|p| p.contains('~'));
        if alias {
            self.pool.drain();
        }
        let folder = match self.folder(&planned.parts[..parents]) {
            Ok(folder) => folder,
            Err(error) => {
                self.common.record(&name, &error);
                return Ok(None);
            }
        };
        if planned.folder {
            if let Some(time) = modified {
                self.folder_times.push((folder, time));
            }
            return Ok(None);
        }
        let file_name = planned.parts.last().expect("至少一段"); // i18n-ok: 程式錯誤才會看到
        self.number += 1;
        let pending = Pending {
            name,
            part: self
                .parts
                .join(staging::part_name(&self.token, self.number)),
            target: folder.join(file_name),
            modified,
        };
        self.shared.borrow_mut().active = Some(Active {
            buffer: Vec::new(),
            file: None,
            pending: Some(pending),
            declared: self.declared.get(index).copied().flatten(),
            written: 0,
        });
        Ok(Some(Box::new(Writer(self.shared.clone()))))
    }

    fn finish(&mut self) -> Result<(), Halt> {
        let Some(mut active) = self.shared.borrow_mut().active.take() else {
            return Ok(());
        };
        let pending = active.pending.take().expect("有暫存名"); // i18n-ok: 程式錯誤才會看到
        match active.file.take() {
            Some(file) => {
                if let Err(error) = commit(&self.common, file, &pending) {
                    discard_part(&pending);
                    self.common.record(&pending.name, &error);
                }
            }
            None if pending.name.contains('~') => {
                write_small(&self.common, pending, &active.buffer);
            }
            None => self.pool.push(Work::File(pending, active.buffer)),
        }
        self.shared.borrow_mut().report(false);
        match self.common.fatal() {
            Some(halt) => Err(halt),
            None => Ok(()),
        }
    }

    fn halted(&mut self) -> Option<Halt> {
        self.shared.borrow_mut().halt.take()
    }

    fn wants_more(&self) -> bool {
        !self.wanted.is_empty()
    }
}

/// 解開 `job.items`。出錯時已完成的留著，原因在回報的 `stopped`。
pub fn run(job: &ExtractJob, hooks: Hooks) -> ExtractReport {
    let common = Arc::new(Common {
        zone: job.zone.clone(),
        zone_lost: AtomicBool::new(false),
        files: AtomicU64::new(0),
        failed: Mutex::default(),
        fatal: Mutex::default(),
    });
    let shared = Rc::new(RefCell::new(Shared {
        active: None,
        total: 0,
        free: job.free,
        packed: job.packed,
        allowed: job.allow_large,
        fail_after: job.fail_after,
        halt: None,
        common: common.clone(),
        ask: hooks.ask,
        progress: hooks.progress,
        reported: Instant::now(),
    }));
    let listed = job
        .items
        .iter()
        .map(|p| p.index as usize + 1)
        .max()
        .unwrap_or(0);
    let mut files = Files {
        root: long_path(&job.staging),
        parts: long_path(&job.parts),
        token: job.token.clone(),
        number: 0,
        wanted: job.items.iter().map(|p| (p.index as usize, p)).collect(),
        declared: vec![None; listed],
        modified: vec![None; listed],
        made: HashSet::new(),
        folder_times: Vec::new(),
        shared: shared.clone(),
        common: common.clone(),
        pool: Pool::new(&common),
    };
    for planned in &job.items {
        let at = planned.index as usize;
        files.declared[at] = planned.size;
        files.modified[at] = planned.modified;
    }
    let source = Source {
        path: &job.archive,
        format: job.format,
        password: job.password.as_ref(),
        cancel: hooks.cancel,
    };
    let result = source.read(&mut files);
    shared.borrow_mut().abandon();
    files.pool.finish();
    // 套件沒有走到的項目：資料夾補建，檔案算失敗。
    if result.is_ok() {
        let mut left: Vec<_> = files.wanted.drain().map(|(_, p)| p).collect();
        left.sort_by_key(|p| p.index);
        for planned in left {
            let name = planned.parts.join("/");
            if !planned.folder {
                common
                    .failed
                    .lock()
                    .unwrap()
                    .push((name, t!(archive::no_content).into()));
            } else {
                match files.folder(&planned.parts) {
                    Ok(folder) => {
                        if let Some(time) = planned.modified {
                            files.folder_times.push((folder, time));
                        }
                    }
                    Err(error) => common.record(&name, &error),
                }
            }
        }
    }
    files.set_folder_times();
    shared.borrow_mut().report(true);
    let stopped = match result {
        Err(fault) => Some(fault.stop()),
        Ok(()) => common.fatal().map(|h| Fault::Halt(h).stop()),
    };
    let failed = std::mem::take(&mut *common.failed.lock().unwrap());
    ExtractReport {
        files: common.files.load(Ordering::Acquire),
        bytes: shared.borrow().total,
        failed,
        zone_lost: common.zone_lost.load(Ordering::Acquire),
        stopped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_on_the_first_write_still_tracks_the_created_file() {
        let dir = std::env::temp_dir().join(staging::token());
        fs::create_dir(&dir).unwrap();
        let part = dir.join("part");
        let mut slot = None;
        let result = open_part(&mut slot, &part, |file| {
            file.write_all(b"incomplete")?;
            Err(io::Error::from_raw_os_error(112))
        });
        assert_eq!(result.unwrap_err().raw_os_error(), Some(112));
        assert!(slot.take().is_some());
        fs::remove_file(part).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    /// 套件沒走到的資料夾補建時，修改時間也要有。
    #[test]
    fn a_folder_made_afterwards_keeps_its_time() {
        let dir = std::env::temp_dir().join(format!("fm-archive-unit-{}", staging::token()));
        let staging = dir.join("staging");
        fs::create_dir_all(&staging).unwrap();
        let archive = dir.join("a.tar");
        fs::write(&archive, [0u8; 10240]).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        let job = ExtractJob {
            archive: archive.clone(),
            format: fm_core::archive::ArchiveFormat::Tar,
            password: None,
            staging: staging.clone(),
            parts: dir.clone(),
            token: staging::token(),
            items: vec![crate::plan::Planned {
                index: 7,
                parts: vec!["empty".into()],
                folder: true,
                size: Some(0),
                modified: Some(time),
            }],
            packed: 10240,
            allow_large: false,
            free: u64::MAX,
            zone: None,
            fail_after: None,
        };
        let report = run(
            &job,
            Hooks {
                cancel: Arc::default(),
                ask: Box::new(|_| false),
                progress: Box::new(|_, _| {}),
            },
        );
        assert!(report.stopped.is_none() && report.failed.is_empty());
        let got = fs::metadata(staging.join("empty"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(got, time);
        fs::remove_dir(staging.join("empty")).unwrap();
        fs::remove_dir(&staging).unwrap();
        fs::remove_file(&archive).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
