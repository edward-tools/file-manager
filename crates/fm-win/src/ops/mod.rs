//! 會改動檔案的部分（`fm_core::ops::FileOps`）。整個程式只有這個資料夾可以改使用者的檔案。
//!
//! # 實測（2026-12-26，Windows 11 26300，NTFS，`IFileOperation`）
//!
//! 1. **同名**：帶 `FOF_RENAMEONCOLLISION` 時，複製與搬移遇到同名資料夾或同名檔
//!    （含「檔案對資料夾」「資料夾對檔案」）一律另取名稱（「名稱 - 複製」），沒有合併、沒有覆蓋。
//!    所以不需要先放進暫存資料夾。
//! 2. **回收筒旗標靠不住**：60 GB 稀疏檔（C: 上限約 48 GB）在 `PreDeleteItem` 仍帶
//!    `TSF_DELETE_RECYCLE_IF_POSSIBLE`，只帶 `FOF_NOCONFIRMATION` 時**直接永久刪除**，
//!    `PostDeleteItem` 給空項目。`\\localhost\` 路徑才沒有這個旗標（中止後檔案還在）。
//!    所以主要把關是動手前自己比大小與上限（`bin.rs`）；另外帶 `FOF_WANTNUKEWARNING`，
//!    實測超過上限時 Windows 會跳「刪除檔案」詢問、沒回答前檔案不動（按「是」仍會永久刪除）；
//!    一般檔案不會跳。Shell 項目建立時就記下大小：建立之後才變大的檔案照舊大小判斷。
//! 3. **從回收筒搬回**：`IFileOperation` 搬 `$R…`、或對回收筒項目叫 `undelete`，都留下孤兒 `$I…`；
//!    `undelete` 遇到原位置有東西時即使 `CMIC_MASK_FLAG_NO_UI` 仍跳「取代或略過」視窗。
//!    所以用不取代的 handle 改名把 `$R…` 搬回原位（不可能覆蓋；`$I…` 小檔留著，回收筒不把它算成項目）。
//! 4. **取消**：`FOF_SILENT` 時 sink 的 `UpdateProgress` 不會被呼叫；自訂
//!    `IOperationsProgressDialog` 有位元組進度，`GetOperationStatus` 回 `PDOPS_CANCELLED` 後，
//!    正在複製的檔案不留下半個（同、跨磁碟都是），資料夾裡已完成的保留。
//!    跨磁碟搬資料夾是逐檔搬：取消時一部分在目的地、其餘在來源。
//! 5. **只改大小寫**：`SetFileInformationByHandle`（`ReplaceIfExists = false`）可以；
//!    改成別人的名稱回錯誤 183。
//! 6. **長路徑**：本機 `LongPathsEnabled = 0`，引擎遇到超過約 260 字的目的地回
//!    `0x8027001E`（做到一半），`\\?\` 路徑它不接受。所以複製與跨磁碟搬移在 `prepare` 就擋；
//!    同磁碟搬移、改名用 handle 做，不受限。

mod act;
mod archive;
mod arrive;
mod bin;
mod check;
mod clipboard;
pub(crate) mod edit;
mod exchange;
pub(crate) mod identity;
mod incoming;
mod journal;
mod jump;
mod make;
pub(crate) mod names;
mod origin;
mod prepare;
mod quick;
mod run;
mod send;
mod shell;
mod shortcut;
mod step;
mod tree;
mod undo;

pub use bin::{pretend_recycle_bin, stand_in_bin};
pub(crate) use jump::jump_page;
pub use prepare::no_replace_in;
pub(crate) use send::send_to;
pub(crate) use shortcut::create_shortcuts;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use fm_core::api::Reply;
use fm_core::external::{Arrival, Exchange};
use fm_core::ops::{Choice, Clip, FileOps, Job, Plan, Request, Target, UndoToken, Unfinished};

use crate::{error, reply};

/// 多久沒進度算「沒有回應」。
const STALL: Duration = Duration::from_secs(30);
/// 沒有開始的檢查結果最多留幾份。
const PLANS_KEPT: usize = 32;

struct Shared {
    journal: journal::Journal,
    undo: undo::Store,
    queue: run::Queue,
    plans: Mutex<BTreeMap<u64, step::Draft>>,
    next_plan: AtomicU64,
    stall: Duration,
    /// 解壓、壓縮用的程式。
    tools: Mutex<Tools>,
    /// 接收拖放內容的暫存資料夾。
    stagings: incoming::Stagings,
    /// 暫存資料夾裡的每一份是從哪裡來的（按 Shift 搬移時刪原檔用）。
    origins: Mutex<std::collections::HashMap<PathBuf, Arc<origin::Origin>>>,
}

#[derive(Clone, Default)]
pub(crate) struct Tools {
    /// 工作行程；`None` 是自己這個 exe。
    pub worker: Option<PathBuf>,
    /// `None` 是去找電腦上裝的 WinRAR。
    pub rar: Option<PathBuf>,
    /// 測試用：寫超過這麼多位元組就當磁碟滿了。
    pub fail_after: Option<u64>,
    /// 測試用：工作行程一啟動就回報它的行程代號。
    pub started: Option<std::sync::mpsc::Sender<u32>>,
    /// 測試用：解壓要取代一個舊檔之前停一下，等測試把送去的那一端丟掉。
    pub replacing: Option<std::sync::mpsc::Sender<std::sync::mpsc::Sender<()>>>,
}

impl Shared {
    /// 記下檢查內容，回傳給畫面的 `Plan`。
    fn keep(&self, request: Request, draft: step::Draft) -> Plan {
        let id = self.next_plan.fetch_add(1, Ordering::Relaxed);
        let plan = Plan {
            id,
            request,
            ready: draft.ready(),
            bytes: draft.bytes(),
            conflicts: draft.conflicts.clone(),
            blocked: draft.blocked.clone(),
            warnings: draft.warnings.clone(),
            need: draft.need.clone(),
            by_ai: false,
            ai_grant: Vec::new(),
            exact: None,
        };
        let mut plans = self.plans.lock().unwrap_or_else(PoisonError::into_inner);
        plans.insert(id, draft);
        while plans.len() > PLANS_KEPT {
            plans.pop_first();
        }
        plan
    }

    /// 每份檢查結果只能用一次。
    fn take(&self, id: u64) -> Option<step::Draft> {
        self.plans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
    }
}

pub struct WindowsFileOps {
    shared: Arc<Shared>,
    clipboard: clipboard::Line,
}

impl WindowsFileOps {
    /// 操作紀錄放在 `config_dir\journal\`。
    pub fn new(config_dir: PathBuf) -> Self {
        Self {
            shared: Arc::new(Shared {
                journal: journal::Journal::new(config_dir.join("journal")),
                undo: undo::Store::default(),
                queue: run::Queue::default(),
                plans: Mutex::default(),
                next_plan: AtomicU64::new(1),
                stall: STALL,
                tools: Mutex::default(),
                stagings: Mutex::default(),
                origins: Mutex::default(),
            }),
            clipboard: clipboard::Line::default(),
        }
    }
}

impl WindowsFileOps {
    /// 跟別的程式互相拖檔案；寫暫存檔與紀錄跟檔案動作用同一份。
    pub fn exchange(&self) -> Arc<dyn Exchange> {
        Arc::new(exchange::Windows {
            shared: self.shared.clone(),
        })
    }

    /// 測試用：換掉工作行程、`Rar.exe`，或注入寫入錯誤。
    #[doc(hidden)]
    pub fn set_archive_tools(
        &self,
        worker: Option<PathBuf>,
        rar: Option<PathBuf>,
        fail_after: Option<u64>,
    ) {
        let mut tools = self
            .shared
            .tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (tools.worker, tools.rar, tools.fail_after) = (worker, rar, fail_after);
    }

    /// 測試用：之後每個工作行程的行程代號。
    #[doc(hidden)]
    pub fn watch_archive_workers(&self) -> std::sync::mpsc::Receiver<u32> {
        let (send, receive) = std::sync::mpsc::channel();
        let mut tools = self
            .shared
            .tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        tools.started = Some(send);
        receive
    }

    /// 測試用：之後解壓每取代一個舊檔之前會停住，丟掉收到的 `Sender` 才繼續。
    #[doc(hidden)]
    pub fn pause_before_replacing(&self) -> std::sync::mpsc::Receiver<std::sync::mpsc::Sender<()>> {
        let (send, receive) = std::sync::mpsc::channel();
        let mut tools = self
            .shared
            .tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        tools.replacing = Some(send);
        receive
    }
}

impl FileOps for WindowsFileOps {
    fn still_undoable(&self, token: &UndoToken) -> bool {
        self.shared.undo.still_undoable(token)
    }

    fn prepare(&self, mut request: Request) -> Reply<Plan> {
        let (once, receiver) = reply::channel();
        let (shared, worker) = (self.shared.clone(), once.clone());
        let spawned = thread::Builder::new()
            .name("fm-prepare".into())
            .spawn(move || {
                let _com = crate::com::init_sta();
                let cancelled = || worker.finished();
                let draft = match &mut request {
                    Request::Extract(x) => archive::prepare_extract(&shared, x, &cancelled),
                    Request::Compress(c) => archive::prepare_compress(&shared, c, &cancelled),
                    Request::Make(m) => make::prepare(m, &cancelled),
                    _ => prepare::draft(&request, &shared.undo, &cancelled),
                };
                let draft = draft.map(|mut draft| {
                    for step in &mut draft.steps {
                        if let step::Step::Transfer(t) = step
                            && t.moving
                        {
                            t.origin = origin::find(&shared, &t.source.path);
                        }
                    }
                    draft
                });
                if !cancelled() {
                    worker.send(draft.map(|draft| shared.keep(request, draft)));
                }
            });
        if let Err(failure) = spawned {
            once.send(Err(error::from_io(&failure)));
        }
        receiver
    }

    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job {
        let (events, receiver) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let (answer, answers) = async_channel::unbounded();
        let job = Job::new(receiver, cancel.clone()).asking(answer);
        // 復原沒開始時，標記要還給畫面。
        let undo = match &plan.request {
            Request::Undo(token) => Some(token.clone()),
            _ => None,
        };
        let Some(mut draft) = self.shared.take(plan.id) else {
            run::not_started(&events, undo);
            return job;
        };
        draft.by_ai = plan.by_ai;
        draft.ai_grant = plan.ai_grant;
        if let Some(exact) = plan.exact {
            draft.follow(Arc::new(exact));
        }
        match (draft.archive.as_deref_mut(), plan.request) {
            (Some(archive::Task::Extract(task)), Request::Extract(extract)) => {
                task.password = extract.passwords.into_iter().next();
            }
            (Some(archive::Task::Compress(task)), Request::Compress(compress)) => {
                task.set_password(compress.password);
            }
            _ => {}
        }
        let shared = self.shared.clone();
        let sender = events.clone();
        let gate = job.gate.clone();
        let spawned = thread::Builder::new()
            .name("fm-operation".into())
            .spawn(move || {
                let _com = crate::com::init_sta();
                run::run(&shared, draft, &choices, sender, cancel, gate, answers);
            });
        if spawned.is_err() {
            run::not_started(&events, undo);
        }
        job
    }

    fn unfinished(&self) -> Reply<Vec<Unfinished>> {
        let shared = self.shared.clone();
        reply::on_own_thread(move || shared.journal.unfinished())
    }

    fn dismiss(&self, id: &str) -> Reply<()> {
        let (shared, id) = (self.shared.clone(), id.to_string());
        reply::on_own_thread(move || shared.journal.dismiss(&id))
    }

    fn has_clipboard(&self) -> bool {
        clipboard::has_files()
    }

    fn clipboard(&self) -> Reply<Option<Clip>> {
        self.clipboard.run(clipboard::read)
    }

    fn set_clipboard(&self, items: Vec<Target>, cut: bool) -> Reply<Clip> {
        self.clipboard
            .run(move |memory| clipboard::write(memory, items, cut))
    }

    fn clear_clipboard(&self, sequence: u32) -> Reply<()> {
        self.clipboard.run(move |_| clipboard::clear(sequence))
    }

    fn virtual_clipboard(&self) -> Reply<Option<Arrival>> {
        arrive::paste(self.shared.clone())
    }

    fn discard_staging(&self, staging: &std::path::Path) {
        incoming::discard(&self.shared, staging);
    }
}
