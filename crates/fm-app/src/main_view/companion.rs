//! 跟工作管理員 TM 互通：找 TM、叫它選好占用檔案的程式；
//! 接 `fm.exe --select` 轉過來的路徑，開資料夾並選好。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fm_core::api::{EntryKind, ErrorKind, FmError, Location};
use fm_core::ops::{ItemResult, Outcome, Request};
use fm_core::path;
use fm_win::Listener;
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::Main;

/// 找過一次之後，至少隔這麼久才再找。
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// 複製、搬移時占用的是目的地那個同名檔案（`COPYENGINE_E_SHARING_VIOLATION_DEST`）。
const BUSY_DESTINATION: u32 = 0x8027_0028;

#[derive(Default)]
pub struct Companion {
    /// 找到的 `tm.exe`；沒有就不出現任何跟 TM 有關的按鈕。
    tm: Option<PathBuf>,
    looked: Option<Instant>,
    looking: Option<Task<()>>,
    /// 因為被占用而失敗的項目 → 要去查誰占用的那個檔案。
    busy: HashMap<PathBuf, PathBuf>,
    /// 接 `--select` 的轉送。
    listener: Option<Listener>,
    listening: Option<Task<()>>,
    /// 按了訊息旁的按鈕、正在查是誰。
    asking: Option<Task<()>>,
    /// （欄、要選的項目）：那一欄列完就選它。
    select: Option<(u64, PathBuf)>,
}

fn in_use(failure: &FmError) -> bool {
    failure.kind == ErrorKind::InUse || matches!(failure.code, Some(32 | 33))
}

fn same_name(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase()
}

impl Main {
    /// 有沒有可以打開的工作管理員。
    pub fn has_task_manager(&self) -> bool {
        self.companion.tm.is_some()
    }

    /// 在背景找 TM。開視窗與視窗回到前面時叫。
    pub(crate) fn look_for_task_manager(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.clone() else {
            return;
        };
        let now = cx.background_executor().now();
        if self
            .companion
            .looked
            .is_some_and(|at| now.saturating_duration_since(at) < LOOK_AGAIN)
        {
            return;
        }
        self.companion.looked = Some(now);
        let answer = shell.task_manager();
        self.companion.looking = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(found)) = answer.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                if main.companion.tm != found {
                    main.companion.tm = found;
                    cx.notify();
                }
            });
        }));
    }

    /// 打開 TM，選好這個程式。
    pub fn show_in_task_manager(&mut self, pid: u32, created: u64, cx: &mut Context<Self>) {
        let (Some(shell), Some(tm)) = (self.shell.clone(), self.companion.tm.clone()) else {
            return;
        };
        let reply = shell.show_in_task_manager(&tm, pid, created);
        self.shell_reply(
            fm_core::t!(app_tools::holders::no_task_manager),
            reply,
            |()| None,
            cx,
        );
    }

    /// 「被占用」訊息旁的按鈕：只有一個程式就直接打開 TM；
    /// 好幾個、沒有或查不到就開「誰占用這個檔案」。
    pub fn ask_who(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.clone() else {
            return;
        };
        let answer = shell.holders(&file);
        self.companion.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let found = answer.recv().await;
            let _ = this.update_in(cx, |main, window, cx| match found {
                Ok(Ok(found)) if found.len() == 1 => {
                    main.show_in_task_manager(found[0].pid, found[0].created, cx);
                }
                _ if main.files.dialog.is_none() => main.show_holders(file, window, cx),
                _ => {}
            });
        }));
    }

    /// 這個失敗的項目旁要不要放按鈕；要的話回傳去查哪個檔案。
    pub(crate) fn busy_file(&self, item: &Path) -> Option<PathBuf> {
        self.companion.tm.as_ref()?;
        self.shell.as_ref()?;
        self.companion.busy.get(item).cloned()
    }

    /// 工作做完：記下哪些是因為檔案被占用。資料夾查不到是誰，不記。
    pub(crate) fn note_busy(&mut self, request: &Request, outcome: &Outcome) {
        for item in &outcome.items {
            self.companion.busy.remove(&item.source);
            let ItemResult::Failed(failure) = &item.result else {
                continue;
            };
            if !in_use(failure) {
                continue;
            }
            let file = match request {
                Request::Copy { into, .. } | Request::Move { into, .. }
                    if failure.code == Some(BUSY_DESTINATION) =>
                {
                    let Some(name) = item.source.file_name() else {
                        continue;
                    };
                    into.join(name)
                }
                _ => item.source.clone(),
            };
            if !self.is_folder(&item.source) {
                self.companion.busy.insert(item.source.clone(), file);
            }
        }
    }

    /// 清單上看得到它是資料夾。
    fn is_folder(&self, item: &Path) -> bool {
        let panes = self.ws.tabs().iter().flat_map(|tab| &tab.panes);
        panes
            .filter_map(|pane| {
                let row = pane.listing.row_of_path(item)?;
                pane.listing.entry(row)
            })
            .any(|entry| entry.kind != EntryKind::File)
    }

    /// 開始接別的 `fm.exe` 轉過來的路徑。
    pub fn listen_for_selects(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let Some(listener) = fm_win::listen(handle.hwnd.get(), id) else {
            return;
        };
        let requests = listener.requests.clone();
        self.companion.listener = Some(listener);
        self.companion.listening = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(item) = requests.recv().await {
                let selected = this.update_in(cx, |main, window, cx| {
                    main.open_and_select(item, window, cx);
                });
                if selected.is_err() {
                    break;
                }
            }
        }));
    }

    /// 這個視窗剛被使用：下一個 `--select` 優先給它。
    pub(crate) fn mark_used(&self) {
        if let Some(listener) = &self.companion.listener {
            listener.used();
        }
    }

    /// 開 `item` 所在的資料夾並選好它。已經開成分頁就切過去，沒有就開新分頁。
    /// 只選取，不開啟、不執行。
    pub fn open_and_select(&mut self, item: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // 磁碟機、共用資料夾的根沒有上一層：開它自己。
        let (folder, item) = match item.parent() {
            Some(parent) => (parent.to_path_buf(), Some(item)),
            None => (item, None),
        };
        let shows = |location: &Location| {
            path::folder(location).is_some_and(|open| same_name(open, &folder))
        };
        let active = self.ws.active_index();
        let found = std::iter::once(active)
            .chain(0..self.ws.tabs().len())
            .find_map(|index| {
                let tab = &self.ws.tabs()[index];
                let side = tab.visible().iter().position(|p| shows(&p.location))?;
                Some((index, (tab.visible().len() > 1).then_some(side)))
            });
        match found {
            Some((index, side)) => {
                self.select_tab(index, window, cx);
                if let Some(side) = side {
                    self.activate(side, window, cx);
                    self.focus_pane(window, cx);
                }
            }
            None => {
                let location = Location::Folder(folder);
                self.want(&location);
                self.ws.open_tab(location, true);
                self.show_tab(window, cx);
                self.save_soon(cx);
            }
        }
        let id = self.active_id();
        self.leave_search(id, cx);
        self.ws.pane_mut().listing.set_filter("");
        self.sync_filter_input(window, cx);
        self.companion.select = item.map(|item| (id, item));
        // 重列一次：剛建立的檔案也選得到；列完由 `finish_select` 選。
        self.reload(id, cx);
        cx.notify();
    }

    /// 那一欄列完了：選好要選的項目。檔名不分大小寫。
    pub(crate) fn finish_select(&mut self, id: u64) {
        let Some((pane_id, item)) = self.companion.select.clone().filter(|s| s.0 == id) else {
            return;
        };
        self.companion.select = None;
        let Some(pane) = self.ws.pane_by_id_mut(pane_id) else {
            return;
        };
        let Some(folder) = path::folder(&pane.location).map(Path::to_path_buf) else {
            return;
        };
        if item.parent().is_none_or(|p| !same_name(p, &folder)) {
            return;
        }
        let Some(name) = item.file_name() else {
            return;
        };
        let wanted = pane
            .listing
            .all_names()
            .find(|n| same_name(Path::new(n), Path::new(name)))
            .map(|n| folder.join(n));
        let Some(wanted) = wanted else {
            return;
        };
        let row = pane.listing.select_paths(std::slice::from_ref(&wanted));
        if let (Some(row), Some(ui)) = (row, self.panes.get(&pane_id))
            && let Some(pane) = self.ws.pane_by_id(pane_id)
        {
            super::actions::reveal(pane, ui, row, ScrollStrategy::Center);
        }
    }
}
