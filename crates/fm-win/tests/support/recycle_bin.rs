//! 測試收尾：只清測試自己丟進資源回收筒的。只給單元測試用。

use std::fs;
use std::path::Path;

/// 只清這個測試自己丟進回收筒的（原路徑在 `root` 底下）。
pub fn purge_own_bin_items(root: &Path) {
    let root = format!("{}\\", root.display()).to_lowercase();
    let drive = &root[..3];
    let Ok(users) = fs::read_dir(format!("{drive}$Recycle.Bin")) else {
        return;
    };
    for user in users.flatten() {
        let Ok(entries) = fs::read_dir(user.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(tail) = name.strip_prefix("$I") else {
                continue;
            };
            let Ok(bytes) = fs::read(entry.path()) else {
                continue;
            };
            let Some(units) = bytes.get(28..) else {
                continue;
            };
            let units: Vec<u16> = units
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&c| c != 0)
                .collect();
            if String::from_utf16_lossy(&units)
                .to_lowercase()
                .starts_with(&root)
            {
                let data = entry.path().with_file_name(format!("$R{tail}"));
                remove(&data);
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// 自己丟進回收筒的那一份（檔案或資料夾）。
fn remove(path: &Path) {
    if path.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            remove(&entry.path());
        }
        let _ = fs::remove_dir(path);
    } else {
        let _ = fs::remove_file(path);
    }
}
