//! 「顯示其他選項」：其他程式裝在右鍵選單裡的項目。
//!
//! 這裡是畫面、Windows 層、工作行程三邊共用的資料。別人的外掛只在工作行程裡執行。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use async_channel::Receiver;

/// 要問哪個選取的項目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuQuery {
    /// 目前的資料夾；「本機」上的磁碟機沒有。
    pub folder: Option<PathBuf>,
    /// 選取的項目（同一個資料夾）；空的代表按在資料夾空白處。
    pub items: Vec<PathBuf>,
    /// Shift＋右鍵：連延伸項目一起列。
    pub extended: bool,
}

/// 預乘透明度的 BGRA。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellItem {
    /// 按下時交回去的編號。
    pub id: u32,
    pub text: String,
    pub icon: Option<MenuImage>,
    /// 外掛自己畫整列、又沒有給字的：它畫出來的樣子。
    pub drawn: Option<MenuImage>,
    /// Windows 的系統動詞（沒有就是空的）。
    #[serde(default)]
    pub verb: String,
    pub enabled: bool,
    pub checked: bool,
    /// 勾選記號是單選的圓點。
    pub radio: bool,
    pub separator: bool,
    /// 有子選單。
    pub children: Option<Vec<ShellItem>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellEntries {
    /// 這一份選單；按下去要帶著它。
    pub token: u64,
    pub items: Vec<ShellItem>,
    /// 沒辦法顯示的項目數（沒有字也畫不出來的）。
    pub unreadable: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuFailure {
    /// 時限內沒有回應。
    Timeout,
    /// 工作行程不見了（多半是某個外掛當掉）。
    Crashed,
    /// 選單是舊的，或檔案已經不是原本那一個。
    Changed,
    Failed(String),
}

pub type MenuReply<T> = Receiver<Result<T, MenuFailure>>;

pub trait ShellMenu: Send + Sync + 'static {
    /// 立刻返回。同樣的選取且檔案沒變，沿用上次那一份。
    fn query(&self, query: MenuQuery) -> MenuReply<ShellEntries>;
    /// 執行 `query` 給的某一項。
    fn invoke(&self, token: u64, id: u32) -> MenuReply<()>;
    /// 放掉留著的選單（外掛可能開著檔案）。
    fn release(&self);
}
