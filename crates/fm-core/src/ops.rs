//! 會改動檔案的接口，和唯讀的 `Backend` 分開。
//!
//! 流程：`prepare` 只檢查、不動任何檔案 → 使用者決定 → `start` 才動手。
//! 丟掉 `prepare` 的 `Receiver` 就是取消檢查；丟掉 `Job` **不會**停止動作，要停一定要呼叫 `cancel`。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::api::{FileId, FmError, Receiver, Reply};
use crate::archive::{Compress, Extract, Need};
use crate::external::Arrival;
use crate::tools::Make;

/// 使用者按下的當下，畫面上那一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// 那一列的 `Entry::id`；從剪貼簿來的沒有。
    pub id: Option<FileId>,
}

/// 新檔案一開始的內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewTemplate {
    Empty,
    Bytes(Vec<u8>),
    /// 照抄這個範本檔。
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    CreateFolder {
        parent: PathBuf,
        name: OsString,
    },
    CreateFile {
        parent: PathBuf,
        name: OsString,
        template: NewTemplate,
    },
    Rename {
        item: Target,
        name: OsString,
    },
    /// 同一個資料夾裡一次改多個名稱；`names` 與 `items` 一一對應。
    /// 任何一個不能改，`prepare` 就整批列入 `blocked`。
    RenameMany {
        items: Vec<Target>,
        names: Vec<OsString>,
    },
    Copy {
        items: Vec<Target>,
        into: PathBuf,
    },
    Move {
        items: Vec<Target>,
        into: PathBuf,
    },
    Recycle {
        items: Vec<Target>,
    },
    /// 把回收筒裡的項目放回原位置。`Target::path` 是回收筒裡那個檔案。
    Restore {
        items: Vec<Target>,
    },
    /// 永久刪除回收筒裡的項目（清空＝全部列出的）。救不回來；動手前要先問過使用者。
    Purge {
        items: Vec<Target>,
    },
    /// 解壓。見 `archive` 模組的說明。
    Extract(Extract),
    Compress(Compress),
    /// 做出新檔案：轉圖片、轉編碼、分割、合併。原檔不動。
    Make(Make),
    Undo(UndoToken),
}

/// 檢查的結果。只有 `prepare` 產生的才能拿去 `start`，而且只能用一次。
#[derive(Debug)]
pub struct Plan {
    /// 後端用來找回自己記下的檢查內容。
    pub id: u64,
    pub request: Request,
    /// 可以做的項目數，含有衝突的，不含 `blocked`。
    pub ready: usize,
    /// 要搬的資料量；不用搬資料時是 0。
    pub bytes: u64,
    pub conflicts: Vec<Conflict>,
    /// 不能處理的項目，`start` 時會自動略過。
    pub blocked: Vec<Blocked>,
    /// 做之前要讓使用者知道並同意的事。
    pub warnings: Vec<String>,
    /// 有值時 `start` 不會動手：回答後用新的 `Request` 重新 `prepare`。
    pub need: Option<Need>,
    /// AI 要求的：可以復原的紀錄跟使用者的分開算。呼叫 `start` 前由畫面填。
    pub by_ai: bool,
    /// 使用者允許這一次寫進「啟動」資料夾的地方。呼叫 `start` 前由畫面填。
    pub ai_grant: Vec<crate::ai_job::StartupPlace>,
    /// 確切要放到哪裡（AI 的計畫）：照著做，遇到沒寫的同名就停，不另外取名。
    /// `None` 照平常的做法。呼叫 `start` 前由畫面填。
    pub exact: Option<Exact>,
}

/// 每一項確切的目的地，以及可以動到的現有東西；全部是完整路徑。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exact {
    /// （來源，放到哪裡）。解壓縮的來源是壓縮檔裡最上層的名稱，包一層的只有一個、是空的。
    /// 沒有列的不做。
    pub places: Vec<(PathBuf, PathBuf)>,
    /// 可以併進去的現有資料夾。
    pub merge: Vec<PathBuf>,
    /// 可以取代的現有檔案。
    pub replace: Vec<PathBuf>,
}

impl Exact {
    fn same(a: &Path, b: &Path) -> bool {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    }

    pub fn place(&self, source: &Path) -> Option<&Path> {
        self.places
            .iter()
            .find(|(from, _)| Self::same(from, source))
            .map(|(_, to)| to.as_path())
    }

    pub fn merges(&self, folder: &Path) -> bool {
        self.merge.iter().any(|p| Self::same(p, folder))
    }

    pub fn replaces(&self, file: &Path) -> bool {
        self.replace.iter().any(|p| Self::same(p, file))
    }
}

#[derive(Clone, Debug)]
pub struct Blocked {
    pub path: PathBuf,
    pub error: FmError,
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub incoming: Side,
    /// 目的地已經有的；來源彼此同名時，是排在前面的那個來源。
    pub existing: Side,
    /// 不能取代時的原因。
    pub cannot_replace: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Side {
    pub path: PathBuf,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    Skip,
    KeepBoth,
    /// 舊的先進資源回收筒。
    Replace,
}

#[derive(Clone, Debug)]
pub enum OpEvent {
    /// 前面還有別的動作在做。
    Queued,
    Progress(Progress),
    /// 30 秒沒有進度，還不確定有沒有做完。之後仍可能有進度或結果。
    Stalled,
    /// 進行中要問使用者（解壓時實際大小超過上限）。用 `Job::answer` 回答。
    Ask(Need),
    /// 最後一個事件。
    Finished(Outcome),
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub items_done: usize,
    pub items_total: usize,
    pub bytes_done: u64,
    /// 還不知道時是 0。
    pub bytes_total: u64,
    /// 正在處理的項目。
    pub current: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    /// 每個項目一筆，含略過與不能處理的。
    pub items: Vec<ItemOutcome>,
    pub cancelled: bool,
    /// 有任何可以復原的才有。
    pub undo: Option<UndoToken>,
    /// 整件事要讓使用者知道的說明（解開幾個、哪些資料沒帶過來）。
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ItemOutcome {
    pub source: PathBuf,
    pub result: ItemResult,
}

#[derive(Clone, Debug)]
pub enum ItemResult {
    /// 完成。`now` 是現在的位置；丟到資源回收筒的沒有。
    Done { now: Option<PathBuf> },
    /// 使用者選擇略過，或取消時還沒做到。
    Skipped,
    /// 沒有做成，或只做了一部分。說明裡要寫清楚做了多少、檔案現在在哪。
    Failed(FmError),
    /// 不確定有沒有做完。
    Uncertain(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoToken {
    pub id: u64,
    /// 例如「搬移 3 個項目」。
    pub label: String,
}

/// 上次沒有結果就結束的動作。
#[derive(Clone, Debug)]
pub struct Unfinished {
    pub id: String,
    pub started: SystemTime,
    /// 例如「複製 12 個項目到 D:\備份」。
    pub label: String,
    /// 沒有結果的項目：來源，以及預定的目的地。
    pub items: Vec<(PathBuf, Option<PathBuf>)>,
    /// 做到一半時記下的說明（例如舊檔在資源回收筒的哪裡）。
    pub notes: Vec<String>,
}

/// 剪貼簿裡的檔案。自己放進去的會帶原本的 `id`，別的程式放的沒有。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub items: Vec<Target>,
    pub cut: bool,
    /// Windows 剪貼簿的序號，用來確認內容沒換過。
    pub sequence: u32,
}

/// 暫停與「立刻開始」：畫面設，做事的那邊讀。
#[derive(Debug, Default)]
pub struct Gate {
    paused: AtomicBool,
    now: AtomicBool,
}

impl Gate {
    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// 排隊中的不等了，現在就做。
    pub fn start_now(&self) {
        self.pause(false);
        self.now.store(true, Ordering::Release);
    }

    pub fn starts_now(&self) -> bool {
        self.now.load(Ordering::Acquire)
    }
}

/// 正在進行的動作。
#[derive(Debug)]
pub struct Job {
    pub events: Receiver<OpEvent>,
    pub gate: Arc<Gate>,
    cancel: Arc<AtomicBool>,
    answers: Option<async_channel::Sender<bool>>,
}

impl Job {
    pub fn new(events: Receiver<OpEvent>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            events,
            gate: Arc::default(),
            cancel,
            answers: None,
        }
    }

    /// 暫停與排隊由這個 `gate` 控制。
    pub fn gated(mut self, gate: Arc<Gate>) -> Self {
        self.gate = gate;
        self
    }

    /// 會發 `OpEvent::Ask` 的工作：回答從 `answers` 的另一端讀。
    pub fn asking(mut self, answers: async_channel::Sender<bool>) -> Self {
        self.answers = Some(answers);
        self
    }

    /// 回答 `OpEvent::Ask`。
    pub fn answer(&self, go_on: bool) {
        if let Some(answers) = &self.answers {
            let _ = answers.try_send(go_on);
        }
    }

    /// 請它停下來。已經做完的保留；結果仍從 `events` 送回。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// 所有方法立刻返回。
pub trait FileOps: Send + Sync + 'static {
    /// 檢查並列出衝突，不改動任何檔案。整件都不能做時回 `Err`。
    fn prepare(&self, request: Request) -> Reply<Plan>;
    /// 動手。`choices` 與 `plan.conflicts` 一一對應，少的當作略過。
    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job;
    /// 上次沒做完的動作；只列出，不重做。
    fn unfinished(&self) -> Reply<Vec<Unfinished>>;
    /// 使用者看過了，下次不再列出。
    fn dismiss(&self, id: &str) -> Reply<()>;
    /// 剪貼簿裡現在有沒有檔案。立刻回答、不讀內容：右鍵選單打開時用。
    fn has_clipboard(&self) -> bool;
    /// 剪貼簿裡沒有檔案時是 `None`。
    fn clipboard(&self) -> Reply<Option<Clip>>;
    /// 回傳放進去之後的內容（含序號）。
    fn set_clipboard(&self, items: Vec<Target>, cut: bool) -> Reply<Clip>;
    /// 剪下的東西貼上成功後呼叫；內容已經換過就不動。
    fn clear_clipboard(&self, sequence: u32) -> Reply<()>;

    /// 剪貼簿裡「還不是檔案」的內容（郵件附件）：寫進暫存資料夾再交出來
    /// （多半是 [`Arrival::Coming`]，可看進度、可取消）。沒有這種內容時是 `None`。
    fn virtual_clipboard(&self) -> Reply<Option<Arrival>> {
        let (send, receive) = async_channel::bounded(1);
        let _ = send.try_send(Ok(None));
        receive
    }

    /// 這個復原標記還做得成任何一步嗎。丟掉的東西已經從資源回收筒清掉就是 `false`。
    fn still_undoable(&self, _token: &UndoToken) -> bool {
        true
    }

    /// `Incoming::staging` 用完了。
    fn discard_staging(&self, _staging: &Path) {}
}
