//! 「最近」：最近開過的檔案、最近去過的資料夾。只存在設定資料夾的 `recent.dat`。
//!
//! 讀寫檔案在 `settings.rs`（設定資料夾的檔案都在那裡寫）。
//! 寫進去之前由呼叫端給的 `seal` 加密（Windows 上是目前使用者的 DPAPI）：
//! 就算有工具讀得到這個檔（例如使用者讓 AI 看整個使用者資料夾），看到的也只是亂碼。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::settings::SavedLocation;

pub const FILE_NAME: &str = "recent.dat";
/// 資料夾與檔案各留這麼多個。
pub const LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentItem {
    pub at: SavedLocation,
    /// 開過的檔案是 `true`，去過的資料夾是 `false`。
    pub file: bool,
    /// Unix 秒。
    pub opened: u64,
}

impl RecentItem {
    pub fn now(at: SavedLocation, file: bool) -> Self {
        let opened = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self { at, file, opened }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// 最新的在前面。
    pub items: Vec<RecentItem>,
}

impl Recent {
    /// 同一個項目移到最前面；每一種超過 [`LIMIT`] 的丟掉。
    pub fn push(&mut self, item: RecentItem) {
        self.items
            .retain(|old| (old.file, &old.at) != (item.file, &item.at));
        let file = item.file;
        self.items.insert(0, item);
        let mut kept = 0;
        self.items.retain(|old| {
            if old.file != file {
                return true;
            }
            kept += 1;
            kept <= LIMIT
        });
    }
}

/// 加密、解密；做不到回 `None`。
pub type Seal = dyn Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync;

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, file: bool) -> RecentItem {
        RecentItem {
            at: SavedLocation::Folder(name.into()),
            file,
            opened: 1,
        }
    }

    #[test]
    fn newest_first_no_duplicates_and_capped_per_kind() {
        let mut recent = Recent::default();
        recent.push(item("folder", false));
        for n in 0..LIMIT + 3 {
            recent.push(item(&format!("f{n}"), true));
        }
        recent.push(item("f10", true));
        assert_eq!(recent.items[0], item("f10", true));
        assert_eq!(recent.items.iter().filter(|i| i.file).count(), LIMIT);
        assert_eq!(recent.items.iter().filter(|i| !i.file).count(), 1);
        assert!(!recent.items.iter().any(|i| *i == item("f0", true)));
    }
}
