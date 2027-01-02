//! 右鍵選單裡交給 Windows 做的事（開終端機、內容、捷徑、傳送到、雜湊、誰占用……）。
//!
//! 規則跟 `api` 一樣：方法立刻返回，結果從 `Receiver` 送回來。
//! 路徑一律整個當參數傳，不組成命令字串。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::api::{FmError, Receiver, Reply};

/// 使用者在 UAC 或系統視窗按了取消：不是錯誤，不用說什麼。
pub const CANCELLED: u32 = 1223;

/// 「傳送到」資料夾裡的一個項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendTarget {
    pub name: String,
    /// 「傳送到」資料夾裡那個檔案（或資料夾）本身。
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub enum HashEvent {
    Progress {
        done: u64,
        total: u64,
    },
    /// 小寫十六進位。
    Done(String),
    Failed(FmError),
}

/// 占用檔案的一個程式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
    /// 建立時間（FILETIME）。編號被別的程式重用時分得出來。
    pub created: u64,
}

pub trait Shell: Send + Sync + 'static {
    /// 在這個資料夾開終端機。
    fn open_terminal(&self, folder: &Path) -> Reply<()>;
    /// 在終端機裡跑 Windows 內建的 `ssh`；參數來自 `net::ssh_arguments`。
    fn open_ssh(&self, args: Vec<OsString>) -> Reply<()>;
    /// 另開一個檔案總管視窗。`beside` 是目前視窗的左上角，新視窗錯開一點。
    fn open_window(&self, folder: &Path, beside: Option<(f32, f32)>) -> Reply<()>;
    /// Windows 的「選擇應用程式」。
    fn open_with(&self, file: &Path) -> Reply<()>;
    /// 使用者的自訂指令：參數一個一個交給程式，一般權限。
    fn run_custom(&self, program: &Path, args: &[OsString], folder: Option<&Path>) -> Reply<()>;
    /// Windows 自己跳 UAC 確認。
    fn run_as_admin(&self, file: &Path) -> Reply<()>;
    /// Windows 的「內容」視窗。多個項目要在同一個資料夾。
    fn properties(&self, items: Vec<PathBuf>) -> Reply<()>;
    /// 在各項目旁邊建立捷徑，回傳建立的檔案。不覆蓋既有的檔案。
    fn create_shortcuts(&self, items: Vec<PathBuf>) -> Reply<Vec<PathBuf>>;
    fn send_to_targets(&self) -> Reply<Vec<SendTarget>>;
    /// 交給「傳送到」的目標；只複製或建立連結，不搬移。
    fn send_to(&self, target: &SendTarget, items: Vec<PathBuf>) -> Reply<()>;
    fn set_wallpaper(&self, image: &Path) -> Reply<()>;
    /// SHA-256。丟掉 `Receiver` 就停止。
    fn hash(&self, file: &Path) -> Receiver<HashEvent>;
    /// 空清單代表「沒有程式占用」；查不到是錯誤。只查，不結束任何程式。
    fn holders(&self, file: &Path) -> Reply<Vec<Holder>>;
    /// 正在執行或裝著的工作管理員 TM（1.3.0 以上）；沒有就是 `None`。
    /// 不支援的實作不回話。
    fn task_manager(&self) -> Reply<Option<PathBuf>> {
        async_channel::bounded(1).1
    }
    /// 打開 `tm` 找到的那個 TM，選好這個程式。
    fn show_in_task_manager(&self, _tm: &Path, _pid: u32, _created: u64) -> Reply<()> {
        async_channel::bounded(1).1
    }
}

/// 貼上的比對值裡挑出 SHA-256：可以帶大小寫、空白、`sha256:`、檔名。
/// 找不到 64 位十六進位就是 `None`。
pub fn sha256_in(text: &str) -> Option<String> {
    let hex = |word: &str| {
        (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| word.to_ascii_lowercase())
    };
    let words = text.split(|c: char| !c.is_ascii_alphanumeric());
    words.filter_map(hex).next().or_else(|| {
        // 中間有空白分段的寫法。
        let joined: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        hex(&joined)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_digest_in_pasted_text() {
        let digest = "ab".repeat(32);
        let upper = digest.to_uppercase();
        for text in [
            digest.clone(),
            format!("  {upper}\r\n"),
            format!("sha256:{digest}"),
            format!("{digest}  檔案.iso"),
            format!("SHA256          {upper}       C:\\a.iso"),
            format!("{} {}", &digest[..32], &digest[32..]),
        ] {
            assert_eq!(sha256_in(&text).as_deref(), Some(digest.as_str()), "{text}");
        }
        assert_eq!(sha256_in(""), None);
        assert_eq!(sha256_in(&digest[1..]), None);
        assert_eq!(sha256_in(&format!("{digest}0")), None);
    }
}
