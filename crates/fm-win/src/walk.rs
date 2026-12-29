//! 整機清單與資料夾大小共用的列目錄：只拿名稱、屬性、大小、時間，不開檔案。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use fm_core::api::{ErrorKind, FmError};
use fm_index::Meta;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_FLAGS,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::error;
use crate::path::wide;

/// 一個項目。名稱是 WTF-8（`OsStr::as_encoded_bytes`）。
#[derive(Debug)]
pub(crate) struct Item {
    pub(crate) name: Vec<u8>,
    pub(crate) meta: Meta,
}

struct Find(HANDLE);

impl Drop for Find {
    fn drop(&mut self) {
        // SAFETY: 來自成功的 FindFirstFileExW，只關這一次。
        let _ = unsafe { FindClose(self.0) };
    }
}

fn first(
    pattern: &Path,
    flags: FIND_FIRST_EX_FLAGS,
    data: &mut WIN32_FIND_DATAW,
) -> windows::core::Result<Find> {
    let pattern = wide(pattern);
    // SAFETY: pattern 以 0 結尾；data 是 FindExInfoBasic 要求的 WIN32_FIND_DATAW。
    unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            std::ptr::from_mut(data).cast(),
            FindExSearchNameMatch,
            None,
            flags,
        )
    }
    .map(Find)
}

fn item(data: &WIN32_FIND_DATAW) -> Option<Item> {
    let length = data.cFileName.iter().position(|&c| c == 0)?;
    let name = &data.cFileName[..length];
    if name == [46] || name == [46, 46] {
        return None;
    }
    let attributes = data.dwFileAttributes;
    // 名稱代理（name surrogate）的重新剖析點＝符號連結、掛接點。
    let link =
        attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && data.dwReserved0 & 0x2000_0000 != 0;
    Some(Item {
        name: OsString::from_wide(name).into_encoded_bytes(),
        meta: Meta {
            folder: attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            link,
            attributes,
            size: u64::from(data.nFileSizeHigh) << 32 | u64::from(data.nFileSizeLow),
            modified: u64::from(data.ftLastWriteTime.dwHighDateTime) << 32
                | u64::from(data.ftLastWriteTime.dwLowDateTime),
        },
    })
}

/// 列一個資料夾（`\\?\` 形式）。`each` 回 false 就停。
pub(crate) fn list(folder: &Path, mut each: impl FnMut(Item) -> bool) -> Result<(), FmError> {
    let mut data = WIN32_FIND_DATAW::default();
    let handle = match first(&folder.join("*"), FIND_FIRST_EX_LARGE_FETCH, &mut data) {
        Ok(handle) => handle,
        // 空的磁碟根目錄沒有 "." 與 ".."。
        Err(failure) if failure.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(()),
        Err(failure) => return Err(error::from_windows(&failure)),
    };
    loop {
        if let Some(found) = item(&data)
            && !each(found)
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

/// 單一項目目前的樣子，名稱是磁碟上的寫法。`Ok(None)` 表示已經不在。
pub(crate) fn stat(file: &Path) -> Result<Option<Item>, FmError> {
    // 萬用字元會被當成比對條件，不是檔名。`\\?\` 開頭的問號不算。
    let name = file.file_name().unwrap_or_default();
    if name
        .encode_wide()
        .any(|c| c == u16::from(b'*') || c == u16::from(b'?'))
    {
        return Ok(None);
    }
    let mut data = WIN32_FIND_DATAW::default();
    match first(file, FIND_FIRST_EX_FLAGS(0), &mut data) {
        Ok(_) => Ok(item(&data)),
        Err(failure) => {
            let failure = error::from_windows(&failure);
            match failure.kind {
                ErrorKind::NotFound => Ok(None),
                _ => Err(failure),
            }
        }
    }
}

/// WTF-8 位元組還原成 Windows 的名稱（含落單代理碼）。壞掉的位元組換成 U+FFFD。
pub(crate) fn os_string(bytes: &[u8]) -> OsString {
    let mut units = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let lead = bytes[at];
        let (length, mut code) = match lead {
            0x00..=0x7F => (1, u32::from(lead)),
            0xC0..=0xDF => (2, u32::from(lead & 0x1F)),
            0xE0..=0xEF => (3, u32::from(lead & 0x0F)),
            0xF0..=0xF7 => (4, u32::from(lead & 0x07)),
            _ => (1, 0xFFFD),
        };
        let Some(rest) = bytes.get(at + 1..at + length) else {
            units.push(0xFFFD);
            break;
        };
        for &next in rest {
            code = code << 6 | u32::from(next & 0x3F);
        }
        at += length;
        match char::from_u32(code) {
            Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            // 落單代理碼。
            None => units.push(u16::try_from(code).unwrap_or(0xFFFD)),
        }
    }
    OsString::from_wide(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_survive_the_roundtrip_including_lone_surrogates() {
        let units: Vec<u16> = [0x41, 0x4E2D, 0xD800, 0xD83D, 0xDE00, 0xDFFF, 0xE9].into();
        let name = OsString::from_wide(&units);
        let back = os_string(name.as_encoded_bytes());
        assert_eq!(back.encode_wide().collect::<Vec<_>>(), units);
    }
}
