//! 「來自網際網路」標記（`Zone.Identifier` 資料流）。解出來的檔案沿用壓縮檔的標記；
//! 壓縮檔裡帶的一概不採用（名稱帶冒號的本來就不解）。

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

/// 正常的標記只有幾百位元組。
const LONGEST: u64 = 16 << 10;

pub fn stream(file: &Path) -> PathBuf {
    let mut name = OsString::from(file.as_os_str());
    name.push(":Zone.Identifier");
    PathBuf::from(name)
}

/// 壓縮檔的標記；沒有回 `None`。
pub fn read(file: &Path) -> Option<Vec<u8>> {
    let mut content = Vec::new();
    std::fs::File::open(stream(&crate::long_path(file)))
        .ok()?
        .take(LONGEST)
        .read_to_end(&mut content)
        .ok()?;
    Some(content)
}
