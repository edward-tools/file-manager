//! 各格式的讀取：列出項目、逐項把資料交給呼叫端。
//!
//! 不呼叫任何套件的「整包解開」函式；寫檔、名稱檢查都在 `extract`。

mod iso;
mod rar;
mod sevenz;
mod tar;
mod zip;

use fm_core::t;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::archive::{ArchiveFormat, Secret};

#[derive(Clone, Debug)]
pub enum RawName {
    /// 沒有標明編碼的原始位元組。
    Bytes(Vec<u8>),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// 符號連結、硬連結。
    Link,
    /// 裝置檔之類。
    Other,
    /// 這種壓縮法不支援：列出來，不解。
    Unsupported,
    /// 壓縮檔裡有完全同名的另一項，這一份讀不到。
    Duplicate,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: RawName,
    pub kind: Kind,
    /// 宣告的解開大小；不知道是 `None`。
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub encrypted: bool,
}

/// 呼叫端要求停下來。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Halt {
    Cancelled,
    /// 寫不進去、超過上限。給使用者看的原因。
    Failed(String),
}

#[derive(Debug)]
pub enum Fault {
    Halt(Halt),
    /// 要密碼才看得到內容。
    NeedPassword,
    /// 密碼不對（加密項目的檢查碼錯也算）。
    BadPassword,
    Damaged(String),
    Unsupported(String),
}

impl From<Halt> for Fault {
    fn from(halt: Halt) -> Self {
        Fault::Halt(halt)
    }
}

/// 收資料的一端。每個項目：`begin` 回 `Some` 才會寫資料，寫完且驗過才 `finish`。
pub trait Sink {
    /// `None`：不要這一項。
    fn begin(&mut self, index: usize) -> Result<Option<Box<dyn Write>>, Halt>;
    fn finish(&mut self) -> Result<(), Halt>;
    /// 寫入端回錯誤時，原因在這裡。
    fn halted(&mut self) -> Option<Halt>;
    /// `false`：後面沒有要的了。
    fn wants_more(&self) -> bool {
        true
    }
}

/// 列清單時的上限：超過就停，清單標成不完整。
#[derive(Clone, Copy, Debug)]
pub struct Limit {
    pub bytes: u64,
    pub items: usize,
}

impl Limit {
    pub const NONE: Limit = Limit {
        bytes: u64::MAX,
        items: usize::MAX,
    };
}

pub struct Catalog {
    pub items: Vec<Item>,
    /// 超過上限，只列到一半。
    pub partial: bool,
}

pub struct Source<'a> {
    /// 一般寫法的路徑。
    pub path: &'a Path,
    pub format: ArchiveFormat,
    pub password: Option<&'a Secret>,
    pub cancel: Arc<AtomicBool>,
}

impl Source<'_> {
    pub(crate) fn file(&self) -> PathBuf {
        crate::long_path(self.path)
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub(crate) fn check(&self) -> Result<(), Fault> {
        if self.cancelled() {
            Err(Halt::Cancelled.into())
        } else {
            Ok(())
        }
    }

    pub fn list(&self, limit: Limit) -> Result<Catalog, Fault> {
        use ArchiveFormat::*;
        match self.format {
            Zip => zip::list(self),
            SevenZ => sevenz::list(self),
            Rar => rar::list(self),
            Iso => iso::list(self),
            Tar | TarGz | TarBz2 | TarXz | TarZst => tar::list(self, limit),
            Gz | Bz2 | Xz | Zst => tar::list_single(self),
        }
    }

    /// 依 `list` 的順序走一遍。
    pub fn read(&self, sink: &mut dyn Sink) -> Result<(), Fault> {
        use ArchiveFormat::*;
        match self.format {
            Zip => zip::read(self, sink),
            SevenZ => sevenz::read(self, sink),
            Rar => rar::read(self, sink),
            Iso => iso::read(self, sink),
            Tar | TarGz | TarBz2 | TarXz | TarZst => tar::read(self, sink),
            Gz | Bz2 | Xz | Zst => tar::read_single(self, sink),
        }
    }
}

pub(crate) fn unix_time(seconds: i64, nanoseconds: u32) -> Option<SystemTime> {
    let base = if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))
    };
    base?.checked_add(Duration::from_nanos(u64::from(nanoseconds)))
}

/// 本地時間（DOS 時間沒有時區）。
pub(crate) fn local_time(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Option<SystemTime> {
    use chrono::TimeZone;
    chrono::Local
        .with_ymd_and_hms(year, month, day, hour, minute, second)
        .earliest()
        .map(SystemTime::from)
}

/// 讀一段、寫一段。讀的錯誤交給 `read_error`，寫的錯誤問 `sink`。
pub(crate) fn pump(
    source: &Source,
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    sink: &mut dyn Sink,
    read_error: impl Fn(io::Error) -> Fault,
) -> Result<u64, Fault> {
    let mut buffer = vec![0u8; 256 << 10];
    let mut total = 0;
    loop {
        source.check()?;
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(read_error(e)),
        };
        if let Err(e) = writer.write_all(&buffer[..n]) {
            return Err(sink
                .halted()
                .unwrap_or_else(|| Halt::Failed(t!(archive::cannot_write(&e.to_string()))))
                .into());
        }
        total += n as u64;
    }
    if let Err(e) = writer.flush() {
        return Err(sink
            .halted()
            .unwrap_or_else(|| Halt::Failed(t!(archive::cannot_write(&e.to_string()))))
            .into());
    }
    Ok(total)
}

pub(crate) fn damaged(error: impl std::fmt::Display) -> Fault {
    Fault::Damaged(t!(archive::damaged(&error.to_string())))
}

impl Fault {
    /// 給使用者看的停止原因。
    pub fn stop(self) -> crate::protocol::Stop {
        use crate::protocol::Stop;
        match self {
            Fault::Halt(Halt::Cancelled) => Stop::Cancelled,
            Fault::Halt(Halt::Failed(reason)) => Stop::Failed(reason),
            Fault::NeedPassword => Stop::Password { wrong: false },
            Fault::BadPassword => Stop::Password { wrong: true },
            Fault::Damaged(reason) | Fault::Unsupported(reason) => Stop::Failed(reason),
        }
    }
}
