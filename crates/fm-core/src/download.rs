//! 下載：檔案總管與 `fm-dl.exe` 之間的接口。兩邊用標準輸入輸出，一行一個 JSON。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::Receiver;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connections {
    /// 從 4 條開始，有變快才加，最多 16。
    #[default]
    Auto,
    /// 1～32。
    Fixed(u8),
}

pub const MAX_CONNECTIONS: u8 = 32;

/// 同一個設定資料夾已經有別的引擎。
pub const BUSY_ELSEWHERE: &str = "另一個檔案總管視窗正在下載，這個視窗不能同時下載。";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDownload {
    /// 由畫面產生，不重複。
    pub id: String,
    pub url: String,
    pub folder: PathBuf,
    pub connections: Connections,
    /// 64 個十六進位字。
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// 開始；同一個 `id` 有進度檔就接著下載。
    Start(NewDownload),
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    /// 伺服器上的檔案變了之後，使用者同意重來。
    Restart {
        id: String,
    },
    /// 停止並刪掉暫存檔。
    Cancel {
        id: String,
    },
    /// 從清單拿掉已完成或失敗的；不動已完成的檔案。
    Remove {
        id: String,
    },
    Limits {
        /// 全部加起來每秒位元組；0 是不限。
        bytes_per_second: u64,
        /// 同時下載幾個，1～10，預設 3。
        parallel: u8,
    },
    /// 列出全部，回一連串 `Event::Item`，最後一個 `Event::Listed`。
    List,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Item(Item),
    Removed {
        id: String,
    },
    /// `List` 列完了。`ids` 是紀錄裡全部的項目（含沒列出來的）；讀不了紀錄是 `None`。
    Listed {
        ids: Option<Vec<String>>,
    },
    /// 引擎本身的問題，跟單一下載無關。
    Trouble {
        message: String,
    },
    /// 引擎一陣子沒事做了；`commands` 是它收過幾個指令。只給啟動它的那一端看，
    /// 對得上送出的數目才收掉它，剛送出的指令才不會漏。
    Idle {
        commands: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// 顯示用；還不知道檔名時是主機名稱。
    pub name: String,
    pub host: String,
    pub folder: PathBuf,
    /// 完成後的完整路徑。
    pub file: Option<PathBuf>,
    pub state: ItemState,
    pub done: u64,
    /// 伺服器沒說就是 `None`。
    pub total: Option<u64>,
    pub bytes_per_second: u64,
    pub connections: u8,
    /// 伺服器不支援分段，只能一條、不能續傳。
    pub single: bool,
    /// `http://`，沒有加密。
    pub plain: bool,
    /// 要讓使用者知道的事，例如「伺服器沒說大小，無法確認完整」。
    pub note: Option<String>,
    /// 失敗後能不能「繼續」「重新下載」；網址本身就不對的不能。
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// 前面還有別的（預設同時 3 個）。
    Queued,
    Running,
    /// 伺服器要求慢一點，或網路連不上，幾秒後再試。
    Waiting {
        seconds: u64,
        /// 連不上伺服器（例如電腦剛睡醒、那台伺服器沒回應）。
        #[serde(default)]
        offline: bool,
        /// 連不上時是第幾次重試。
        #[serde(default)]
        attempt: u32,
    },
    Paused,
    /// 核對 SHA-256。
    Checking,
    Done,
    /// 伺服器上已經是另一個檔案，要使用者決定重來或取消。
    Changed,
    /// 要的是檔案卻拿到網頁（多半是登入或錯誤頁）。還沒下載任何東西時「繼續」表示照樣存；
    /// 下載到一半的是再試一次原本的檔案。
    WebPage,
    Failed {
        message: String,
    },
    /// 比較新版的下載程式給的狀況（升級時舊視窗還開著）。
    #[serde(untagged)]
    Unknown(Unknown),
}

/// 不認得的內容整個收下、不看。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unknown;

impl Serialize for Unknown {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("unknown")
    }
}

impl<'de> Deserialize<'de> for Unknown {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer)?;
        Ok(Unknown)
    }
}

pub trait Downloads: Send + Sync + 'static {
    /// 需要時才啟動 `fm-dl.exe`。
    fn send(&self, command: Command);
    /// 現在開始下載會失敗的原因；送出前問，畫面才能留住填好的內容。
    fn blocked(&self) -> Option<String> {
        None
    }
    /// 只能取一次。
    fn events(&self) -> Receiver<Event>;
    /// 還沒完成、需要先存好進度的數量。
    fn active(&self) -> usize;
    /// 要它存好進度並結束，最多等 5 秒。
    fn shut_down(&self) -> Receiver<()>;
}
