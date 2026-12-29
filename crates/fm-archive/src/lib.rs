//! 壓縮、解壓、ISO 讀取。不依賴畫面與 `windows` 套件。
//!
//! 正式使用時都在獨立行程裡跑（`fm.exe --archive-worker`，見 [`worker`] 與 [`protocol`]）：
//! 解析別人給的檔案當掉或吃光記憶體，不會拖垮檔案總管。
//!
//! 寫入規則：名稱檢查在 [`names`]；要寫什麼在 [`plan`]；
//! 寫檔在 [`extract`]，只寫進剛建好的暫存資料夾（[`staging`]），搬到定位由檔案總管做。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub mod compress;
pub mod encoding;
pub mod extract;
pub mod format;
pub mod names;
pub mod plan;
pub mod probe;
pub mod protocol;
pub mod read;
pub mod staging;
pub mod worker;
pub mod zone;

/// 超過這麼多位元組、又超過壓縮檔的 [`RATIO`] 倍，要先問。
pub const HIGH_BYTES: u64 = 1 << 30;
pub const RATIO: u64 = 100;
/// 超過這麼多項目要先問。
pub const MANY_ITEMS: usize = 100_000;

pub fn suspicious(unpacked: u64, packed: u64) -> bool {
    unpacked > HIGH_BYTES && unpacked > packed.saturating_mul(RATIO)
}

/// 加上 `\\?\`，超過 260 字元也能用。已經有的、相對路徑的不動。
pub fn long_path(path: &Path) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\") || !path.is_absolute() {
        return path.to_path_buf();
    }
    // `\\?\` 之後不再正規化，先把 `/` 換掉。
    let plain: PathBuf = path.components().collect();
    let mut long = OsString::new();
    if text.starts_with(r"\\") {
        long.push(r"\\?\UNC\");
        let rest = plain.as_os_str().to_string_lossy();
        long.push(rest.trim_start_matches('\\'));
    } else {
        long.push(r"\\?\");
        long.push(plain.as_os_str());
    }
    PathBuf::from(long)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths() {
        let of = |p: &str| long_path(Path::new(p)).to_string_lossy().into_owned();
        assert_eq!(of(r"C:\a/b"), r"\\?\C:\a\b");
        assert_eq!(of(r"\\s\share\a"), r"\\?\UNC\s\share\a");
        assert_eq!(of(r"\\?\C:\a"), r"\\?\C:\a");
    }
}
