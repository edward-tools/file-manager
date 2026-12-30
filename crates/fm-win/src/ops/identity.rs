//! 「是不是同一個」：路徑、檔案 ID、大小與修改時間。
//!
//! 磁碟序號與檔案編號一律取自 `FileIdInfo`，列目錄（`list.rs`）與這裡同一個來源。
//! 讀取用的 handle 三種分享全開，不擋別人改名、刪除。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::api::{ErrorKind, FileId, FmError};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
    FILE_NAME_NORMALIZED, FILE_STANDARD_INFO, FileAttributeTagInfo, FileBasicInfo, FileIdInfo,
    FileStandardInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW,
};

use crate::error;
use crate::path::{self, from_wide};

pub(crate) const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
/// 只讀屬性，不讀內容。
const READ_ATTRIBUTES: u32 = 0x80;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
pub(crate) const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const OPEN_NO_RECALL: u32 = 0x0010_0000;
const NAME_SURROGATE: u32 = 0x2000_0000;

/// 某個項目當下的樣子。
#[derive(Clone, Debug)]
pub(crate) struct Stamp {
    /// 磁碟不提供時是 `None`。
    pub id: Option<FileId>,
    pub folder: bool,
    /// 符號連結、掛接點。
    pub link: bool,
    pub size: u64,
    /// FILETIME。
    pub modified: u64,
}

impl Stamp {
    /// 有 ID 比 ID；沒有就比種類、大小、修改時間。
    pub(crate) fn same_item(&self, now: &Stamp) -> bool {
        match (self.id, now.id) {
            (Some(a), Some(b)) => a == b && self.folder == now.folder && self.link == now.link,
            (None, None) => {
                self.folder == now.folder
                    && self.link == now.link
                    && self.size == now.size
                    && self.modified == now.modified
            }
            _ => false,
        }
    }

    pub(crate) fn modified_time(&self) -> Option<SystemTime> {
        const UNIX_TICKS: u64 = 116_444_736_000_000_000;
        let since = self.modified.checked_sub(UNIX_TICKS)?;
        UNIX_EPOCH.checked_add(Duration::new(
            since / 10_000_000,
            (since % 10_000_000) as u32 * 100,
        ))
    }
}

fn parsed(path: &Path) -> Result<path::Absolute, FmError> {
    path::absolute(path)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))
}

/// `\\?\` 形式，給檔案 API。
pub(crate) fn verbatim(path: &Path) -> Result<PathBuf, FmError> {
    Ok(parsed(path)?.verbatim())
}

/// 一般寫法，給畫面與 Shell API。
pub(crate) fn plain(path: &Path) -> Result<PathBuf, FmError> {
    Ok(parsed(path)?.plain())
}

/// Shell 會去掉名稱結尾的空白與點而指到別的檔案，這種路徑不交給它。
pub(crate) fn shell_safe(path: &Path) -> Result<PathBuf, FmError> {
    let parsed = parsed(path)?;
    if parsed.shell_would_rename() {
        return Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::ops::trailing_space),
        ));
    }
    Ok(parsed.plain())
}

fn open(path: &Path, flags: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(BACKUP_SEMANTICS | OPEN_NO_RECALL | flags)
        .open(path)
}

/// `class` 與 `T` 要對應。
fn query<T: Default>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Result<T, FmError> {
    let mut info = T::default();
    // SAFETY: handle 由 file 持有；呼叫端保證 T 是 class 要求的純資料結構，大小照傳。
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            class,
            (&raw mut info).cast(),
            size_of::<T>() as u32,
        )
    }
    .map_err(|e| error::from_windows(&e))?;
    Ok(info)
}

/// 開著的 handle 指到的檔案 ID。
pub(crate) fn id_of(file: &File) -> Option<FileId> {
    let info: FILE_ID_INFO = query(file, FileIdInfo).ok()?;
    let id = FileId {
        volume: info.VolumeSerialNumber,
        file: info.FileId.Identifier,
    };
    (id.file != [0; 16] && id.file != [0xFF; 16]).then_some(id)
}

/// 有些檔案系統只提供較舊的 64 位元檔案代號。
pub(crate) fn archive_id(file: &File) -> Option<FileId> {
    id_of(file).or_else(|| {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: 控制代碼由 file 持有，輸出結構在呼叫期間有效。
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        (index != 0 && index != u64::MAX).then(|| FileId {
            volume: u64::from(info.dwVolumeSerialNumber),
            file: u128::from(index).to_le_bytes(),
        })
    })
}

pub(crate) fn stamp_handle(file: &File) -> Result<Stamp, FmError> {
    let basic: FILE_BASIC_INFO = query(file, FileBasicInfo)?;
    let standard: FILE_STANDARD_INFO = query(file, FileStandardInfo)?;
    let attributes = basic.FileAttributes;
    let folder = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let link = attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        && query::<FILE_ATTRIBUTE_TAG_INFO>(file, FileAttributeTagInfo)?.ReparseTag
            & NAME_SURROGATE
            != 0;
    Ok(Stamp {
        id: id_of(file),
        folder,
        link,
        size: if folder { 0 } else { standard.EndOfFile as u64 },
        modified: basic.LastWriteTime as u64,
    })
}

/// 項目本身（是連結就看連結）。
pub(crate) fn stamp(path: &Path) -> Result<Stamp, FmError> {
    let file = open(&verbatim(path)?, OPEN_REPARSE_POINT).map_err(|e| error::from_io(&e))?;
    stamp_handle(&file)
}

/// 目的資料夾：跟著連結走到真正的資料夾。
pub(crate) fn stamp_folder(path: &Path) -> Result<Stamp, FmError> {
    let file = open(&verbatim(path)?, 0).map_err(|e| error::from_io(&e))?;
    let stamp = stamp_handle(&file)?;
    if !stamp.folder {
        return Err(error::new(
            ErrorKind::NotFound,
            fm_core::t!(win::ops::not_a_folder),
        ));
    }
    Ok(stamp)
}

/// 「不存在」以外的錯誤一律回報，不當成空位。
pub(crate) fn exists(path: &Path) -> Result<bool, FmError> {
    match open(&verbatim(path)?, OPEN_REPARSE_POINT) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => Ok(false),
        Err(e) => Err(error::from_io(&e)),
    }
}

/// 畫面上（或剛才）記下的那一個，現在還在不在原處。
pub(crate) fn expect(path: &Path, expected: &Stamp) -> Result<(), FmError> {
    if expected.same_item(&stamp(path)?) {
        Ok(())
    } else {
        Err(changed())
    }
}

pub(crate) fn expect_folder(path: &Path, expected: &Stamp) -> Result<(), FmError> {
    let now = stamp_folder(path)?;
    // 資料夾的修改時間會因為裡面有變而改，沒有 ID 時只能比種類。
    if expected.id == now.id {
        Ok(())
    } else {
        Err(changed())
    }
}

pub(crate) fn changed() -> FmError {
    error::new(ErrorKind::Changed, fm_core::t!(win::ops::no_longer_same))
}

/// 解開連結、對應磁碟之後的真正路徑（`\\?\` 形式）。
pub(crate) fn final_path(folder: &Path) -> Result<PathBuf, FmError> {
    let file = open(&verbatim(folder)?, 0).map_err(|e| error::from_io(&e))?;
    // 有些檔案系統不支援，退回原路徑。
    final_of(&file).map_or_else(|| verbatim(folder), Ok)
}

/// 開著的 handle 現在的真正路徑（`\\?\` 形式）；查不到回 `None`。
pub(crate) fn final_of(file: &File) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: handle 由 file 持有；buffer 長度由切片帶入。
    let length = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut buffer,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    (length != 0 && length < buffer.len()).then(|| PathBuf::from(from_wide(&buffer[..length])))
}

/// `folder` 自己與每一層上層的 ID。用來擋「放進自己裡面」，不受大小寫、連結、短檔名影響。
pub(crate) fn lineage(folder: &Path) -> Vec<FileId> {
    let Ok(real) = final_path(folder) else {
        return Vec::new();
    };
    real.ancestors()
        .filter_map(|level| stamp(level).ok()?.id)
        .collect()
}
