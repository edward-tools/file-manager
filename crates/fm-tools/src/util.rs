//! 進度、取消、長路徑、走資料夾、不蓋檔的輸出。

use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use fm_archive::long_path;
use fm_core::tools::{ToolError, ToolProgress};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle, MoveFileExW,
};

/// 回傳 `false` 表示使用者不要了。
pub type Tick<'a> = dyn FnMut(&ToolProgress) -> bool + 'a;

/// 進度不必每個檔案都送。
const EVERY: Duration = Duration::from_millis(100);

pub struct Meter<'a, 'b> {
    pub progress: ToolProgress,
    tick: &'a mut Tick<'b>,
    last: Option<Instant>,
}

impl<'a, 'b> Meter<'a, 'b> {
    pub fn new(tick: &'a mut Tick<'b>) -> Self {
        Meter {
            progress: ToolProgress::default(),
            tick,
            last: None,
        }
    }

    pub fn phase(
        &mut self,
        phase: &'static str,
        total: u64,
        bytes_total: u64,
    ) -> Result<(), ToolError> {
        self.progress = ToolProgress {
            phase,
            total,
            bytes_total,
            ..Default::default()
        };
        self.last = None;
        self.check()
    }

    /// 回報進度並看是否取消。
    pub fn check(&mut self) -> Result<(), ToolError> {
        if self.last.is_some_and(|at| at.elapsed() < EVERY) {
            return Ok(());
        }
        self.last = Some(Instant::now());
        if (self.tick)(&self.progress) {
            Ok(())
        } else {
            Err(ToolError::Cancelled)
        }
    }

    pub fn on(&mut self, path: &Path) -> Result<(), ToolError> {
        self.progress.current = path.display().to_string();
        self.check()
    }

    /// 讀一段，順便算進度。
    pub fn read(
        &mut self,
        file: &mut File,
        buffer: &mut [u8],
        path: &Path,
    ) -> Result<usize, ToolError> {
        self.check()?;
        let n = file.read(buffer).map_err(|e| failed(path, &e))?;
        self.progress.bytes_done += n as u64;
        Ok(n)
    }
}

/// 給使用者看的原因。
pub fn why(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(2 | 3) => fm_core::t!(tools::not_found).into(),
        Some(5) => fm_core::t!(tools::no_permission).into(),
        Some(32 | 33) => fm_core::t!(tools::in_use).into(),
        Some(112) => fm_core::t!(tools::disk_full).into(),
        Some(19) => fm_core::t!(tools::read_only_disk).into(),
        _ => error.to_string(),
    }
}

pub fn failed(path: &Path, error: &io::Error) -> ToolError {
    ToolError::Failed(fm_core::t!(tools::with_reason(name_of(path), why(error))))
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

pub fn open(path: &Path) -> io::Result<File> {
    File::open(long_path(path))
}

pub fn metadata(path: &Path) -> io::Result<Metadata> {
    std::fs::symlink_metadata(long_path(path))
}

/// 捷徑連結與目錄連接點：不跟進去。
pub fn is_link(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// 內容只在雲端：讀它會觸發下載。
pub fn cloud_only(meta: &Metadata) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// （磁碟序號, 檔案編號）；同一個就是硬連結。
pub fn identity(file: &File) -> Option<(u32, u64)> {
    // SAFETY: 結構全是整數，全零是合法初值。
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: handle 在呼叫期間有效，輸出指向本地變數。
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), &mut info) };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (ok != 0 && index != 0).then_some((info.dwVolumeSerialNumber, index))
}

/// 資料夾內容，名稱排好。
pub fn entries(dir: &Path) -> io::Result<Vec<(std::ffi::OsString, io::Result<Metadata>)>> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(long_path(dir))? {
        let entry = entry?;
        all.push((entry.file_name(), entry.metadata()));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(all)
}

/// 寫到一半的輸出。沒有 [`Output::keep`] 就在丟掉時刪掉暫存檔。
pub struct Output {
    temp: PathBuf,
    dir: PathBuf,
    file: Option<File>,
    kept: bool,
}

impl Output {
    pub fn new(dir: &Path) -> io::Result<Output> {
        let temp = dir.join(format!(".fm-{}.tmp", fm_archive::staging::token()));
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(long_path(&temp))?;
        Ok(Output {
            temp,
            dir: dir.to_path_buf(),
            file: Some(file),
            kept: false,
        })
    }

    /// 目前的暫存名稱。
    pub fn temp(&self) -> &Path {
        &self.temp
    }

    pub fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("still open")
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file().write_all(bytes)
    }

    /// 寫完、關檔，暫存檔留著：之後的改名與清理由呼叫端負責。
    pub fn close(mut self) -> io::Result<()> {
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        self.kept = true;
        Ok(())
    }

    /// 改成正式名稱；有人用了就加編號。回傳實際的路徑。
    pub fn keep(mut self, name: &str) -> io::Result<PathBuf> {
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        for n in 1..10_000 {
            let candidate = if n == 1 {
                name.to_owned()
            } else {
                fm_archive::names::numbered(name, false, n)
            };
            let target = self.dir.join(candidate);
            match rename_new(&self.temp, &target) {
                Ok(()) => {
                    self.kept = true;
                    return Ok(target);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.file = None;
        if !self.kept {
            let _ = std::fs::remove_file(long_path(&self.temp));
        }
    }
}

/// 目的地已經有東西就失敗（`std::fs::rename` 會蓋掉）。
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide =
        |p: &Path| -> Vec<u16> { long_path(p).as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: 兩個字串都以 0 結尾，呼叫期間有效。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
