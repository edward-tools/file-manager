//! 解壓先寫進目的資料夾裡的暫存資料夾，檔案總管再一項一項搬到定位
//! （同名衝突、進回收筒、復原都用現有那一套）。
//!
//! 壓縮的暫存檔也放在同樣的暫存資料夾裡。這裡只刪暫存資料夾裡的東西；資料夾本身與登記過的
//! 暫存檔由檔案總管的操作紀錄照檔案代號核對後刪。

use fm_core::t;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const PREFIX: &str = ".fm-extract-";
const PART: &str = ".fm-part-";

/// 猜不到的代號：暫存資料夾與寫到一半的檔名用。
pub fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    format!("{:016x}", hasher.finish())
}

pub fn folder_name(token: &str) -> String {
    format!("{PREFIX}{token}")
}

pub(crate) fn part_name(token: &str, number: u64) -> String {
    format!("{PART}{token}-{number}")
}

fn ours(root: &Path) -> bool {
    root.file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.starts_with(PREFIX))
}

/// 清理呼叫端已核對、並開著控制代碼的暫存資料夾。任何子項目清不掉就回報。
pub fn clear_contents(root: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;

    if !ours(root) {
        return Err(io::Error::other(t!(archive::not_staging)));
    }
    for child in fs::read_dir(crate::long_path(root))? {
        let child = child?;
        let kind = child.file_type()?;
        if kind.is_dir() {
            fs::remove_dir_all(child.path())?;
        } else if kind.is_symlink_dir() {
            fs::remove_dir(child.path())?;
        } else {
            fs::remove_file(child.path())?;
        }
    }
    Ok(())
}
