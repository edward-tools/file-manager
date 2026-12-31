//! 檔名檢查與「名稱 (2)」「名稱 - 複製」。純邏輯。

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use fm_core::api::{ErrorKind, FmError};
use fm_core::rename_many::name_problem;
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

use crate::error;

const LONGEST: usize = 255;

/// 使用者輸入的新名稱能不能用。規則在 `fm_core`，跟批次改名的預覽同一套。
pub(crate) fn check(name: &OsStr) -> Result<(), FmError> {
    name_problem(name).map_or(Ok(()), |message| {
        Err(error::new(ErrorKind::InvalidName, message))
    })
}

/// Windows 比對檔名的方式：不分大小寫、逐字比較。
pub(crate) fn same(a: &OsStr, b: &OsStr) -> bool {
    let a: Vec<u16> = a.encode_wide().collect();
    let b: Vec<u16> = b.encode_wide().collect();
    // SAFETY: 兩個切片在呼叫期間有效，長度由切片帶入。
    unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
}

/// 計畫寫的 `target` 在 `into` 裡的名稱；沒有寫（給的就是 `into`）或不在裡面的不做。
pub(crate) fn exact<'p>(target: &'p Path, into: &Path) -> Result<&'p OsStr, FmError> {
    let inside = target
        .parent()
        .is_some_and(|folder| same(folder.as_os_str(), into.as_os_str()));
    target
        .file_name()
        .filter(|_| inside)
        .ok_or_else(|| error::new(ErrorKind::Other, fm_core::t!(win_ai::plan_not_listed)))
}

/// 主檔名與副檔名（含點）。資料夾與開頭是點的名稱不拆。
fn split(name: &OsStr, folder: bool) -> (Vec<u16>, Vec<u16>) {
    let mut stem: Vec<u16> = name.encode_wide().collect();
    let dot = stem.iter().rposition(|&c| c == u16::from(b'.'));
    match dot {
        Some(at) if at > 0 && !folder => {
            let extension = stem.split_off(at);
            (stem, extension)
        }
        _ => (stem, Vec::new()),
    }
}

/// 主檔名後面接 `tail`；超過長度上限就縮短主檔名。
fn joined(name: &OsStr, folder: bool, tail: &str) -> OsString {
    let (mut stem, extension) = split(name, folder);
    let tail: Vec<u16> = tail.encode_utf16().collect();
    let mut extension = extension;
    // 「副檔名」本身就快佔滿長度上限：當成名稱的一部分一起縮短。
    if tail.len() + extension.len() >= LONGEST {
        stem.append(&mut extension);
    }
    let room = LONGEST.saturating_sub(tail.len() + extension.len()).max(1);
    if stem.len() > room {
        stem.truncate(room);
        // 不可以把代理對切成一半。
        if stem.last().is_some_and(|c| (0xD800..0xDC00).contains(c)) {
            stem.pop();
        }
    }
    stem.extend(tail);
    stem.extend(extension);
    OsString::from_wide(&stem)
}

/// 太長就縮短主檔名（副檔名留著）。
pub(crate) fn fit(name: &OsStr) -> OsString {
    joined(name, false, "")
}

/// 「名稱 (2).副檔名」，`n` 從 2 起。
pub(crate) fn numbered(name: &OsStr, folder: bool, n: u32) -> OsString {
    joined(name, folder, &format!(" ({n})"))
}

/// 「名稱 - 複製.副檔名」，`n` 從 1 起，2 起加編號。
pub(crate) fn duplicate(name: &OsStr, folder: bool, n: u32) -> OsString {
    let tail = if n == 1 {
        fm_core::t!(win::ops::copy_suffix).to_string()
    } else {
        fm_core::t!(win::ops::copy_suffix_numbered(&n))
    };
    joined(name, folder, &tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(name: &str) -> bool {
        check(OsStr::new(name)).is_err_and(|e| e.kind == ErrorKind::InvalidName)
    }

    #[test]
    fn rejects_what_windows_cannot_keep() {
        for name in [
            "", "   ", "a\\b", "a/b", "a:b", "a*", "a?", "a\"", "<a", "a>", "a|b", "a\u{1}", "a ",
            "a.", ".", "..", "CON", "nul.txt", "Com1", "lpt9.log", "AUX .x",
        ] {
            assert!(bad(name), "{name:?}");
        }
        assert!(bad(&"a".repeat(256)));
    }

    #[test]
    fn accepts_ordinary_names() {
        for name in [
            "a",
            ".gitignore",
            "中文 😀.txt",
            "console",
            "COM10",
            "a.b.c",
            " 前面空白",
        ] {
            assert!(check(OsStr::new(name)).is_ok(), "{name:?}");
        }
        assert!(check(OsStr::new(&"a".repeat(255))).is_ok());
    }

    #[test]
    fn numbering_keeps_the_extension() {
        let name = OsStr::new("報告.tar.gz");
        assert_eq!(numbered(name, false, 2), "報告.tar (2).gz");
        assert_eq!(numbered(name, true, 3), "報告.tar.gz (3)");
        assert_eq!(numbered(OsStr::new(".env"), false, 2), ".env (2)");
        assert_eq!(duplicate(OsStr::new("a.txt"), false, 1), "a - 複製.txt");
        assert_eq!(duplicate(OsStr::new("a"), true, 2), "a - 複製 (2)");
        let long = OsString::from(format!("{}.txt", "a".repeat(251)));
        assert_eq!(numbered(&long, false, 2).encode_wide().count(), 255);
        assert!(same(OsStr::new("Abc.TXT"), OsStr::new("aBC.txt")));
        assert!(!same(OsStr::new("a"), OsStr::new("b")));
    }
}
