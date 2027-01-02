//! 遠端連線（SFTP、FTPS、FTP）：檔案總管與 `fm-net.exe` 之間的接口。
//! 兩邊用標準輸入輸出，一行一個 JSON，做法跟 `download` 相同。AI 連線在 `remote`，跟這裡無關。
//!
//! 規則：
//! - 密碼與金鑰通行碼**不**放進 `Site`、設定檔、紀錄或錯誤說明；存在 Windows 認證管理員，
//!   由 `fm-net.exe` 依 `Site::id` 自己拿。只有當場問使用者時才經過 `Answer`。
//! - 遠端路徑只用 `RemotePath`，不放進 `PathBuf`。
//! - 改名、刪除、搬移斷線後不自動重送；不確定就回 `ItemState::Uncertain`。

use std::time::SystemTime;

use crate::search::{FolderSize, KindFilter, SizeFilter};
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::Receiver;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// 第一次連線時判斷；認出來就改成下面某一種。
    Auto,
    Sftp,
    /// 先連 21，再用 AUTH TLS 加密。
    FtpsExplicit,
    /// 一連上就加密，通常是 990。
    FtpsImplicit,
    /// 沒有加密。
    Ftp,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            // 不填：自己找。
            Self::Auto => 0,
            Self::Sftp => 22,
            Self::FtpsExplicit | Self::Ftp => 21,
            Self::FtpsImplicit => 990,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Login {
    /// 也包含伺服器一題一題問（鍵盤互動、兩步驟驗證）。
    #[default]
    Password,
    /// 金鑰檔；有通行碼時才問。只有 SFTP。
    Key(PathBuf),
    /// Windows 的 ssh-agent。只有 SFTP。
    Agent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameEncoding {
    #[default]
    Utf8,
    Big5,
    Gbk,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsVersion {
    /// 1.3 優先；伺服器要求沿用而 1.3 做不到時自動改 1.2。
    #[default]
    Auto,
    /// 自動改過之後記在這裡，下次直接用。使用者可以改回 `Auto`。
    Only12,
}

/// 一筆存起來的連線。整筆寫進設定檔，所以不含任何密碼。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    /// 由畫面產生，不重複、不再變；認證管理員用它當名稱的一部分。
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    /// 0 只用在 `Protocol::Auto`，代表沒有填。
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub login: Login,
    /// 連上後開的資料夾；空的是伺服器給的起始位置。
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub encoding: NameEncoding,
    #[serde(default)]
    pub tls: TlsVersion,
    /// 使用者確認過的主機身分：SSH 主機金鑰或 TLS 憑證的 SHA-256，格式 `SHA256:…`。
    /// 憑證本來就受 Windows 信任時是 `None`。
    #[serde(default)]
    pub trusted: Option<String>,
    /// 使用者看過「沒有加密」的警告。
    #[serde(default)]
    pub plain_accepted: bool,
    /// 伺服器不准改名或刪除：上傳直接用正式名稱，不經過 `.fmpart`。
    #[serde(default)]
    pub direct: bool,
    /// 類型原本是「自動」，連線時認出來的。AI 新增「自動」的連線時，只跟這種或還沒認出來的比重複。
    #[serde(default)]
    pub detected: bool,
    /// AI 新增、使用者還沒確認過：AI 第一次用它之前要先問。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ai_added: bool,
    /// AI 傳過檔案到這條連線了（第一次會提醒使用者）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ai_uploaded: bool,
    /// AI 能不能用這筆連線、限在哪個資料夾。沒有限制時不寫進檔案。
    #[serde(default, skip_serializing_if = "SiteAi::is_default")]
    pub ai: SiteAi,
}

impl Site {
    /// 沒有加密的 FTP。類型是「自動」的要認出來才算。
    pub fn unencrypted(&self) -> bool {
        self.protocol == Protocol::Ftp
    }

    /// FTP（含 FTPS）的匿名登入。
    pub fn anonymous(&self) -> bool {
        matches!(
            self.protocol,
            Protocol::Ftp | Protocol::FtpsExplicit | Protocol::FtpsImplicit
        ) && (self.user.is_empty() || self.user.eq_ignore_ascii_case("anonymous"))
    }
}

/// 「在終端機開啟」交給 `ssh` 的參數；`folder` 是要停的資料夾，`home` 是這條連線的家目錄。
/// 密碼不在裡面（`Site` 本來就沒有）。主機名稱怪到可能被當成選項的是 `None`。
pub fn ssh_arguments(
    site: &Site,
    folder: Option<&RemotePath>,
    home: Option<&RemotePath>,
) -> Option<Vec<OsString>> {
    let host = site.host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty()
        || host.starts_with('-')
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    // `/C:/…` 是 Windows 主機：那邊沒有 `sh`，停在家目錄就好。`/` 在那種主機上是磁碟清單，
    // 要知道家目錄不是那種形式才送（家目錄記成 `/` 的也分不出來）。
    let windows = |path: &RemotePath| {
        let bytes = path.as_str().as_bytes();
        bytes.len() >= 3 && bytes[1].is_ascii_alphabetic() && bytes[2] == b':'
    };
    let command = folder
        .filter(|f| {
            let unix = home.is_some_and(|h| h.as_str() != "/" && !windows(h));
            !windows(f) && !home.is_some_and(windows) && (f.as_str() != "/" || unix)
        })
        .and_then(|f| remote_command(f.as_str(), site.encoding));
    let mut args: Vec<OsString> = Vec::new();
    if site.port != 0 {
        args.extend(["-p".into(), site.port.to_string().into()]);
    }
    if !site.user.is_empty() {
        args.extend(["-l".into(), site.user.as_str().into()]);
    }
    if let Login::Key(file) = &site.login {
        args.extend(["-i".into(), file.clone().into_os_string()]);
    }
    if command.is_some() {
        args.push("-t".into());
    }
    args.extend(["--".into(), host.into()]);
    args.extend(command.map(OsString::from));
    Some(args)
}

/// 金鑰檔是 PuTTY 的格式：Windows 的 `ssh` 讀不了。
pub fn is_putty_key(file: &std::path::Path) -> bool {
    use std::io::Read as _;
    const HEAD: &[u8] = b"PuTTY-User-Key-File";
    let mut head = [0; HEAD.len()];
    std::fs::File::open(file).is_ok_and(|mut f| f.read_exact(&mut head).is_ok() && head == HEAD)
}

/// 在遠端換到那個資料夾再開登入殼層；換不過去就留在家目錄。用 `sh` 跑，登入殼層是
/// `fish` 之類的主機也一樣。
///
/// 整句不含雙引號與 `%`（Windows Terminal 重組命令列時不會幫忙跳脫雙引號，
/// 也會展開 `%名稱%`）：路徑裡有的話讓遠端的 `printf` 生出來。
fn remote_command(path: &str, encoding: NameEncoding) -> Option<String> {
    let script = stay_in(path, encoding)?;
    Some(format!("sh -c '{}'", script.replace('\'', r"'\''")))
}

fn stay_in(path: &str, encoding: NameEncoding) -> Option<String> {
    let shell = "2>/dev/null; exec ${SHELL:-sh} -l";
    let charset = match encoding {
        NameEncoding::Utf8 => None,
        NameEncoding::Big5 => Some(encoding_rs::BIG5),
        NameEncoding::Gbk => Some(encoding_rs::GBK),
    };
    if let Some(charset) = charset.filter(|_| !path.is_ascii()) {
        // 伺服器上的名稱是那個編碼的位元組：整條路徑用八進位生出來。
        let (bytes, _, unmappable) = charset.encode(path);
        if unmappable {
            return None;
        }
        let octal: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
        return Some(format!(
            "d=$(printf '{octal}'); IFS=; set -f; cd $d {shell}"
        ));
    }
    let mut quoted = String::from("'");
    for c in path.chars() {
        match c {
            '\'' => quoted.push_str(r"'\''"),
            '"' => quoted.push_str("'$q'"),
            '%' => quoted.push_str("'$p'"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    let mut set = String::new();
    for (character, name, code) in [('"', "q", "042"), ('%', "p", "045")] {
        if path.contains(character) {
            set.push_str(&format!("{name}=$(printf '\\{code}'); "));
        }
    }
    Some(format!("{set}cd {quoted} {shell}"))
}

/// 一筆連線給 AI 的限制。沒有這個欄位（1.4.1 以前存的）就是可以用、不限資料夾。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteAi {
    pub allowed: bool,
    /// 「AI 只能用這個資料夾底下」；空的是不限。
    pub root: String,
}

impl Default for SiteAi {
    fn default() -> Self {
        Self {
            allowed: true,
            root: String::new(),
        }
    }
}

/// 寫的限制資料夾不是遠端路徑（手改過檔案）：當成什麼都不給。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadFolder;

impl SiteAi {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 限制的資料夾；`Ok(None)` 是不限。
    pub fn folder(&self) -> Result<Option<RemotePath>, BadFolder> {
        let text = self.root.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let found = RemotePath::parse(text).ok_or(BadFolder)?;
        Ok((found != RemotePath::root()).then_some(found))
    }

    /// 這個遠端位置 AI 能不能碰（只看文字；連結另外查）。分大小寫。
    pub fn covers(&self, path: &RemotePath) -> bool {
        self.allowed
            && match self.folder() {
                Ok(None) => true,
                Ok(Some(root)) => path.is_under(&root),
                Err(BadFolder) => false,
            }
    }
}

/// 伺服器上的絕對路徑：`/` 開頭、`/` 分隔、分大小寫。已經解成文字；解不出來的檔名不會做成這個。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RemotePath(String);

impl RemotePath {
    pub fn root() -> Self {
        Self("/".into())
    }

    /// 多餘的 `/` 與 `.` 會整理掉；含 `..`、控制字元或不是絕對路徑的不收。
    pub fn parse(text: &str) -> Option<Self> {
        if !text.starts_with('/') || text.chars().any(char::is_control) {
            return None;
        }
        let parts: Vec<&str> = text
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        if parts.contains(&"..") {
            return None;
        }
        Some(Self(format!("/{}", parts.join("/"))))
    }

    /// 伺服器給的名稱不可信：`/`、`..`、控制字元這類一律不收。
    pub fn join(&self, name: &str) -> Option<Self> {
        valid_name(name).then(|| Self(format!("{}/{name}", self.0.trim_end_matches('/'))))
    }

    pub fn parent(&self) -> Option<Self> {
        let (parent, name) = self.0.rsplit_once('/')?;
        (!name.is_empty()).then(|| Self(if parent.is_empty() { "/" } else { parent }.into()))
    }

    /// 根目錄沒有名稱。
    pub fn name(&self) -> Option<&str> {
        self.0.rsplit('/').next().filter(|name| !name.is_empty())
    }

    /// 自己或底下。
    pub fn is_under(&self, base: &Self) -> bool {
        self == base
            || self
                .0
                .strip_prefix(base.0.trim_end_matches('/'))
                .is_some_and(|rest| rest.starts_with('/'))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RemotePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RemotePath {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or(crate::t!(core_net::bad_remote_path))
    }
}

impl From<RemotePath> for String {
    fn from(path: RemotePath) -> Self {
        path.0
    }
}

/// Windows 一個名稱最長幾個 UTF-16。
const LONGEST_NAME: usize = 255;

/// 把遠端的名稱改成 Windows 放得下的：不能用的字換成 `_`、結尾的空格與句點去掉、
/// 保留名稱前面加 `_`、太長就截短（留副檔名）。結果一定只是一層名稱。
pub fn windows_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out.truncate(out.trim_end_matches([' ', '.']).len());
    if out.trim().is_empty() {
        out = "_".into();
    }
    if out.encode_utf16().count() > LONGEST_NAME {
        let at = out
            .rfind('.')
            .filter(|&at| out[at..].encode_utf16().count() < 32)
            .unwrap_or(out.len());
        let (stem, extension) = out.split_at(at);
        let mut left = LONGEST_NAME - extension.encode_utf16().count();
        let kept: String = stem
            .chars()
            .take_while(|c| {
                let fits = c.len_utf16() <= left;
                left = left.saturating_sub(c.len_utf16());
                fits
            })
            .collect();
        out = format!("{kept}{extension}");
        out.truncate(out.trim_end_matches([' ', '.']).len());
    }
    // 剩下的問題只可能是保留名稱。
    if crate::rename_many::name_problem(out.as_ref()).is_some() {
        out.insert(0, '_');
    }
    out
}

/// 可以當遠端檔名。`\` 在 Linux 合法，但下載到 Windows 會變成路徑，由下載那邊另外擋。
pub fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains('/') && !name.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteKind {
    Folder,
    File,
    /// 不跟進去；刪除只刪連結本身。
    Link,
    /// 裝置、管線等，只顯示。
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteEntry {
    /// 顯示用；解不出來的字用替代字元。
    pub name: String,
    /// 不能操作的（檔名解不出來或不安全）是 `None`。
    pub path: Option<RemotePath>,
    pub kind: RemoteKind,
    pub size: Option<u64>,
    /// UTC，1970 起的秒數。
    pub modified: Option<i64>,
    /// 時間只有大概（`LIST` 來的），只能顯示，不能拿來比對。
    pub approximate_time: bool,
}

/// 動手時確認還是畫面上那一個。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteTarget {
    pub path: RemotePath,
    pub kind: RemoteKind,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Work {
    CreateFolder {
        parent: RemotePath,
        name: String,
    },
    Rename {
        item: RemoteTarget,
        name: String,
    },
    /// 同一台主機內搬移（用改名）；不會退回成複製再刪除。
    Move {
        items: Vec<RemoteTarget>,
        into: RemotePath,
    },
    /// 同一台主機內複製（主機自己抄，不行就經過這台電腦）。來源只讀。
    Copy {
        items: Vec<RemoteTarget>,
        into: RemotePath,
    },
    /// 永久刪除，不能復原。資料夾連內容一起。
    Delete {
        items: Vec<RemoteTarget>,
    },
    Upload {
        items: Vec<PathBuf>,
        into: RemotePath,
    },
    Download {
        items: Vec<RemoteTarget>,
        into: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    #[default]
    Skip,
    KeepBoth,
    /// 遠端的舊檔會消失，不能復原；本機的舊檔先進資源回收筒。資料夾不能取代。
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clash {
    pub incoming: Facts,
    pub existing: Facts,
    pub cannot_replace: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    /// 本機或遠端路徑的文字，只供顯示。
    pub path: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub path: String,
    pub message: String,
    #[serde(default)]
    pub kind: FailKind,
}

/// 要刪除的資料夾（或要上傳的本機項目）裡面的東西。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inside {
    pub path: String,
    pub files: u64,
    pub folders: u64,
    /// 裡面每一項的路徑、種類、大小、修改時間算成的摘要；確認前後不一樣就是內容變了。
    /// 上傳的每一個本機項目也有一筆（含自己）。
    pub digest: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// 畫面換了語言。
    Language { lang: crate::i18n::Lang },
    /// 新增或改過的連線。用到之前一定先送；同一個 `id` 再送一次就換成新的內容，舊連線關掉。
    Site { site: Box<Site> },
    /// 沒連線就先連。結果是一串 `Entries`，最後 `Listed` 或 `Failed`。
    List {
        id: u64,
        site: String,
        /// `None` 是連線設定的起始位置。
        path: Option<RemotePath>,
    },
    /// 只檢查，不改動任何東西。回 `Prepared` 或 `Failed`。
    Prepare {
        id: u64,
        site: String,
        work: Work,
        /// AI 要求的：下載不能寫進某些本機位置。
        #[serde(default)]
        by_ai: bool,
        /// 使用者允許這一次寫進「啟動」資料夾的地方。
        #[serde(default)]
        grant: Vec<crate::ai_job::StartupPlace>,
        /// 上傳、下載確切要叫什麼（AI 的計畫）：（來源，名稱）。有寫的話照著做，
        /// 目的地有同名的一律列成衝突，資料夾也不併進去；空的照平常的做法。
        #[serde(default)]
        exact: Vec<(String, String)>,
    },
    /// 預覽：從頭讀一個檔案，最多 `limit` 位元組。只用已經連著的連線（不會跳出詢問），
    /// 走自己的一條線，不進傳輸清單。回一串 `PreviewData`，最後 `Previewed` 或 `Failed`。
    Preview {
        id: u64,
        site: String,
        path: RemotePath,
        limit: u64,
    },
    /// 在遠端資料夾和子資料夾裡找名稱：回 `Hits`、`Searching`，最後 `Searched`
    /// 或 `Failed`。`Cancel` 停止。
    Search {
        id: u64,
        site: String,
        folder: RemotePath,
        text: String,
        kind: KindFilter,
        size: SizeFilter,
        /// 修改時間在 `[after, before)`。
        after: Option<SystemTime>,
        before: Option<SystemTime>,
        show_hidden: bool,
    },
    /// 加總遠端資料夾裡的檔案大小：回一串 `Sized`，最後一個 `done`；或 `Failed`。
    /// `Cancel` 停止。
    Size {
        id: u64,
        site: String,
        folder: RemotePath,
    },
    /// `id` 是 `Prepare` 的那個，只能用一次；`decisions` 與 `clashes` 一一對應，少的當作略過。
    Start { id: u64, decisions: Vec<Decision> },
    /// 停止列出、檢查或動作。
    Cancel { id: u64 },
    /// 上傳、下載暫停或繼續；大檔傳到一半也停得住。
    Pause { id: u64, paused: bool },
    /// 回答 `Ask`。
    Answer { ask: u64, answer: Answer },
    /// 關掉連線；進行中的動作會停下來。
    Disconnect { site: String },
    /// 把認證管理員裡這個連線的密碼刪掉。
    Forget { site: String },
}

/// `Debug` 不會印出內容。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// 與 `Question::Secrets` 的 `prompts` 一一對應。登入成功而且 `remember` 才存。
    Secrets { values: Vec<Secret>, remember: bool },
    /// 接受這個主機身分，或答應用沒有加密的 FTP。
    Trust,
    /// 取消，這次連線失敗。
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    pub text: String,
    /// 可以顯示打的字（例如帳號）；密碼與驗證碼是 `false`。
    pub echo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Question {
    Secrets {
        prompts: Vec<Prompt>,
        /// 上一次為什麼不行，例如「密碼不對」。
        reason: Option<String>,
        /// 可以記住（密碼、金鑰通行碼）；驗證碼不行。
        can_remember: bool,
    },
    /// 判斷的結果是只有沒加密的 FTP；回 `Trust` 才用。
    PlainOnly { port: u16 },
    /// 第一次連這台 SSH 主機。
    HostKey {
        algorithm: String,
        fingerprint: String,
        /// 使用者的 `known_hosts` 裡有同一把。
        known: bool,
    },
    /// 憑證不受 Windows 信任（例如 NAS 自簽）。
    Certificate {
        fingerprint: String,
        subject: String,
        issuer: String,
        /// UTC 秒數。
        not_before: i64,
        not_after: i64,
        /// 為什麼不受信任。
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailKind {
    NotFound,
    Denied,
    Unreachable,
    /// 帳號、密碼或金鑰不對。
    Login,
    /// 主機身分跟記下的不同。**不可以**在這裡提供「仍然繼續」。
    IdentityChanged,
    /// 加密談不成；不會退回明文。
    Encryption,
    /// 憑證被撤銷，或資料連線的憑證被擋下來。
    Certificate,
    /// 金鑰檔讀不到或不是文字檔；訊息裡有本機路徑。
    KeyFile,
    Cancelled,
    Unsupported,
    #[default]
    Other,
}

/// 給 AI 與活動紀錄的文字，由錯誤的種類決定。`message` 帶金鑰檔路徑、指紋等細節，
/// 只給視窗看；沒有分類到、但看起來帶本機路徑或指紋的，換成一句通用的說法。
pub fn ai_text(kind: FailKind, message: &str) -> String {
    let fixed = match kind {
        FailKind::IdentityChanged => crate::t!(core_net::ai_identity),
        FailKind::Certificate => crate::t!(core_net::ai_certificate),
        FailKind::KeyFile => crate::t!(core_net::ai_key_file),
        FailKind::Encryption => crate::t!(core_net::ai_encryption),
        _ if private(message) => crate::t!(core_net::ai_private),
        _ => message,
    };
    fixed.to_owned()
}

/// 有指紋、磁碟機路徑或網路路徑。
fn private(message: &str) -> bool {
    let drive = message
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_alphabetic() && w[1] == b':' && w[2] == b'\\');
    drive || message.contains("\\\\") || message.contains("SHA256:")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// 要使用者決定；沒回答前那條連線停在這裡，還沒送出密碼。
    Ask {
        ask: u64,
        site: String,
        question: Question,
    },
    /// 認出了類型、使用者接受了身分或自動改了 TLS 版本，畫面要存進設定。
    /// 類型或埠變了的話，舊的 `trusted` 一併清掉。
    SiteChanged {
        site: String,
        /// 引擎這次連的主機。存著的那一筆已經改到別台的話，整個事件不算數。
        host: String,
        protocol: Protocol,
        port: u16,
        trusted: Option<String>,
        tls: TlsVersion,
        plain_accepted: bool,
    },
    /// 這台伺服器不能改名，改用正式名稱直接上傳了；畫面要把那筆連線的 `direct` 存起來。
    NoRename {
        site: String,
        /// 意義同 `SiteChanged::host`。
        host: String,
    },
    /// `path` 是實際列出的位置（起始位置要靠它知道）。
    Entries {
        id: u64,
        path: RemotePath,
        entries: Vec<RemoteEntry>,
    },
    Listed {
        id: u64,
        path: RemotePath,
    },
    /// 預覽讀到的一段（base64），照順序接起來。
    PreviewData {
        id: u64,
        data: String,
    },
    /// 預覽讀完；`more` 表示檔案比要的上限還長。
    Previewed {
        id: u64,
        more: bool,
    },
    Prepared {
        id: u64,
        ready: usize,
        bytes: u64,
        clashes: Vec<Clash>,
        refused: Vec<Refused>,
        warnings: Vec<String>,
        /// 要刪的每個資料夾裡面有什麼（只有刪除有）。
        #[serde(default)]
        inside: Vec<Inside>,
    },
    /// 這個詢問沒有人在等了（要求它的工作取消了）：視窗收掉。
    AskGone {
        ask: u64,
    },
    Progress {
        id: u64,
        progress: WorkProgress,
    },
    /// 這個 `id` 的最後一個事件。
    /// 一批搜尋到的項目。
    Hits {
        id: u64,
        entries: Vec<RemoteEntry>,
    },
    /// 搜尋已經看過幾個資料夾。
    Searching {
        id: u64,
        folders: u64,
    },
    Searched {
        id: u64,
        folders: u64,
        /// 進不去而略過的資料夾數。
        skipped: u64,
        /// 還有更多，只列前面這些。
        truncated: bool,
    },
    /// 目前累計；`unreadable` 是進不去的資料夾與查不到大小的檔案數。
    Sized {
        id: u64,
        size: FolderSize,
        done: bool,
    },
    Finished {
        id: u64,
        items: Vec<ItemReport>,
        cancelled: bool,
        /// 有做到一半的檔案，用同樣的 `Work` 再做一次就會接著傳。
        resumable: bool,
        /// 刪資料夾做到一半停下來時，還沒刪掉的路徑。
        #[serde(default)]
        left: Vec<String>,
        /// 有直接用正式名稱上傳的：沒有半檔可接，「繼續」是重新傳。
        from_start: bool,
    },
    /// `List` 或 `Prepare` 失敗；也是最後一個事件。
    Failed {
        id: u64,
        kind: FailKind,
        message: String,
    },
    Disconnected {
        site: String,
        /// 為什麼斷的；給 AI 的文字只看這個。
        #[serde(default)]
        kind: FailKind,
        message: Option<String>,
    },
    /// 引擎本身的問題。
    Trouble {
        message: String,
    },
    /// 跟 `download::Event::Idle` 相同。
    Idle {
        commands: u64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkProgress {
    pub items_done: usize,
    pub items_total: usize,
    pub bytes_done: u64,
    /// 還不知道時是 0。
    pub bytes_total: u64,
    pub bytes_per_second: u64,
    pub current: String,
    /// 正在重新連線等，要讓使用者知道的事。
    pub note: Option<String>,
    /// 這個工作有直接用正式名稱上傳的：停下來沒有半檔可接。
    #[serde(default)]
    pub direct: bool,
    /// 正在直接蓋掉原檔。
    #[serde(default)]
    pub overwriting: bool,
    /// 同機複製走的是「讀回來再寫回去」。
    #[serde(default)]
    pub relayed: bool,
    /// 同機複製略過的捷徑與類型不明的項目。
    #[serde(default)]
    pub skipped_links: usize,
}

/// 直接上傳留下東西時訊息裡固定的字，畫面靠它決定標題與要不要自動關窗。
pub fn left_partial() -> &'static str {
    crate::t!(core_net::left_partial)
}
pub fn uploaded_but() -> &'static str {
    crate::t!(shared::uploaded_but)
}
pub fn check_server() -> &'static str {
    crate::t!(core_net::check_server)
}
/// 直接取代沒做完：原本的檔不在了（或只剩不完整的）。後面接完整路徑。
pub fn original_gone() -> &'static str {
    crate::t!(core_net::original_gone)
}
/// 開頭是這句：搬好了，只是伺服器上多留了舊檔的備份。
pub fn moved_but() -> &'static str {
    crate::t!(shared::moved_but)
}

/// 開頭是不是 [`uploaded_but`]（任一語言：訊息可能是切換語言前組好的）。
pub fn starts_uploaded_but(message: &str) -> bool {
    let said = crate::either!(shared::uploaded_but);
    said.iter().any(|said| message.starts_with(said))
}

/// 開頭是不是 [`moved_but`]（任一語言）。
pub fn starts_moved_but(message: &str) -> bool {
    let said = crate::either!(shared::moved_but);
    said.iter().any(|said| message.starts_with(said))
}

/// 這句注意事項是不是已經說了「取代會直接蓋掉原檔」（任一語言）。
pub fn warns_direct(warning: &str) -> bool {
    crate::either!(shared::direct_overwrite)
        .into_iter()
        .chain(crate::either!(shared::direct_overwrite_some))
        .any(|said| warning.contains(said))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemReport {
    pub source: String,
    /// 給 AI 的說法。伺服器上多留或少了東西時才有：固定的字加遠端路徑，
    /// 不帶原因的原文（原文可能有伺服器回話或本機路徑，只給視窗看）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    pub state: ItemState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ItemState {
    Done {
        /// 現在的位置；刪掉的沒有。
        now: Option<String>,
    },
    Skipped,
    Failed {
        message: String,
        #[serde(default)]
        kind: FailKind,
    },
    Uncertain {
        message: String,
    },
}

/// 沒有 `fm-net.exe` 就沒有這個服務，畫面不顯示「遠端連線」。
pub trait Servers: Send + Sync + 'static {
    /// 需要時才啟動 `fm-net.exe`。
    fn send(&self, command: Command);
    /// 畫面換了語言：開著的引擎跟著換；沒開著的啟動時本來就是新語言。
    fn language_changed(&self) {}
    /// 只能取一次。
    fn events(&self) -> Receiver<Event>;
    /// 正在進行的傳輸與改動數量，關視窗前要問。
    fn active(&self) -> usize;
    /// 停下來並結束，最多等 5 秒。半檔保留，之後可以接著傳。
    fn shut_down(&self) -> Receiver<()>;
    /// 「編輯」用的暫存副本放哪裡；`None` 就不提供「編輯」。
    fn edits(&self) -> Option<std::sync::Arc<dyn crate::edit::Edits>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> RemotePath {
        RemotePath::parse(text).unwrap()
    }

    fn ssh_site(host: &str, user: &str) -> Site {
        let mut site: Site = serde_json::from_str(
            r#"{"id":"a","name":"a","protocol":"sftp","host":"h","port":2222,"user":""}"#,
        )
        .unwrap();
        (site.host, site.user) = (host.into(), user.into());
        site
    }

    fn words(site: &Site, folder: Option<&str>) -> Vec<String> {
        ssh_arguments(site, folder.map(path).as_ref(), None)
            .unwrap()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn ssh_gets_the_account_and_host_as_values_never_as_options() {
        let mut site = ssh_site("[::1]", "-oProxyCommand=x");
        let got = words(&site, None);
        assert_eq!(got, ["-p", "2222", "-l", "-oProxyCommand=x", "--", "::1"]);
        site.login = Login::Key(r"C:\keys\my key".into());
        site.port = 0;
        site.user = String::new();
        let got = words(&site, None);
        assert_eq!(got, ["-i", r"C:\keys\my key", "--", "::1"]);
        for bad in ["", "-V", "a b", "a\nb"] {
            assert_eq!(
                ssh_arguments(&ssh_site(bad, "u"), None, None),
                None,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn ssh_stays_in_the_folder_and_quotes_it() {
        let site = ssh_site("h", "u");
        let got = words(&site, Some("/a b/中文 it's;$x"));
        assert_eq!(got[..7], ["-p", "2222", "-l", "u", "-t", "--", "h"]);
        assert_eq!(
            got[7],
            r"sh -c 'cd '\''/a b/中文 it'\''\'\'''\''s;$x'\'' 2>/dev/null; exec ${SHELL:-sh} -l'"
        );
        let got = words(&site, Some(r#"/say "hi" 100%"#));
        assert!(!got[7].contains(['"', '%']), "{}", got[7]);
        // Windows 主機與「/」：不帶指令。
        for none in ["/", "/C:", "/d:/Users"] {
            assert_eq!(
                words(&site, Some(none)),
                ["-p", "2222", "-l", "u", "--", "h"]
            );
        }
        let home = path("/C:/Users/u");
        for folder in ["/x", "/"] {
            let got = ssh_arguments(&site, Some(&path(folder)), Some(&home)).unwrap();
            assert_eq!(got.len(), 6, "{got:?}");
        }
        // Unix 主機的 `/` 照常進去。
        let got = ssh_arguments(&site, Some(&path("/")), Some(&path("/home/u"))).unwrap();
        assert_eq!(
            got.last().unwrap().to_str().unwrap(),
            r"sh -c 'cd '\''/'\'' 2>/dev/null; exec ${SHELL:-sh} -l'"
        );
    }

    #[test]
    fn ssh_sends_the_folder_in_the_encoding_of_the_connection() {
        let mut site = ssh_site("h", "u");
        site.encoding = NameEncoding::Big5;
        let got = words(&site, Some("/中"));
        assert_eq!(
            got[7],
            r"sh -c 'd=$(printf '\''\057\244\244'\''); IFS=; set -f; cd $d 2>/dev/null; exec ${SHELL:-sh} -l'"
        );
    }

    #[test]
    fn the_anonymous_account_is_recognised_in_any_case() {
        let mut site: Site = serde_json::from_str(
            r#"{"id":"a","name":"a","protocol":"ftp","host":"h","port":21,"user":""}"#,
        )
        .unwrap();
        site.protocol = Protocol::Ftp;
        for user in ["", "anonymous", "Anonymous", "ANONYMOUS"] {
            site.user = user.into();
            assert!(site.anonymous(), "{user}");
        }
        site.user = "amy".into();
        assert!(!site.anonymous());
    }

    #[test]
    fn the_kind_decides_what_the_ai_is_told() {
        let detail = r"讀不到金鑰檔「C:\Users\amy\.ssh\id」，現在是 SHA256:abc。";
        for kind in [
            FailKind::IdentityChanged,
            FailKind::Certificate,
            FailKind::KeyFile,
            FailKind::Encryption,
            FailKind::Login,
            FailKind::Other,
        ] {
            let said = ai_text(kind, detail);
            assert!(
                !said.contains("SHA256:") && !said.contains("amy"),
                "{kind:?} {said}"
            );
        }
        // 伺服器的回話裡有指紋字樣不算換鑰。
        assert!(!ai_text(FailKind::Other, "伺服器回了錯誤（SHA256: x）。").contains("身分"));
        assert!(!ai_text(FailKind::Other, r"讀不到 \\nas\share\x").contains("nas"));
        for said in [
            "沒有權限。",
            "伺服器拒絕（550 /home/a: Permission denied）。",
        ] {
            assert_eq!(ai_text(FailKind::Denied, said), said);
        }
    }

    #[test]
    fn paths_are_cleaned_and_unsafe_ones_refused() {
        assert_eq!(path("/a//b/./c/").as_str(), "/a/b/c");
        assert_eq!(path("//"), RemotePath::root());
        for bad in ["", "a/b", "/a/../b", "/a\nb", "/a\0"] {
            assert_eq!(RemotePath::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn names_from_the_server_cannot_escape() {
        let base = path("/home");
        assert_eq!(base.join("a b").unwrap().as_str(), "/home/a b");
        assert_eq!(RemotePath::root().join("x").unwrap().as_str(), "/x");
        for bad in ["", ".", "..", "a/b", "/etc", "a\r\nDELE b"] {
            assert_eq!(base.join(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parents_names_and_containment() {
        assert_eq!(path("/a/b").parent(), Some(path("/a")));
        assert_eq!(path("/a").parent(), Some(RemotePath::root()));
        assert_eq!(RemotePath::root().parent(), None);
        assert_eq!(path("/a/b").name(), Some("b"));
        assert_eq!(RemotePath::root().name(), None);
        assert!(path("/a/b").is_under(&path("/a")));
        assert!(path("/a").is_under(&RemotePath::root()));
        assert!(!path("/ab").is_under(&path("/a")));
    }

    #[test]
    fn a_path_on_the_wire_is_checked_again() {
        assert!(serde_json::from_str::<RemotePath>(r#""/a/../b""#).is_err());
        assert_eq!(serde_json::to_string(&path("/a")).unwrap(), r#""/a""#);
    }

    #[test]
    fn secrets_never_show_up_in_debug_output() {
        let command = Command::Answer {
            ask: 1,
            answer: Answer::Secrets {
                values: vec![Secret("hunter2".into())],
                remember: true,
            },
        };
        assert!(!format!("{command:?}").contains("hunter2"));
        let line = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&line).unwrap(), command);
    }
}
