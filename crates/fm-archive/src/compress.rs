//! 壓縮。先掃過來源、寫到暫存檔、重新打開逐項驗過才算成功。
//! 正式名稱由呼叫端決定。來源只讀不改。

use fm_core::t;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::archive::{ArchiveFormat, Level, PackFormat, Secret};
use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, NtTime, Password, SourceReader};
use zip::write::FullFileOptions;
use zip::{AesMode, CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::protocol::{CompressJob, PackReport, Stop};
use crate::read::{Halt, Item, Kind, Limit, RawName, Sink, Source};
use crate::{long_path, names};

/// 不超過這個大小的檔才分給多條執行緒壓 ZIP。
const PARALLEL_UNDER: u64 = 8 << 20;
/// 7z 的小檔湊成一塊（固實壓縮）。
const SOLID_BLOCK: u64 = 64 << 20;

pub struct Hooks {
    pub cancel: Arc<AtomicBool>,
    /// （已讀的來源位元組、總位元組）。
    pub progress: Box<dyn FnMut(u64, u64)>,
}

pub const TEMP_PREFIX: &str = ".fm-compress-";

#[derive(Clone)]
struct Member {
    /// 來源（一般寫法，回報用）。
    path: PathBuf,
    /// 壓縮檔裡的名稱，`/` 分隔。
    name: String,
    folder: bool,
    size: u64,
    modified: Option<SystemTime>,
}

enum Failure {
    /// 這個來源讀不了：拿掉它重來（或跳過它）。
    Source(usize, io::Error),
    Stop(Stop),
}

fn output_error(error: impl std::fmt::Display, full: bool) -> Failure {
    Failure::Stop(Stop::Failed(if full {
        t!(archive::disk_full).into()
    } else {
        t!(archive::cannot_write(&error.to_string()))
    }))
}

fn io_output(error: io::Error) -> Failure {
    let full = matches!(error.raw_os_error(), Some(39 | 112)) || error.to_string().contains(FULL);
    output_error(error, full)
}

/// 注入的磁碟滿錯誤。
const FULL: &str = "disk full (test)";

struct Output {
    file: File,
    written: u64,
    fail_after: Option<u64>,
}

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self
            .fail_after
            .is_some_and(|n| self.written + data.len() as u64 > n)
        {
            return Err(io::Error::other(FULL));
        }
        let n = self.file.write(data)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Output {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// 進度：讀來源的地方都算在這裡（7z 的讀取端由套件拿著，所以另外共用）。
struct Meter {
    progress: RefCell<Box<dyn FnMut(u64, u64)>>,
    done: Cell<u64>,
    total: Cell<u64>,
}

impl Meter {
    fn add(&self, bytes: u64) {
        self.done.set(self.done.get() + bytes);
        let total = self.total.get();
        (self.progress.borrow_mut())(self.done.get().min(total), total);
    }
}

struct Run {
    cancel: Arc<AtomicBool>,
    meter: Rc<Meter>,
}

impl Run {
    fn check(&self) -> Result<(), Failure> {
        if self.cancel.load(Ordering::Acquire) {
            Err(Failure::Stop(Stop::Cancelled))
        } else {
            Ok(())
        }
    }

    fn advance(&mut self, bytes: u64) {
        self.meter.add(bytes);
    }
}

/// 掃描來源。連結不跟進去；打不開（被鎖住）的列出來。
fn scan(
    job: &CompressJob,
    run: &Run,
    skipped: &mut Vec<(OsString, String)>,
) -> Result<Vec<Member>, Failure> {
    let work = job.temp.parent().expect("有暫存資料夾"); // i18n-ok: 程式錯誤才會看到
    let temp = names::fold(&work.to_string_lossy());
    let mut members = Vec::new();
    let mut tops = HashSet::new();
    let mut pending: Vec<(PathBuf, String)> = Vec::new();
    for source in &job.sources {
        let path = PathBuf::from(source);
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            skipped.push((source.clone(), t!(archive::whole_disk).into()));
            continue;
        };
        // 不同資料夾選來的同名項目改個名字。
        let folder = path.is_dir();
        let mut unique = name.clone();
        let mut n = 2;
        while !tops.insert(names::fold(&unique)) {
            unique = names::numbered(&name, folder, n);
            n += 1;
        }
        pending.push((path, unique));
    }
    pending.reverse();
    while let Some((path, name)) = pending.pop() {
        run.check()?;
        if names::fold(&path.to_string_lossy()) == temp {
            continue;
        }
        let mut skip = |reason: String| skipped.push((path.clone().into_os_string(), reason));
        let meta = match fs::symlink_metadata(long_path(&path)) {
            Ok(meta) => meta,
            Err(e) => {
                skip(t!(archive::cannot_read(&e.to_string())));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            skip(t!(archive::link_not_followed).into());
            continue;
        }
        if path.file_name().is_some_and(|n| n.to_str().is_none()) {
            skip(t!(archive::unrepresentable_name).into());
            continue;
        }
        if meta.is_dir() {
            let listed = fs::read_dir(long_path(&path)).and_then(|d| {
                d.map(|item| item.map(|i| i.file_name()))
                    .collect::<io::Result<Vec<_>>>()
            });
            match listed {
                Ok(mut children) => {
                    children.sort();
                    for child in children.into_iter().rev() {
                        pending.push((
                            path.join(&child),
                            format!("{name}/{}", child.to_string_lossy()),
                        ));
                    }
                }
                Err(e) => {
                    skip(t!(archive::cannot_open_folder(&e.to_string())));
                    continue;
                }
            }
        } else if let Err(e) = File::open(long_path(&path)) {
            skip(locked_reason(&e));
            continue;
        }
        members.push(Member {
            folder: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            path,
            name,
        });
    }
    Ok(members)
}

fn locked_reason(error: &io::Error) -> String {
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        t!(archive::in_use).into()
    } else {
        t!(archive::cannot_read(&error.to_string()))
    }
}

/// 打開時才開檔；讀壞了記下是哪一個。長度固定是掃描時的大小之內。
struct Lazy {
    path: PathBuf,
    file: Option<File>,
    index: usize,
    failed: Rc<RefCell<Option<(usize, io::Error)>>>,
    cancel: Arc<AtomicBool>,
    meter: Rc<Meter>,
}

impl Read for Lazy {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::other("cancelled"));
        }
        let result = (|| {
            if self.file.is_none() {
                self.file = Some(File::open(&self.path)?);
            }
            self.file.as_mut().expect("剛開").read(buffer) // i18n-ok: 程式錯誤才會看到
        })();
        match result {
            Ok(n) => {
                if n == 0 {
                    // 讀完就關，不要同時開著上萬個檔。
                    self.file = None;
                    self.path = PathBuf::from("NUL");
                }
                self.meter.add(n as u64);
                Ok(n)
            }
            Err(e) => {
                let copy = io::Error::new(e.kind(), e.to_string());
                *self.failed.borrow_mut() = Some((self.index, e));
                Err(copy)
            }
        }
    }
}

fn dos_time(time: Option<SystemTime>) -> Option<DateTime> {
    use chrono::{Datelike, Timelike};
    let local: chrono::DateTime<chrono::Local> = time?.into();
    DateTime::from_date_and_time(
        u16::try_from(local.year()).ok()?,
        local.month() as u8,
        local.day() as u8,
        local.hour() as u8,
        local.minute() as u8,
        local.second() as u8,
    )
    .ok()
}

fn zip_level(level: Level) -> i64 {
    match level {
        Level::Fast => 1,
        Level::Normal => 6,
        Level::Best => 9,
    }
}

fn zip_options<'a>(
    member: &Member,
    level: Level,
    password: Option<&'a Secret>,
) -> Result<FullFileOptions<'a, 'static>, Failure> {
    let bad = |e: zip::result::ZipError| {
        Failure::Stop(Stop::Failed(t!(archive::cannot_compress(&e.to_string()))))
    };
    let mut options = FullFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(zip_level(level)))
        .large_file(member.size >= 0xF000_0000);
    if let Some(time) = dos_time(member.modified) {
        options = options.last_modified_time(time);
    }
    let seconds = member
        .modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u32::try_from(d.as_secs()).ok());
    if let Some(seconds) = seconds {
        options = options
            .with_extended_timestamp(Some(seconds), None, None)
            .map_err(bad)?;
    }
    if let Some(password) = password
        && !member.folder
    {
        options = options.with_aes_encryption(AesMode::Aes256, password.expose());
    }
    Ok(options)
}

fn zip_error(error: zip::result::ZipError) -> Failure {
    match error {
        zip::result::ZipError::Io(e) => io_output(e),
        other => Failure::Stop(Stop::Failed(t!(archive::cannot_compress(
            &other.to_string()
        )))),
    }
}

/// 讀一個來源寫進 `out`。
fn feed(run: &mut Run, index: usize, member: &Member, out: &mut dyn Write) -> Result<(), Failure> {
    let mut file = File::open(long_path(&member.path)).map_err(|e| Failure::Source(index, e))?;
    let mut buffer = vec![0u8; 256 << 10];
    loop {
        run.check()?;
        let n = match file.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Failure::Source(index, e)),
        };
        out.write_all(&buffer[..n]).map_err(io_output)?;
        run.advance(n as u64);
    }
}

/// 一個檔壓成只有一項的 ZIP（在記憶體裡），之後原樣搬進大的那份。
fn pack_one(
    member: &Member,
    level: Level,
    password: Option<&Secret>,
) -> Result<Vec<u8>, Result<io::Error, Failure>> {
    let data = fs::read(long_path(&member.path)).map_err(Ok)?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip_options(member, level, password).map_err(Err)?;
    writer
        .start_file(member.name.as_str(), options)
        .map_err(|e| Err(zip_error(e)))?;
    writer.write_all(&data).map_err(|e| Err(io_output(e)))?;
    let cursor = writer.finish().map_err(|e| Err(zip_error(e)))?;
    Ok(cursor.into_inner())
}

fn write_zip(
    job: &CompressJob,
    run: &mut Run,
    members: &[Member],
    output: Output,
    lost: &mut Vec<(usize, io::Error)>,
) -> Result<(), Failure> {
    let password = job.password.as_ref();
    let threads = thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 16));
    let mut writer = ZipWriter::new(output);
    let small = |m: &Member| !m.folder && m.size < PARALLEL_UNDER;
    let mut at = 0;
    while at < members.len() {
        run.check()?;
        let member = &members[at];
        if member.folder {
            let options = zip_options(member, job.level, None)?;
            writer
                .add_directory(member.name.as_str(), options)
                .map_err(zip_error)?;
            at += 1;
        } else if !small(member) || threads == 1 {
            let options = zip_options(member, job.level, password)?;
            writer
                .start_file(member.name.as_str(), options)
                .map_err(zip_error)?;
            match feed(run, at, member, &mut writer) {
                Ok(()) => {}
                Err(Failure::Source(index, error)) => {
                    writer.abort_file().map_err(zip_error)?;
                    lost.push((index, error));
                }
                Err(stop) => return Err(stop),
            }
            at += 1;
        } else {
            let batch: Vec<usize> = (at..members.len())
                .take_while(|&i| small(&members[i]))
                .take(threads * 2)
                .collect();
            let packed: Vec<_> = thread::scope(|scope| {
                let handles: Vec<_> = batch
                    .iter()
                    .map(|&i| scope.spawn(move || pack_one(&members[i], job.level, password)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("壓縮執行緒")) // i18n-ok: 程式錯誤才會看到
                    .collect()
            });
            for (&index, result) in batch.iter().zip(packed) {
                run.check()?;
                match result {
                    Ok(bytes) => {
                        let mut one = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
                        let file = one.by_index_raw(0).map_err(zip_error)?;
                        writer.raw_copy_file(file).map_err(zip_error)?;
                        run.advance(members[index].size);
                    }
                    Err(Ok(error)) => lost.push((index, error)),
                    Err(Err(failure)) => return Err(failure),
                }
            }
            at += batch.len();
        }
    }
    writer.finish().map_err(zip_error)?;
    Ok(())
}

fn seven_error(error: sevenz_rust2::Error) -> Failure {
    let text = error.to_string();
    let full = text.contains(FULL) || text.contains("os error 112");
    output_error(
        format!("{error}"),
        full || format!("{error:?}").contains(FULL),
    )
}

fn seven_entry(member: &Member) -> sevenz_rust2::ArchiveEntry {
    let mut entry = if member.folder {
        sevenz_rust2::ArchiveEntry::new_directory(&member.name)
    } else {
        sevenz_rust2::ArchiveEntry::new_file(&member.name)
    };
    if let Some(time) = member.modified.and_then(|t| NtTime::try_from(t).ok()) {
        entry.last_modified_date = time;
        entry.has_last_modified_date = true;
    }
    entry
}

fn seven_methods(level: Level, password: Option<&Secret>, size: u64) -> Vec<EncoderConfiguration> {
    let cores = thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8)) as u32;
    let (preset, threads) = match level {
        Level::Fast => (1, cores),
        Level::Normal => (6, cores),
        // 「最小」的字典大，每條執行緒要七百多 MB。
        Level::Best => (9, cores.min(2)),
    };
    const CHUNK: u64 = 32 << 20;
    let lzma = if size > CHUNK && threads > 1 {
        Lzma2Options::from_level_mt(preset, threads, CHUNK)
    } else {
        Lzma2Options::from_level(preset)
    };
    let mut methods: Vec<EncoderConfiguration> = Vec::new();
    if let Some(password) = password {
        methods.push(AesEncoderOptions::new(Password::from(password.expose())).into());
    }
    methods.push(lzma.into());
    methods
}

fn write_seven(
    job: &CompressJob,
    run: &mut Run,
    members: &[Member],
    output: Output,
) -> Result<(), Failure> {
    let failed = Rc::new(RefCell::new(None));
    let mut writer = ArchiveWriter::new(output).map_err(seven_error)?;
    let cancel = run.cancel.clone();
    let meter = run.meter.clone();
    let lazy = |index: usize, member: &Member| Lazy {
        path: long_path(&member.path),
        file: None,
        index,
        failed: failed.clone(),
        cancel: cancel.clone(),
        meter: meter.clone(),
    };
    let explain = |error: sevenz_rust2::Error| {
        if cancel.load(Ordering::Acquire) {
            Failure::Stop(Stop::Cancelled)
        } else if let Some((index, error)) = failed.borrow_mut().take() {
            Failure::Source(index, error)
        } else {
            seven_error(error)
        }
    };
    let mut at = 0;
    while at < members.len() {
        run.check()?;
        let member = &members[at];
        if member.folder || member.size == 0 {
            writer
                .push_archive_entry::<&[u8]>(seven_entry(member), None)
                .map_err(explain)?;
            at += 1;
            continue;
        }
        let mut block = Vec::new();
        let mut bytes = 0;
        while at < members.len() && bytes < SOLID_BLOCK {
            let next = &members[at];
            if next.folder || next.size == 0 || (!block.is_empty() && next.size > SOLID_BLOCK) {
                break;
            }
            bytes += next.size;
            block.push(at);
            at += 1;
        }
        writer.set_content_methods(seven_methods(job.level, job.password.as_ref(), bytes));
        let entries = block.iter().map(|&i| seven_entry(&members[i])).collect();
        let readers = block
            .iter()
            .map(|&i| SourceReader::new(lazy(i, &members[i])))
            .collect();
        writer
            .push_archive_entries(entries, readers)
            .map_err(explain)?;
    }
    // 只有資料夾或空檔時，標頭也要照密碼設定。
    writer.set_content_methods(seven_methods(job.level, job.password.as_ref(), 0));
    writer.finish().map_err(io_output)?;
    Ok(())
}

/// 讀剛好 `left` 個位元組：來源變短就補零（之後列為「內容改了」）。
struct Exact<'a> {
    file: File,
    left: u64,
    index: usize,
    failed: &'a mut Option<(usize, io::Error)>,
    run: &'a mut Run,
}

impl Read for Exact<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.run.cancel.load(Ordering::Acquire) {
            return Err(io::Error::other("cancelled"));
        }
        let want = buffer
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if want == 0 {
            return Ok(0);
        }
        let n = match self.file.read(&mut buffer[..want]) {
            Ok(0) => {
                buffer[..want].fill(0);
                want
            }
            Ok(n) => n,
            Err(e) => {
                let copy = io::Error::new(e.kind(), e.to_string());
                *self.failed = Some((self.index, e));
                return Err(copy);
            }
        };
        self.left -= n as u64;
        self.run.advance(n as u64);
        Ok(n)
    }
}

/// TAR.GZ。非 ASCII 或超過 100 位元組的名稱用 PAX 記錄，Windows 內建的才解得出中文。
fn write_tar_gz(
    job: &CompressJob,
    run: &mut Run,
    members: &[Member],
    output: Output,
) -> Result<(), Failure> {
    let level = flate2::Compression::new(zip_level(job.level) as u32);
    let buffered = io::BufWriter::with_capacity(1 << 20, output);
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(buffered, level));
    for (index, member) in members.iter().enumerate() {
        run.check()?;
        let mut name = member.name.clone();
        if member.folder {
            name.push('/');
        }
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(if member.folder {
            tar::EntryType::Directory
        } else {
            tar::EntryType::Regular
        });
        header.set_mode(if member.folder { 0o755 } else { 0o644 });
        header.set_size(member.size);
        header.set_mtime(
            member
                .modified
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        let plain = name.is_ascii() && name.len() <= 100;
        if !plain {
            builder
                .append_pax_extensions([("path", name.as_bytes())])
                .map_err(io_output)?;
            name = format!("pax-{index}{}", if member.folder { "/" } else { "" });
        }
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        if member.folder {
            builder.append(&header, io::empty()).map_err(io_output)?;
            continue;
        }
        let file = File::open(long_path(&member.path)).map_err(|e| Failure::Source(index, e))?;
        let mut failed = None;
        let appended = builder.append(
            &header,
            Exact {
                file,
                left: member.size,
                index,
                failed: &mut failed,
                run,
            },
        );
        if let Err(error) = appended {
            run.check()?;
            return Err(match failed {
                Some((index, error)) => Failure::Source(index, error),
                None => io_output(error),
            });
        }
    }
    builder
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .and_then(|mut buffered| buffered.flush())
        .map_err(io_output)
}

/// 輸出在某個來源裡面時，自己的暫存資料夾（含裡面的東西）不要壓進去。
fn rar_exclusions(work: &Path, sources: &[OsString]) -> Vec<String> {
    let folded = |path: &Path| PathBuf::from(names::fold(&path.to_string_lossy()));
    let inside = folded(work);
    if !sources
        .iter()
        .any(|source| inside.starts_with(folded(Path::new(source))))
    {
        return Vec::new();
    }
    let name = work.file_name().unwrap_or_default().to_string_lossy();
    vec![
        format!("-x{name}"),
        format!("-x*\\{name}"),
        format!("-x*\\{name}\\*"),
    ]
}

/// 呼叫電腦上的 `Rar.exe`。
fn write_rar(job: &CompressJob, run: &mut Run, members: &[Member]) -> Result<(), Failure> {
    let failed = |text: String| Failure::Stop(Stop::Failed(text));
    let rar = job
        .rar
        .as_ref()
        .ok_or_else(|| failed(t!(archive::no_winrar).into()))?;
    let level = match job.level {
        Level::Fast => "-m1",
        Level::Normal => "-m3",
        Level::Best => "-m5",
    };
    let work = job.temp.parent().expect("有暫存資料夾"); // i18n-ok: 程式錯誤才會看到
    let exclusions = rar_exclusions(work, &job.sources);
    let add = |run: &mut Run, sources: &[&OsStr]| {
        // `-ep1`：不記上層路徑；`-ol`：連結存成連結，不跟進去；`--` 之後都是檔名。
        let mut command = Command::new(rar);
        command.args(["a", "-ep1", level, "-idq", "-y", "-ol"]);
        command.args(&exclusions);
        command.arg("--").arg(&job.temp).args(sources);
        run_rar(command, run)
    };
    // `-@`：名稱開頭是 `@` 的不當成清單檔。參數是一對一對的「舊名、新名」。
    let rename = |run: &mut Run, pairs: &[(&OsStr, &OsStr)]| {
        let mut command = Command::new(rar);
        command.args(["rn", "-idq", "-y", "-@", "--"]);
        command.arg(&job.temp);
        for (from, to) in pairs {
            command.args([from, to]);
        }
        run_rar(command, run)
    };
    // 不同資料夾選來的同名項目，Rar.exe 會拿後面的蓋掉前面的：要改名的一個一個加進去，
    // 先改成不會撞到任何來源的暫時名稱，全部加完才改成最後的名稱。
    // 打不開的（被鎖住的）不在清單裡，不交給它。
    let mut plain = Vec::new();
    let mut renamed = Vec::new();
    for (index, member) in members.iter().enumerate() {
        if member.name.contains('/') {
            continue;
        }
        let source = member.path.as_os_str();
        let original = member.path.file_name().unwrap_or_default();
        if original == member.name.as_str() {
            plain.push(source);
            continue;
        }
        add(run, &[source])?;
        // 剛好在這時被鎖住、什麼都沒加進去：壓縮檔可能還沒建出來，沒有東西可改名。
        if !long_path(&job.temp).exists() {
            continue;
        }
        let mut temporary = work.file_name().unwrap_or_default().to_os_string();
        temporary.push(format!("-rename-{index}"));
        rename(run, &[(original, &temporary)])?;
        renamed.push((temporary, OsStr::new(&member.name)));
    }
    if !plain.is_empty() {
        add(run, &plain)?;
    }
    // 分批送，免得命令列太長。
    for chunk in renamed.chunks(40) {
        let pairs: Vec<_> = chunk
            .iter()
            .map(|(from, to)| (from.as_os_str(), *to))
            .collect();
        rename(run, &pairs)?;
    }
    Ok(())
}

fn run_rar(mut command: Command, run: &mut Run) -> Result<(), Failure> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let failed = |text: String| Failure::Stop(Stop::Failed(text));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| failed(t!(archive::rar_cannot_start(&e.to_string()))))?;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| failed(t!(archive::rar_cannot_wait(&e.to_string()))))?
        {
            break status;
        }
        if run.check().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::Stop(Stop::Cancelled));
        }
        thread::sleep(Duration::from_millis(50));
    };
    match status.code() {
        // 1 是警告、6 是有檔案打不開：其他的都壓好了，少的由後面逐項核對列出來。
        Some(0 | 1 | 6) => Ok(()),
        Some(5) => Err(failed(t!(archive::rar_cannot_write).into())),
        code => Err(failed(t!(archive::rar_failed(&format!("{code:?}"))))),
    }
}

/// 重新打開、每一項讀到底（套件會驗檢查碼）。
struct Count {
    files: u64,
}

impl Sink for Count {
    fn begin(&mut self, _: usize) -> Result<Option<Box<dyn Write>>, Halt> {
        Ok(Some(Box::new(io::sink())))
    }

    fn finish(&mut self) -> Result<(), Halt> {
        self.files += 1;
        Ok(())
    }

    fn halted(&mut self) -> Option<Halt> {
        None
    }
}

fn rar_members(
    members: &mut Vec<Member>,
    items: Vec<Item>,
    report: &mut PackReport,
) -> Result<(), Failure> {
    // 名稱不分大小寫比；同一個資料夾分大小寫時會有兩個，各自記著。
    let mut actual = HashMap::<(String, bool), Vec<Option<u64>>>::new();
    let mismatch = || Failure::Stop(Stop::Failed(t!(archive::verify_unexpected).into()));
    for item in items {
        let RawName::Text(name) = item.name else {
            return Err(mismatch());
        };
        let name = name.replace('\\', "/");
        match item.kind {
            // 來源裡的連結 `-ol` 存成連結：掃描時已經列為略過，這裡不算。
            Kind::Link => continue,
            Kind::File | Kind::Folder => {}
            _ => return Err(mismatch()),
        }
        let key = (
            names::fold(name.trim_end_matches('/')),
            item.kind == Kind::Folder,
        );
        actual.entry(key).or_default().push(item.size);
    }
    let mut wrong_size = false;
    members.retain(|member| {
        let key = (names::fold(&member.name), member.folder);
        let found = actual.get_mut(&key).and_then(|sizes| {
            let same = sizes.iter().position(|size| *size == Some(member.size));
            (!sizes.is_empty()).then(|| sizes.swap_remove(same.unwrap_or(0)))
        });
        let reason = match found {
            Some(size) if size == Some(member.size) || (member.folder && size.is_none()) => {
                return true;
            }
            Some(_) => {
                wrong_size = true;
                t!(archive::verify_size)
            }
            None => t!(archive::verify_missing),
        };
        report
            .skipped
            .push((member.path.clone().into_os_string(), reason.into()));
        false
    });
    if wrong_size || actual.values().any(|sizes| !sizes.is_empty()) || members.is_empty() {
        return Err(mismatch());
    }
    Ok(())
}

fn verify(
    job: &CompressJob,
    run: &Run,
    members: &mut Vec<Member>,
    report: &mut PackReport,
) -> Result<(), Failure> {
    let format = match job.format {
        PackFormat::Zip => ArchiveFormat::Zip,
        PackFormat::SevenZ => ArchiveFormat::SevenZ,
        PackFormat::TarGz => ArchiveFormat::TarGz,
        PackFormat::Rar => ArchiveFormat::Rar,
    };
    let source = Source {
        path: &job.temp,
        format,
        password: job.password.as_ref(),
        cancel: run.cancel.clone(),
    };
    if job.format == PackFormat::Rar {
        let catalog = source
            .list(Limit::NONE)
            .map_err(|fault| Failure::Stop(fault.stop()))?;
        rar_members(members, catalog.items, report)?;
    }
    let mut count = Count { files: 0 };
    let result = source.read(&mut count);
    run.check()?;
    let expected = members.iter().filter(|m| !m.folder).count() as u64;
    // 各格式對資料夾項目要不要回呼 `begin` 不一樣，所以只要求不比檔案少。
    match result {
        Ok(()) if count.files >= expected => Ok(()),
        Ok(()) => Err(Failure::Stop(Stop::Failed(
            t!(archive::verify_fewer).into(),
        ))),
        Err(fault) => Err(Failure::Stop(Stop::Failed(t!(archive::verify_failed(
            &format!("{:?}", fault.stop())
        ))))),
    }
}

fn write_once(
    job: &CompressJob,
    run: &mut Run,
    members: &[Member],
    lost: &mut Vec<(usize, io::Error)>,
) -> Result<(), Failure> {
    if job.format == PackFormat::Rar {
        return write_rar(job, run, members);
    }
    let file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(long_path(&job.temp))
        .map_err(io_output)?;
    let output = Output {
        file,
        written: 0,
        fail_after: job.fail_after,
    };
    match job.format {
        PackFormat::Zip => write_zip(job, run, members, output, lost),
        PackFormat::SevenZ => write_seven(job, run, members, output),
        PackFormat::TarGz => write_tar_gz(job, run, members, output),
        PackFormat::Rar => unreachable!("上面處理掉了"), // i18n-ok: 程式錯誤才會看到
    }
}

fn pack(job: &CompressJob, run: &mut Run, report: &mut PackReport) -> Result<(), Failure> {
    if job.password.is_some() && !job.format.takes_password() {
        return Err(Failure::Stop(Stop::Failed(
            t!(archive::password_formats).into(),
        )));
    }
    let mut members = scan(job, run, &mut report.skipped)?;
    if members.is_empty() {
        return Err(Failure::Stop(Stop::Failed(
            t!(archive::nothing_to_pack).into(),
        )));
    }
    loop {
        run.meter.done.set(0);
        run.meter.total.set(members.iter().map(|m| m.size).sum());
        let mut lost = Vec::new();
        let written = write_once(job, run, &members, &mut lost);
        match written {
            Ok(()) => {
                lost.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
                for (index, error) in lost {
                    let member = members.remove(index);
                    report
                        .skipped
                        .push((member.path.into_os_string(), locked_reason(&error)));
                }
                break;
            }
            Err(Failure::Source(index, error)) => {
                // 中途讀不了：拿掉它，整份重寫。
                let member = members.remove(index);
                report
                    .skipped
                    .push((member.path.into_os_string(), locked_reason(&error)));
            }
            Err(stop) => return Err(stop),
        }
    }
    verify(job, run, &mut members, report)?;
    for member in members.iter().filter(|m| !m.folder) {
        let same = fs::metadata(long_path(&member.path)).is_ok_and(|now: Metadata| {
            now.len() == member.size && now.modified().ok() == member.modified
        });
        if !same {
            report.changed.push(member.path.clone().into_os_string());
        }
    }
    report.files = members.iter().filter(|m| !m.folder).count() as u64;
    let total = run.meter.total.get();
    (run.meter.progress.borrow_mut())(total, total);
    Ok(())
}

/// 做出 `job.temp`。失敗或取消時，由持有操作紀錄的呼叫端清理。
pub fn run(job: &CompressJob, hooks: Hooks) -> PackReport {
    let mut report = PackReport::default();
    let mut run = Run {
        cancel: hooks.cancel,
        meter: Rc::new(Meter {
            progress: RefCell::new(hooks.progress),
            done: Cell::new(0),
            total: Cell::new(0),
        }),
    };
    // 已經有的檔案不是我們的，不能刪。
    if job.format == PackFormat::Rar && fs::symlink_metadata(long_path(&job.temp)).is_ok() {
        report.stopped = Some(Stop::Failed(t!(archive::temp_exists).into()));
        return report;
    }
    if let Err(failure) = pack(job, &mut run, &mut report) {
        report.stopped = Some(match failure {
            Failure::Stop(stop) => stop,
            Failure::Source(_, error) => {
                Stop::Failed(t!(archive::cannot_read_source(&error.to_string())))
            }
        });
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, folder: bool, size: u64) -> Member {
        Member {
            path: PathBuf::from(name),
            name: name.into(),
            folder,
            size,
            modified: None,
        }
    }

    fn item(name: &str, kind: Kind, size: u64) -> Item {
        Item {
            name: RawName::Text(name.into()),
            kind,
            size: (kind == Kind::File).then_some(size),
            modified: None,
            encrypted: false,
        }
    }

    fn checked(members: &[Member], items: Vec<Item>) -> (bool, Vec<String>) {
        let mut members = members.to_vec();
        let mut report = PackReport::default();
        let ok = rar_members(&mut members, items, &mut report).is_ok();
        let skipped = report
            .skipped
            .iter()
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect();
        (ok, skipped)
    }

    /// 掃描時已經列為略過的連結，RAR 裡存成連結：不讓整包作廢。
    #[test]
    fn a_link_stored_in_the_rar_does_not_fail_the_whole_archive() {
        let members = [member("d", true, 0), member("d/a", false, 1)];
        let items = vec![
            item("d", Kind::Folder, 0),
            item("d\\a", Kind::File, 1),
            item("d\\link", Kind::Link, 0),
        ];
        assert_eq!(checked(&members, items), (true, vec![]));
    }

    #[test]
    fn names_compare_without_case() {
        let members = [member("Folder/Read.TXT", false, 1)];
        let items = vec![item("folder\\read.txt", Kind::File, 1)];
        assert_eq!(checked(&members, items), (true, vec![]));
    }

    /// 輸出在來源深處、路徑大小寫跟來源寫法不同，暫存夾本身與內容都要排除。
    #[test]
    fn the_staging_folder_is_excluded_wherever_it_is() {
        let work = Path::new(r"C:\Data\Src\sub\.fm-extract-1");
        let sources = [OsString::from(r"c:\data\src")];
        assert_eq!(
            rar_exclusions(work, &sources),
            [
                r"-x.fm-extract-1",
                r"-x*\.fm-extract-1",
                r"-x*\.fm-extract-1\*"
            ]
        );
        assert!(rar_exclusions(work, &[OsString::from(r"C:\Data\Sr")]).is_empty());
    }

    #[test]
    fn only_what_is_really_missing_is_listed() {
        let members = [member("a", false, 1), member("b", false, 1)];
        let items = vec![item("a", Kind::File, 1)];
        assert_eq!(checked(&members, items), (true, vec!["b".to_string()]));
        let items = vec![item("a", Kind::File, 1), item("x", Kind::File, 1)];
        assert!(!checked(&members, items).0, "多出不認得的東西");
    }

    /// 要改名的那個在掃描之後才被鎖住（沒加進去）：列為略過，其他照壓。
    #[test]
    #[ignore = "要有 Rar.exe（FM_TEST_RAR）"]
    fn a_locked_item_waiting_for_rename_does_not_fail_the_rar() {
        use std::os::windows::fs::OpenOptionsExt;
        let rar = std::env::var_os("FM_TEST_RAR").expect("要設 FM_TEST_RAR");
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap();
        let root = workspace.join(format!(
            r"target\testdata\rar-locked-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let work = root.join(".fm-compress-test");
        fs::create_dir_all(&work).unwrap();
        let mut members = Vec::new();
        for (folder, name) in [("a", "f (2).txt"), ("b", "f.txt")] {
            fs::create_dir_all(root.join(folder)).unwrap();
            let path = root.join(folder).join("f.txt");
            fs::write(&path, folder).unwrap();
            members.push(Member {
                path,
                name: name.into(),
                folder: false,
                size: 1,
                modified: None,
            });
        }
        let job = CompressJob {
            sources: members.iter().map(|m| m.path.clone().into()).collect(),
            temp: work.join("x.rar"),
            format: PackFormat::Rar,
            level: Level::Normal,
            password: None,
            rar: Some(rar),
            fail_after: None,
        };
        let mut run = Run {
            cancel: Arc::new(AtomicBool::new(false)),
            meter: Rc::new(Meter {
                progress: RefCell::new(Box::new(|_, _| {})),
                done: Cell::new(0),
                total: Cell::new(0),
            }),
        };
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&members[0].path)
            .unwrap();
        let written = write_rar(&job, &mut run, &members);
        drop(locked);
        assert!(written.is_ok(), "整包失敗了");
        assert!(job.temp.is_file());
        let mut report = PackReport::default();
        if let Err(Failure::Stop(stop)) = verify(&job, &run, &mut members, &mut report) {
            panic!("{stop:?}");
        }
        assert_eq!(report.skipped.len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
