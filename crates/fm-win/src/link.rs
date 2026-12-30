//! 檔案本身是連結（名稱代理的重新剖析點）時不讀內容，避免跟到別台伺服器。
//!
//! OneDrive 等雲端檔案也是重新剖析點，但不是名稱代理，下載到本機的照常讀。
//! 一律先開「項目本身」（`FILE_FLAG_OPEN_REPARSE_POINT`）再判斷。判斷後要再開一次的
//! （雲端檔案、Shell 縮圖）中間有極短空隙；不為此鎖住檔案，別人隨時能改名、刪除。

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo,
    GetFileInformationByHandleEx,
};

use crate::error;

/// 三種分享模式全開：別人可以讀、寫、刪除。
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
/// 不讓雲端檔案因為開啟而下載。
const OPEN_NO_RECALL: u32 = 0x0010_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const NAME_SURROGATE: u32 = 0x2000_0000;

/// 打開來讀內容。`path` 要是 `\\?\` 形式。
pub(crate) fn open(path: &Path) -> Result<File, FmError> {
    let (file, reparse) = open_itself(path)?;
    if !reparse {
        return Ok(file);
    }
    open_with(path, OPEN_NO_RECALL)
}

/// 是連結就回錯誤：給只能用路徑開檔的呼叫（Shell 縮圖）先檢查。
pub(crate) fn refuse(path: &Path) -> Result<(), FmError> {
    open_itself(path).map(|_| ())
}

/// 開項目本身，是連結就拒絕。回傳值的 bool 表示它是（非連結的）重新剖析點。
fn open_itself(path: &Path) -> Result<(File, bool), FmError> {
    let file = open_with(path, OPEN_NO_RECALL | OPEN_REPARSE_POINT)?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: handle 由 file 持有；info 是 FileAttributeTagInfo 要求的結構與大小。
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    }
    .map_err(|e| error::from_windows(&e))?;
    let reparse = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    if reparse && info.ReparseTag & NAME_SURROGATE != 0 {
        return Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::preview::link),
        ));
    }
    Ok((file, reparse))
}

fn open_with(path: &Path, flags: u32) -> Result<File, FmError> {
    OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| error::from_io(&e))
}
