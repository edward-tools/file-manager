//! 下載：檔案總管與 `fm-dl.exe` 之間的接口。兩邊用標準輸入輸出，一行一個 JSON。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::Receiver;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connections {
    /// 從 8 條開始，有變快才加，最多 16。
    #[default]
    Auto,
    /// 1～32。
    Fixed(u8),
}

pub const MAX_CONNECTIONS: u8 = 32;

/// 同一個設定資料夾已經有別的引擎。
pub fn busy_elsewhere() -> &'static str {
    crate::t!(core_net::busy_elsewhere)
}

/// 下載紀錄（`downloads.json`）裡的說明存代號與參數，顯示時才照目前語言組字。
/// 一段是 `\u{1}`、JSON、`\u{2}`；可以好幾段接在一起，也可以夾在別的字裡。
/// 沒有代號的字（舊紀錄的整句）照原樣。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Note {
    Replaced,
    NeedFullFolder,
    FolderMissing,
    NotAFolder,
    LocalDiskOnly,
    BadSha,
    TempSizeWrong,
    SizeUnknown,
    NoMarkStreams,
    ShaMismatch,
    NoTempRecord,
    MarkFailed,
    NoFreeName,
    AiPlaceChanged,
    AiNameTaken,
    OneAtATime,
    DiskFull,
    ThreadDied,
    TempGone,
    TooManyTemps,
    NoDiskInfo,
    PartKept,
    BadRange,
    ResumeRefused,
    Compressed,
    RetryLater { seconds: u64 },
    TempClosed,
    Retried { times: u32, message: String },
    KeptSlowing,
    NoRoomForPage,
    ServerBusy { status: u16 },
    ServerError { status: u16 },
    ServerRefused { status: u16 },
    BadGzip,
    WholeForPart,
    ShortData,
    PageTooBig,
    RedirectNoTarget,
    RedirectInsecure,
    TooManyRedirects,
    NeedScheme,
    HttpOnly,
    UrlHasLogin,
    BadHost,
    Certificate,
    TimedOut,
    HostNotFound,
    CantConnect,
    Dropped,
    ClientCert,
    NoProxySettings { code: u32 },
    Network { code: u32 },
    BadHeader,
    BadHeaders,
    BadResponse,
    ProxyWantsPassword,
    ProxyOldWindows,
    SiteWantsProxy,
    ProxyRefused,
    ReadTemp(String),
    WriteDisk(String),
    ReadBack(String),
    WriteProgress(String),
    Rename(String),
    FileInfo(String),
    FreeSpace(String),
    CreateTemp(String),
    ClearTemp(String),
    OpenTemp(String),
    Fat32 { size: Option<u64> },
    DiskShort { need: u64, free: u64 },
    NotSameFile,
    CantTell,
    NeedLogin,
    SortFolder(String),
    MissedSchedule,
}

const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

impl Note {
    /// 存進紀錄的寫法。
    pub fn code(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{OPEN}{json}{CLOSE}")
    }

    fn words(&self) -> String {
        match self {
            Self::Replaced => crate::t!(dl::file_replaced).into(),
            Self::NeedFullFolder => crate::t!(dl::need_full_folder).into(),
            Self::FolderMissing => crate::t!(dl::folder_missing).into(),
            Self::NotAFolder => crate::t!(dl::not_a_folder).into(),
            Self::LocalDiskOnly => crate::t!(dl::local_disk_only).into(),
            Self::BadSha => crate::t!(dl::bad_sha).into(),
            Self::TempSizeWrong => crate::t!(dl::temp_size_wrong).into(),
            Self::SizeUnknown => crate::t!(dl::size_unknown).into(),
            Self::NoMarkStreams => crate::t!(dl::no_mark_streams).into(),
            Self::ShaMismatch => crate::t!(dl::sha_mismatch).into(),
            Self::NoTempRecord => crate::t!(dl::no_temp_record).into(),
            Self::MarkFailed => crate::t!(dl::mark_failed).into(),
            Self::NoFreeName => crate::t!(dl::no_free_name).into(),
            Self::AiPlaceChanged => crate::t!(dl::ai_place_changed).into(),
            Self::AiNameTaken => crate::t!(dl::ai_name_taken).into(),
            Self::OneAtATime => crate::t!(dl::one_at_a_time).into(),
            Self::DiskFull => crate::t!(dl::disk_full).into(),
            Self::ThreadDied => crate::t!(dl::thread_died).into(),
            Self::TempGone => crate::t!(dl::temp_gone).into(),
            Self::TooManyTemps => crate::t!(dl::too_many_temps).into(),
            Self::NoDiskInfo => crate::t!(dl::no_disk_info).into(),
            Self::PartKept => crate::t!(dl::part_kept).into(),
            Self::BadRange => crate::t!(dl::bad_range).into(),
            Self::ResumeRefused => crate::t!(dl::resume_refused).into(),
            Self::Compressed => crate::t!(dl::compressed_response).into(),
            Self::RetryLater { seconds } => crate::t!(dl::retry_later(*seconds)),
            Self::TempClosed => crate::t!(dl::temp_closed).into(),
            Self::Retried { times, message } => crate::t!(dl::retried(*times, render(message))),
            Self::KeptSlowing => crate::t!(dl::kept_slowing).into(),
            Self::NoRoomForPage => crate::t!(dl::no_room_for_page).into(),
            Self::ServerBusy { status } => crate::t!(dl::server_busy(*status)),
            Self::ServerError { status } => crate::t!(dl::server_error_status(*status)),
            Self::ServerRefused { status } => crate::t!(dl::server_refused_status(*status)),
            Self::BadGzip => crate::t!(dl::bad_gzip).into(),
            Self::WholeForPart => crate::t!(dl::whole_for_part).into(),
            Self::ShortData => crate::t!(dl::short_data).into(),
            Self::PageTooBig => crate::t!(dl::page_too_big).into(),
            Self::RedirectNoTarget => crate::t!(dl::redirect_no_target).into(),
            Self::RedirectInsecure => crate::t!(dl::redirect_insecure).into(),
            Self::TooManyRedirects => crate::t!(dl::too_many_redirects).into(),
            Self::NeedScheme => crate::t!(dl::need_scheme).into(),
            Self::HttpOnly => crate::t!(dl::http_only).into(),
            Self::UrlHasLogin => crate::t!(dl::url_has_login).into(),
            Self::BadHost => crate::t!(dl::bad_host).into(),
            Self::Certificate => crate::t!(dl::certificate_problem).into(),
            Self::TimedOut => crate::t!(dl::timed_out).into(),
            Self::HostNotFound => crate::t!(dl::host_not_found).into(),
            Self::CantConnect => crate::t!(dl::cant_connect).into(),
            Self::Dropped => crate::t!(dl::dropped).into(),
            Self::ClientCert => crate::t!(dl::client_cert).into(),
            Self::NoProxySettings { code } => crate::t!(dl::no_proxy_settings(*code)),
            Self::Network { code } => crate::t!(dl::network_error(*code)),
            Self::BadHeader => crate::t!(dl::bad_header).into(),
            Self::BadHeaders => crate::t!(dl::bad_headers).into(),
            Self::BadResponse => crate::t!(dl::bad_response).into(),
            Self::ProxyWantsPassword => crate::t!(dl::proxy_wants_password).into(),
            Self::ProxyOldWindows => crate::t!(dl::proxy_old_windows).into(),
            Self::SiteWantsProxy => crate::t!(dl::site_wants_proxy).into(),
            Self::ProxyRefused => crate::t!(dl::proxy_refused).into(),
            Self::ReadTemp(error) => crate::t!(dl::read_temp(render(error))),
            Self::WriteDisk(error) => crate::t!(dl::write_disk(render(error))),
            Self::ReadBack(error) => crate::t!(dl::read_back(render(error))),
            Self::WriteProgress(error) => crate::t!(dl::write_progress(render(error))),
            Self::Rename(error) => crate::t!(dl::rename_failed(render(error))),
            Self::FileInfo(error) => crate::t!(dl::file_info(render(error))),
            Self::FreeSpace(error) => crate::t!(dl::free_space(render(error))),
            Self::CreateTemp(error) => crate::t!(dl::create_temp(render(error))),
            Self::ClearTemp(error) => crate::t!(dl::clear_temp(render(error))),
            Self::OpenTemp(error) => crate::t!(dl::open_temp(render(error))),
            Self::Fat32 { size } => {
                let size = size.map_or_else(String::new, |s| {
                    crate::t!(dl::fat32_size(s as f64 / f64::from(1 << 30)))
                });
                crate::t!(dl::fat32(size))
            }
            Self::DiskShort { need, free } => crate::t!(dl::disk_short(*need, *free)),
            Self::NotSameFile => crate::t!(dl_more::not_same_file).into(),
            Self::CantTell => crate::t!(dl_more::cant_tell).into(),
            Self::NeedLogin => crate::t!(dl_more::need_login).into(),
            Self::MissedSchedule => crate::t!(dl_more::missed_schedule).into(),
            Self::SortFolder(error) => crate::t!(dl_more::sort_folder(render(error))),
        }
    }
}

/// 存檔前：`note` 與失敗原因換成讀得懂的字（舊版看得到），代號另放 `note_code`、`error_code`。
pub fn readable(record: &mut serde_json::Value) {
    if let Some(code) = swap(record.get_mut("note")) {
        record["note_code"] = code;
    }
    if let Some(code) = swap(record.pointer_mut("/state/failed/message")) {
        record["error_code"] = code;
    }
}

fn swap(field: Option<&mut serde_json::Value>) -> Option<serde_json::Value> {
    let field = field?;
    let text = field.as_str().filter(|text| text.contains(OPEN))?;
    let words = render(text);
    Some(std::mem::replace(field, words.into()))
}

/// 讀檔後：有代號就用代號。
pub fn coded(record: &mut serde_json::Value) {
    for (key, field) in [
        ("note_code", "/note"),
        ("error_code", "/state/failed/message"),
    ] {
        let Some(code) = record.get(key).filter(|code| code.is_string()).cloned() else {
            continue;
        };
        if let Some(target) = record.pointer_mut(field) {
            *target = code;
        }
    }
}

/// 把代號換成目前語言的字。
pub fn render(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let mut after_note = false;
    while let Some((before, tail)) = rest.split_once(OPEN) {
        let Some((json, after)) = tail.split_once(CLOSE) else {
            break;
        };
        // 英文兩句相接要空一格。
        if after_note && before.is_empty() && crate::i18n::lang() == crate::i18n::Lang::En {
            out.push(' ');
        }
        out.push_str(before);
        match serde_json::from_str::<Note>(json) {
            Ok(note) => out.push_str(&note.words()),
            // 比較新版寫的、這一版不認得。
            Err(_) => out.push_str(crate::t!(shared::stale)),
        }
        after_note = true;
        rest = after;
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDownload {
    /// 由畫面產生，不重複。
    pub id: String,
    pub url: String,
    pub folder: PathBuf,
    pub connections: Connections,
    /// 64 個十六進位字。
    pub sha256: Option<String>,
    #[serde(default)]
    pub options: Options,
    /// AI 要求的下載；使用者自己的是 `None`。
    #[serde(default)]
    pub ai: Option<AiTarget>,
}

/// AI 要求的下載只能寫到使用者允許的那個地方；下載引擎寫入前自己再核對。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTarget {
    /// 按允許時的真正位置。
    pub folder: PathBuf,
    /// 放進「啟動」資料夾的許可；檔名固定用視窗上那一個。
    pub startup: Vec<crate::ai_job::StartupPlace>,
}

impl AiTarget {
    pub fn forced_name(&self) -> Option<&str> {
        self.startup.first()?.names.first().map(String::as_str)
    }
}

/// 新增下載時選的其他事。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// 下載完解壓到同名子資料夾。
    pub extract: bool,
    pub when: Option<When>,
    /// 依類型分資料夾；使用者自己選了存放位置就是 `None`。
    pub sort: Option<SortFolders>,
    pub secrets: Secrets,
}

/// 定時：引擎開著（檔案總管開著）才有效。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct When {
    /// 畫面填的開始時間（當地時間的第幾分鐘）；引擎收到時換成 `at`。
    pub start: Option<u16>,
    /// 這個時間（1970 起的秒數）之後才開始。
    pub at: Option<u64>,
    /// 每天只在這段時間下載：當地時間的第幾分鐘，（從, 到）；可以跨午夜。
    pub window: Option<(u16, u16)>,
}

impl When {
    pub fn due(&self, now: u64, minute: u16) -> bool {
        self.at.is_none_or(|at| now >= at)
            && self.window.is_none_or(|(from, to)| match from <= to {
                true => (from..to).contains(&minute),
                false => minute >= from || minute < to,
            })
    }
}

/// 依類型分資料夾的五類，順序同 [`SortFolders::folders`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Documents,
    Images,
    Videos,
    Archives,
    Programs,
}

impl Category {
    pub const ALL: [Self; 5] = [
        Self::Documents,
        Self::Images,
        Self::Videos,
        Self::Archives,
        Self::Programs,
    ];

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Documents => &[
                "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf",
                "txt", "md", "csv", "epub",
            ],
            Self::Images => &[
                "jpg", "jpeg", "png", "gif", "bmp", "webp", "svg", "tif", "tiff", "heic", "avif",
                "ico",
            ],
            Self::Videos => &[
                "mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v", "mpg", "mpeg", "ts",
            ],
            Self::Archives => &[
                "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "tbz2", "txz", "tzst",
            ],
            Self::Programs => &["exe", "msi", "msix", "appx", "msixbundle", "iso", "img"],
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        let extension = extension(name)?;
        Self::ALL
            .into_iter()
            .find(|c| c.extensions().contains(&extension.as_str()))
    }
}

/// 小寫的副檔名。
pub fn extension(name: &str) -> Option<String> {
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty()).then(|| extension.to_ascii_lowercase())
}

/// 每一類放哪個資料夾（完整路徑）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortFolders {
    pub folders: [PathBuf; 5],
}

impl SortFolders {
    /// 這個檔名該放哪；認不得的類型回 `None`（照原本的資料夾）。
    pub fn folder(&self, name: &str) -> Option<&PathBuf> {
        let category = Category::of(name)?;
        let folder = &self.folders[category as usize];
        (!folder.as_os_str().is_empty()).then_some(folder)
    }
}

/// 要登入的下載貼的 Cookie 與標頭。只在記憶體與兩個行程之間的管道；
/// 不寫進任何檔案，除錯輸出也不印內容。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secrets(Vec<(String, String)>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "Secrets(none)"
        } else {
            "Secrets(hidden)"
        })
    }
}

/// 這些由下載程式自己決定，不讓使用者覆蓋。
const OWN_HEADERS: [&str; 9] = [
    "host",
    "range",
    "if-range",
    "content-length",
    "accept-encoding",
    "transfer-encoding",
    "connection",
    "proxy-authorization",
    "upgrade",
];
/// 全部加起來最多這麼多位元組（指令一行的上限是 64 KB）。
const MOST_SECRET_BYTES: usize = 16 * 1024;

impl Secrets {
    /// `cookie` 是一行 Cookie（可以帶 `Cookie:`）；`headers` 一行一個 `名稱: 值`。
    /// 看不懂回 `None`（不把內容寫進任何訊息）。
    pub fn parse(cookie: &str, headers: &str) -> Option<Self> {
        let mut out = Vec::new();
        let cookie = cookie.trim();
        let cookie = match cookie.split_once(':') {
            Some((name, value)) if name.eq_ignore_ascii_case("cookie") => value.trim(),
            _ => cookie,
        };
        if !cookie.is_empty() {
            out.push(("Cookie".to_owned(), cookie.to_owned()));
        }
        for line in headers.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':')?;
            out.push((name.trim().to_owned(), value.trim().to_owned()));
        }
        let secrets = Self(out);
        secrets.valid().then_some(secrets)
    }

    pub fn valid(&self) -> bool {
        let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        let size: usize = self.0.iter().map(|(n, v)| n.len() + v.len()).sum();
        size <= MOST_SECRET_BYTES
            && self.0.iter().all(|(name, value)| {
                !name.is_empty()
                    && name.bytes().all(token)
                    && !OWN_HEADERS.iter().any(|own| name.eq_ignore_ascii_case(own))
                    && !value.contains(['\r', '\n', '\0'])
            })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.0
    }
}

/// 清單上一項的其他資訊（也存進下載紀錄；不含任何登入資料）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemExtra {
    pub extract: bool,
    pub when: Option<When>,
    /// 這個下載要登入資料。
    pub login: bool,
    /// 要登入資料、但手上沒有（檔案總管關過）：要重貼。
    pub missing_login: bool,
}

/// 使用者的下載設定（存在 `settings.json`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadPrefs {
    /// 全部加起來每秒 KB；0 是不限。
    pub speed_kb: u64,
    /// 同時下載幾個；0 是預設。
    pub parallel: u8,
    /// 依類型分資料夾。
    pub sort: bool,
    /// 五類各放哪（順序同 [`Category::ALL`]）；空的用預設。
    pub folders: [String; 5],
    /// 不要提示剪貼簿裡的下載網址。
    pub no_clipboard: bool,
}

pub const DEFAULT_PARALLEL: u8 = 3;
pub const MAX_PARALLEL: u8 = 10;

impl DownloadPrefs {
    /// 要告訴引擎的；跟引擎的預設一樣就不用說。
    pub fn limits(&self) -> Command {
        Command::Limits {
            bytes_per_second: self.speed_kb.saturating_mul(1024),
            parallel: match self.parallel {
                0 => DEFAULT_PARALLEL,
                n => n.min(MAX_PARALLEL),
            },
        }
    }

    pub fn is_default_limits(&self) -> bool {
        self.speed_kb == 0 && matches!(self.parallel, 0 | DEFAULT_PARALLEL)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
// 一次傳一則的訊息（序列化成一行 JSON），大小差異不影響。
#[allow(clippy::large_enum_variant)]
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
    /// 畫面換了語言。
    Language {
        lang: crate::i18n::Lang,
    },
    /// 換網址接著下載；核對是同一個檔才接。
    Retarget {
        id: String,
        url: String,
    },
    /// 核對不出來、使用者決定照樣接下去。
    Accept {
        id: String,
    },
    /// 調排隊順序：移到 `before` 前面；`None` 是最後面。
    Move {
        id: String,
        before: Option<String>,
    },
    /// 重貼登入資料並繼續。
    SignIn {
        id: String,
        secrets: Secrets,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
// 一次傳一則的訊息（序列化成一行 JSON），大小差異不影響。
#[allow(clippy::large_enum_variant)]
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
    #[serde(default)]
    pub extra: ItemExtra,
}

impl Item {
    /// 紀錄裡的代號換成目前語言的字。
    pub fn render(mut self) -> Self {
        if let ItemState::Failed { message } = &mut self.state {
            *message = render(message);
        }
        self.note = self.note.as_deref().map(render);
        self
    }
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
    /// 換了網址、核對不出是不是同一個檔，要使用者決定。
    Unsure,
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
    /// 畫面換了語言：開著的引擎跟著換；沒開著的啟動時本來就是新語言。
    fn language_changed(&self) {}
    /// 剪貼簿的替身：`Some` 就看它、不碰系統的剪貼簿（示範模式）。
    fn copied_text(&self) -> Option<Option<String>> {
        None
    }
    /// 發一則 Windows 通知。
    fn notify(&self, title: &str, text: &str) {
        let _ = (title, text);
    }
    /// 只能取一次。
    fn events(&self) -> Receiver<Event>;
    /// 還沒完成、需要先存好進度的數量。
    fn active(&self) -> usize;
    /// 要它存好進度並結束，最多等 5 秒。
    fn shut_down(&self) -> Receiver<()>;
}
