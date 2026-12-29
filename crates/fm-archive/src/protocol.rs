//! 主程式與工作行程之間的訊息：匿名管道、一行一個 JSON。
//!
//! 主程式先送一行工作（[`ToWorker::List`]、[`ToWorker::Extract`]、[`ToWorker::Compress`]），
//! 之後只會送 [`ToWorker::Answer`]、[`ToWorker::Cancel`]。關掉 stdin 表示主程式不在了。
//!
//! 工作行程回 [`FromWorker`]，最後一行一定是 `Listed`、`Extracted`、`Packed` 或 `Error`；
//! 沒收到就結束代表它當掉了（或被記憶體上限擋下）。密碼只走這條管道。

use std::ffi::OsString;
use std::path::PathBuf;

use fm_core::archive::{
    ArchiveEntry, ArchiveFormat, Level, NameEncoding, Need, PackFormat, Secret,
};
use serde::{Deserialize, Serialize};

use crate::plan::Planned;

/// 工作行程的命令列參數。
pub const WORKER_ARG: &str = "--archive-worker";

/// 路徑用 `OsString` 傳：檔名不一定是合法的 Unicode。
mod os_path {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        path.as_os_str().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        OsString::deserialize(deserializer).map(PathBuf::from)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListJob {
    #[serde(with = "os_path")]
    pub archive: PathBuf,
    /// 依序試。
    pub passwords: Vec<Secret>,
    pub encoding: NameEncoding,
    pub allow_large: bool,
    /// 內容有加密時，拿最小的一項驗密碼（解壓前）。
    pub verify: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExtractJob {
    #[serde(with = "os_path")]
    pub archive: PathBuf,
    pub format: ArchiveFormat,
    pub password: Option<Secret>,
    /// 呼叫端剛建好的空資料夾。
    #[serde(with = "os_path")]
    pub staging: PathBuf,
    /// 寫到一半的檔放在這裡，和已驗證的檔分開。
    #[serde(with = "os_path")]
    pub parts: PathBuf,
    /// 暫存檔名用的代號（[`crate::staging::token`]）。
    pub token: String,
    /// 要寫的項目，依清單順序。
    pub items: Vec<Planned>,
    /// 壓縮檔大小（分卷合計）。
    pub packed: u64,
    pub allow_large: bool,
    /// 目的磁碟剩多少。
    pub free: u64,
    /// 來源標記的內容。
    pub zone: Option<Vec<u8>>,
    /// 測試用：寫超過這麼多位元組就當磁碟滿了。
    pub fail_after: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CompressJob {
    /// 要壓的檔案與資料夾。
    pub sources: Vec<OsString>,
    /// 先寫到這裡，驗過後由呼叫端改成正式名。呼叫端要先建好這個空檔（RAR 例外：
    /// 不可以已經存在，由 `Rar.exe` 自己建）；失敗與取消時也由呼叫端清理。
    #[serde(with = "os_path")]
    pub temp: PathBuf,
    pub format: PackFormat,
    pub level: Level,
    pub password: Option<Secret>,
    /// 壓成 RAR 時的 `Rar.exe`。
    pub rar: Option<OsString>,
    /// 測試用：寫超過這麼多位元組就當磁碟滿了。
    pub fail_after: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ToWorker {
    List(ListJob),
    Extract(ExtractJob),
    Compress(CompressJob),
    /// 回答 `Ask`。
    Answer {
        go: bool,
    },
    Cancel,
}

/// 沒做完的原因。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stop {
    Cancelled,
    Password { wrong: bool },
    Failed(String),
}

/// 清單的摘要；項目本身在之前的 `Entries`。
#[derive(Debug, Serialize, Deserialize)]
pub struct Listed {
    pub format: ArchiveFormat,
    pub encoding: NameEncoding,
    pub legacy_names: bool,
    /// 宣告的解開大小合計。
    pub total: u64,
    pub items: usize,
    /// 壓縮檔大小（分卷合計）。
    pub packed: u64,
    pub need: Option<Need>,
    /// 通過驗證的是第幾個密碼。
    pub password: Option<usize>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ExtractReport {
    /// 完成的檔案數。
    pub files: u64,
    pub bytes: u64,
    /// （壓縮檔裡的名稱、原因）。
    pub failed: Vec<(String, String)>,
    /// 目的地存不了來源標記。
    pub zone_lost: bool,
    /// 中途停下來的原因；`None` 是做完了。
    pub stopped: Option<Stop>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PackReport {
    /// 壓進去的檔案數。
    pub files: u64,
    /// （來源路徑、沒壓進去的原因）。
    pub skipped: Vec<(OsString, String)>,
    /// 壓的途中內容改了（仍在壓縮檔裡）。
    pub changed: Vec<OsString>,
    /// `None` 是做完而且驗過了。
    pub stopped: Option<Stop>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum FromWorker {
    Entries(Vec<ArchiveEntry>),
    Listed(Listed),
    /// 解壓：（已解出的位元組、檔案數）。壓縮：（已讀的位元組、總位元組）。
    Progress {
        bytes: u64,
        count: u64,
    },
    /// 等 `Answer`。
    Ask(Need),
    Extracted(ExtractReport),
    Packed(PackReport),
    Error(Stop),
}
