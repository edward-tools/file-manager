//! 檔案操作的指令：按鍵、選單、剪貼簿、視窗開關。對象一律在按下的當下固定。

use fm_core::net::RemoteKind;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use fm_core::api::{Entry, EntryKind, Location};
use fm_core::fileops::{self, Report, UndoStack};
use fm_core::format::error_text;
use fm_core::group::GroupBy;
use fm_core::listing::{Sort, SortColumn};
use fm_core::net::{Answer, Command, RemoteTarget};
use fm_core::ops::{
    Choice, Clip, FileOps, NewTemplate, Plan, Request, Target, UndoToken, Unfinished,
};
use fm_core::path;
use fm_core::tools::ImageKind;
use gpui_kit::*;

use super::Main;
use super::ai_jobs::AiPasswordForm;
use super::ai_net::AiConfirm;
use super::ai_propose::AiAsk;
use super::archive::{BrowseForm, JobAsk, LargeForm, PackForm, PasswordForm, WhereForm};
use super::batch::Batch;
use super::downloads::Form;
use super::jobs::{JobState, Op, Preparing, Running};
use super::menu::{self, ArchiveItem, ArchiveRequest, MenuNav, SendList};
use super::net_forms::{AskForm, SiteForm};
use super::net_work::{Fetch, NameForm, NetDialog};
use super::rename::{NewFolder, Rename};
use super::toolbox::{ToolDialog, ToolItem, is_part, maybe_text};
use super::tools::{HashForm, HoldersForm};

pub(crate) fn closing() -> &'static str {
    fm_core::t!(shared::closing)
}
/// 關視窗時等接收清乾淨最久多久。
const RECEIVE_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
pub fn unavailable() -> &'static str {
    fm_core::t!(app_list::files::unavailable)
}

/// 擋在畫面中間、要使用者回答的事。
pub enum Dialog {
    /// 有不能處理的或要先知道的事。
    Confirm {
        op: Op,
        plan: Plan,
    },
    Conflicts {
        op: Op,
        plan: Plan,
        choices: Vec<Choice>,
        scroll: ScrollHandle,
    },
    /// 改了副檔名。
    Extension,
    Closing,
    Unfinished(Vec<Unfinished>),
    RenameMany(Box<Batch>),
    /// AI 連線設定。
    Ai,
    /// 版本、安裝位置、套件授權。
    About,
    Settings,
    /// 第一次開啟問語言。
    AskLanguage,
    Download(Box<Form>),
    /// 下載設定、多個網址、換網址等。
    DownloadMore(Box<super::downloads_more::More>),
    /// 還有下載中的就要關程式。
    ClosingDownloads,
    /// 遠端連線設定。
    Site(Box<SiteForm>),
    RemoveSite(String),
    /// 清除「最近」。
    ClearRecent,
    /// 永久刪除資源回收筒裡的東西之前。
    Purge(Box<super::recycle::PurgeAsk>),
    /// 中斷網路磁碟或共用之前要先問的事。
    Disconnect(DisconnectAsk),
    /// 連線時要密碼，或要確認主機身分。
    Ask(Box<AskForm>),
    /// 主機身分跟記下的不同。
    Identity {
        site: String,
        message: String,
    },
    /// 還有傳輸沒做完就要關程式。
    ClosingRemote,
    /// 遠端傳輸與改動的確認、同名。
    Net(Box<NetDialog>),
    RemoteName(Box<NameForm>),
    Fetch(Box<Fetch>),
    /// SHA-256。
    Hash(Box<HashForm>),
    /// 誰占用這個檔案。
    Holders(Box<HoldersForm>),
    /// 「工具 ▸」的視窗。
    Tool(ToolDialog),
    /// 快速前往（Ctrl+P）。
    Quick(Box<super::quick::QuickForm>),
    /// 解壓要密碼。
    Password(Box<PasswordForm>),
    /// AI 要看內容的壓縮檔要密碼。
    AiPassword(Box<AiPasswordForm>),
    /// 解開後超過上限，開始前先問。
    Large(Box<LargeForm>),
    /// 解到一半超過上限。
    JobAsk(JobAsk),
    /// AI 要改名、刪除、搬移或覆蓋遠端的東西。
    AiConfirm(Box<AiConfirm>),
    /// AI 提議改名、搬移、丟回收筒，或要求下載。
    AiAsk(Box<AiAsk>),
    /// AI 的整個計畫，等使用者勾選。
    AiPlan(Box<super::plan::PlanAsk>),
    /// 解到哪個資料夾。
    Where(Box<WhereForm>),
    /// 「壓縮…」。
    Pack(Box<PackForm>),
    /// 壓縮檔的內容。
    Browse(Box<BrowseForm>),
    /// 新增或編輯自訂指令（從設定視窗換過來）。
    Command(Box<super::custom::CommandForm>),
}

/// 右鍵選單；內容在打開的那一刻就固定了。
pub struct Menu {
    pub at: Point<Pixels>,
    pub pane: u64,
    pub targets: Vec<Target>,
    /// 「開啟」的對象：右鍵點到的那一個；按在空白處沒有。
    pub clicked: Option<(PathBuf, EntryKind)>,
    /// 目前這一欄的資料夾；「本機」與伺服器沒有。
    pub folder: Option<PathBuf>,
    /// 雙欄時另一欄的資料夾。
    pub other: Option<PathBuf>,
    pub dual: bool,
    /// 剪貼簿裡有檔案。
    pub can_paste: bool,
    /// 在搜尋結果上按的。
    pub results: bool,
    /// 選取的資料夾、這裡所有的資料夾（計算大小用）。
    pub picked_folders: Vec<(PathBuf, Option<SystemTime>)>,
    pub all_folders: Vec<(PathBuf, Option<SystemTime>)>,
    /// 在遠端分頁上按的。
    pub remote: Option<RemoteMenu>,
    /// 另一欄是遠端資料夾：「複製到另一欄」是上傳。
    pub other_remote: bool,
    /// 本機分頁上選取的項目（含磁碟機、共用資料夾）。
    pub items: Vec<(PathBuf, EntryKind)>,
    /// 選的是光碟機。
    pub optical: bool,
    /// 選的 ISO 已經掛著（打開選單之後才會知道）。
    pub mounted: bool,
    pub(crate) _mount: Option<Task<()>>,
    /// 按在左側欄的項目上。只放開啟、中斷連線、退出。
    pub side: Option<Side>,
    /// 打開時按著 Shift：其他程式的項目連延伸的一起列。
    pub extended: bool,
    /// 有沒有 `Shell`。
    pub shell: bool,
    pub nav: MenuNav,
}

/// 左側欄按右鍵的那一個。
pub enum Side {
    Place(Location),
    /// 「遠端連線」那一區的某一台。
    Site(String),
    /// 側欄的空白處。
    Sidebar,
    /// 工具列的「說明」按鈕。
    Help,
    /// 分頁列的某一個分頁。
    Tab(usize),
    /// 詳細檢視的標題列。
    Columns,
}

/// 「中斷連線」的確認視窗。
pub struct DisconnectAsk {
    pub root: PathBuf,
    /// FM 自己還有幾個工作正在用那裡。
    pub jobs: usize,
    /// Windows 回報還有檔案開著。
    pub open_files: bool,
}

impl DisconnectAsk {
    /// 確認視窗裡名稱下面那幾句。
    pub fn warnings(&self) -> Vec<String> {
        let jobs = (self.jobs > 0).then(|| fm_core::t!(app_list::files::jobs_using(self.jobs)));
        let files = match self.open_files {
            true => fm_core::t!(app_list::files::open_files),
            false => fm_core::t!(app_list::files::maybe_open),
        };
        jobs.into_iter().chain([files.to_owned()]).collect()
    }
}

pub struct RemoteMenu {
    pub items: Vec<RemoteTarget>,
    pub clicked: Option<Entry>,
    /// 現在是連著的。
    pub live: bool,
    /// 另一欄是同一台主機的資料夾：可以「複製到另一欄」。
    pub copy_other: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    /// 標題列右鍵：顯示或隱藏一欄。
    ShowColumn(fm_core::columns::Column),
    /// 「選取」子選單。
    InvertSelection,
    SelectSameType,
    /// 「說明」選單的四項。
    Manual,
    WhatsNew,
    About,
    Settings,
    /// 「排序方式」。
    SortBy(SortColumn),
    SortDirection(bool),
    /// 「分組方式」。
    Group(Option<GroupBy>),
    /// 收合目前游標所在的那一組。
    CollapseGroup(usize),
    ExpandGroup(usize),
    CollapseAll,
    ExpandAll,
    /// 「所有資料夾都用這個顯示方式」。
    ViewEverywhere,
    /// 使用者的自訂指令（它的編號）。
    Custom(u64),
    /// 側欄：把樹展開到目前的資料夾。
    ExpandToCurrent,
    /// 資源回收筒：放回原位置。
    Restore,
    /// 資源回收筒：清空。
    EmptyBin,
    /// 「新增」裡的文件：0 是文字文件，之後是這台電腦登記的類型。
    NewFile(usize),
    /// 分頁右鍵選單。
    DuplicateTab,
    CloseTab,
    CloseOtherTabs,
    CloseTabsRight,
    Open,
    OpenContaining,
    CalcSize,
    CalcAllSizes,
    StopSizes,
    Cut,
    Copy,
    Paste,
    CopyToOther,
    MoveToOther,
    Rename,
    Recycle,
    NewFolder,
    CopyPath,
    /// 遠端項目下載到「下載」資料夾。
    Download,
    /// 遠端檔案「編輯」。
    EditRemote,
    NewTab,
    NewWindow,
    Pin,
    Terminal,
    OpenWith,
    RunAsAdmin,
    Properties,
    CreateShortcut,
    /// 「傳送到」清單的第幾個。
    SendTo(usize),
    Wallpaper,
    CopyName,
    CopyStem,
    Hash,
    Holders,
    /// 壓縮、解壓、ISO。
    Archive(ArchiveItem),
    /// 找重複、比較、圖片、編碼、分割合併。
    Tool(ToolItem),
    /// 其他程式的項目（清單裡的第幾個）。
    Other(usize),
    /// 其他程式的清單沒讀到，再讀一次。
    RetryOthers,
    /// 網路磁碟、共用的「中斷連線」。
    Disconnect,
    /// 分頁右鍵「找回剛關掉的分頁」。
    ReopenTab,
    /// 「加到暫存籃」。
    AddToShelf,
}

impl MenuCommand {
    /// 只改清單怎麼排：哪一種資料夾都能用。
    fn arranges(self) -> bool {
        matches!(
            self,
            Self::SortBy(_)
                | Self::SortDirection(_)
                | Self::Group(_)
                | Self::CollapseGroup(_)
                | Self::ExpandGroup(_)
                | Self::CollapseAll
                | Self::ExpandAll
                | Self::ViewEverywhere
        )
    }
}

/// 對話框收掉後要回到哪個打字框。
#[derive(Clone, Copy)]
pub(crate) enum TypingIn {
    Address,
    Filter,
}

/// 成功時下面那一行。
pub struct Toast {
    pub text: SharedString,
    pub undo: Option<u64>,
    pub(crate) _task: Task<()>,
}

pub struct Files {
    pub(crate) ops: Option<Arc<dyn FileOps>>,
    pub dialog: Option<Dialog>,
    pub(crate) waiting: VecDeque<Dialog>,
    pub(crate) ai_guard: super::ai_guard::AiGuard,
    /// 對話框打斷前使用者在打字的地方。
    pub(crate) typing_in: Option<TypingIn>,
    pub menu: Option<Menu>,
    /// 功能搜尋框列選單時，選到的 ISO 是不是掛著。
    pub(crate) palette_mounted: bool,
    pub rename: Option<Rename>,
    /// 改名時按了 Tab：做完接著改這一個（欄、項目）。
    pub(crate) rename_next: Option<(u64, fm_core::ops::Target)>,
    /// 改名框畫在哪裡（點在裡面不算「點別處」）。
    pub(crate) rename_box: Rc<Cell<Bounds<Pixels>>>,
    pub preparing: Vec<Preparing>,
    pub running: Vec<Running>,
    /// 放下了、內容還在背景讀的。
    pub receiving: Vec<super::external::Receiving>,
    /// 正在為側欄的「清空資源回收筒」讀清單。
    pub(super) reading_bin: bool,
    /// 關視窗時等接收清乾淨的計時。
    receive_close: Option<Task<()>>,
    receive_timed_out: bool,
    /// 按了「直接關」。
    quitting: bool,
    pub toast: Option<Toast>,
    pub reports: Vec<Report>,
    pub undo: UndoStack,
    /// 各個復原標記會動到的路徑，復原前要先放開監看。
    pub(crate) undo_paths: HashMap<u64, Vec<PathBuf>>,
    /// 剪下還沒貼上的來源與剪貼簿序號。
    pub cut: Option<(HashSet<PathBuf>, u32)>,
    /// 進度清單有沒有展開。
    pub jobs_open: bool,
    /// 等動作做完就關視窗。
    pub closing: bool,
    /// 選了「停止後關閉」：不再開始任何新動作。
    pub(crate) stopping: bool,
    /// 還在等剪貼簿回覆的貼上。
    pub(crate) pasting: usize,
    /// 剛建好、等清單出現就要改名的資料夾。
    pub(crate) new_folder: Option<NewFolder>,
    pub(crate) next_key: u64,
    pub(crate) dialog_focus: FocusHandle,
    pub(crate) menu_focus: FocusHandle,
    pub(crate) clip_task: Option<Task<()>>,
    pub(crate) unfinished_task: Option<Task<()>>,
}

impl Files {
    pub(crate) fn new(ops: Option<Arc<dyn FileOps>>, cx: &mut Context<Main>) -> Self {
        Self {
            ops,
            dialog: None,
            waiting: VecDeque::new(),
            ai_guard: Default::default(),
            typing_in: None,
            menu: None,
            palette_mounted: false,
            rename: None,
            rename_next: None,
            rename_box: Rc::default(),
            preparing: Vec::new(),
            running: Vec::new(),
            receiving: Vec::new(),
            reading_bin: false,
            receive_close: None,
            receive_timed_out: false,
            quitting: false,
            toast: None,
            reports: Vec::new(),
            undo: UndoStack::default(),
            undo_paths: HashMap::new(),
            cut: None,
            jobs_open: false,
            closing: false,
            stopping: false,
            pasting: 0,
            new_folder: None,
            next_key: 0,
            dialog_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            clip_task: None,
            unfinished_task: None,
        }
    }
}

impl Main {
    pub fn can_change_files(&self) -> bool {
        self.files.ops.is_some()
    }

    /// 這一欄的資料夾。
    pub(crate) fn folder_of(&self, pane: u64) -> Option<PathBuf> {
        let location = &self.ws.pane_by_id(pane)?.location;
        path::folder(location).map(Path::to_path_buf)
    }

    /// 已經在關了（等動作做完，或等下載存好）：不再開始新的下載與檔案動作。
    pub(crate) fn closing_started(&self) -> bool {
        self.files.closing || self.files.stopping || self.loads.closing() || self.net.closing
    }

    /// 還有沒做完的檔案動作：進行中、排隊中、檢查中、問使用者中、等剪貼簿。
    pub(crate) fn file_work(&self) -> bool {
        let asking = self
            .files
            .dialog
            .iter()
            .chain(&self.files.waiting)
            .any(|d| {
                matches!(
                    d,
                    Dialog::Confirm { .. }
                        | Dialog::Conflicts { .. }
                        | Dialog::Extension
                        | Dialog::Password(_)
                        | Dialog::Large(_)
                )
            });
        // 「停止後關閉」之後，還沒動手的都不會做了。
        let coming =
            !self.files.stopping && (!self.files.preparing.is_empty() || self.files.pasting > 0);
        let receiving = self.files.receiving.iter().any(|r| !r.cancelled);
        // 整個計畫在步驟之間、停下來問的時候也算還在做事。
        let planning = !self.ai.executing.is_empty();
        !self.files.running.is_empty() || receiving || coming || asking || planning
    }

    /// 能不能開始一個檔案動作；不能就說明。
    pub(crate) fn ready(&mut self, cx: &mut Context<Self>) -> Option<Arc<dyn FileOps>> {
        if self.files.dialog.is_some() {
            return None;
        }
        if self.files.stopping {
            self.say(fm_core::t!(app_list::files::stopping), cx);
            return None;
        }
        if self.closing_started() {
            self.say(closing(), cx);
            return None;
        }
        if self.files.ops.is_none() {
            self.say(unavailable(), cx);
        }
        self.files.ops.clone()
    }

    pub(crate) fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        cx.notify();
    }

    fn selected_targets(&self) -> Vec<Target> {
        let mut targets = fileops::targets(&self.ws.pane().listing);
        // 「最近」裡的遠端資料夾沒有本機路徑，不可以放進剪貼簿。
        targets.retain(|t| !fm_core::site::is_key(&t.path));
        targets
    }

    /// Ctrl+C／Ctrl+X。
    pub fn copy_selection(&mut self, cut: bool, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        // 回收筒裡的檔名沒有意義，複製出去也沒用。
        if (cut || self.active_in_bin()) && self.refused_in_results(cx) {
            return;
        }
        if self.active_remote().is_some() {
            return self.copy_remote(cut, cx);
        }
        let targets = self.selected_targets();
        self.put_on_clipboard(targets, cut, cx);
    }

    /// 搜尋結果只能開啟與複製。
    fn refused_in_results(&mut self, cx: &mut Context<Self>) -> bool {
        let results = self.active_showing_results();
        if results {
            self.say(self.no_changes_here(), cx);
        }
        results
    }

    fn put_on_clipboard(&mut self, mut targets: Vec<Target>, cut: bool, cx: &mut Context<Self>) {
        // 遠端項目的鍵不是本機路徑。
        targets.retain(|t| !fm_core::site::is_key(&t.path));
        let Some(ops) = self.ready(cx) else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        self.net.clip = None;
        let receiver = ops.set_clipboard(targets, cut);
        self.files.clip_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| match result {
                Ok(clip) => main.clipboard_holds(clip, cx),
                Err(error) => main.say(
                    fm_core::t!(app_list::files::clipboard_failed(&error_text(&error))),
                    cx,
                ),
            });
        }));
    }

    fn clipboard_holds(&mut self, clip: Clip, cx: &mut Context<Self>) {
        let count = clip.items.len();
        self.files.cut = clip.cut.then(|| {
            let paths = clip.items.into_iter().map(|t| t.path).collect();
            (paths, clip.sequence)
        });
        let text = if clip.cut {
            fm_core::t!(app_list::files::cut_count(count))
        } else {
            fm_core::t!(app_list::files::copied_count(count))
        };
        self.say(text, cx);
    }

    /// 視窗回到前面時：剪貼簿被別的程式換掉了就不再淡色顯示。
    pub(crate) fn check_cut(&mut self, cx: &mut Context<Self>) {
        let (Some(ops), Some((_, sequence))) = (&self.files.ops, &self.files.cut) else {
            return;
        };
        let (receiver, sequence) = (ops.clipboard(), *sequence);
        self.files.clip_task = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(clip)) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                if clip.is_none_or(|c| c.sequence != sequence) {
                    main.files.cut = None;
                    cx.notify();
                }
            });
        }));
    }

    /// Ctrl+V：貼到按下時所在的資料夾。
    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refused_in_results(cx) {
            return;
        }
        let pane = self.active_id();
        if self.remote_pane(pane).is_some() {
            return self.paste_to_remote(pane, window, cx);
        }
        if let Some(folder) = self.folder_of(pane) {
            self.paste_local(pane, folder, window, cx);
        }
    }

    /// 貼到本機資料夾：Ctrl+V 與右鍵選單走同一條路，以最後一次複製的為準。
    fn paste_local(
        &mut self,
        pane: u64,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.paste_from_remote(pane, folder.clone(), window, cx) {
            self.paste_into(pane, folder, window, cx);
        }
    }

    pub(crate) fn paste_into(
        &mut self,
        pane: u64,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ops) = self.ready(cx) else {
            return;
        };
        // 目的地與當下的選取狀態現在就記下，剪貼簿的回覆晚到也不受影響。
        let empty = Request::Copy {
            items: Vec::new(),
            into: folder.clone(),
        };
        let mut op = self.new_op(pane, empty);
        // 後端照呼叫順序處理剪貼簿：前一個剪下／複製寫完才讀得到。
        let receiver = ops.clipboard();
        self.files.pasting += 1;
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update_in(cx, |main, window, cx| match result {
                Err(_) => {
                    main.files.pasting -= 1;
                    main.say(fm_core::t!(app_list::files::clipboard_unreadable), cx);
                }
                Ok(Ok(Some(clip))) if !clip.items.is_empty() => {
                    main.files.pasting -= 1;
                    let items = clip.items;
                    op.request = if clip.cut {
                        op.paste = Some(clip.sequence);
                        Request::Move {
                            items,
                            into: folder,
                        }
                    } else {
                        Request::Copy {
                            items,
                            into: folder,
                        }
                    };
                    main.submit(op, window, cx);
                }
                Ok(Ok(_)) => {
                    main.files.pasting -= 1;
                    main.paste_virtual(op, folder, window, cx);
                }
                Ok(Err(error)) => {
                    main.files.pasting -= 1;
                    main.say(
                        fm_core::t!(app_list::files::not_pasted(&error_text(&error))),
                        cx,
                    );
                }
            });
            let _ = this.update_in(cx, |main, window, cx| main.close_if_done(window, cx));
        })
        .detach();
    }

    /// Delete：丟資源回收筒，不另外確認。
    pub fn recycle_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 已經在回收筒裡：再刪就是永久刪除（會先問）。
        if self.active_in_bin() {
            return self.ask_purge(window, cx);
        }
        if self.remote_results(self.active_id()) {
            return self.delete_remote(cx);
        }
        if self.refused_in_results(cx) {
            return;
        }
        if self.active_remote().is_some() {
            return self.delete_remote(cx);
        }
        let targets = self.selected_targets();
        self.recycle(self.active_id(), targets, window, cx);
    }

    pub(super) fn recycle(
        &mut self,
        pane: u64,
        items: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() || items.is_empty() {
            return;
        }
        let mut op = self.new_op(pane, Request::Recycle { items });
        op.reveal = false;
        self.submit(op, window, cx);
    }

    pub fn refuse_permanent_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_in_bin() {
            return self.ask_purge(window, cx);
        }
        // 遠端沒有資源回收筒，本來就是永久刪除（會先問）。
        if self.active_remote().is_some() {
            return self.delete_remote(cx);
        }
        self.say(fm_core::t!(app_list::files::no_permanent_delete), cx);
    }

    /// Ctrl+Shift+N。
    pub fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refused_in_results(cx) {
            return;
        }
        let pane = self.active_id();
        if self.remote_pane(pane).is_some() {
            return self.new_remote_folder(window, cx);
        }
        let Some(parent) = self.folder_of(pane) else {
            return;
        };
        if self.ready(cx).is_none() {
            return;
        }
        let mut names: Vec<_> = self.ws.pane().listing.all_names().cloned().collect();
        // 上一個「新增資料夾」可能還沒出現在清單上。
        names.extend(self.pending_folder_names(&parent));
        let name = fileops::free_folder_name(&names);
        let op = self.new_op(pane, Request::CreateFolder { parent, name });
        self.submit(op, window, cx);
    }

    /// 「新增 ▸」的文件：建好直接改名。
    pub fn new_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.refused_in_results(cx) {
            return;
        }
        let pane = self.active_id();
        let Some(parent) = self.folder_of(pane) else {
            return;
        };
        let (kind, extension, template) = match index.checked_sub(1) {
            None => (
                fm_core::t!(app_list::files::text_document).to_owned(),
                ".txt".to_owned(),
                NewTemplate::Empty,
            ),
            Some(at) => match self.new_types.get(at) {
                Some(t) => (t.label.clone(), t.extension.clone(), t.template.clone()),
                None => return,
            },
        };
        if self.ready(cx).is_none() {
            return;
        }
        let mut names: Vec<_> = self.ws.pane().listing.all_names().cloned().collect();
        names.extend(self.pending_folder_names(&parent));
        let name = fileops::free_file_name(&names, &kind, &extension);
        let request = Request::CreateFile {
            parent,
            name,
            template,
        };
        let op = self.new_op(pane, request);
        self.submit(op, window, cx);
    }

    /// 這台電腦登記的新文件類型，第一次打開「新增」時問一次。
    pub(crate) fn load_new_types(&mut self, cx: &mut Context<Self>) {
        if self.new_types_asked {
            return;
        }
        self.new_types_asked = true;
        let reply = self.backend.new_file_types();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(found)) = reply.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                main.new_types = found;
                cx.notify();
            });
        })
        .detach();
    }

    /// Ctrl+Z。
    pub fn undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, token)) = self.files.undo.top() else {
            return;
        };
        let id = token.id;
        self.undo(id, window, cx);
    }

    /// 還有事沒做完時復原，拿掉的可能是更早的那一件。
    pub(super) fn must_wait_before_undo(&self, order: u64) -> bool {
        let undoing = |r: &Running| r.op.is_undo();
        self.files.preparing.iter().any(|p| p.ai.is_none())
            || self.files.pasting > 0
            || self.files.running.iter().any(undoing)
            || self.newer_job_than(order)
    }

    pub fn undo(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready(cx).is_none() {
            return;
        }
        let Some((order, token)) = self.files.undo.take(id) else {
            return;
        };
        if self.must_wait_before_undo(order) {
            self.files.undo.push(order, token);
            self.say(fm_core::t!(app_list::files::wait_before_undo), cx);
            return;
        }
        if self
            .files
            .toast
            .as_ref()
            .is_some_and(|t| t.undo == Some(id))
        {
            self.files.toast = None;
        }
        let pane = self.active_id();
        let mut op = self.new_op(pane, Request::Undo(token.clone()));
        op.reveal = false;
        op.undo = Some((order, token));
        self.submit(op, window, cx);
    }

    /// 工具列與 Ctrl+Z 會復原哪一個。
    pub fn next_undo(&self) -> Option<&UndoToken> {
        self.files.undo.top().map(|(_, token)| token)
    }

    /// 在目前選取上打開右鍵選單。`clicked` 是點到的那一個。
    pub(crate) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        clicked: Option<(PathBuf, EntryKind)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.build_menu(at, clicked, false, window, cx);
    }

    /// 按在空白處的那個選單，但不動目前的選取（功能搜尋框用）。
    pub(crate) fn open_blank_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.build_menu(at, None, true, window, cx);
    }

    fn build_menu(
        &mut self,
        at: Point<Pixels>,
        clicked: Option<(PathBuf, EntryKind)>,
        blank: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() || self.results_stale(self.active_id()) {
            return;
        }
        let pane = self.ws.pane();
        let tab = self.ws.tab();
        let other = &tab.panes[1 - tab.active];
        let other_shown = tab.dual && !self.showing_results(other.id);
        let remote = self
            .remote_selection(pane.id)
            .map(|(at, items)| RemoteMenu {
                items: if blank { Vec::new() } else { items },
                clicked: clicked
                    .as_ref()
                    .and_then(|(path, _)| pane.listing.row_of_path(path))
                    .and_then(|row| pane.listing.entry(row))
                    .cloned(),
                live: self.net.live.contains(&at),
                copy_other: other_shown
                    && self.remote_folder(other.id).is_some_and(|(to, _)| to == at),
            });
        let other_remote = other_shown && self.remote_folder(other.id).is_some();
        // 打開的那一刻就要知道：「貼上」晚一點才插進來會讓下面的列移位。
        let can_paste = self
            .files
            .ops
            .as_ref()
            .is_some_and(|ops| ops.has_clipboard());
        // 本機分頁選到的項目；遠端與搜尋結果用不到。
        let chosen: Vec<_> = if blank || remote.is_some() || self.showing_results(pane.id) {
            Vec::new()
        } else {
            pane.listing
                .selected_entries()
                .filter(|e| e.remote.is_none() && !fm_core::site::is_key(&e.location))
                .collect()
        };
        let optical = matches!(
            &chosen[..],
            // 只有退得掉的（掛載的 ISO、USB 裝置、記憶卡）。
            [drive] if drive.kind == EntryKind::Drive && self.ejectable(&drive.location)
        );
        let items: Vec<_> = chosen
            .into_iter()
            .map(|e| (e.location.clone(), e.kind))
            .collect();
        let iso = match &items[..] {
            [(path, EntryKind::File)] if self.archive_menu && menu::is_iso(path) => {
                self.iso_mounted(path)
            }
            _ => None,
        };
        let mount = iso.map(|receiver| {
            cx.spawn(async move |this, cx| {
                let Ok(Ok(found)) = receiver.recv().await else {
                    return;
                };
                let _ = this.update(cx, |main, cx| {
                    if let Some(menu) = &mut main.files.menu {
                        menu.mounted = found.is_some();
                        cx.notify();
                    }
                });
            })
        });
        let menu = Menu {
            at,
            pane: pane.id,
            targets: match blank {
                true => Vec::new(),
                false => fileops::targets(&pane.listing),
            },
            clicked,
            folder: path::folder(&pane.location).map(Path::to_path_buf),
            other: path::folder(&other.location)
                .filter(|_| other_shown)
                .map(Path::to_path_buf),
            dual: tab.dual,
            can_paste,
            results: self.showing_results(pane.id),
            picked_folders: match blank {
                true => Vec::new(),
                false => self.folders_here(false),
            },
            all_folders: self.folders_here(true),
            remote,
            other_remote,
            items,
            optical,
            mounted: false,
            _mount: mount,
            side: None,
            extended: window.modifiers().shift,
            shell: self.shell.is_some(),
            nav: MenuNav::default(),
        };
        self.files.menu = Some(menu);
        self.files.menu_focus.focus(window, cx);
        cx.notify();
    }

    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drop_menu() {
            self.focus_pane(window, cx);
        }
    }

    /// 沒有執行任何項目就收掉選單：外掛可能開著檔案，一併放掉。
    fn drop_menu(&mut self) -> bool {
        let open = self.files.menu.take().is_some();
        if open && let Some(others) = &self.shell_menu {
            others.release();
        }
        open
    }

    /// 選單項目能不能按。
    pub fn menu_enabled(&self, menu: &Menu, command: MenuCommand) -> bool {
        use MenuCommand::*;
        if let Some(side) = &menu.side {
            return self.side_enabled(side, command);
        }
        let change = self.can_change_files();
        let some = !menu.targets.is_empty();
        // 只動選取，搜尋結果、「最近」、遠端、回收筒都可以。
        if matches!(command, InvertSelection | SelectSameType) {
            let pane = self.ws.pane_by_id(menu.pane);
            return command == InvertSelection
                || pane.is_some_and(|p| p.listing.selected_count() > 0);
        }
        // 資源回收筒只能還原與永久刪除。
        if self.in_bin(menu.pane) && !command.arranges() {
            return match command {
                Restore | Recycle => change && some,
                EmptyBin => self.can_empty_bin(menu.pane),
                _ => false,
            };
        }
        // 暫存籃只記位置：本機、搜尋結果、遠端都可以；磁碟機不收。
        if command == AddToShelf {
            return match &menu.remote {
                Some(remote) => !remote.items.is_empty(),
                None => {
                    some && !menu.items.iter().any(|(_, kind)| *kind == EntryKind::Drive)
                        && menu.targets.iter().any(|t| !fm_core::site::is_key(&t.path))
                }
            };
        }
        let below = self.remote_results(menu.pane);
        // 排序與分組只動畫面，結果與「最近」也可以用。遠端搜尋結果另外可以下載、改名、刪除。
        if menu.results
            && !command.arranges()
            && !matches!(command, Open | OpenContaining | Copy | CopyPath)
            && !(below && matches!(command, Download | Rename | Recycle))
        {
            return false;
        }
        let shell = menu.shell;
        let file = menu
            .single()
            .filter(|(_, kind)| *kind == EntryKind::File)
            .map(|(path, _)| path);
        if command.arranges() {
            return true;
        }
        // 「最近」裡的遠端項目沒有本機路徑：開所在資料夾、複製都不能（遠端搜尋結果可以）。
        let key = |path: &Path| fm_core::site::is_key(path) && !below;
        if command == OpenContaining && menu.clicked.as_ref().is_some_and(|(p, _)| key(p))
            || command == Copy && menu.results && some && menu.targets.iter().all(|t| key(&t.path))
        {
            return false;
        }
        // 「最近」本身不是路徑：沒選東西時沒有路徑可以複製。
        if command == CopyPath && !some && menu.clicked.is_none() && self.in_recent(menu.pane) {
            return self.finder.results.contains_key(&menu.pane);
        }
        if let Some(remote) = &menu.remote {
            let some = remote.live && !remote.items.is_empty();
            let folder = remote.live && self.remote_folder(menu.pane).is_some();
            return match command {
                Open | OpenContaining => remote.clicked.is_some(),
                CopyPath => true,
                CalcSize => some && remote.items.iter().any(|i| i.kind == RemoteKind::Folder),
                StopSizes => self.sizes.running(),
                Copy => some,
                Cut => some && !menu.results,
                Paste => folder && !menu.results && (menu.can_paste || self.net.clip.is_some()),
                CopyToOther => some && (menu.other.is_some() || remote.copy_other),
                MoveToOther => false,
                Rename => some && remote.items.len() == 1,
                Recycle => some,
                NewFolder => folder,
                Download => some,
                EditRemote => some && self.edits.store.is_some(),
                Terminal => {
                    remote.live
                        && self.shell.is_some()
                        && self.ssh_place(menu.pane, remote).is_some()
                }
                _ => false,
            };
        }
        match command {
            Download | Manual | WhatsNew | About | Settings | ExpandToCurrent | Restore
            | EmptyBin | AddToShelf | EditRemote | ShowColumn(_) => false,
            DuplicateTab | CloseTab | CloseOtherTabs | CloseTabsRight | ReopenTab => false,
            SortBy(_) | SortDirection(_) | Group(_) | CollapseGroup(_) | ExpandGroup(_)
            | CollapseAll | ExpandAll | ViewEverywhere => true,
            NewFile(_) => change && menu.folder.is_some(),
            // 出現與否在列清單時就決定了。
            Custom(_) => shell,
            Open | OpenContaining => menu.clicked.is_some(),
            // 上面已經回答了。
            InvertSelection | SelectSameType => true,
            CopyPath => true,
            CalcSize => !menu.picked_folders.is_empty(),
            CalcAllSizes => !menu.all_folders.is_empty(),
            StopSizes => self.sizes.running(),
            Cut | Copy | Recycle => change && some,
            Rename => change && some,
            Paste => change && menu.folder.is_some() && (menu.can_paste || self.net.clip.is_some()),
            CopyToOther => change && some && menu.other.is_some() || some && menu.other_remote,
            MoveToOther => change && some && menu.other.is_some(),
            NewFolder => change && menu.folder.is_some(),
            NewTab | Pin => menu.single_folder().is_some(),
            NewWindow => shell && menu.single_folder().is_some(),
            Terminal => shell && menu.place().is_some(),
            OpenWith => shell && file.is_some(),
            RunAsAdmin => shell && file.is_some_and(menu::is_program),
            Properties => shell && !menu.described().is_empty(),
            CreateShortcut => shell && change && some,
            SendTo(index) => {
                let listed =
                    matches!(&menu.nav.send_to, Some(SendList::Ready(l)) if index < l.len());
                shell && change && some && listed
            }
            Wallpaper => shell && file.is_some_and(menu::is_picture),
            Hash | Holders => shell && file.is_some(),
            CopyName | CopyStem => menu
                .copied()
                .iter()
                .any(|(path, _)| path.file_name().is_some()),
            Archive(item) => self.archive_menu && self.archive_enabled(menu, item),
            Other(index) => menu.nav.others_item(index).is_some_and(|i| i.enabled),
            RetryOthers => true,
            Disconnect => menu
                .single()
                .is_some_and(|(path, _)| self.network_place(path)),
            Tool(item) => self.tool_enabled(menu, item),
        }
    }

    /// 工具項目什麼時候出現（只看種類與副檔名，不讀檔）。
    fn tool_enabled(&self, menu: &Menu, item: ToolItem) -> bool {
        if self.tools.is_none() || menu.remote.is_some() {
            return false;
        }
        let change = self.can_change_files();
        let files =
            !menu.items.is_empty() && menu.items.iter().all(|(_, kind)| *kind == EntryKind::File);
        let one = menu
            .single()
            .filter(|(_, kind)| *kind == EntryKind::File)
            .map(|(path, _)| path);
        let readable = |path: &Path| {
            path.extension()
                .is_some_and(|e| ImageKind::readable(&e.to_string_lossy()))
        };
        match item {
            ToolItem::Largest => {
                if menu.items.is_empty() {
                    menu.folder.is_some()
                } else {
                    menu.items.iter().all(|(_, kind)| *kind != EntryKind::File)
                }
            }
            ToolItem::Duplicates => {
                if menu.items.is_empty() {
                    menu.folder.is_some()
                } else {
                    menu.items.len() > 1 || menu.single_folder().is_some()
                }
            }
            ToolItem::CompareFolders => menu.dual && self.both_folders().is_some(),
            ToolItem::CompareFiles => files && menu.items.len() == 2,
            ToolItem::Images => {
                change && files && menu.items.iter().all(|(path, _)| readable(path))
            }
            ToolItem::Encoding => change && one.is_some_and(|p| maybe_text(p) && !is_part(p)),
            ToolItem::Split => change && one.is_some_and(|p| !is_part(p)),
            ToolItem::Join => change && one.is_some_and(is_part),
        }
    }

    /// 壓縮、解壓、ISO 的項目什麼時候能用（看種類與副檔名）。
    fn archive_enabled(&self, menu: &Menu, item: ArchiveItem) -> bool {
        use ArchiveItem::*;
        let change = self.can_change_files();
        let engine = self.archives.is_some();
        let discs = self.discs.is_some();
        let archives = !menu.targets.is_empty()
            && menu.targets.len() == menu.items.len()
            && menu
                .items
                .iter()
                .all(|(path, kind)| *kind == EntryKind::File && menu::is_archive(path));
        let one = archives && menu.items.len() == 1;
        let iso = menu
            .single()
            .is_some_and(|(path, kind)| kind == EntryKind::File && menu::is_iso(path));
        match item {
            ExtractSmart | ExtractHere | ExtractNamed => {
                engine && change && one && menu.folder.is_some()
            }
            ExtractChoose => engine && change && one,
            ExtractEach => engine && change && archives && menu.items.len() > 1,
            ExtractOther => engine && change && one && menu.other.is_some(),
            Browse => engine && one,
            CompressNamed | CompressAsk => {
                engine && change && !menu.targets.is_empty() && menu.folder.is_some()
            }
            Mount => discs && iso && !menu.mounted,
            UnpackIso => engine && change && iso && menu.folder.is_some(),
            OpenDisc => discs && iso && menu.mounted,
            Eject => discs && iso && menu.mounted || menu.optical,
        }
    }

    pub fn run_menu(&mut self, command: MenuCommand, window: &mut Window, cx: &mut Context<Self>) {
        let enabled = self.files.menu.as_ref().is_some_and(|m| {
            self.menu_enabled(m, command) && (m.side.is_some() || !self.results_stale(m.pane))
        });
        if !enabled {
            return;
        }
        // 重試不關選單。
        if command == MenuCommand::RetryOthers {
            return self.retry_others(cx);
        }
        let Some(menu) = self.files.menu.take() else {
            return;
        };
        // 外掛可能開著檔案：要改名、刪除、退出之前先放掉。
        if !matches!(command, MenuCommand::Other(_))
            && let Some(others) = &self.shell_menu
        {
            others.release();
        }
        self.focus_pane(window, cx);
        let pane = menu.pane;
        if command == MenuCommand::AddToShelf {
            match (menu.remote, self.remote_pane(pane)) {
                (Some(remote), Some(site)) => self.shelf_add_remote(site, remote.items, window, cx),
                _ => {
                    let paths = menu.targets.into_iter().map(|t| t.path).collect();
                    self.shelf_add_paths(paths, window, cx);
                }
            }
            return;
        }
        if let Some(side) = menu.side {
            return self.run_side_menu(command, side, window, cx);
        }
        if !command.arranges()
            && !matches!(
                command,
                MenuCommand::InvertSelection | MenuCommand::SelectSameType
            )
            && let Some(remote) = menu.remote
        {
            return self.run_remote_menu(command, pane, remote, window, cx);
        }
        // 另一欄是遠端：上傳。
        if command == MenuCommand::CopyToOther && menu.other_remote {
            let other = self.ws.tab().panes.iter().find(|p| p.id != pane);
            if let Some((at, into)) = other.and_then(|p| self.remote_folder(p.id)) {
                let items = menu.targets.into_iter().map(|t| t.path).collect();
                self.upload(items, at, into, cx);
            }
            return;
        }
        match command {
            MenuCommand::Download
            | MenuCommand::EditRemote
            | MenuCommand::ShowColumn(_)
            | MenuCommand::RetryOthers => {}
            MenuCommand::SortBy(column) => {
                let descending = self.ws.pane().listing.sort().descending;
                self.set_order(Sort { column, descending }, cx);
            }
            MenuCommand::SortDirection(descending) => {
                let column = self.ws.pane().listing.sort().column;
                self.set_order(Sort { column, descending }, cx);
            }
            MenuCommand::Group(group) => self.set_group(group, cx),
            MenuCommand::InvertSelection => self.invert_selection(cx),
            MenuCommand::SelectSameType => self.select_same_type(cx),
            MenuCommand::CollapseGroup(index) => self.set_collapsed(index, true, cx),
            MenuCommand::ExpandGroup(index) => self.set_collapsed(index, false, cx),
            MenuCommand::CollapseAll => self.set_all_collapsed(true, cx),
            MenuCommand::ExpandAll => self.set_all_collapsed(false, cx),
            MenuCommand::ViewEverywhere => self.use_view_everywhere(cx),
            MenuCommand::NewFile(index) => self.new_file(index, window, cx),
            // 只在「說明」選單上，走 `run_side_menu`。
            MenuCommand::Manual
            | MenuCommand::WhatsNew
            | MenuCommand::About
            | MenuCommand::Settings => {}
            MenuCommand::ExpandToCurrent => {}
            MenuCommand::Restore => self.restore_selection(window, cx),
            MenuCommand::EmptyBin => self.ask_empty_bin(window, cx),
            // 只在分頁的選單上，同上。
            MenuCommand::DuplicateTab
            | MenuCommand::CloseTab
            | MenuCommand::CloseOtherTabs
            | MenuCommand::CloseTabsRight
            | MenuCommand::ReopenTab
            | MenuCommand::AddToShelf => {}
            MenuCommand::Disconnect => {
                if let Some((path, _)) = menu.single() {
                    self.ask_disconnect(path.to_path_buf(), window, cx);
                }
            }
            MenuCommand::Other(index) => {
                if let Some((token, item)) = menu.nav.others_command(index) {
                    self.run_other(token, item, cx);
                }
            }
            MenuCommand::NewTab => {
                if let Some(folder) = menu.single_folder() {
                    self.open_in_new_tab(Location::Folder(folder.into()), cx);
                }
            }
            MenuCommand::NewWindow => {
                if let Some(folder) = menu.single_folder() {
                    let at = window.bounds().origin;
                    self.open_window(folder, (at.x.into(), at.y.into()), cx);
                }
            }
            MenuCommand::Pin => {
                if let Some(folder) = menu.single_folder() {
                    self.settings.toggle_pin(&Location::Folder(folder.into()));
                    self.save_soon(cx);
                    cx.notify();
                }
            }
            MenuCommand::Terminal => {
                if let Some(folder) = menu.place() {
                    self.open_terminal(folder, cx);
                }
            }
            MenuCommand::OpenWith => {
                if let Some((file, _)) = menu.single() {
                    self.open_with(file, cx);
                }
            }
            MenuCommand::RunAsAdmin => {
                if let Some((file, _)) = menu.single() {
                    self.run_as_admin(file, cx);
                }
            }
            MenuCommand::Custom(id) => self.run_custom(id, &menu, cx),
            MenuCommand::Properties => self.show_properties(menu.described(), cx),
            MenuCommand::CreateShortcut => {
                let items = menu.targets.into_iter().map(|t| t.path).collect();
                self.create_shortcuts(items, cx);
            }
            MenuCommand::SendTo(index) => {
                if let Some(SendList::Ready(list)) = menu.nav.send_to
                    && let Some(target) = list.into_iter().nth(index)
                {
                    let items = menu.targets.into_iter().map(|t| t.path).collect();
                    self.send_to(target, items, cx);
                }
            }
            MenuCommand::Wallpaper => {
                if let Some((file, _)) = menu.single() {
                    self.set_wallpaper(file, cx);
                }
            }
            MenuCommand::CopyName => self.copy_names(menu.copied(), false, cx),
            MenuCommand::CopyStem => self.copy_names(menu.copied(), true, cx),
            MenuCommand::Hash => {
                if let Some((file, _)) = menu.single() {
                    self.show_hash(file.to_path_buf(), window, cx);
                }
            }
            MenuCommand::Holders => {
                if let Some((file, _)) = menu.single() {
                    self.show_holders(file.to_path_buf(), window, cx);
                }
            }
            MenuCommand::Tool(item) => {
                let items = menu.items.iter().map(|(path, _)| path.clone()).collect();
                self.run_tool(item, pane, items, menu.folder, window, cx);
            }
            MenuCommand::Archive(item) => {
                let request = ArchiveRequest {
                    item,
                    pane,
                    name: menu.archive_name(),
                    sources: menu.items.into_iter().map(|(path, _)| path).collect(),
                    folder: menu.folder,
                    other: menu.other,
                };
                self.run_archive(request, menu.targets, window, cx);
            }
            MenuCommand::Open => {
                if let Some((path, kind)) = menu.clicked {
                    // 「最近」裡的遠端項目沒有本機路徑，照它記的位置走。
                    if let Some(location) = self.recent_remote(&path)
                        && self.in_recent(menu.pane)
                    {
                        return self.go(location, window, cx);
                    }
                    match kind {
                        EntryKind::File => self.open_file(path, cx),
                        _ => self.open_folder(path, window, cx),
                    }
                }
            }
            MenuCommand::OpenContaining => {
                if let Some((path, _)) = menu.clicked {
                    self.open_containing(path, window, cx);
                }
            }
            MenuCommand::CalcSize => self.measure_folders(menu.picked_folders, cx),
            MenuCommand::CalcAllSizes => self.measure_folders(menu.all_folders, cx),
            MenuCommand::StopSizes => self.stop_measuring(cx),
            MenuCommand::Cut => self.put_on_clipboard(menu.targets, true, cx),
            MenuCommand::Copy => self.put_on_clipboard(menu.targets, false, cx),
            MenuCommand::Paste => {
                if let Some(folder) = menu.folder {
                    self.paste_local(pane, folder, window, cx);
                }
            }
            MenuCommand::CopyToOther | MenuCommand::MoveToOther => {
                if let Some(into) = menu.other.filter(|_| self.ready(cx).is_some()) {
                    let items = menu.targets;
                    let request = if command == MenuCommand::CopyToOther {
                        Request::Copy { items, into }
                    } else {
                        Request::Move { items, into }
                    };
                    let mut op = self.new_op(pane, request);
                    op.reveal = false;
                    self.submit(op, window, cx);
                }
            }
            MenuCommand::Rename => match &menu.targets[..] {
                [target] => self.begin_rename(pane, target.clone(), window, cx),
                _ => self.open_batch(pane, menu.targets, window, cx),
            },
            MenuCommand::Recycle if self.in_bin(pane) => self.ask_purge(window, cx),
            MenuCommand::Recycle => self.recycle(pane, menu.targets, window, cx),
            MenuCommand::NewFolder => self.new_folder(window, cx),
            MenuCommand::CopyPath if self.in_recent(menu.pane) => self.copy_path(cx),
            MenuCommand::CopyPath => {
                // 磁碟機與共用資料夾不在 `targets` 裡，複製它們自己的路徑（跟 Ctrl+Shift+C 一樣）。
                let paths = if menu.results {
                    menu.targets.iter().map(|t| t.path.clone()).collect()
                } else {
                    menu.items.iter().map(|(path, _)| path.clone()).collect()
                };
                self.copy_paths(paths, menu.folder, cx);
            }
        }
    }

    fn run_remote_menu(
        &mut self,
        command: MenuCommand,
        pane: u64,
        menu: RemoteMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            MenuCommand::Open => {
                if let Some(entry) = menu.clicked {
                    self.open_remote(&entry, window, cx);
                }
            }
            MenuCommand::Download => self.ask_fetch(menu.items, window, cx),
            MenuCommand::EditRemote => self.edit_remote(menu.items, cx),
            MenuCommand::Cut => self.copy_remote(true, cx),
            MenuCommand::Copy => self.copy_remote(false, cx),
            MenuCommand::Paste => self.paste_to_remote(pane, window, cx),
            MenuCommand::CopyToOther => {
                let other = self.ws.tab().panes.iter().find(|p| p.id != pane);
                if let (Some(other), Some(at)) = (other.map(|p| p.id), self.remote_pane(pane)) {
                    self.send_to_pane(false, menu.items, at, other, cx);
                }
            }
            MenuCommand::Rename => self.rename_remote(window, cx),
            MenuCommand::Terminal => {
                if let Some((site, folder)) = self.ssh_place(pane, &menu) {
                    self.open_ssh_terminal(&site, &folder, cx);
                }
            }
            MenuCommand::Recycle => self.delete_remote(cx),
            MenuCommand::CalcSize => self.measure_remote(pane, &menu.items, cx),
            MenuCommand::StopSizes => self.stop_measuring(cx),
            MenuCommand::OpenContaining => {
                if let Some(entry) = menu.clicked {
                    self.open_containing(entry.location, window, cx);
                }
            }
            MenuCommand::NewFolder => self.new_remote_folder(window, cx),
            MenuCommand::CopyPath => {
                let paths: Vec<_> = menu.items.into_iter().map(|i| i.path).collect();
                self.copy_remote_paths(&paths, cx);
            }
            _ => {}
        }
    }

    /// 開啟程式時列出上次沒做完的。
    pub(crate) fn load_unfinished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ops) = &self.files.ops else {
            return;
        };
        let receiver = ops.unfinished();
        self.files.unfinished_task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update_in(cx, |main, window, cx| match result {
                Ok(list) if !list.is_empty() => {
                    main.show_dialog(Dialog::Unfinished(list), window, cx);
                }
                Ok(_) => {}
                Err(error) => main.say(
                    fm_core::t!(app_list::files::journal_unreadable(&error_text(&error))),
                    cx,
                ),
            });
        }));
    }

    pub fn dismiss_unfinished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Unfinished(list)) = &self.files.dialog
            && let Some(ops) = &self.files.ops
        {
            for item in list {
                // 不用等回覆；沒記成功的話下次會再列一次。
                drop(ops.dismiss(&item.id));
            }
        }
        self.end_dialog(window, cx);
    }

    /// 一次只問一件，其餘排隊。
    pub(crate) fn show_dialog(
        &mut self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() {
            self.files.waiting.push_back(dialog);
            return;
        }
        let ai = self.by_ai(&dialog);
        if ai && self.ai_quiet(cx).is_some() {
            self.files.waiting.push_back(dialog);
            self.show_held_later(window, cx);
            return;
        }
        self.note_typing(window, cx);
        self.drop_menu();
        let input = dialog.first_input();
        self.files.dialog = Some(dialog);
        self.files.dialog_focus.focus(window, cx);
        if let Some(input) = input {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        if ai {
            self.restart_arming(window, cx);
        }
        cx.notify();
    }

    /// 對話框要搶焦點之前記下打字的地方。焦點已經在對話框上（接著問下一件）就沿用。
    fn note_typing(&mut self, window: &Window, cx: &App) {
        if self.address.focus_handle(cx).is_focused(window) {
            self.files.typing_in = Some(TypingIn::Address);
        } else if self.filter.focus_handle(cx).is_focused(window) {
            self.files.typing_in = Some(TypingIn::Filter);
        } else if self.list_focused(window) {
            self.files.typing_in = None;
        }
    }

    /// 收掉目前的對話框，換下一個。
    pub(crate) fn end_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Dialog> {
        let ended = self.files.dialog.take();
        if ended.as_ref().is_some_and(|d| self.by_ai(d)) {
            self.quiet_after_ai(cx);
        }
        self.next_dialog(window, cx);
        cx.notify();
        ended
    }

    /// 換下一個排著的對話框。AI 的視窗要停一下才輪到，使用者自己的不用等。
    pub(crate) fn next_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let quiet = self.ai_quiet(cx).is_some();
        let at = self
            .files
            .waiting
            .iter()
            .position(|d| !(quiet && self.by_ai(d)));
        match at.and_then(|at| self.files.waiting.remove(at)) {
            Some(next) => self.show_dialog(next, window, cx),
            None => {
                self.focus_back(window, cx);
                self.show_held_later(window, cx);
            }
        }
    }

    /// 最後一個對話框收掉了：回到原本輸入的地方。
    fn focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.files.typing_in.take() {
            Some(TypingIn::Address) => {
                // 失去焦點時網址框收起來了；打的字還在。
                self.address_editing = true;
                self.address.update(cx, |input, cx| input.focus(window, cx));
            }
            Some(TypingIn::Filter) => {
                self.filter.update(cx, |input, cx| input.focus(window, cx));
            }
            // 改名改到一半被對話框打斷：回到框裡。
            None if self.rename_on_screen()
                && self.files.rename.as_ref().is_some_and(|r| !r.busy) =>
            {
                self.focus_rename_box(window, cx);
            }
            None => self.focus_pane(window, cx),
        }
    }

    /// Esc 或「取消」：什麼都不做。
    pub fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.files.dialog {
            Some(Dialog::Extension) => self.answer_extension(false, window, cx),
            Some(Dialog::Closing | Dialog::ClosingDownloads | Dialog::ClosingRemote) => {
                self.stay(window, cx);
            }
            Some(Dialog::Ask(form)) => {
                let ask = form.ask;
                if let Some(mut closed) = self.end_dialog(window, cx) {
                    Self::wipe_dialog(&mut closed, window, cx);
                }
                self.net.send(Command::Answer {
                    ask,
                    answer: Answer::Cancel,
                });
            }
            Some(Dialog::Net(_)) => {
                if let Some(Dialog::Net(dialog)) = self.end_dialog(window, cx) {
                    self.abandon_job(dialog.job(), cx);
                }
            }
            Some(Dialog::JobAsk(_)) => self.answer_job(false, window, cx),
            Some(Dialog::Command(_)) => self.back_to_settings(window, cx),
            Some(Dialog::AiConfirm(_)) => self.confirm_ai(false, window, cx),
            Some(Dialog::AiAsk(_)) => self.answer_ai_ask(false, window, cx),
            Some(Dialog::AiPlan(_)) => self.answer_plan(false, window, cx),
            // 沒挑就照 Windows，之後不再問。
            Some(Dialog::AskLanguage) => {
                self.choose_language(fm_core::i18n::Language::System, window, cx);
            }
            Some(_) => {
                let mut closed = self.end_dialog(window, cx);
                if let Some(dialog) = &mut closed {
                    Self::wipe_dialog(dialog, window, cx);
                }
                match closed {
                    Some(Dialog::Confirm { op, .. } | Dialog::Conflicts { op, .. }) => {
                        self.abandon(op);
                    }
                    Some(Dialog::Password(form)) => self.abandon(form.op),
                    Some(Dialog::Large(form)) => self.abandon(form.op),
                    _ => {}
                }
                self.close_if_done(window, cx);
            }
            None => {}
        }
    }

    /// 「不關了」或 Esc：之前選的「等它做完」「停止後關閉」都收回，之後照常使用。
    fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disc_close = None;
        self.disc_close_timed_out = false;
        self.files.closing = false;
        self.files.stopping = false;
        self.net.closing = false;
        self.net.saved = false;
        self.loads.closing = false;
        self.loads.saved = false;
        self.files.waiting.retain(|d| {
            !matches!(
                d,
                Dialog::Closing | Dialog::ClosingDownloads | Dialog::ClosingRemote
            )
        });
        self.end_dialog(window, cx);
    }

    /// 回傳視窗可不可以現在關。
    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settings_closing {
            return false;
        }
        if !self.file_work() {
            if matches!(self.files.dialog, Some(Dialog::Browse(_) | Dialog::Pack(_))) {
                self.cancel_dialog(window, cx);
            }
            if self.wait_for_disc(window, cx) || self.wait_for_receiving(window, cx) {
                self.files.closing = true;
                return false;
            }
            if !self.may_close_remote(window, cx) || !self.may_close_downloads(window, cx) {
                return false;
            }
            self.ai_fetch_closing();
            return self.close_after_saving(window, false, cx);
        }
        let asking = matches!(self.files.dialog, Some(Dialog::Closing));
        if !asking {
            // 插到最前面；原本在問的事等一下再問。
            if let Some(current) = self.files.dialog.take() {
                self.files.waiting.push_front(current);
            }
            self.show_dialog(Dialog::Closing, window, cx);
        }
        false
    }

    /// `stop`：先請所有動作停下來。兩種都是等結果回來才關。
    pub fn close_when_done(&mut self, stop: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.files.closing = true;
        if stop {
            self.stop_everything(window, cx);
        } else {
            self.resume_everything(cx);
        }
        self.end_dialog(window, cx);
        self.files.jobs_open = true;
        self.close_if_done(window, cx);
    }

    /// 「等它做完」：暫停中的自己不會做完，全部繼續。
    fn resume_everything(&mut self, cx: &mut Context<Self>) {
        let local: Vec<u64> = self.files.running.iter().map(|r| r.key).collect();
        for key in local {
            self.pause_job(key, false, cx);
        }
        let paused: Vec<u64> = self
            .net
            .jobs
            .iter()
            .filter(|j| j.paused)
            .map(|j| j.id)
            .collect();
        for id in paused {
            self.pause_transfer(id, false, cx);
        }
    }

    /// 先擋住還在檢查與還在問的，再停進行中與排隊的。
    fn stop_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 下面會直接丟掉視窗：框裡打到一半的密碼先清掉。
        self.wipe_secrets(window, cx);
        self.files.stopping = true;
        self.cancel_ai_confirms(window, cx);
        let plans: Vec<u64> = self.ai.executing.iter().map(|e| e.id()).collect();
        for id in plans {
            self.stop_plan(id, window, cx);
        }
        // 丟掉 Receiver，後端停止檢查。還沒動手的復原標記放回去（之後可能又不關了）。
        for check in std::mem::take(&mut self.files.preparing) {
            if let Some((order, token)) = check.undo {
                self.files.undo.push(order, token);
            }
            // AI 的工作要結案，等它的人（整個計畫）才會往下收尾。
            if let Some(job) = check.ai {
                job.finish_cancelled(None);
            }
        }
        for dialog in std::mem::take(&mut self.files.waiting) {
            match dialog {
                Dialog::Confirm { op, .. } | Dialog::Conflicts { op, .. } => self.abandon(op),
                Dialog::Password(form) => self.abandon(form.op),
                Dialog::Large(form) => self.abandon(form.op),
                // 進行中的下面一起取消；還沒開始的視窗直接收掉。
                Dialog::Extension
                | Dialog::JobAsk(_)
                | Dialog::AiConfirm(_)
                | Dialog::AiAsk(_)
                | Dialog::AiPlan(_)
                | Dialog::Where(_)
                | Dialog::Pack(_)
                | Dialog::Browse(_)
                | Dialog::Tool(_)
                | Dialog::Quick(_)
                | Dialog::AiPassword(_) => {}
                other => self.files.waiting.push_back(other),
            }
        }
        self.files.rename = None;
        self.cancel_all_receiving();
        // 後排的先取消：前一個讓出位置時，它已經知道不用做了。
        let keys: Vec<u64> = self.files.running.iter().rev().map(|r| r.key).collect();
        keys.into_iter().for_each(|key| self.cancel_job(key, cx));
    }

    /// 清掉開著與排隊中的視窗裡的密碼（框裡打的、已經記住的）。
    pub(crate) fn wipe_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.files.dialog.iter_mut().chain(&mut self.files.waiting);
        for dialog in shown {
            Self::wipe_dialog(dialog, window, cx);
        }
    }

    pub(crate) fn wipe_dialog(dialog: &mut Dialog, window: &mut Window, cx: &mut Context<Self>) {
        match dialog {
            Dialog::Password(form) => drop(Self::take_secret(&form.input, window, cx)),
            Dialog::Pack(form) => {
                Self::take_secret(&form.password, window, cx);
                Self::take_secret(&form.confirm, window, cx);
            }
            Dialog::Browse(form) => form.wipe(window, cx),
            Dialog::AiPassword(form) => drop(Self::take_secret(&form.input, window, cx)),
            // 下載的登入資料與遠端問的密碼：同樣的做法。
            Dialog::Download(form) => {
                Self::take_secret(&form.cookie, window, cx);
                form.headers
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            Dialog::DownloadMore(more) => {
                if let super::downloads_more::More::Login(form) = &**more {
                    Self::take_secret(&form.cookie, window, cx);
                    form.headers
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            Dialog::Ask(form) => {
                for input in &form.inputs {
                    Self::take_secret(input, window, cx);
                }
            }
            _ => {}
        }
    }

    /// 進行中的沒有回應，等不到它停：直接關。操作紀錄下次開啟時會列出來。
    pub fn close_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_stalled_job() {
            return;
        }
        self.stop_everything(window, cx);
        self.files.closing = true;
        self.files.quitting = true;
        self.close_if_done(window, cx);
    }

    pub(crate) fn has_stalled_job(&self) -> bool {
        self.files
            .running
            .iter()
            .any(|r| r.state == JobState::Stalled)
    }

    pub(crate) fn close_if_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let quit = self.files.quitting;
        if self.files.closing && (quit || !self.file_work()) {
            if self.wait_for_disc(window, cx) || self.wait_for_receiving(window, cx) {
                return;
            }
            // 「直接關」不再為遠端與下載停下來問。
            if !quit
                && (!self.may_close_remote(window, cx) || !self.may_close_downloads(window, cx))
            {
                return;
            }
            self.ai_fetch_closing();
            if self.close_after_saving(window, quit, cx) {
                window.remove_window();
                if quit {
                    cx.quit();
                }
            }
        }
    }

    /// 取消掉的接收還在清暫存檔：等它清完，最多 [`RECEIVE_CLOSE_WAIT`]。
    /// 超過就照樣關，剩下的下次啟動時依操作紀錄清掉。
    fn wait_for_receiving(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.files.receiving.is_empty() || self.files.receive_timed_out {
            return false;
        }
        if self.files.receive_close.is_none() {
            self.files.receive_close = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(RECEIVE_CLOSE_WAIT).await;
                let _ = this.update_in(cx, |main, window, cx| {
                    main.files.receive_timed_out = true;
                    main.close_if_done(window, cx);
                });
            }));
        }
        true
    }

    fn wait_for_disc(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.disc_pending == 0 || self.disc_close_timed_out {
            return false;
        }
        if self.disc_close.is_none() {
            self.disc_close = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
                let _ = this.update_in(cx, |main, window, cx| {
                    main.disc_close_timed_out = true;
                    main.close_if_done(window, cx);
                });
            }));
        }
        true
    }
}
