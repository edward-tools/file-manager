//! 資源回收筒裡有什麼。只讀；還原與永久刪除在 `ops`。
//!
//! Windows 在每顆磁碟的 `$Recycle.Bin\<使用者 SID>` 放兩個檔：`$R…` 是丟進去的
//! 檔案或資料夾本身，`$I…` 記原本的路徑、大小、刪除時間。只認兩個都在的。

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_core::api::{Entry, EntryFlags, EntryKind, ErrorKind, FmError};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, GetDriveTypeW, GetLogicalDrives,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, PWSTR};

use crate::list::{Sink, system_time};
use crate::meta::{TypeNames, sort_key};
use crate::ops::identity;
use crate::{error, path};

/// `$I` 最大就是路徑上限那麼長；比這大的不是紀錄檔。
const INFO_LIMIT: u64 = 28 + 2 * 32_768;

/// `$I` 裡記的事。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Info {
    pub size: u64,
    /// FILETIME。
    pub deleted: i64,
    pub original: PathBuf,
}

/// 兩種版本：2（Windows 10 起）帶長度，1 是固定 260 字。
pub(crate) fn parse(bytes: &[u8]) -> Option<Info> {
    let number = |at: usize| Some(i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let name = match number(0)? {
        1 => bytes.get(24..24 + 520)?,
        2 => {
            let length = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
            bytes.get(28..28usize.checked_add(length.checked_mul(2)?)?)?
        }
        _ => return None,
    };
    let wide: Vec<u16> = name
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&c| c != 0)
        .collect();
    if wide.is_empty() {
        return None;
    }
    Some(Info {
        size: u64::try_from(number(8)?).ok()?,
        deleted: number(16)?,
        original: PathBuf::from(OsString::from_wide(&wide)),
    })
}

/// 目前使用者的 SID 文字。
fn user_sid() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: 目前行程的虛擬 handle 一定有效；token 是可寫的變數。
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
    // u64 保證對齊；TOKEN_USER 加最長的 SID 不到 128 位元組。
    let mut buffer = [0u64; 32];
    let mut length = 0;
    // SAFETY: buffer 大小照傳；token 用完就關。
    let found = unsafe {
        let found = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        found
    };
    found.ok()?;
    let mut text = PWSTR::null();
    // SAFETY: 上面成功後 buffer 開頭是 TOKEN_USER，SID 指向同一塊緩衝區；
    // 轉出來的字串以 0 結尾，用完以 LocalFree 釋放。
    unsafe {
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let sid = text.to_string().ok();
        LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// 有資源回收筒的磁碟上，這個使用者的那個資料夾。網路磁碟與光碟沒有。
fn folders() -> Vec<PathBuf> {
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const RAMDISK: u32 = 6;
    let Some(sid) = user_sid() else {
        return Vec::new();
    };
    // SAFETY: 沒有參數。
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let root = format!("{}:\\", char::from(b'A' + i));
            let wide = path::wide(OsStr::new(&root));
            // SAFETY: 以 0 結尾的字串。
            let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            matches!(kind, REMOVABLE | FIXED | RAMDISK)
                .then(|| PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}")))
        })
        .collect()
}

/// `$Rxxxx` 對應的 `$Ixxxx`。
pub(crate) fn info_path(item: &Path) -> Option<PathBuf> {
    let name: Vec<u16> = item.file_name()?.encode_wide().collect();
    let rest = name.strip_prefix(&[u16::from(b'$'), u16::from(b'R')])?;
    let mut info = vec![u16::from(b'$'), u16::from(b'I')];
    info.extend_from_slice(rest);
    Some(item.with_file_name(OsString::from_wide(&info)))
}

fn read_info(file: &Path) -> Option<Info> {
    let file = std::fs::File::open(identity::verbatim(file).ok()?).ok()?;
    let mut bytes = Vec::new();
    file.take(INFO_LIMIT).read_to_end(&mut bytes).ok()?;
    parse(&bytes)
}

/// `$I` 記的磁碟代號換成現在看到的（隨身碟換過代號）。
fn on_drive(original: &Path, bin: &Path) -> Option<PathBuf> {
    let original: Vec<u16> = original.as_os_str().encode_wide().collect();
    let letter = bin.as_os_str().encode_wide().next()?;
    let rooted =
        original.len() > 3 && original[1] == u16::from(b':') && original[2] == u16::from(b'\\');
    rooted.then(|| {
        let mut moved = original.clone();
        if !same_letter(original[0], letter) {
            moved[0] = letter;
        }
        PathBuf::from(OsString::from_wide(&moved))
    })
}

fn same_letter(a: u16, b: u16) -> bool {
    let lower = |c: u16| u8::try_from(c).map_or(c, |b| u16::from(b.to_ascii_lowercase()));
    lower(a) == lower(b)
}

/// 這個路徑是不是目前使用者回收筒裡的一個項目；是的話回傳它的紀錄
/// （`original` 已換成現在的磁碟代號）。還原與永久刪除只認這裡認得的。
pub(crate) fn locate(item: &Path) -> Result<Info, FmError> {
    let no = |text: &str| error::new(ErrorKind::NotFound, text);
    let parent = item
        .parent()
        .ok_or_else(|| no(fm_core::t!(win::bin::not_in_bin)))?;
    let inside = folders()
        .iter()
        .any(|folder| folder.as_os_str().eq_ignore_ascii_case(parent.as_os_str()));
    let record = info_path(item)
        .filter(|_| inside)
        .ok_or_else(|| no(fm_core::t!(win::bin::not_in_bin)))?;
    let mut info = read_info(&record).ok_or_else(|| no(fm_core::t!(win::bin::no_record)))?;
    info.original =
        on_drive(&info.original, item).ok_or_else(|| no(fm_core::t!(win::bin::unknown_origin)))?;
    Ok(info)
}

/// 一個回收筒資料夾裡的項目。
fn entry(item: PathBuf, info: Info, types: &TypeNames) -> Option<Entry> {
    let data = std::fs::symlink_metadata(identity::verbatim(&item).ok()?).ok()?;
    let attributes = data.file_attributes();
    let has = |flag: u32| attributes & flag != 0;
    let folder = has(FILE_ATTRIBUTE_DIRECTORY.0);
    let original = on_drive(&info.original, &item)?;
    let name = original.file_name()?.to_os_string();
    let from = original.parent()?.to_string_lossy();
    let id = identity::stamp(&item).ok().and_then(|stamp| stamp.id);
    Some(Entry {
        display: Arc::from(name.to_string_lossy().as_ref()),
        sort_key: sort_key(&name),
        location: item,
        kind: match folder {
            true => EntryKind::Folder,
            false => EntryKind::File,
        },
        size: Some(info.size),
        modified: system_time(u64::try_from(info.deleted).unwrap_or(0)),
        type_name: match from.is_empty() {
            true => types.folder(),
            false => Arc::from(from.as_ref()),
        },
        flags: EntryFlags {
            hidden: has(FILE_ATTRIBUTE_HIDDEN.0),
            system: has(FILE_ATTRIBUTE_SYSTEM.0),
            read_only: has(FILE_ATTRIBUTE_READONLY.0),
            link: has(FILE_ATTRIBUTE_REPARSE_POINT.0),
            cloud_only: false,
        },
        id,
        remote: None,
        name,
        created: None,
        media: None,
        drive: None,
    })
}

/// 裝置裡沒有東西（讀卡機的空插槽）。
const NOT_READY: i32 = 21;

/// 把 `folder` 裡的項目交給 `push`；`Ok(false)` 表示沒人要了。資料夾不存在
/// （那顆磁碟沒丟過東西）與沒放卡的插槽算空的，其他讀不到的回傳原因。
fn read(
    folder: &Path,
    types: &TypeNames,
    push: &mut dyn FnMut(Entry) -> bool,
) -> std::io::Result<bool> {
    let found = match std::fs::read_dir(folder) {
        Ok(found) => found,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) if e.raw_os_error() == Some(NOT_READY) => return Ok(true),
        Err(e) => return Err(e),
    };
    for file in found {
        let file = file?;
        let record = file.path();
        let Some(rest) = file
            .file_name()
            .to_string_lossy()
            .strip_prefix("$I")
            .map(str::to_owned)
        else {
            continue;
        };
        let item = record.with_file_name(format!("$R{rest}"));
        let Some(entry) = read_info(&record).and_then(|info| entry(item, info, types)) else {
            continue;
        };
        if !push(entry) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 一個一個讀；讀不到的不擋其他的，最後說是哪幾顆磁碟。
fn gather(
    folders: &[PathBuf],
    types: &TypeNames,
    push: &mut dyn FnMut(Entry) -> bool,
) -> Result<(), FmError> {
    let mut drives = Vec::new();
    let mut why = None;
    for folder in folders {
        match read(folder, types, push) {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                drives.push(folder.to_string_lossy().chars().take(2).collect::<String>());
                why.get_or_insert_with(|| error::from_io(&e).message);
            }
        }
    }
    match why {
        None => Ok(()),
        Some(why) => Err(error::new(
            ErrorKind::Other,
            fm_core::t!(win::bin::unreadable(
                &drives.join(fm_core::t!(core_tools::list_sep)),
                &why
            )),
        )),
    }
}

/// 所有磁碟的回收筒。
pub(crate) fn list(types: &TypeNames, sink: &Sink) -> Result<(), FmError> {
    // 讀卡機的空插槽不要跳「磁碟機裡沒有磁片」的系統對話框（只影響本執行緒）。
    // SAFETY: 只改本執行緒的錯誤模式。
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
    }
    gather(&folders(), types, &mut |entry| sink.push(entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: i64, original: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        for number in [version, 1234, 132_000_000_000_000_000] {
            bytes.extend(number.to_le_bytes());
        }
        let mut wide: Vec<u16> = original.encode_utf16().chain([0]).collect();
        match version {
            1 => wide.resize(260, 0),
            _ => bytes.extend((wide.len() as u32).to_le_bytes()),
        }
        bytes.extend(wide.iter().flat_map(|c| c.to_le_bytes()));
        bytes
    }

    #[test]
    fn both_record_versions_are_read_and_damaged_ones_are_refused() {
        for version in [1, 2] {
            let found = parse(&record(version, r"C:\工作\報告.txt")).unwrap();
            assert_eq!(found.original, Path::new(r"C:\工作\報告.txt"));
            assert_eq!((found.size, found.deleted), (1234, 132_000_000_000_000_000));
        }
        let good = record(2, r"C:\a.txt");
        for length in [0, 7, 27, good.len() - 3] {
            assert_eq!(parse(&good[..length]), None, "長度 {length}");
        }
        assert_eq!(parse(&record(3, r"C:\a.txt")), None);
        assert_eq!(parse(&record(2, "")), None);
    }

    #[test]
    fn the_record_of_an_item_sits_next_to_it() {
        assert_eq!(
            info_path(Path::new(r"C:\$Recycle.Bin\S-1\$RAB12.txt")),
            Some(PathBuf::from(r"C:\$Recycle.Bin\S-1\$IAB12.txt"))
        );
        assert_eq!(info_path(Path::new(r"C:\x\report.txt")), None);
    }

    #[test]
    fn the_drive_letter_follows_the_bin_it_is_found_in() {
        let moved = |original: &str| on_drive(Path::new(original), Path::new(r"E:\$Recycle.Bin"));
        assert_eq!(moved(r"F:\a\b"), Some(PathBuf::from(r"E:\a\b")));
        assert_eq!(moved(r"e:\a"), Some(PathBuf::from(r"e:\a")));
        assert_eq!(moved(r"\\server\share\a"), None);
        assert_eq!(moved("a.txt"), None);
    }

    #[test]
    fn a_bin_that_cannot_be_read_is_reported_and_a_missing_one_is_empty() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("$RAB12.txt"), "x").unwrap();
        std::fs::write(bin.join("$IAB12.txt"), record(2, r"C:\a.txt")).unwrap();
        // 該是資料夾的地方是個檔案：讀不到，但不是「不存在」。
        let broken = root.path().join("broken");
        std::fs::write(&broken, "x").unwrap();
        let types = TypeNames::default();
        let mut found = 0;
        let mut count = |folders: &[PathBuf]| {
            found = 0;
            let result = gather(folders, &types, &mut |_| {
                found += 1;
                true
            });
            (found, result)
        };
        let (found, result) = count(&[root.path().join("從沒丟過"), bin.clone()]);
        assert_eq!(found, 1);
        assert!(result.is_ok(), "{result:?}");
        let (found, result) = count(&[broken.clone(), bin.clone()]);
        assert_eq!(found, 1, "讀得到的照列");
        let message = result.unwrap_err().message;
        let drive: String = broken.to_string_lossy().chars().take(2).collect();
        assert!(
            message.contains(&format!("讀不到 {drive} 的資源回收筒")),
            "{message}"
        );
    }

    #[test]
    fn only_items_inside_the_users_own_bin_are_recognised() {
        let folder = tempfile::tempdir().unwrap();
        let item = folder.path().join("$RAB12.txt");
        std::fs::write(&item, "x").unwrap();
        std::fs::write(folder.path().join("$IAB12.txt"), record(2, r"C:\a.txt")).unwrap();
        assert!(locate(&item).is_err(), "別的資料夾裡長得像的不算");
    }
}
