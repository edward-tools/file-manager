//! AI 連線：設定、狀態、最近的要求，以及 AI 要我們切到哪裡。

use fm_core::t;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use fm_core::ai_job::AiTicket;
use fm_core::ai_log;
use fm_core::api::Location;
use fm_core::format::error_text;
use fm_core::net::RemotePath;
use fm_core::path;
use fm_core::remote::{
    AiSwitch, AppCall, LogLine, Remote, RemoteEvent, State, StatePane, StateRemote, StateTab,
};
use gpui_kit::*;

use super::Main;
use super::ai_jobs::AiRow;
use super::files::Dialog;

/// 只留在記憶體裡的要求紀錄。
const LOG_LIMIT: usize = 50;

pub struct Ai {
    pub(crate) backend: Option<Arc<dyn Remote>>,
    pub clients: usize,
    /// 最新的在前面。
    pub log: VecDeque<LogLine>,
    /// 開不起來的原因。
    pub error: Option<SharedString>,
    /// 給 AI 用的程式，跟 `fm.exe` 放在一起。
    pub command: String,
    /// 掛載、雜湊這類不走檔案動作的 AI 工作。
    pub rows: Vec<AiRow>,
    /// 打開動作紀錄用的程式；測試換掉。
    pub log_viewer: Arc<dyn Fn(&std::path::Path)>,
    /// AI 要求、還沒下載完的：（下載編號、工作）。
    pub(crate) fetches: Vec<(String, AiTicket)>,
    /// 按了確定的整個計畫（進度面板）。
    pub plans: Vec<super::plan::PlanRun>,
    /// 正在照做的計畫。
    pub(super) executing: Vec<super::plan_run::PlanExec>,
    /// AI 掛載、還沒退出的光碟：（ISO、磁碟根目錄）。
    pub discs: Vec<(PathBuf, PathBuf)>,
    pub(crate) ticking: bool,
    tasks: Vec<Task<()>>,
    apply: Option<Task<()>>,
}

impl Ai {
    pub(crate) fn new(backend: Option<Arc<dyn Remote>>) -> Self {
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("fm-ai.exe")))
            .unwrap_or_else(|| PathBuf::from("fm-ai.exe"));
        Self {
            backend,
            clients: 0,
            log: VecDeque::new(),
            error: None,
            // `--scope user`：在任何資料夾開 Claude Code 都用得到。
            command: format!(
                "claude mcp add --scope user fm -- \"{}\" mcp",
                program.display()
            ),
            rows: Vec::new(),
            fetches: Vec::new(),
            plans: Vec::new(),
            executing: Vec::new(),
            // 用記事本：`.jsonl` 不一定有對應的程式。
            log_viewer: Arc::new(|file| {
                let _ = std::process::Command::new("notepad.exe").arg(file).spawn();
            }),
            discs: Vec::new(),
            ticking: false,
            tasks: Vec::new(),
            apply: None,
        }
    }
}

impl Main {
    pub fn can_connect_ai(&self) -> bool {
        self.ai.backend.is_some()
    }

    pub(crate) fn start_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = self.ai.backend.clone() else {
            return;
        };
        let calls = remote.calls();
        let events = remote.events();
        self.ai
            .tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                while let Ok(call) = calls.recv().await {
                    if this
                        .update_in(cx, |main, window, cx| main.ai_call(call, window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        self.ai.tasks.push(cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |main, cx| main.ai_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.apply_remote(cx);
    }

    /// 把設定交給管道伺服器；開不起來就寫在視窗裡。
    pub(crate) fn apply_remote(&mut self, cx: &mut Context<Self>) {
        let Some(remote) = self.ai.backend.clone() else {
            return;
        };
        let reply = remote.apply(self.settings.remote.clone());
        self.ai.apply = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = reply.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                main.ai.error = result.err().map(|e| error_text(&e).into());
                cx.notify();
            });
        }));
    }

    fn ai_event(&mut self, event: RemoteEvent, cx: &mut Context<Self>) {
        match event {
            RemoteEvent::Clients(count) => self.ai.clients = count,
            RemoteEvent::Log(line) => {
                self.ai.log.push_front(line);
                self.ai.log.truncate(LOG_LIMIT);
            }
        }
        cx.notify();
    }

    pub fn show_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_connect_ai() && self.files.dialog.is_none() {
            self.ai_check_discs(cx);
            self.show_dialog(Dialog::Ai, window, cx);
        }
    }

    pub fn set_ai_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.remote.enabled != enabled {
            self.settings.remote.enabled = enabled;
            self.ai_settings_changed(cx);
        }
    }

    /// 「AI 連線」視窗的四個開關。
    pub fn toggle_ai_switch(&mut self, which: AiSwitch, cx: &mut Context<Self>) {
        let on = !self.settings.remote.allow.get(which);
        self.settings.remote.allow.set(which, on);
        self.ai_settings_changed(cx);
    }

    /// 目前作用欄的資料夾，可以加進允許清單的才回傳。
    pub(crate) fn folder_to_allow(&self) -> Option<PathBuf> {
        let folder = path::folder(&self.ws.pane().location)?.to_path_buf();
        (!self.settings.remote.folders.contains(&folder)).then_some(folder)
    }

    pub(crate) fn current_folder_allowed(&self) -> bool {
        path::folder(&self.ws.pane().location)
            .is_some_and(|f| self.settings.remote.folders.iter().any(|a| a == f))
    }

    pub fn allow_current_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder_to_allow() {
            self.settings.remote.folders.push(folder);
            self.ai_settings_changed(cx);
        }
    }

    pub fn disallow_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.settings.remote.folders.len() {
            self.settings.remote.folders.remove(index);
            self.ai_settings_changed(cx);
        }
    }

    /// 馬上寫檔：正在服務 AI 的可能是另一個視窗的行程。
    fn ai_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.save_now(None, cx);
        self.apply_remote(cx);
        cx.notify();
    }

    /// AI 動作紀錄的檔案（[`fm_core::ai_log`]）；這次不存檔就沒有。
    pub fn ai_log_file(&self) -> Option<PathBuf> {
        self.config_dir
            .as_ref()
            .map(|folder| folder.join(ai_log::FILE_NAME))
    }

    pub fn open_ai_log(&mut self, cx: &mut Context<Self>) {
        match self.ai_log_file().filter(|file| file.is_file()) {
            Some(file) => (self.ai.log_viewer)(&file),
            None => self.say(t!(app_ai::log_empty), cx),
        }
    }

    pub fn clear_ai_log(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.ai_log_file() else {
            return;
        };
        match ai_log::clear(&file) {
            Err(error) => self.say(t!(app_ai::log_not_cleared(&error.to_string())), cx),
            Ok(()) => self.say(t!(app_ai::log_cleared), cx),
        }
    }

    pub fn copy_ai_command(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.ai.command.clone()));
        self.files.cut = None;
        self.say(t!(app_ai::command_copied), cx);
    }

    fn ai_call(&mut self, call: AppCall, window: &mut Window, cx: &mut Context<Self>) {
        match call {
            AppCall::State(reply) => {
                // 別的視窗可能剛關掉開關或收緊了某個連線的 AI 限制。
                self.reload_ai(cx);
                let _ = reply.try_send(self.ai_state());
            }
            AppCall::Open {
                folder,
                select,
                done,
            } => {
                let result = self.ai_open(folder, select, window, cx);
                let _ = done.try_send(result);
            }
            AppCall::Sites(reply) => {
                let _ = reply.try_send(self.ai_sites(cx));
            }
            AppCall::AddSite(new, reply) => {
                let _ = reply.try_send(self.ai_add_site(*new, cx));
            }
            AppCall::Run(ticket, work) => self.ai_work(ticket, work, window, cx),
            AppCall::Watch(job) => self.ai_row(job, window, cx),
            AppCall::UndoList(reply) => {
                let _ = reply.try_send(self.ai_undo_entries());
            }
            AppCall::Password {
                job,
                name,
                wrong,
                reply,
            } => self.ai_ask_password(job, name, wrong, reply, window, cx),
        }
    }

    /// 原始狀態；哪些可以給 AI 看由管道伺服器過濾。
    fn ai_state(&self) -> State {
        let allow = self.settings.remote.allow;
        let enabled = self.settings.remote.enabled;
        let tabs = self
            .ws
            .tabs()
            .iter()
            .map(|tab| {
                let panes = tab
                    .visible()
                    .iter()
                    .map(|pane| match &pane.location {
                        // 遠端分頁：給連線與伺服器上的路徑；名稱讀不出來的選取項目給不了。
                        Location::Site { id, path } => {
                            // 刪掉了（分頁還開著）、沒開放給 AI 的連線、AI 總開關關著，
                            // 或下載與上傳兩個開關都關著：什麼都不給；
                            // 「從遠端下載」關著（不能列遠端）或限定資料夾以外的，位置與選取不給。
                            let remote_on = enabled && (allow.download || allow.upload);
                            let Some(site) = self.site(id).filter(|s| remote_on && s.ai.allowed)
                            else {
                                return StatePane::default();
                            };
                            let ai = site.ai.clone();
                            let looks = allow.download;
                            let shown = |p: &RemotePath| looks && ai.covers(p);
                            let selected: Vec<String> = pane
                                .listing
                                .selected_entries()
                                .filter_map(|e| e.remote.as_ref())
                                .filter(|r| shown(&r.path))
                                .map(|r| r.path.to_string())
                                .collect();
                            StatePane {
                                folder: None,
                                // 不能列遠端時連「有沒有選取」都不透露。
                                selected_partial: looks
                                    && selected.len() < pane.listing.selected_entries().count(),
                                selected,
                                selected_outside: 0,
                                remote: Some(StateRemote {
                                    id: id.clone(),
                                    name: Some(site.name.clone()),
                                    path: path
                                        .as_ref()
                                        .filter(|p| shown(p))
                                        .map(ToString::to_string),
                                }),
                            }
                        }
                        // 「最近」與資源回收筒的內容只給使用者看，AI 工具拿不到。
                        Location::Recent | Location::RecycleBin => StatePane {
                            folder: None,
                            selected: Vec::new(),
                            selected_outside: 0,
                            selected_partial: false,
                            remote: None,
                        },
                        _ => StatePane {
                            folder: path::folder(&pane.location)
                                .map(|f| f.to_string_lossy().into_owned()),
                            selected: pane
                                .listing
                                .selected_paths()
                                .iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect(),
                            selected_outside: 0,
                            selected_partial: false,
                            remote: None,
                        },
                    })
                    .collect();
                StateTab {
                    panes,
                    active_pane: if tab.dual { tab.active } else { 0 },
                }
            })
            .collect();
        State {
            tabs,
            active_tab: self.ws.active_index(),
            allowed: Vec::new(),
            drives: self.ai_drives(),
        }
    }

    /// 使用者正在打字、回答問題時不打斷。
    fn busy_with_user(&self, window: &Window, cx: &App) -> bool {
        self.files.dialog.is_some()
            || self.files.menu.is_some()
            || self.files.rename.is_some()
            || self.address_editing
            || self.input_focused(window, cx)
    }

    fn ai_open(
        &mut self,
        folder: PathBuf,
        select: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.busy_with_user(window, cx) {
            return Err(t!(app_ai::user_busy).into());
        }
        let id = self.active_id();
        self.leave_search(id, cx);
        self.go_reveal(Location::Folder(folder), select, window, cx);
        Ok(())
    }
}
