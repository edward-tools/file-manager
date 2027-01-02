//! 內部介面：工作流程（列、檢查、衝突、上下傳、續傳、取消、重連、報告）只用這裡的東西，
//! SFTP（`sftp.rs`）與 FTP／FTPS（`ftp*.rs`）各自實作。
//!
//! - `Connect` → `Link`（一台主機、登入好的）→ `Session`（一條工作用的線，同時只做一件事）。
//! - 一個工作同時最多開 3 條 `Session`（1 瀏覽、2 傳輸）。SFTP 是同一條 SSH 上的多個通道；
//!   FTP 是多條控制連線，`Link` 自己保存登入需要的東西（用 `Zeroizing`）。
//! - 連線死了回 `Fail { lost: true }`：讀取與傳輸會重開再試一次，改名、刪除不重送。
//! - 傳輸途中取消或出錯的 `Session` 會直接丟掉不再用，實作不必替它收拾狀態。

use std::sync::Arc;

use async_trait::async_trait;
use fm_core::net::{FailKind, NameEncoding, RemoteEntry, RemoteKind, RemotePath};

use crate::login::Login;

/// 一次失敗。`message` 是給使用者看的白話中文，不可以含密碼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fail {
    pub kind: FailKind,
    pub message: String,
    /// 連線已經不能用了；這次的要求有沒有做到不確定。
    pub lost: bool,
}

pub type Result<T> = std::result::Result<T, Fail>;

impl Fail {
    pub fn new(kind: FailKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            lost: false,
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(FailKind::Other, message)
    }

    /// 連線中斷。
    pub fn lost(message: impl Into<String>) -> Self {
        Self {
            kind: FailKind::Unreachable,
            message: message.into(),
            lost: true,
        }
    }

    pub fn cancelled() -> Self {
        Self::new(FailKind::Cancelled, fm_core::t!(net::was_cancelled_short))
    }
}

/// 一個項目的現況。不跟著連結走。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub kind: RemoteKind,
    pub size: Option<u64>,
    /// UTC 秒數。只有大概的時間（`LIST` 來的）回 `None`：它不能拿來判斷續傳。
    pub modified: Option<i64>,
}

/// 讀一個遠端檔案。
#[async_trait]
pub trait Reader: Send {
    /// 回 0 表示讀完。
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize>;
    /// 讀完之後確認傳輸正常結束（FTP 要收最後的回覆）。
    async fn finish(self: Box<Self>) -> Result<()>;
}

/// 寫一個遠端檔案。
#[async_trait]
pub trait Writer: Send {
    async fn write(&mut self, data: &[u8]) -> Result<()>;
    /// 等伺服器確認全部寫好並關檔。
    async fn finish(self: Box<Self>) -> Result<()>;
}

/// 主機自己抄一個檔（SFTP 的 `copy-data`）。目的檔在開的時候就建好了。
#[async_trait]
pub trait ServerCopy: Send {
    /// 抄這一段。`false`＝主機說不支援。
    async fn step(&mut self, offset: u64, length: u64) -> Result<bool>;
    /// 兩個檔都關好。
    async fn finish(self: Box<Self>) -> Result<()>;
}

/// 收到一批列出的項目；回 `false` 就停止列出（`list` 回 `Ok`）。
pub type Sink<'a> = dyn FnMut(Vec<RemoteEntry>) -> bool + Send + 'a;

#[async_trait]
pub trait Session: Send {
    /// 刪除、取代、往下走之前用的 `stat`：一定要能分辨捷徑，分辨不了就回錯。
    async fn stat_sure(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        self.stat(path).await
    }

    /// 傳完之後核對大小用的便宜問法：伺服器直接答得出大小才回 `Some`（不分辨捷徑，
    /// 只能用在已經確認過不是捷徑的檔）。`None`＝照 `stat` 問。
    async fn confirm(&mut self, _path: &RemotePath) -> Result<Option<Stat>> {
        Ok(None)
    }

    /// 只改大小寫的改名：目的地算不算已經有東西。`None` 表示照平常的方式問。
    async fn taken_for_case_rename(
        &mut self,
        _from: &RemotePath,
        _to: &RemotePath,
    ) -> Result<Option<bool>> {
        Ok(None)
    }

    /// 取代前讓 `to`（暫存檔）的權限跟 `from`（原檔）一樣。做不到就算了，只有斷線回錯。
    async fn keep_mode(&mut self, _from: &RemotePath, _to: &RemotePath) -> Result<()> {
        Ok(())
    }

    /// 只問一個檔案的準確修改時間（清單只給大概時間的伺服器用）；沒辦法就 `None`。
    async fn modified(&mut self, path: &RemotePath) -> Result<Option<i64>> {
        Ok(self.stat(path).await?.and_then(|s| s.modified))
    }

    /// 伺服器給的起始資料夾。
    async fn home(&mut self) -> Result<RemotePath>;

    /// 列資料夾，一邊收一邊交給 `sink`。不含 `.`、`..`。
    /// 檔名解不出來或不安全的項目 `path` 是 `None`（用 `Codec::entry` 做就會這樣）。
    async fn list(&mut self, folder: &RemotePath, sink: &mut Sink<'_>) -> Result<()>;

    /// 查一筆，連結回連結本身；不存在是 `Ok(None)`。
    async fn stat(&mut self, path: &RemotePath) -> Result<Option<Stat>>;

    async fn make_folder(&mut self, path: &RemotePath) -> Result<()>;

    /// 改名或搬移。呼叫端會先查目的地不存在；伺服器支援時，目的地已存在應該要失敗。
    async fn rename(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()>;

    /// `replace` 能不能一步蓋掉已經存在的檔案。
    fn can_replace(&self) -> bool;

    /// 一步取代（`can_replace` 為真才呼叫）。
    async fn replace(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()>;

    /// 刪檔案或連結（只刪連結本身）。
    async fn remove_file(&mut self, path: &RemotePath) -> Result<()>;

    /// 刪空資料夾。
    async fn remove_folder(&mut self, path: &RemotePath) -> Result<()>;

    /// 從 `offset` 開始讀。
    async fn reader(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Reader>>;

    /// `offset` 是 0：建立新檔（呼叫端已經確認不存在）。大於 0：從那個位置接著寫。
    async fn writer(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Writer>>;

    /// 開啟已經存在的檔案、清空後寫入（不能改名的伺服器取代時用）。
    /// `writer(path, 0)` 本來就會蓋掉的（FTP 的 `STOR`）不用另外寫。
    async fn overwriter(&mut self, path: &RemotePath) -> Result<Box<dyn Writer>> {
        self.writer(path, 0).await
    }

    /// 盡量把修改時間設成這個；伺服器不支援就什麼都不做。
    async fn set_modified(&mut self, path: &RemotePath, seconds: i64) -> Result<()>;

    /// 同一條線上再分一個可以同時做事的把手（SFTP 同時傳幾個小檔用）。
    /// 做不到的（FTP）不用寫，回 `None`。
    fn fork(&self) -> Option<Box<dyn Session>> {
        None
    }

    /// 捷徑解開之後的實際位置；查不出來（FTP）是 `None`。
    async fn real_path(&mut self, _path: &RemotePath) -> Result<Option<RemotePath>> {
        Ok(None)
    }

    /// 主機自己把 `from` 抄到新檔 `to`；沒有這個功能是 `None`（什麼都沒建）。
    async fn server_copy(
        &mut self,
        _from: &RemotePath,
        _to: &RemotePath,
    ) -> Result<Option<Box<dyn ServerCopy>>> {
        Ok(None)
    }
}

#[async_trait]
pub trait Link: Send + Sync {
    /// 開一條工作用的線。
    async fn open(&self) -> Result<Box<dyn Session>>;
    /// 已經知道斷了。
    fn is_closed(&self) -> bool;
    async fn close(&self);
}

/// 依 `login.site.protocol` 連線並登入。
#[async_trait]
pub trait Connect: Send + Sync {
    async fn connect(&self, login: &mut Login) -> Result<Arc<dyn Link>>;
}

/// 伺服器上的檔名位元組與 `RemotePath` 文字之間的轉換。
#[derive(Clone, Copy, Debug)]
pub struct Codec(pub NameEncoding);

impl Codec {
    fn encoding(self) -> &'static encoding_rs::Encoding {
        match self.0 {
            NameEncoding::Utf8 => encoding_rs::UTF_8,
            NameEncoding::Big5 => encoding_rs::BIG5,
            NameEncoding::Gbk => encoding_rs::GBK,
        }
    }

    /// 解不出來（或轉回去不是原來的位元組）是 `None`。
    pub fn decode(self, bytes: &[u8]) -> Option<String> {
        let text = self
            .encoding()
            .decode_without_bom_handling_and_without_replacement(bytes)?;
        (self.encode(&text)? == bytes).then(|| text.into_owned())
    }

    /// 顯示用；解不出來的字用替代字元。
    pub fn lossy(self, bytes: &[u8]) -> String {
        self.encoding()
            .decode_without_bom_handling(bytes)
            .0
            .into_owned()
    }

    /// 編不出來的字回 `None`。
    pub fn encode(self, text: &str) -> Option<Vec<u8>> {
        let (bytes, _, unmappable) = self.encoding().encode(text);
        (!unmappable).then(|| bytes.into_owned())
    }

    /// 伺服器回的一筆。名稱是 `.`、`..` 的回 `None`，呼叫端略過。
    pub fn entry(
        self,
        folder: &RemotePath,
        name: &[u8],
        kind: RemoteKind,
        size: Option<u64>,
        modified: Option<i64>,
        approximate_time: bool,
    ) -> Option<RemoteEntry> {
        if name == b"." || name == b".." {
            return None;
        }
        let decoded = self.decode(name);
        let path = decoded.as_deref().and_then(|name| folder.join(name));
        Some(RemoteEntry {
            name: decoded.unwrap_or_else(|| self.lossy(name)),
            path,
            kind,
            size,
            modified,
            approximate_time,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_or_are_not_usable() {
        let big5 = Codec(NameEncoding::Big5);
        let bytes = big5.encode("中文.txt").unwrap();
        assert_eq!(big5.decode(&bytes).as_deref(), Some("中文.txt"));
        assert_eq!(Codec(NameEncoding::Utf8).decode(&bytes), None);
        assert_eq!(big5.encode("é😀"), None);
        let folder = RemotePath::root();
        let entry = |name: &[u8]| {
            Codec(NameEncoding::Utf8).entry(&folder, name, RemoteKind::File, None, None, false)
        };
        assert!(entry(b"..").is_none());
        for bad in [&b"a/b"[..], b"a\nb", &bytes] {
            assert_eq!(entry(bad).unwrap().path, None, "{bad:?}");
        }
        assert!(entry(b"ok").unwrap().path.is_some());
    }
}
