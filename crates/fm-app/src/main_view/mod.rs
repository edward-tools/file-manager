//! 主畫面的狀態。指令在 `actions`，向後端要資料在 `loading` 與 `preview`，畫法在 `ui`。

mod actions;
mod ai_guard;
pub mod ai_jobs;
pub mod ai_net;
pub mod ai_propose;
pub mod archive;
pub mod batch;
mod companion;
pub mod custom;
mod disks;
pub mod download_url;
pub mod downloads;
pub mod downloads_more;
pub(crate) mod drag;
mod drive_preview;
pub mod edit;
mod external;
mod files;
mod git;
pub(crate) mod groups;
pub mod help;
mod jobs;
pub mod language;
mod loading;
pub(crate) mod marquee;
mod mass_rename;
mod media;
pub mod menu;
pub mod net;
pub mod net_forms;
pub mod net_work;
mod netdrive;
pub mod others;
pub(crate) mod palette;
pub mod plan;
mod plan_check;
mod plan_known;
pub(crate) mod plan_run;
pub mod plan_words;
pub(crate) mod popup;
mod preview;
pub mod quick;
mod recent;
pub(crate) mod recycle;
mod remote;
mod remote_preview;
mod rename;
pub mod search;
pub mod shelf;
pub mod sizes;
pub(crate) mod spring;
pub(crate) mod tabs;
pub mod toolbox;
pub mod tools;
pub(crate) mod tree;
mod type_ahead;
mod viewing;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::future::{Future, poll_fn};
use std::io;
use std::path::PathBuf;
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use fm_core::api::{Backend, Location, Place};
use fm_core::archive::{Archives, Discs};
use fm_core::pane::ViewMode;
use fm_core::settings::{Settings, Store, WindowAt, WindowSize};
use fm_core::shell::Shell;
use fm_core::shell_menu::ShellMenu;
use fm_core::tools::Tools;
use fm_core::workspace::{LEFT, RIGHT, Workspace};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::Options;
use crate::images::Images;
use crate::keys;
use crate::theme::{self, ThemeChoice};

pub use ai_jobs::{AiPasswordForm, AiRow};
pub use files::{Dialog, DisconnectAsk, Files, Menu, MenuCommand, Side, Toast, unavailable};
pub use jobs::{JobState, Preparing, Running};
pub use menu::{ArchiveItem, ArchiveRequest, MenuRow, SubMenu};
pub use others::{Art, Others};
pub use popup::{Pick, Popup, PopupItem, PopupKind};
pub use preview::{DocView, PreviewBody, PreviewState, ShortcutNotes};
pub(crate) use preview::{local_time_text, preview_width};
pub use remote::Ai;
pub use rename::Rename;
pub use search::{DateChoice, Filters, SearchScope};

/// 設定變動後隔多久寫檔。
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// 多久看一次別的視窗有沒有改設定。
const SYNC_EVERY: Duration = Duration::from_millis(700);
const CLOSE_SAVE_WAIT: Duration = Duration::from_secs(2);

/// 每一欄的畫面狀態，跟 `Pane` 用同一個編號對應。
pub struct PaneUi {
    pub focus: FocusHandle,
    pub scroll: UniformListScrollHandle,
    pub(crate) load: Option<Task<()>>,
    pub(crate) watch: Option<Task<()>>,
    /// 網址列打的路徑，確認存在之前清單不換。
    pub(crate) probe: Option<Task<()>>,
    /// 監看到有變、還沒更新到清單的名稱；`changed_all` 是要整個重列。
    pub(crate) changed_names: HashSet<OsString>,
    pub(crate) changed_all: bool,
    /// 正在重讀那幾個名稱。
    pub(crate) patching: Option<Task<()>>,
    /// 正在背景讀哪個資料夾的照片、影片資料；丟掉就停。
    pub(crate) media: Option<(Location, Task<()>)>,
    /// 列目錄途中又收到變更，列完再來一次。
    pub(crate) reload_again: bool,
    /// 進行中的這一次是因為資料夾變動而重列的。
    pub(crate) paced_load: bool,
    /// 上一次這種重列列完的時間，與之後連續變了幾次。
    pub(crate) watched_at: Option<std::time::Instant>,
    pub(crate) streak: u8,
    /// 資料夾一直在變時，排好的下一次重列。
    pub(crate) later: Option<Task<()>>,
    /// 不在畫面上的時候資料夾變了，看得到了再重列。
    pub(crate) stale: bool,
    /// 監看中斷了，下次重列要重新監看。
    pub(crate) watch_lost: bool,
    /// 列目錄途中就監看中斷：列成功了才需要告訴使用者。
    pub(crate) lost_pending: bool,
    /// 「最近」記到第幾次導覽。
    pub(crate) noted: u64,
    /// 清單區實際大小（上一次畫面）。
    pub size: Size<Pixels>,
    /// 清單區在視窗的位置（拖到上下緣要捲動用）。
    pub(crate) area: Bounds<Pixels>,
    /// 縮圖檢視一列幾格。
    pub per_row: usize,
    /// 「清單」檢視的欄寬；那時 `per_row` 是一欄幾個。
    pub column: f32,
    /// `column` 是照哪一份名稱、哪個縮放量的。
    pub(crate) measured: Option<(u64, u32, Option<fm_core::group::GroupBy>)>,
    /// 比例條的滿格，和它是照哪一份清單與大小算的。
    pub(crate) scale: Option<((u64, usize, u64), Option<u64>)>,
    /// 量過幾次（測試用）。
    pub measures: u32,
    /// 下一次程式自動選取時不要捲動（使用者已經捲到別的地方）。
    pub(crate) keep_scroll: bool,
}

/// `Resizing::column` 除了詳細檢視的欄（1 到 7），還有左側欄與預覽窗格的分隔處。
pub(crate) const SIDEBAR_EDGE: usize = 10;
pub(crate) const PREVIEW_EDGE: usize = 11;

/// 拖曳中的欄寬。
#[derive(Clone, Copy)]
pub(crate) struct Resizing {
    pub column: usize,
    pub start_x: Pixels,
    pub start_width: f32,
}

/// 測速用：畫完一格時記下時間。
#[derive(Default)]
pub(crate) struct Probe {
    pub enabled: bool,
    pub render_started: Option<std::time::Instant>,
    pub painted: Option<std::time::Instant>,
    pub paint_count: u64,
    pub render_ms: f64,
}

pub struct Main {
    pub backend: Arc<dyn Backend>,
    /// 右鍵選單的 Windows 功能；`None` 就不顯示那些項目。
    pub(crate) shell: Option<Arc<dyn Shell>>,
    /// 其他程式的右鍵項目。
    pub(crate) shell_menu: Option<Arc<dyn ShellMenu>>,
    /// 那些項目的圖示：同樣的圖只轉一次。
    pub(crate) shell_images: others::Pictures,
    /// 找重複、比較、Git 狀態等只讀的工具。
    pub(crate) tools: Option<Arc<dyn Tools>>,
    /// 工具視窗的編號，用來認回背景結果。
    tool_seq: u64,
    /// 每一欄的 Git 狀態。
    git: HashMap<u64, git::GitView>,
    /// 壓縮、解壓、ISO 的項目要不要顯示（見 `menu::ARCHIVE_MENU`）。
    pub archive_menu: bool,
    pub(crate) archives: Option<Arc<dyn Archives>>,
    pub(crate) discs: Option<Arc<dyn Discs>>,
    disc_pending: usize,
    disc_close: Option<Task<()>>,
    disc_close_timed_out: bool,
    /// 另開的視窗：不動記住的分頁。
    secondary: bool,
    pub ws: Workspace,
    pub settings: Settings,
    pub(crate) store: Option<Store>,
    /// 這個行程上次讀或存時手上的值：跟現在比就知道自己改了什麼。
    synced: Settings,
    /// 那時磁碟上的內容：不一樣就是別的視窗改過了。
    on_disk: Settings,
    /// 上一次沒存成功。
    unsaved: bool,
    settings_busy: bool,
    save_pending: bool,
    save_waiters: Vec<async_channel::Sender<()>>,
    settings_closing: bool,
    sync_task: Option<Task<()>>,
    health_query: drive_preview::HealthQuery,
    pub panes: HashMap<u64, PaneUi>,
    renames: mass_rename::Renames,
    pub places: Vec<Place>,
    pub(crate) disks: disks::Disks,
    /// 跟工作管理員互通、接 `--select`。
    companion: companion::Companion,
    /// 上一格畫面上的資料夾；換掉了就清它的逐檔圖示。
    pub(crate) shown: Vec<std::path::PathBuf>,
    /// 常用位置的查詢還沒回來。
    pub(crate) places_busy: bool,
    /// 查詢中又要查：做完再查一次。
    pub(crate) places_next: Option<loading::PlacesWant>,
    pub address: Entity<InputState>,
    pub address_editing: bool,
    /// 上一格量到的網址列位置，浮動清單貼在它下面。
    pub(crate) address_box: Rc<Cell<Bounds<Pixels>>>,
    /// 目前開著的浮動清單。
    pub popup: Option<popup::Popup>,
    /// 上一格量到的路徑列寬度。
    pub(crate) address_width: f32,
    pub filter: Entity<InputState>,
    /// 清單上原地改名用的框。
    pub rename_input: Entity<InputState>,
    /// 這個畫面所在的視窗：背景結果回來要換資料夾時用。
    window: AnyWindowHandle,
    /// 清單直接打字找檔名。
    pub(crate) type_ahead: type_ahead::TypeAhead,
    pub(crate) tree: tree::Tree,
    /// 檔案操作的狀態。
    pub files: Files,
    /// 「編輯」中的遠端檔案。
    pub edits: edit::Edited,
    pub finder: search::Finder,
    /// Windows 的「連線網路磁碟機」視窗開著。
    pub(crate) connecting_drive: bool,
    pub recent: recent::RecentState,
    pub sizes: sizes::Sizer,
    pub ai: Ai,
    pub loads: downloads::Loads,
    /// 遠端連線。
    pub net: net::Net,
    /// 從搜尋結果走過去時的目標：（欄、路徑、目標是資料夾本身）。
    pub(crate) jump: Option<(u64, PathBuf, bool)>,
    /// 所有打字框：組字中要吞掉按鍵、AI 不可以打斷。
    inputs: Rc<RefCell<Vec<WeakEntity<InputState>>>>,
    /// 狀態列的訊息（錯誤、提示）。
    pub notice: Option<SharedString>,
    /// 矮視窗時使用者自己展開的下方面板。
    pub panel_pick: Option<crate::ui::Panel>,
    /// 一定要讓使用者看到的話（設定檔出問題），按掉才消失。
    pub warning: Option<SharedString>,
    /// 上一下按在哪一欄的哪個項目，兩下要同一個才算雙擊。
    pub(crate) last_press: Option<(u64, PathBuf)>,
    pub(crate) images: Images,
    pub preview_open: bool,
    /// 視窗放不下，預覽暫時收著。
    pub(crate) preview_folded: bool,
    pub preview: Option<PreviewState>,
    /// 最近看過的遠端檔案內容（只在記憶體裡）。
    remote_seen: std::collections::VecDeque<remote_preview::Seen>,
    remote_wanted: Option<(String, fm_core::net::RemotePath)>,
    /// 分頁列放不下時的捲動位置。
    pub(crate) tab_scroll: ScrollHandle,
    /// 上次自動捲到作用中分頁時的（第幾個、幾個、視窗寬）；沒變就不打擾使用者自己捲。
    pub(crate) tabs_shown: (usize, usize, Pixels),
    /// 預覽面板一行放得下幾個半形字。
    pub preview_columns: usize,
    /// 「說明」按鈕畫在哪裡；選單從它下面開。
    pub(crate) help_box: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// 放 `fm.exe` 的資料夾；`docs\` 在它底下。
    pub program_dir: PathBuf,
    /// 設定與紀錄的資料夾；`None` 是這次不存檔。
    pub(crate) config_dir: Option<PathBuf>,
    pub(crate) resizing: Option<Resizing>,
    /// Ctrl＋滾輪還沒湊滿一格的量。
    zoom: f32,
    /// 同步瀏覽：另一欄還要走進哪幾層。
    follow: Option<viewing::Follow>,
    /// 同步瀏覽時，帶頭那一欄有幾層是另一欄沒跟進去的。
    lag: std::collections::HashMap<u64, usize>,
    /// 按在分頁上還沒放開。
    pub(crate) tab_drag: Option<tabs::TabDrag>,
    pub(crate) tab_bounds: tabs::TabBounds,
    /// 拖曳中停得開的資料夾，與打開前的樣子。
    pub(crate) springs: spring::Springs,
    pub(crate) spring_back: spring::SpringBack,
    /// 暫存籃。
    pub shelf: shelf::ShelfState,
    pub(crate) new_types: Vec<fm_core::api::NewFileType>,
    pub(crate) new_types_asked: bool,
    /// 游標那一列畫在哪（鍵盤開右鍵選單用）。
    pub(crate) cursor_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 按住左鍵拖項目中（含還沒超過起拖距離）。
    pub drag: Option<drag::Drag>,
    pub(crate) drop_zones: drag::Zones,
    exchange: Option<Arc<dyn fm_core::external::Exchange>>,
    /// 視窗代號；拖出去時用。
    hwnd: isize,
    /// 按在空白處、正在（或可能）框選。
    pub(crate) marquee: Option<marquee::Marquee>,
    pub(crate) save_task: Option<Task<()>>,
    pub(crate) probe: Rc<RefCell<Probe>>,
    pub(crate) theme: ThemeChoice,
    _subscriptions: Vec<Subscription>,
}

impl Main {
    pub fn new(options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Options {
            backend,
            ops,
            search,
            sizes,
            remote,
            downloads,
            servers,
            config_dir,
            start,
            theme,
            shell,
            shell_menu,
            tools,
            secondary,
            archives,
            discs,
            exchange,
            ..
        } = options;
        theme::apply(theme, window, cx);

        let mut warning = None;
        let options_config_dir = config_dir.clone();
        let mut store = config_dir.map(Store::new);
        let mut settings = Settings::default();
        if let Some(found) = &store {
            match found.load() {
                Ok((loaded, message)) => {
                    settings = loaded;
                    warning = message.map(SharedString::from);
                }
                Err(error) => {
                    // 讀不出來就不要覆寫它。
                    warning = Some(
                        fm_core::t!(app_list::window::settings_unreadable(&error.to_string()))
                            .into(),
                    );
                    store = None;
                }
            }
        }
        settings.fill_default_view();
        // 連線清單是獨立的檔案（好幾個視窗共用）。
        if let Some(found) = &store {
            match found.init_sites(std::mem::take(&mut settings.sites)) {
                Ok((sites, message)) => {
                    settings.sites = sites;
                    warning = warning.or(message.map(SharedString::from));
                }
                Err(error) => {
                    warning = Some(
                        fm_core::t!(app_list::window::sites_unreadable(&error.to_string())).into(),
                    );
                    store = None;
                }
            }
        }
        if let Some(found) = &store {
            found.remove_old_changes();
        }
        // 另開的視窗只開指定的資料夾，不帶上次的分頁。
        let saved: &[_] = if secondary { &[] } else { &settings.tabs };
        let mut ws = Workspace::new(saved, settings.active_tab, settings.show_hidden);
        let on_disk = Settings {
            sites: Vec::new(),
            ..settings.clone()
        };
        let mut synced = settings.clone();
        if !secondary {
            synced.tabs = ws.saved_tabs();
            synced.active_tab = ws.active_index();
        }
        if let Some(location) = start {
            // 已經有分頁就另開一個，不蓋掉上次的位置。
            if saved.is_empty() {
                ws.pane_mut().location = location;
            } else {
                ws.open_tab(location, true);
            }
        }

        language::follow_components();
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder(fm_core::t!(app_list::window::address_hint))
        });
        let filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder(fm_core::t!(app_list::window::filter_hint))
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx));
        let inputs: Rc<RefCell<Vec<WeakEntity<InputState>>>> = Rc::new(RefCell::new(vec![
            address.downgrade(),
            filter.downgrade(),
            rename_input.downgrade(),
        ]));
        let mut subscriptions =
            Self::subscribe(&inputs, &address, &filter, &rename_input, window, cx);
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            // 切到別的視窗再回來，AI 視窗的防誤按重新起算。
            this.restart_arming(window, cx);
            if window.is_window_active() {
                this.check_cut(cx);
                this.check_copied_link(cx);
                this.reload_sites(cx);
                this.refresh_disks(cx);
                this.reload_shelf(window, cx);
                this.check_shelf(window, cx);
                this.mark_used();
                this.look_for_task_manager(cx);
            } else {
                // 別的程式正拖著東西過來時，這個視窗本來就不是使用中的。
                if !this.drag_from_system() {
                    this.cancel_drag(cx);
                }
                this.end_marquee(cx);
            }
        }));
        // AI 確認視窗還沒解鎖時按鍵一律吃掉（Tab 也不能把焦點移到按鈕上）。
        let handle = window.window_handle();
        let armed = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |_, window, cx| {
            if window.window_handle() == handle
                && armed
                    .upgrade()
                    .is_some_and(|main| main.read(cx).ai_unarmed(cx))
            {
                cx.stop_propagation();
            }
        }));
        // 拖曳中按 Esc 只取消拖曳，不讓清單收到。
        let dragged = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle || event.keystroke.key != "escape" {
                return;
            }
            let cancelled = dragged.update(cx, |main, cx| {
                let active = main.dragging();
                main.cancel_drag(cx);
                main.cancel_marquee(cx) || active
            });
            if cancelled.unwrap_or(false) {
                cx.stop_propagation();
            }
        }));

        // 浮動清單開著時，上下、Enter、Esc 先給它；篩選的下拉另有鍵盤開法。
        let floating = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let taken =
                floating.update(cx, |main, cx| main.popup_key(&event.keystroke, window, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        }));

        // 在清單上組字時，跟打字框一樣不讓 Enter、空白、方向鍵跑去做別的事。
        let composer = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let keystroke = &event.keystroke;
            if window.window_handle() != handle
                || !(keys::blocked_while_composing(keystroke) || keystroke.key == "space")
            {
                return;
            }
            let composing = composer.update(cx, |main, _| {
                !main.type_ahead.composing.is_empty() && main.list_focused(window)
            });
            if composing.unwrap_or(false) {
                cx.stop_propagation();
            }
        }));

        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |main, cx| main.request_close(window, cx))
                .unwrap_or(true)
        });

        let mut main = Self {
            backend,
            shell,
            shell_menu,
            shell_images: Default::default(),
            tools,
            tool_seq: 0,
            git: HashMap::new(),
            archive_menu: menu::ARCHIVE_MENU,
            archives,
            discs,
            disc_pending: 0,
            disc_close: None,
            disc_close_timed_out: false,
            secondary,
            ws,
            settings,
            store,
            synced,
            on_disk,
            unsaved: false,
            settings_busy: false,
            save_pending: false,
            save_waiters: Vec::new(),
            settings_closing: false,
            sync_task: None,
            health_query: Default::default(),
            panes: HashMap::new(),
            renames: Default::default(),
            places: Vec::new(),
            disks: Default::default(),
            companion: Default::default(),
            shown: Vec::new(),
            places_busy: false,
            places_next: None,
            address,
            address_editing: false,
            address_box: Rc::default(),
            popup: None,
            address_width: 0.,
            filter,
            rename_input,
            type_ahead: Default::default(),
            tree: tree::Tree::new(cx),
            window: window.window_handle(),
            files: Files::new(ops, cx),
            finder: search::Finder::new(search),
            recent: Default::default(),
            connecting_drive: false,
            sizes: sizes::Sizer::new(sizes),
            ai: Ai::new(remote),
            loads: downloads::Loads::new(downloads),
            edits: edit::Edited::new(servers.as_ref().and_then(|s| s.edits())),
            net: net::Net::new(servers),
            jump: None,
            inputs,
            notice: None,
            panel_pick: None,
            warning,
            last_press: None,
            images: Images::default(),
            preview_open: false,
            preview_folded: false,
            preview: None,
            remote_seen: Default::default(),
            remote_wanted: None,
            tab_scroll: ScrollHandle::new(),
            tabs_shown: (0, 0, px(0.)),
            preview_columns: 56,
            help_box: Default::default(),
            program_dir: help::program_dir(),
            config_dir: options_config_dir,
            resizing: None,
            zoom: 0.,
            follow: None,
            lag: Default::default(),
            tab_drag: None,
            tab_bounds: Rc::default(),
            springs: Default::default(),
            spring_back: Default::default(),
            shelf: Default::default(),
            new_types: Vec::new(),
            new_types_asked: false,
            cursor_bounds: Rc::default(),
            drag: None,
            drop_zones: Rc::default(),
            exchange,
            hwnd: 0,
            marquee: None,
            save_task: None,
            probe: Rc::default(),
            theme,
            _subscriptions: subscriptions,
        };
        main.load_places(cx);
        main.look_for_task_manager(cx);
        main.load_recent(cx);
        main.watch_drives(cx);
        main.show_tab(window, cx);
        main.load_unfinished(window, cx);
        main.start_remote(window, cx);
        main.start_downloads(window, cx);
        main.start_servers(window, cx);
        main.recall_edits(cx);
        main.watch_settings(cx);
        main.start_shelf(window, cx);
        main.accept_drops(window, cx);
        // 免安裝版第一次開啟問語言；設定讀不到時存不了，不問。
        if language::context(cx).ask && main.store.is_some() && !main.secondary {
            main.show_dialog(files::Dialog::AskLanguage, window, cx);
        }
        main
    }

    /// 測試看快取有沒有收下來。
    #[doc(hidden)]
    pub fn image_cache_bytes(&self) -> usize {
        self.images.bytes()
    }

    pub(crate) fn theme_choice(&self) -> ThemeChoice {
        self.theme
    }

    fn subscribe(
        inputs: &Rc<RefCell<Vec<WeakEntity<InputState>>>>,
        address: &Entity<InputState>,
        filter: &Entity<InputState>,
        rename: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        // 組字中的 Enter、Esc、方向鍵與快速鍵一律吞掉。
        let inputs = inputs.clone();
        let handle = window.window_handle();
        let guard = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle || !keys::blocked_while_composing(&event.keystroke)
            {
                return;
            }
            let composing = inputs
                .borrow()
                .iter()
                .filter_map(|input| input.upgrade())
                .any(|input| {
                    let input = input.read(cx);
                    input.is_composing() && input.focus_handle(cx).is_focused(window)
                });
            if composing {
                cx.stop_propagation();
            }
        });
        vec![
            guard,
            // 組字中的注音不會發 Change，選字完成才會。
            cx.subscribe_in(
                filter,
                window,
                |this, filter, event, window, cx| match event {
                    InputEvent::Change => {
                        let text = filter.read(cx).value();
                        // 遠端：改字就停掉正在找的，回到過濾這一層。
                        if this
                            .remote_query(this.active_id())
                            .is_some_and(|q| q != text.as_str())
                        {
                            this.set_scope(SearchScope::Folder, window, cx);
                        } else if this.search_scope(this.active_id()) != SearchScope::Folder {
                            this.search_input(&text, cx);
                        } else {
                            this.apply_filter(&text, cx);
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        // 遠端：Enter 才往子資料夾找。
                        let id = this.active_id();
                        if this.remote_pane(id).is_some()
                            && this.search_scope(id) == SearchScope::Folder
                            && !filter.read(cx).value().trim().is_empty()
                        {
                            this.set_scope(SearchScope::Under, window, cx);
                        }
                        this.focus_pane(window, cx);
                        if this.ws.pane().listing.cursor_row().is_none() {
                            this.move_cursor(1, false, cx);
                        }
                    }
                    _ => cx.notify(),
                },
            ),
            cx.subscribe_in(
                address,
                window,
                |this, address, event, window, cx| match event {
                    InputEvent::Change => {
                        let text = address.read(cx).value();
                        this.address_changed(&text, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        let text = address.read(cx).value();
                        this.submit_address(&text, window, cx);
                    }
                    InputEvent::Blur => {
                        this.address_editing = false;
                        this.popup = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(rename, window, |this, _, event, window, cx| {
                this.rename_event(event, window, cx);
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                theme::apply(this.theme, window, cx);
            }),
        ]
    }

    /// 畫面上看得到的欄需要什麼就去要；切換分頁、開雙欄都走這裡。
    /// 剛建立的欄套用顯示方式（含日期分段）。開分頁、開雙欄、啟動都經過這裡。
    pub(crate) fn settle_panes(&mut self) {
        self.ws.settle(&self.settings, groups::date_cuts());
    }

    pub(crate) fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 等待中的跳轉只有換了分頁才不走（關背景分頁也會走到這裡）。
        let visible = self.ws.tab().visible();
        if let Some(follow) = &self.follow
            && !visible.iter().any(|p| p.id == follow.pane)
        {
            self.drop_follow();
        }
        self.settle_panes();
        let visible: Vec<u64> = self.ws.tab().visible().iter().map(|p| p.id).collect();
        for id in visible {
            let known = self.panes.contains_key(&id);
            self.ensure_pane_ui(id, cx);
            if !known {
                self.start_load(id, false, cx);
                self.start_watch(id, cx);
            } else {
                self.catch_up(id, cx);
            }
        }
        self.address_editing = false;
        self.popup = None;
        self.sync_filter_input(window, cx);
        self.focus_pane(window, cx);
        self.update_title(window);
        self.sync_preview(cx);
        self.leave_hidden_rename(window, cx);
        cx.notify();
    }

    pub(crate) fn ensure_pane_ui(&mut self, id: u64, cx: &mut Context<Self>) {
        self.panes.entry(id).or_insert_with(|| PaneUi {
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            load: None,
            watch: None,
            probe: None,
            changed_names: HashSet::new(),
            changed_all: false,
            patching: None,
            media: None,
            reload_again: false,
            paced_load: false,
            watched_at: None,
            streak: 0,
            later: None,
            stale: false,
            watch_lost: false,
            lost_pending: false,
            noted: 0,
            size: Size::default(),
            area: Bounds::default(),
            per_row: 1,
            column: 0.,
            measured: None,
            scale: None,
            measures: 0,
            keep_scroll: false,
        });
    }

    pub fn active_id(&self) -> u64 {
        self.ws.pane().id
    }

    /// 鍵盤焦點交給作用中的清單。
    pub fn focus_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.active_id();
        self.ensure_pane_ui(id, cx);
        if let Some(ui) = self.panes.get(&id) {
            ui.focus.clone().focus(window, cx);
        }
        cx.notify();
    }

    /// 點到另一欄：工具列、網址列、過濾框、預覽都跟著換。
    pub(crate) fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        debug_assert!(index == LEFT || index == RIGHT);
        if self.ws.tab().active == index {
            return;
        }
        self.ws.tab_mut().active = index;
        self.address_editing = false;
        self.popup = None;
        self.sync_filter_input(window, cx);
        self.update_title(window);
        self.sync_preview(cx);
        self.save_soon(cx);
        cx.notify();
    }

    pub(crate) fn sync_filter_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.active_id();
        let text = match self.finder.results.get(&id) {
            Some(results) => results.text.clone(),
            None => self.ws.pane().listing.filter().to_owned(),
        };
        let hint = match self.search_scope(id) {
            SearchScope::Computer => fm_core::t!(app_list::window::search_computer_hint),
            SearchScope::Under => fm_core::t!(app_list::window::search_under_hint),
            SearchScope::Content => fm_core::t!(app_list::window::search_content_hint),
            SearchScope::Folder => fm_core::t!(app_list::window::filter_hint),
        };
        self.filter.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            if input.value().as_ref() != text {
                input.set_value(text, window, cx);
            }
        });
    }

    /// 對話框用的打字框。
    pub(crate) fn dialog_input(
        &mut self,
        hint: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let hint = SharedString::from(hint.to_owned());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        if !value.is_empty() {
            let value = value.to_owned();
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let mut inputs = self.inputs.borrow_mut();
        inputs.retain(|old| old.upgrade().is_some());
        inputs.push(input.downgrade());
        input
    }

    pub(crate) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .borrow()
            .iter()
            .filter_map(|input| input.upgrade())
            .any(|input| input.focus_handle(cx).is_focused(window))
    }

    /// 換語言時重取清單這一區快取住的字。
    pub(crate) fn relabel_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = fm_core::t!(app_list::window::address_hint);
        self.address
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        self.popup = None;
        // 分組標題是分組時組好存著的。
        let panes: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|tab| tab.panes.iter().map(|pane| pane.id))
            .collect();
        for id in panes {
            if let Some(pane) = self.ws.pane_by_id_mut(id) {
                pane.listing.relabel_groups();
            }
        }
        self.finder.relabel();
        // 常用位置的名稱、清單裡的類型名稱與「最近」的說明是讀進來時組好的。
        self.load_places(cx);
        let visible: Vec<u64> = self
            .ws
            .tab()
            .visible()
            .iter()
            .map(|pane| pane.id)
            .filter(|&id| self.remote_pane(id).is_none() && !self.finder.results.contains_key(&id))
            .collect();
        for id in visible {
            self.reload(id, cx);
        }
        // 預覽面板的欄位與說明也是載入時組好的。
        if self.preview.is_some() {
            self.drop_preview(cx);
            self.sync_preview(cx);
        }
    }

    pub(crate) fn update_title(&self, window: &mut Window) {
        window.set_window_title(&fm_core::t!(app_list::window::title(
            &self.title_of(&self.ws.pane().location)
        )));
    }

    /// 稍後寫設定；連續變動只寫一次。
    pub(crate) fn save_soon(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |main, cx| main.save_now(None, cx));
        }));
    }

    /// 別的視窗改了設定就跟上。
    fn watch_settings(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() {
            return;
        }
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SYNC_EVERY).await;
                if this
                    .update(cx, |main, cx| main.start_settings_io(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// 要求背景存檔。若上一次還沒完成，就在它之後存最新的設定。
    #[doc(hidden)]
    pub fn save_now(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(window) = window {
            let bounds = window.window_bounds();
            let rect = bounds.get_bounds();
            let screen = window.display(cx).and_then(|d| {
                let area = d.visible_bounds();
                Some((d.uuid().ok()?, area))
            });
            self.settings.window = Some(WindowSize {
                width: rect.size.width.into(),
                height: rect.size.height.into(),
                maximized: matches!(bounds, WindowBounds::Maximized(_)),
                at: screen.map(|(screen, area)| WindowAt {
                    x: rect.origin.x.into(),
                    y: rect.origin.y.into(),
                    screen: screen.as_u128() as u64,
                    area: Some([
                        area.origin.x.into(),
                        area.origin.y.into(),
                        area.size.width.into(),
                        area.size.height.into(),
                    ]),
                }),
            });
        }
        self.save_pending = true;
        self.start_settings_io(cx);
    }

    fn flush_settings(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<()>> {
        self.store.as_ref()?;
        let (done, wait) = async_channel::bounded(1);
        self.save_waiters.push(done);
        self.save_now(window, cx);
        Some(wait)
    }

    /// 有設定要存時，先讓視窗繼續回應，存檔完成或逾時再關閉。
    fn close_after_saving(
        &mut self,
        window: &mut Window,
        quit: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.settings_closing {
            return false;
        }
        // AI 的雜湊、比對、看內容不擋關閉：叫它停。
        self.ai.rows.iter().for_each(|row| row.job.cancel());
        self.wipe_secrets(window, cx);
        // 沒改過的「編輯」副本不留。
        self.edits.drop_unchanged();
        let recent = self.flush_recent(cx);
        let Some(saved) = self.flush_settings(Some(window), cx) else {
            self.drop_own_changes();
            return true;
        };
        self.settings_closing = true;
        let timer = cx.background_executor().timer(CLOSE_SAVE_WAIT);
        cx.spawn_in(window, async move |this, cx| {
            let mut saved = pin!(async move {
                if let Some(recent) = recent {
                    let _ = recent.recv().await;
                }
                saved.recv().await
            });
            let mut timer = pin!(timer);
            poll_fn(|cx| {
                if saved.as_mut().poll(cx).is_ready() || timer.as_mut().poll(cx).is_ready() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.drop_own_changes();
                window.remove_window();
                if quit {
                    cx.quit();
                }
            });
        })
        .detach();
        false
    }

    fn start_settings_io(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.settings_busy || (self.settings_closing && !self.save_pending) {
            return;
        }
        let force = std::mem::take(&mut self.save_pending) || self.unsaved;
        let waiters = std::mem::take(&mut self.save_waiters);
        self.settings_busy = true;
        let mine = self.settings_snapshot();
        let base = self.synced.clone();
        let on_disk = self.on_disk.clone();
        let saved = cx.background_executor().spawn(async move {
            if !force && !matches!(store.read(), Ok(Some(now)) if now != on_disk) {
                return None;
            }
            let result = store.update(&base, &mine);
            Some((mine, result))
        });
        cx.spawn(async move |this, cx| {
            let result = saved.await;
            let _ = this.update(cx, |main, cx| {
                main.settings_busy = false;
                if let Some((mine, result)) = result {
                    main.settings_saved(mine, result, cx);
                }
                if main.save_pending {
                    main.start_settings_io(cx);
                }
            });
            for done in waiters {
                let _ = done.try_send(());
            }
        })
        .detach();
    }

    fn settings_snapshot(&mut self) -> Settings {
        self.settings.tabs = self.ws.saved_tabs();
        // 搜尋中的欄借了清單：排序要存原本那一份的。
        for (saved, tab) in self.settings.tabs.iter_mut().zip(self.ws.tabs()) {
            for (saved, pane) in saved.panes.iter_mut().zip(&tab.panes) {
                if let Some(listing) = self.finder.saved_listing(pane.id) {
                    saved.sort = listing.sort();
                    saved.group = listing.group_by();
                }
                if let Some((view, thumb)) = self.finder.saved_view(pane.id) {
                    saved.list = view == ViewMode::List;
                    saved.view = match view {
                        ViewMode::List => ViewMode::Details,
                        view => view,
                    };
                    saved.thumb = thumb;
                }
            }
        }
        self.settings.active_tab = self.ws.active_index();
        self.settings.show_hidden = self.ws.show_hidden();
        let mut mine = self.settings.clone();
        // 另開的視窗：分頁與視窗大小當作沒改過，留著磁碟上那一份。
        if self.secondary {
            mine.tabs = self.synced.tabs.clone();
            mine.active_tab = self.synced.active_tab;
            mine.window = self.synced.window;
        }
        mine
    }

    fn settings_saved(
        &mut self,
        mine: Settings,
        result: io::Result<Settings>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(merged) => {
                self.unsaved = false;
                self.on_disk = Settings {
                    sites: Vec::new(),
                    ..merged.clone()
                };
                self.synced = Settings {
                    tabs: mine.tabs.clone(),
                    active_tab: mine.active_tab,
                    window: mine.window,
                    ..merged.clone()
                };
                // 存檔途中又有操作，先把這些編輯套在剛合併的設定上。
                let mut now = self.settings.clone();
                now.show_hidden = self.ws.show_hidden();
                self.adopt(Settings::merged(&mine, &now, &merged), cx);
            }
            Err(error) => {
                if !self.unsaved {
                    self.notice =
                        Some(fm_core::t!(app_list::window::save_failed(&error.to_string())).into());
                    cx.notify();
                }
                self.unsaved = true;
            }
        }
    }

    /// 馬上重讀「AI 連線」的設定（平常的同步是非同步的，晚一拍）。
    pub(crate) fn reload_remote_settings(&mut self, cx: &mut Context<Self>) {
        let read = self
            .store
            .as_ref()
            .map(|store| store.read_over(&self.settings));
        let Some(Ok(Some((disk, _)))) = read else {
            return;
        };
        let merged = Settings::merged(&self.synced, &self.settings, &disk).remote;
        self.synced.remote = disk.remote;
        if self.settings.remote != merged {
            self.settings.remote = merged;
            self.apply_remote(cx);
            cx.notify();
        }
    }

    /// 合併出來、跟畫面上不一樣的（別的視窗改的）套進來。分頁與視窗大小各管各的。
    fn adopt(&mut self, merged: Settings, cx: &mut Context<Self>) {
        // 逐一列出來：之後多了欄位，這裡沒處理就編不過。
        let Settings {
            pins,
            columns,
            sidebar_width,
            preview_width,
            window: _,
            tabs: _,
            active_tab: _,
            show_hidden,
            remote,
            sites: _,
            folders,
            default_view,
            recent_off,
            rename_presets,
            custom_commands,
            recent_commands,
            downloads,
            language,
        } = merged;
        let mut changed = self.settings.pins != pins;
        self.settings.pins = pins;
        changed |= self.settings.columns != columns;
        self.settings.columns = columns;
        self.settings.folders = folders;
        self.settings.default_view = default_view;
        changed |= self.settings.sidebar_width != sidebar_width
            || self.settings.preview_width != preview_width;
        self.settings.sidebar_width = sidebar_width;
        self.settings.preview_width = preview_width;
        if self.ws.show_hidden() != show_hidden {
            self.apply_show_hidden(show_hidden, cx);
            changed = true;
        }
        self.settings.show_hidden = show_hidden;
        self.follow_language(language, cx);
        changed |= self.settings.recent_off != recent_off;
        self.settings.recent_off = recent_off;
        changed |= self.settings.rename_presets != rename_presets;
        self.settings.rename_presets = rename_presets;
        changed |= self.settings.custom_commands != custom_commands;
        self.settings.custom_commands = custom_commands;
        self.settings.recent_commands = recent_commands;
        self.sync_recording();
        if self.settings.downloads != downloads {
            self.apply_download_prefs(downloads, cx);
        }
        if self.settings.remote != remote {
            self.settings.remote = remote;
            self.apply_remote(cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }
}
