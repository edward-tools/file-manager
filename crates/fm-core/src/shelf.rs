//! 暫存籃：先收集幾個地方的檔案，之後一次複製、搬移或壓縮。只記位置。
//!
//! 清單放在設定資料夾的 `shelf.dat`（加密，同「最近」），所有視窗共用，FM 全部關掉就不算數。
//! 讀寫檔案在 `settings.rs`。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::net::RemoteTarget;

pub const FILE_NAME: &str = "shelf.dat";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfItem {
    Local(PathBuf),
    Remote { site: String, target: RemoteTarget },
}

impl ShelfItem {
    /// 同一個位置只收一次。
    pub fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => a == b,
            (
                Self::Remote { site, target },
                Self::Remote {
                    site: to,
                    target: at,
                },
            ) => site == to && target.path == at.path,
            _ => false,
        }
    }
}

/// 加進還沒有的。
pub fn add(items: &mut Vec<ShelfItem>, new: &[ShelfItem]) {
    for item in new {
        if !items.iter().any(|i| i.same_place(item)) {
            items.push(item.clone());
        }
    }
}
