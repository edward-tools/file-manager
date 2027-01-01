//! AI 介面：`fm-ai.exe` 經具名管道問檔案總管。
//!
//! 查詢、切換資料夾，解壓、壓縮、掛載，以及遠端連線（SFTP／FTP）的新增、列出、下載、上傳；
//! 改檔案的部分一律走檔案總管自己的引擎與工作列（工作的型別在 [`crate::ai_job`]）。
//! 這個檔名的 remote 是「AI 連線」，不是 SFTP；遠端連線的型別在 [`crate::net`]。
//! 白名單的檢查全部在管道伺服器那一側做完，畫面只收到已經允許的要求。
//! 密碼不在任何一個型別裡：要密碼時由檔案總管視窗問使用者。

use crate::ai_plan::{AskStep, Plan, PlanReport};
use crate::t;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use async_channel::Sender;
use serde::{Deserialize, Serialize};

pub use crate::ai_job::{AiJob, AiTicket, JobInfo, JobProgress, JobStatus};
use crate::api::{Receiver, Reply};
use crate::archive::{PackFormat, Secret};
use crate::net::{Protocol, RemoteKind, RemotePath};
use crate::tools::Make;

/// 一行一個 JSON。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    State,
    List {
        folder: String,
    },
    Search {
        text: String,
        #[serde(default)]
        under: Option<String>,
    },
    Open {
        path: String,
    },
    ArchiveList {
        archive: String,
        #[serde(default)]
        offset: u64,
    },
    Hash {
        path: String,
    },
    Compare {
        first: String,
        second: String,
        /// 比資料夾時，大小相同的檔案比內容（不然看大小與修改時間）。
        #[serde(default)]
        by_content: bool,
        #[serde(default)]
        offset: u64,
    },
    Duplicates {
        folder: String,
        #[serde(default)]
        offset: u64,
    },
    GitStatus {
        folder: String,
        #[serde(default)]
        offset: u64,
    },
    WhoLocks {
        file: String,
    },
    Image {
        sources: Vec<String>,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        percent: Option<u32>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        rotate: Option<u32>,
        #[serde(default)]
        flip: Option<String>,
        #[serde(default)]
        quality: Option<u32>,
    },
    Encode {
        file: String,
        to: String,
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        newline: Option<String>,
    },
    Split {
        file: String,
        mb: u64,
    },
    Join {
        file: String,
    },
    Extract {
        archive: String,
        #[serde(default)]
        into: Option<String>,
        #[serde(default)]
        replace: bool,
    },
    Compress {
        output: String,
        sources: Vec<String>,
        #[serde(default)]
        replace: bool,
    },
    Mount {
        iso: String,
    },
    Unmount {
        iso: String,
    },
    /// 查空間：最大的子資料夾與最大的檔案。
    Space {
        folder: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// 資料夾總覽。
    Overview {
        folder: String,
    },
    /// AI 最近做的、還可以復原的動作。
    UndoList,
    /// 復原其中一件（`undo_list` 的 `id`）。
    Undo {
        id: u64,
    },
    /// 整個計畫一次同意（最多 [`MOST_STEPS`](crate::ai_plan::MOST_STEPS) 步）。
    ProposePlan {
        steps: Vec<AskStep>,
    },
    Job {
        id: u64,
        #[serde(default)]
        cancel: bool,
        /// 最多等幾秒（到 [`MOST_WAIT_SECONDS`]）：做完、失敗、要使用者回答就立刻回。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_seconds: Option<u32>,
        /// 同一次長等分成好幾段問，這是後面的段：紀錄不再加一行。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        again: bool,
    },
    RemoteSites,
    /// 沒有密碼欄位：密碼只在檔案總管視窗裡輸入。
    RemoteAdd {
        name: String,
        host: String,
        user: String,
        #[serde(default)]
        port: Option<u32>,
        #[serde(default)]
        protocol: Option<String>,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        agent: bool,
        #[serde(default)]
        start: Option<String>,
        #[serde(default)]
        direct: bool,
    },
    RemoteList {
        /// 名稱或 `id`。
        connection: String,
        #[serde(default)]
        folder: Option<String>,
        #[serde(default)]
        offset: u64,
    },
    RemoteDownload {
        connection: String,
        paths: Vec<String>,
        into: String,
    },
    RemoteUpload {
        connection: String,
        sources: Vec<String>,
        into: String,
        /// 蓋掉遠端同名的檔案；使用者在視窗確認過才做。
        #[serde(default)]
        replace: bool,
    },
    /// 下面三件每一次都在檔案總管的視窗問使用者，按確定才做。
    RemoteRename {
        connection: String,
        path: String,
        name: String,
    },
    RemoteDelete {
        connection: String,
        paths: Vec<String>,
    },
    RemoteMove {
        connection: String,
        paths: Vec<String>,
        into: String,
        #[serde(default)]
        replace: bool,
    },
    /// 下面三件是提議：檔案總管列出對照表，使用者逐項勾選、按確定才做。
    ProposeRename {
        items: Vec<RenameItem>,
    },
    ProposeMove {
        paths: Vec<String>,
        into: String,
        /// 目的地有同名檔時取代（舊檔進回收筒）；否則另外取名。
        #[serde(default)]
        replace: bool,
    },
    ProposeTrash {
        paths: Vec<String>,
    },
    /// 要檔案總管下載一個網址；使用者在視窗按確定才下載。
    /// 沒有 Cookie、標頭、解壓、定時的欄位。
    DownloadUrl {
        url: String,
        into: String,
    },
}

/// `propose_rename` 的一項。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameItem {
    pub path: String,
    /// 新名稱（不含路徑）。
    pub name: String,
}

/// 一次最多提議幾項。
/// `space` 一次最多列幾個子資料夾、幾個檔案。
pub const MOST_LARGEST: u32 = 50;
/// `overview` 最大與最近改過的各列幾個、類型列幾種。
pub const OVERVIEW_FILES: usize = 10;
pub const OVERVIEW_TYPES: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SizedFile {
    pub path: String,
    pub size: u64,
    /// 1970 年起的秒數（UTC）。
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SizedFolder {
    pub path: String,
    pub files: u64,
    pub size: u64,
}

/// 比上次新增或變大的資料夾。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GrownFolder {
    pub path: String,
    pub size: u64,
    /// 上次的大小；上次沒有這個資料夾就沒有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_before: Option<u64>,
}

/// 跟上次查同一個資料夾比。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SinceLast {
    /// 上次查的時間（Unix 秒）。
    pub at: i64,
    pub files_before: u64,
    pub size_before: u64,
    /// 新增與變大的，多最多的在前。
    pub grown: Vec<GrownFolder>,
    pub grown_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpaceInfo {
    pub folder: String,
    pub files: u64,
    pub size: u64,
    /// 直接子資料夾（含它裡面全部），大的在前。
    pub folders: Vec<SizedFolder>,
    pub folders_total: u64,
    pub largest: Vec<SizedFile>,
    /// 讀不到的。
    pub unreadable: u64,
    /// 只在雲端、沒算的。
    pub cloud_only: u64,
    /// 捷徑式連結、沒算的。
    pub links: u64,
    /// 以前查過才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_last: Option<SinceLast>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TypeTotal {
    /// 副檔名（小寫、不含點）；空字串是沒有副檔名。
    pub extension: String,
    pub files: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub folder: String,
    pub files: u64,
    pub size: u64,
    pub types: Vec<TypeTotal>,
    /// 沒列出的類型合計。
    pub other_files: u64,
    pub other_size: u64,
    pub largest: Vec<SizedFile>,
    pub recent: Vec<SizedFile>,
    /// 名稱與大小都一樣的組數；要確定用 `duplicates`。
    pub same_name_size_groups: u64,
    pub unreadable: u64,
    pub cloud_only: u64,
    pub links: u64,
    /// `false`：還沒算完，這是目前算到的；用 `job` 拿完整結果。
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u64>,
}

/// AI 做的一件可以復原的事。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UndoItem {
    pub id: u64,
    /// 例如「搬移 3 個項目」。
    pub what: String,
    /// 哪個工具做的。
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// 紀錄上的時間（Unix 毫秒）；紀錄關掉時沒有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// 動到的位置，最多 10 個。
    pub paths: Vec<String>,
    pub paths_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Undos {
    /// 新的在前。
    pub items: Vec<UndoItem>,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Undone {
    pub what: String,
    /// `from` 原本在哪、`to` 復原到哪（丟掉新增的東西時沒有）。
    pub done: Vec<Changed>,
    pub done_total: u64,
    pub failed: Vec<Problem>,
    pub failed_total: u64,
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// `job` 的 `wait_seconds` 上限。
pub const MOST_WAIT_SECONDS: u32 = 50;

pub const MOST_PROPOSED: usize = 500;

impl Ask {
    /// 工具名稱（管道上的 `cmd`）。
    pub fn tool(&self) -> &'static str {
        match self {
            Ask::State => "state",
            Ask::List { .. } => "list",
            Ask::Search { .. } => "search",
            Ask::Open { .. } => "open",
            Ask::ArchiveList { .. } => "archive_list",
            Ask::Hash { .. } => "hash",
            Ask::Compare { .. } => "compare",
            Ask::Duplicates { .. } => "duplicates",
            Ask::GitStatus { .. } => "git_status",
            Ask::WhoLocks { .. } => "who_locks",
            Ask::Image { .. } => "image",
            Ask::Encode { .. } => "encode",
            Ask::Split { .. } => "split",
            Ask::Join { .. } => "join",
            Ask::Extract { .. } => "extract",
            Ask::Compress { .. } => "compress",
            Ask::Mount { .. } => "mount",
            Ask::Unmount { .. } => "unmount",
            Ask::Space { .. } => "space",
            Ask::Overview { .. } => "overview",
            Ask::UndoList => "undo_list",
            Ask::Undo { .. } => "undo",
            Ask::ProposePlan { .. } => "propose_plan",
            Ask::Job { .. } => "job",
            Ask::RemoteSites => "remote_sites",
            Ask::RemoteAdd { .. } => "remote_add",
            Ask::RemoteList { .. } => "remote_list",
            Ask::RemoteDownload { .. } => "remote_download",
            Ask::RemoteUpload { .. } => "remote_upload",
            Ask::RemoteRename { .. } => "remote_rename",
            Ask::RemoteDelete { .. } => "remote_delete",
            Ask::RemoteMove { .. } => "remote_move",
            Ask::ProposeRename { .. } => "propose_rename",
            Ask::ProposeMove { .. } => "propose_move",
            Ask::ProposeTrash { .. } => "propose_trash",
            Ask::DownloadUrl { .. } => "download_url",
        }
    }

    /// 會開工作的：最多等二十秒，做不完回工作編號。
    pub fn takes_long(&self) -> bool {
        !matches!(
            self,
            Ask::State
                | Ask::List { .. }
                | Ask::Search { .. }
                | Ask::Open { .. }
                | Ask::RemoteSites
                | Ask::RemoteAdd { .. }
                | Ask::UndoList
        )
    }

    /// `job` 要等的秒數；不等的是 `None`。
    pub fn waits(&self) -> Option<u32> {
        match self {
            Ask::Job {
                cancel: false,
                wait_seconds: Some(seconds),
                ..
            } if *seconds > 0 => Some((*seconds).min(MOST_WAIT_SECONDS)),
            _ => None,
        }
    }

    /// 重送一次不會多做任何事：連線斷了可以直接重送。
    pub fn harmless_to_repeat(&self) -> bool {
        !matches!(
            self,
            Ask::Extract { .. }
                | Ask::Compress { .. }
                | Ask::Mount { .. }
                | Ask::Unmount { .. }
                | Ask::Image { .. }
                | Ask::Encode { .. }
                | Ask::Split { .. }
                | Ask::Join { .. }
                | Ask::RemoteDownload { .. }
                | Ask::RemoteUpload { .. }
                | Ask::RemoteRename { .. }
                | Ask::RemoteDelete { .. }
                | Ask::RemoteMove { .. }
                | Ask::ProposeRename { .. }
                | Ask::ProposeMove { .. }
                | Ask::ProposeTrash { .. }
                | Ask::DownloadUrl { .. }
                | Ask::Undo { .. }
                | Ask::ProposePlan { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    State(State),
    Items(Items),
    Opened {
        folder: String,
    },
    Archive(ArchivePage),
    Hash(Hashed),
    Compare(Compared),
    Folders(FolderCompared),
    Duplicates(Duplicates),
    Git(GitInfo),
    Holders(Holders),
    Made(Made),
    Extracted(Extracted),
    Compressed(Compressed),
    Mounted(Disc),
    Unmounted(Disc),
    Job(JobInfo),
    Space(SpaceInfo),
    Undos(Undos),
    Undone(Undone),
    Plan(PlanReport),
    Overview(Overview),
    Sites(SiteList),
    Added(SiteAdded),
    Remote(RemotePage),
    Transferred(Transferred),
    /// 遠端改名、刪除、搬移的結果。
    Changed(Transferred),
    /// 提議改名、搬移、丟回收筒的結果。
    Proposed(Proposed),
    /// 下載網址的結果。
    Fetched(Fetched),
    Error {
        code: Refusal,
        message: String,
    },
}

impl Answer {
    pub fn error(code: Refusal, message: impl Into<String>) -> Self {
        Answer::Error {
            code,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// 不在允許的資料夾。不存在的也回這個，不透露差別。
    NotAllowed,
    BadRequest,
    Busy,
    Failed,
    /// 檔案總管沒有開。下面這兩個的其中 `NotRunning` 只由 `fm-ai` 自己給。
    NotRunning,
    /// 檔案總管開著，「AI 連線」沒有打開。
    AiOff,
}

/// 一筆遠端連線，給 AI 看的部分：沒有密碼、金鑰內容與主機身分。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteView {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    /// 類型是 `auto` 而且沒填埠時是 0。
    pub port: u16,
    pub user: String,
    /// `password`、`key`、`agent`。
    pub login: String,
    /// 連上後開的資料夾；空的是帳號的家目錄。
    pub start: String,
    pub connected: bool,
    /// AI 新增、還沒用過的連線：第一次使用時檔案總管會先問使用者。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub first_use_asks: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteList {
    pub sites: Vec<SiteView>,
    /// 有使用者沒開放給 AI 的連線時才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteAdded {
    pub site: SiteView,
    /// 原本就有，沒有再加一筆。
    pub existed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRef {
    pub id: String,
    pub name: String,
}

/// 遠端資料夾的一頁。名稱是伺服器給的，一律當資料。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemotePage {
    pub site: SiteRef,
    pub folder: String,
    pub entries: Vec<RemoteItem>,
    pub total: u64,
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteItem {
    pub path: String,
    pub kind: RemoteKind,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

/// 下載或上傳的結果。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transferred {
    pub site: SiteRef,
    /// 實際寫出的完整路徑。
    pub outputs: Vec<String>,
    pub outputs_total: u64,
    /// 遠端已經有同名的，沒有傳。
    pub skipped: Vec<String>,
    pub skipped_total: u64,
    pub failed: Vec<FailedPath>,
    pub failed_total: u64,
    /// 全部傳完，沒有略過也沒有失敗。
    pub complete: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedPath {
    pub path: String,
    pub reason: String,
}

/// `remote_add` 要加的連線。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSite {
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u32>,
    pub protocol: Protocol,
    pub key: Option<String>,
    pub agent: bool,
    pub start: Option<String>,
    pub direct: bool,
}

/// 壓縮檔裡的一頁項目。名稱是壓縮檔裡寫的，一律當資料。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ArchivePage {
    pub archive: String,
    pub format: String,
    pub entries: Vec<ArchiveItem>,
    /// 讀到的項目總數。
    pub total: u64,
    pub offset: u64,
    /// 下一頁從哪裡開始；沒有下一頁就沒有這一欄。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    /// 這一頁之外還有沒列出的。
    pub partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ArchiveItem {
    /// 壓縮檔裡的路徑，用 `/` 分隔。
    pub path: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub encrypted: bool,
    /// 有的話，解壓時不會解這一項（原因）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hashed {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Compared {
    pub first: String,
    pub second: String,
    pub identical: bool,
    pub first_size: u64,
    pub second_size: u64,
    /// 不同而且兩邊都是文字時的差異（unified diff）。內容是檔案裡寫的字，一律當資料。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 兩個資料夾的比較；只列不一樣的。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderCompared {
    pub first: String,
    pub second: String,
    pub by_content: bool,
    /// 沒有任何不一樣，也沒有略過的。
    pub identical: bool,
    pub only_first: u64,
    pub only_second: u64,
    pub different: u64,
    pub same: u64,
    pub rows: Vec<FolderRow>,
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    pub skipped: Vec<Problem>,
    pub skipped_total: u64,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderRow {
    /// 相對於兩邊資料夾。
    pub path: String,
    /// `only_first`、`only_second`、`different`。
    pub state: String,
    pub folder: bool,
    pub first_size: Option<u64>,
    pub second_size: Option<u64>,
}

/// 重複檔案；只列出，不動任何東西。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Duplicates {
    pub folder: String,
    pub groups: Vec<DuplicateGroup>,
    pub total_groups: u64,
    /// 所有組合計的檔案數；分頁以檔案為單位。
    pub total_files: u64,
    /// 每組只留一個可以省下的位元組。
    pub wasted: u64,
    pub scanned: u64,
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    pub skipped: Vec<Problem>,
    pub skipped_total: u64,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DuplicateGroup {
    /// 每個檔案的大小。
    pub size: u64,
    /// 這一組共有幾個（可能分在兩頁）。
    pub count: u64,
    pub files: Vec<DuplicateFile>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DuplicateFile {
    pub path: String,
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GitInfo {
    pub folder: String,
    /// `false`：不是 Git 儲存庫，或儲存庫的根目錄不在允許的資料夾裡。
    pub repository: bool,
    pub root: String,
    pub branch: String,
    pub detached: bool,
    /// 整個儲存庫的數量。
    pub changed: u32,
    pub added: u32,
    pub untracked: u32,
    pub deleted: u32,
    /// 這個資料夾整個在未追蹤的資料夾裡。
    pub untracked_folder: bool,
    /// 這個資料夾直接內容裡有改動的。
    pub entries: Vec<GitEntry>,
    pub total: u64,
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GitEntry {
    pub name: String,
    /// `changed`、`added`、`untracked`、`inside`。
    pub state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Holders {
    pub file: String,
    /// 空的表示沒有程式占用。
    pub processes: Vec<Holder>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
}

/// 轉圖片、轉編碼、分割、合併寫出的新檔案。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub outputs: Vec<String>,
    pub outputs_total: u64,
    pub failed: Vec<Problem>,
    pub failed_total: u64,
    pub complete: bool,
    pub notes: Vec<String>,
    /// 只有合併有：`false` 是沒有核對，尾端可能少了分割片也看不出來。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
}

/// 沒做成的一項。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extracted {
    pub archive: String,
    pub into: String,
    /// 解出來的最上層項目現在的實際路徑（同名時是換過的名字）。
    pub outputs: Vec<String>,
    pub outputs_total: u64,
    pub failed: Vec<Problem>,
    pub failed_total: u64,
    /// 每一項都解出來了。
    pub complete: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Compressed {
    /// 實際寫出的壓縮檔。
    pub output: String,
    pub failed: Vec<Problem>,
    pub failed_total: u64,
    /// 每個來源都完整壓進去了。
    pub complete: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Proposed {
    /// 做了的。
    pub done: Vec<Changed>,
    pub done_total: u64,
    /// 使用者勾著、但沒做成的。
    pub failed: Vec<Problem>,
    pub failed_total: u64,
    /// 使用者取消勾選、或整個取消而沒做的。
    pub unchecked: Vec<String>,
    pub unchecked_total: u64,
    /// 提議的每一項都做了。
    pub complete: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub from: String,
    /// 現在的位置；丟回收筒的沒有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// 下載好的檔案。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fetched {
    pub file: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Disc {
    pub iso: String,
    /// 磁碟根目錄，例如 `E:\`。
    pub drive: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub tabs: Vec<StateTab>,
    pub active_tab: usize,
    /// 允許的資料夾（含 AI 掛載、還沒退出的光碟）。
    pub allowed: Vec<String>,
    /// 各磁碟的容量與剩餘空間（側欄上看得到的那些）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<StateDrive>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StateDrive {
    pub drive: String,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StateTab {
    pub panes: Vec<StatePane>,
    pub active_pane: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatePane {
    /// 範圍外的是 `None`。
    pub folder: Option<String>,
    /// 只有範圍內的才有。
    pub selected: Vec<String>,
    /// 選取了但在範圍外的數量。
    pub selected_outside: usize,
    /// 超過筆數或字元上限，選取的沒有全部列出。
    #[serde(default)]
    pub selected_partial: bool,
    /// 遠端分頁才有；這時 `folder` 是 `None`、`selected` 是遠端路徑。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<StateRemote>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StateRemote {
    pub id: String,
    /// 連線已經刪掉時是 `None`。
    pub name: Option<String>,
    /// 還不知道位置時是 `None`。
    pub path: Option<String>,
}

impl State {
    /// 依序（目前那一欄最先）保留選取的項目，直到 `fits` 回 `false`；
    /// 有沒列出的欄位標上 `selected_partial`。
    pub fn limit_selected(&mut self, mut fits: impl FnMut(&str) -> bool) {
        let tab = self.active_tab;
        let pane = self.tabs.get(tab).map_or(0, |t| t.active_pane);
        let mut panes: Vec<(bool, &mut StatePane)> = Vec::new();
        for (t, one) in self.tabs.iter_mut().enumerate() {
            for (p, two) in one.panes.iter_mut().enumerate() {
                panes.push(((t, p) != (tab, pane), two));
            }
        }
        panes.sort_by_key(|(other, _)| *other);
        let mut full = false;
        for (_, pane) in panes {
            let keep = pane
                .selected
                .iter()
                .take_while(|path| {
                    full = full || !fits(path);
                    !full
                })
                .count();
            if keep < pane.selected.len() {
                pane.selected.truncate(keep);
                pane.selected_partial = true;
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Items {
    pub items: Vec<Item>,
    /// 範圍內符合的總數。
    pub total: usize,
    /// 有更多沒列出來，或索引還沒建完。
    pub partial: bool,
    /// 需要說明時才有（例如搜尋清單還在建立）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    pub folder: bool,
    /// 連結：只給名稱，不說指到哪、不給大小與日期。
    pub link: bool,
    pub size: Option<u64>,
    /// 從 1970 年起的秒數。
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    pub enabled: bool,
    pub folders: Vec<PathBuf>,
    /// 打開「AI 連線」之後的幾個開關。每次都整組寫出：
    /// 檔案裡缺了就代表是不認得它的舊版寫的（見 `settings::Store::read_over`）。
    pub allow: AiSwitches,
}

/// AI 可以做哪幾類事。沒有這些欄位時：原本四類（1.4.1 以前存的、全新安裝）全開，
/// 後來加的兩類（提議、下載網址）關著。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSwitches {
    pub look: bool,
    pub create: bool,
    pub download: bool,
    pub upload: bool,
    /// 提出改名、搬移、丟回收筒。
    pub propose: bool,
    /// 要求下載網址。
    pub fetch: bool,
}

impl Default for AiSwitches {
    fn default() -> Self {
        Self {
            look: true,
            create: true,
            download: true,
            upload: true,
            propose: false,
            fetch: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiSwitch {
    Look,
    Create,
    Download,
    Upload,
    Propose,
    Fetch,
}

impl AiSwitch {
    pub const ALL: [AiSwitch; 6] = [
        Self::Look,
        Self::Create,
        Self::Download,
        Self::Upload,
        Self::Propose,
        Self::Fetch,
    ];

    /// 視窗上的名稱。
    pub fn label(self) -> &'static str {
        match self {
            Self::Look => t!(core_ai::switch_look),
            Self::Create => t!(core_ai::switch_create),
            Self::Download => t!(core_ai::switch_download),
            Self::Upload => t!(core_ai::switch_upload),
            Self::Propose => t!(core_ai::switch_propose),
            Self::Fetch => t!(core_ai::switch_fetch),
        }
    }

    /// 這個工具歸哪個開關；列出的任一個開著就可以用。
    /// `job` 是空的：看它查的那件工作是哪個工具開的。
    pub fn of(tool: &str) -> &'static [AiSwitch] {
        match tool {
            "state" | "list" | "search" | "open" | "archive_list" | "hash" | "compare"
            | "duplicates" | "git_status" | "who_locks" | "space" | "overview" | "undo_list" => {
                &[Self::Look]
            }
            "extract" | "compress" | "image" | "encode" | "split" | "join" | "mount"
            | "unmount" => &[Self::Create],
            "remote_list" | "remote_download" => &[Self::Download],
            "remote_upload" | "remote_rename" | "remote_delete" | "remote_move" | "remote_add" => {
                &[Self::Upload]
            }
            "remote_sites" => &[Self::Download, Self::Upload],
            "propose_rename" | "propose_move" | "propose_trash" | "propose_plan" | "undo" => {
                &[Self::Propose]
            }
            "download_url" => &[Self::Fetch],
            _ => &[],
        }
    }
}

impl AiSwitches {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn get(&self, which: AiSwitch) -> bool {
        match which {
            AiSwitch::Look => self.look,
            AiSwitch::Create => self.create,
            AiSwitch::Download => self.download,
            AiSwitch::Upload => self.upload,
            AiSwitch::Propose => self.propose,
            AiSwitch::Fetch => self.fetch,
        }
    }

    pub fn set(&mut self, which: AiSwitch, on: bool) {
        *match which {
            AiSwitch::Look => &mut self.look,
            AiSwitch::Create => &mut self.create,
            AiSwitch::Download => &mut self.download,
            AiSwitch::Upload => &mut self.upload,
            AiSwitch::Propose => &mut self.propose,
            AiSwitch::Fetch => &mut self.fetch,
        } = on;
    }

    /// 兩邊都開著的才算開。
    pub fn narrowed(self, other: Self) -> Self {
        Self {
            look: self.look && other.look,
            create: self.create && other.create,
            download: self.download && other.download,
            upload: self.upload && other.upload,
            propose: self.propose && other.propose,
            fetch: self.fetch && other.fetch,
        }
    }

    /// 這個工具現在不能用的話，回要告訴 AI 的話。
    pub fn refusal(&self, tool: &str) -> Option<String> {
        let needs = AiSwitch::of(tool);
        if needs.is_empty() || needs.iter().any(|&s| self.get(s)) {
            return None;
        }
        let names: Vec<&str> = needs.iter().map(|s| s.label()).collect();
        Some(t!(core_ai::not_opened(&names)))
    }
}

/// 計畫的一步裡已經檢查、轉好型別的部分。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanExtra {
    /// 壓縮的格式。
    pub format: Option<PackFormat>,

    /// 這一步會寫進「啟動」資料夾的地方；勾選表上寫明，按確定才算允許。
    pub startup: Vec<crate::ai_job::StartupPlace>,
}

/// AI 要檔案總管動手做的事。路徑都已經檢查過、是真正的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiWork {
    /// 整個計畫：畫面先列給使用者勾，按確定後依序做。`extra` 一步一個。
    Plan {
        plan: Box<Plan>,
        extra: Vec<PlanExtra>,
    },
    /// 復原 AI 做的一件事；畫面先問使用者。
    Undo {
        id: u64,
    },
    Extract {
        archive: PathBuf,
        into: PathBuf,
        /// 同名時取代（舊檔進回收筒）；否則另外取名。
        replace: bool,
    },
    Compress {
        sources: Vec<PathBuf>,
        into: PathBuf,
        name: OsString,
        format: PackFormat,
        replace: bool,
    },
    Mount {
        iso: PathBuf,
    },
    Unmount {
        iso: PathBuf,
    },
    Make(Make),
    /// 要先給使用者看對照表。
    Propose(Propose),
    /// 要先問使用者。`into` 是檢查過的資料夾。
    DownloadUrl {
        url: String,
        into: PathBuf,
    },
    /// 遠端的幾件：`connection` 是名稱或 `id`。
    RemoteList {
        connection: String,
        folder: Option<RemotePath>,
        offset: u64,
    },
    RemoteDownload {
        connection: String,
        paths: Vec<RemotePath>,
        into: PathBuf,
    },
    RemoteUpload {
        connection: String,
        sources: Vec<PathBuf>,
        into: RemotePath,
        replace: bool,
    },
    RemoteRename {
        connection: String,
        path: RemotePath,
        name: String,
    },
    RemoteDelete {
        connection: String,
        paths: Vec<RemotePath>,
    },
    RemoteMove {
        connection: String,
        paths: Vec<RemotePath>,
        into: RemotePath,
        replace: bool,
    },
}

/// AI 提議的一件事。路徑是所在資料夾的真正位置接上名稱。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Propose {
    /// （原本的路徑、新名稱）。
    Rename(Vec<(PathBuf, OsString)>),
    Move {
        paths: Vec<PathBuf>,
        into: PathBuf,
        replace: bool,
    },
    Trash(Vec<PathBuf>),
}

/// 管道伺服器問畫面的事。
/// 畫面回給伺服器的一件（位置還沒過濾）。
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub item: UndoItem,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum AppCall {
    /// 原始狀態；過濾由伺服器做。畫面填 `folder`、`selected`，`allowed` 留空。
    State(Sender<State>),
    /// 已經檢查過。切到 `folder` 並選取 `select`；畫面在使用者正輸入或有對話框時可以拒絕。
    Open {
        folder: PathBuf,
        select: Option<PathBuf>,
        done: Sender<Result<(), String>>,
    },
    /// 遠端連線的清單；馬上回。
    Sites(Sender<Answer>),
    /// 新增一筆遠端連線；馬上回。
    AddSite(Box<NewSite>, Sender<Answer>),
    /// 做一件事；進度與結果寫回工作裡。
    Run(AiTicket, AiWork),
    /// 伺服器自己在做的工作（雜湊、比對、看內容）：畫面顯示在工作列、可以取消。
    Watch(Arc<AiJob>),
    /// 列出 AI 做的、還可以復原的動作（位置由管道伺服器過濾）。
    UndoList(async_channel::Sender<Vec<UndoEntry>>),
    /// 看內容要密碼：問使用者。取消就把 `reply` 丟掉。
    Password {
        job: Arc<AiJob>,
        /// 壓縮檔的檔名。
        name: String,
        /// 上一次輸入的不對。
        wrong: bool,
        reply: Sender<Secret>,
    },
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub at: SystemTime,
    /// 例如「搜尋：報價單」。
    pub what: String,
    /// 被擋或失敗的原因。
    pub refused: Option<String>,
}

#[derive(Clone, Debug)]
pub enum RemoteEvent {
    /// 目前連著的數量。
    Clients(usize),
    Log(LogLine),
}

pub trait Remote: Send + Sync + 'static {
    /// 套用設定：開、關、換白名單。關閉後管道不存在，已連上的也斷掉。
    fn apply(&self, settings: RemoteSettings) -> Reply<()>;
    /// 畫面要處理的；只能取一次。
    fn calls(&self) -> Receiver<AppCall>;
    fn events(&self) -> Receiver<RemoteEvent>;
    /// 現在的時間。示範資料回固定的，截圖才不會每次不同。
    fn now(&self) -> std::time::SystemTime {
        std::time::SystemTime::now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_switches_are_all_on_and_written_out_next_time() {
        // 1.4.1 寫的樣子。
        let old = r#"{"enabled":true,"folders":["D:\\work"]}"#;
        let read: RemoteSettings = serde_json::from_str(old).unwrap();
        assert!(read.allow.is_default());
        let written = serde_json::to_string(&read).unwrap();
        assert!(
            written.contains(r#""propose":false,"fetch":false"#),
            "{written}"
        );
        // 只寫一個的，其他還是開著。
        let some: RemoteSettings = serde_json::from_str(r#"{"allow":{"upload":false}}"#).unwrap();
        assert!(some.allow.look && some.allow.create && some.allow.download);
        assert!(!some.allow.upload);
    }

    #[test]
    fn upgrading_keeps_the_ai_settings_and_leaves_the_new_switches_off() {
        // 1.4.3 寫的樣子：全開時不寫 allow，關過哪一類就四類都寫。
        for old in [
            r#"{"enabled":true,"folders":["D:\\work"]}"#,
            r#"{"enabled":true,"folders":["D:\\work"],"allow":{"look":true,"create":true,"download":true,"upload":false}}"#,
        ] {
            let read: RemoteSettings = serde_json::from_str(old).unwrap();
            assert!(!read.allow.propose && !read.allow.fetch);
            let again = serde_json::to_string(&read).unwrap();
            assert_eq!(
                serde_json::from_str::<RemoteSettings>(&again).unwrap(),
                read
            );
        }
    }

    #[test]
    fn a_tool_is_refused_only_when_all_its_switches_are_off() {
        let mut allow = AiSwitches::default();
        allow.set(AiSwitch::Download, false);
        assert!(allow.refusal("remote_sites").is_none());
        assert!(allow.refusal("remote_list").unwrap().contains("從遠端下載"));
        assert!(allow.refusal("list").is_none());
        assert!(allow.refusal("job").is_none());
        allow.set(AiSwitch::Upload, false);
        assert!(allow.refusal("remote_sites").is_some());
    }
}
