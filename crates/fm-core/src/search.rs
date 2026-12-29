//! 整機檔名搜尋與資料夾大小的接口。只讀，不碰檔案內容。

use std::path::{Path, PathBuf};

use crate::api::{Entry, FmError, Receiver, Reply};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// 索引裡的全部。只有使用者自己搜尋時用。
    Everything,
    /// 只找這些資料夾底下的；空的就什麼都找不到。必須是真正的路徑。
    Under(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub scope: Scope,
    pub limit: usize,
}

#[derive(Clone, Debug)]
pub struct Found {
    /// 排好順序。`Entry::location` 是完整路徑，`id` 是 `None`。
    pub entries: Vec<Entry>,
    /// 符合的總數，可能比 `entries` 多。
    pub total: usize,
    /// 清單還沒建完，結果可能不完整。
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    /// 還沒用過搜尋，沒有掃過。
    Off,
    /// `usable`：已有上次的清單或掃到一半的，可以先搜。
    Scanning {
        items: u64,
        usable: bool,
    },
    Ready {
        items: u64,
        /// 沒有權限而略過的資料夾數。
        skipped: u64,
    },
    Failed(String),
}

pub trait Search: Send + Sync + 'static {
    /// 開始建立或更新清單；已經在做就不重複。第一次搜尋時由畫面呼叫。
    fn wake(&self);
    /// 先送目前狀態，之後有變才送（最多每 0.2 秒一次）。
    fn status(&self) -> Receiver<IndexStatus>;
    /// 丟掉 `Receiver` 就停止查詢。
    fn find(&self, query: Query) -> Reply<Found>;
    /// 發現這個路徑已經不在了。
    fn forget(&self, path: &Path);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderSize {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// 讀不到的資料夾數；不是 0 就代表實際更大。
    pub unreadable: u64,
}

#[derive(Clone, Debug)]
pub enum SizeEvent {
    /// 目前累計。
    Progress(FolderSize),
    Done(FolderSize),
    Failed(FmError),
}

pub trait Sizes: Send + Sync + 'static {
    /// 丟掉 `Receiver` 就停止計算。
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent>;
}
