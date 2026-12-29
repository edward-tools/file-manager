//! 整機搜尋。結果借用作用欄原本的清單元件顯示：原本的清單先收起來，離開搜尋再放回去。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fm_core::api::{ErrorKind, Location};
use fm_core::format::{error_text, group_digits};
use fm_core::listing::Listing;
use fm_core::pane::LoadState;
use fm_core::path;
use fm_core::search::{Found, IndexStatus, Query, Scope, Search};
use gpui_kit::*;

use super::Main;

/// 停手這麼久才查，不會每打一個字查一次。
const TYPING_PAUSE: Duration = Duration::from_millis(150);
const LIMIT: usize = 1000;
pub const NO_CHANGES_HERE: &str = "搜尋結果不能這樣做，請先「開啟所在資料夾」。";

/// 一欄正在顯示搜尋結果時，要記住的事。
pub struct Results {
    saved: Listing,
    saved_scroll: UniformListScrollHandle,
    pub text: String,
    pub total: usize,
    /// 索引還沒建完時查到的。
    pub partial: bool,
    /// 已經打了新的字，結果還沒回來。
    pub pending: bool,
    /// 清單是舊的字查到的：可以看，不可以對它動作。
    stale: bool,
    pub error: Option<SharedString>,
    /// 換掉它就丟掉舊查詢的 `Receiver`，晚到的結果蓋不到新的。
    task: Option<Task<()>>,
}

/// 照目前排序方式的空清單。
fn empty_results(current: &Listing, show_hidden: bool) -> Listing {
    if current.is_ranked() {
        Listing::ranked(current.sort(), show_hidden)
    } else {
        Listing::new(current.sort(), show_hidden)
    }
}

pub struct Finder {
    pub(crate) backend: Option<Arc<dyn Search>>,
    /// 範圍切到整台電腦的欄。
    computer: HashSet<u64>,
    pub results: HashMap<u64, Results>,
    pub status: IndexStatus,
    watching: Option<Task<()>>,
}

impl Finder {
    pub(crate) fn new(backend: Option<Arc<dyn Search>>) -> Self {
        Self {
            backend,
            computer: HashSet::new(),
            results: HashMap::new(),
            status: IndexStatus::Off,
            watching: None,
        }
    }

    /// 存設定時要用原本清單的排序，不是搜尋結果的。
    pub(crate) fn saved_listing(&self, pane: u64) -> Option<&Listing> {
        self.results.get(&pane).map(|r| &r.saved)
    }
}

impl Main {
    pub fn can_search(&self) -> bool {
        self.finder.backend.is_some()
    }

    /// 這一欄的搜尋框是不是在找整台電腦。
    pub fn searches_computer(&self, pane: u64) -> bool {
        // 遠端分頁的搜尋框只過濾目前資料夾。
        self.finder.computer.contains(&pane) && self.remote_pane(pane).is_none()
    }

    /// 這一欄現在顯示的是搜尋結果。
    pub fn showing_results(&self, pane: u64) -> bool {
        self.finder.results.contains_key(&pane)
    }

    /// 打的字已經變了而新結果還沒回來：Enter 之類的不可以開到舊的項目。
    pub(crate) fn results_stale(&self, pane: u64) -> bool {
        self.finder.results.get(&pane).is_some_and(|r| r.stale)
    }

    pub(crate) fn active_showing_results(&self) -> bool {
        self.showing_results(self.active_id())
    }

    /// 工具列的兩個範圍鈕。
    pub fn set_search_scope(
        &mut self,
        computer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_search() || self.files.dialog.is_some() {
            return;
        }
        let id = self.active_id();
        if computer && self.remote_pane(id).is_some() {
            return self.say(super::net::NOT_HERE, cx);
        }
        let text = self.filter.read(cx).value().to_string();
        if computer {
            if self.finder.computer.insert(id) {
                self.apply_filter("", cx);
                self.search_input(&text, cx);
            }
        } else if self.finder.computer.contains(&id) {
            self.leave_search(id, cx);
            self.apply_filter(&text, cx);
        }
        self.sync_filter_input(window, cx);
        cx.notify();
    }

    /// Ctrl+Shift+F。
    pub fn focus_computer_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_search() || self.files.dialog.is_some() {
            return;
        }
        self.set_search_scope(true, window, cx);
        self.focus_filter_box(window, cx);
    }

    /// 回原本的資料夾，範圍也切回「這個資料夾」。
    pub(crate) fn leave_search(&mut self, id: u64, cx: &mut Context<Self>) {
        self.restore_listing(id, cx);
        self.finder.computer.remove(&id);
    }

    /// 關掉的分頁不留搜尋狀態。
    pub(crate) fn forget_search(&mut self, id: u64) {
        self.finder.results.remove(&id);
        self.finder.computer.remove(&id);
    }

    /// 框裡的字變了（組字中不會走到這裡）。
    pub(crate) fn search_input(&mut self, text: &str, cx: &mut Context<Self>) {
        let id = self.active_id();
        if text.trim().is_empty() {
            self.restore_listing(id, cx);
            return;
        }
        self.enter_results(id, cx);
        if let Some(results) = self.finder.results.get_mut(&id) {
            if results.text == text {
                return;
            }
            results.text = text.to_owned();
            results.stale = true;
        }
        self.run_query(id, cx);
    }

    fn enter_results(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.finder.results.contains_key(&id) {
            return;
        }
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(ui)) = (self.ws.pane_by_id_mut(id), self.panes.get_mut(&id)) else {
            return;
        };
        pane.abandon_load();
        ui.load = None;
        ui.watch = None;
        ui.probe = None;
        ui.watch_lost = true;
        let ranked = Listing::ranked(pane.listing.sort(), show_hidden);
        let results = Results {
            saved: std::mem::replace(&mut pane.listing, ranked),
            saved_scroll: std::mem::replace(&mut ui.scroll, UniformListScrollHandle::new()),
            text: String::new(),
            total: 0,
            partial: false,
            pending: true,
            stale: true,
            error: None,
            task: None,
        };
        self.finder.results.insert(id, results);
        self.sync_preview(cx);
    }

    /// 放回原本的清單（選取、游標、捲動位置都還在），並補上離開期間的變化。
    fn restore_listing(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(results) = self.finder.results.remove(&id) else {
            return;
        };
        let show_hidden = self.ws.show_hidden();
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        pane.listing = results.saved;
        pane.listing.set_show_hidden(show_hidden);
        let loaded = !matches!(pane.state, LoadState::Idle);
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = results.saved_scroll;
            ui.stale = false;
        }
        self.start_watch(id, cx);
        self.start_load(id, loaded, cx);
        self.sync_preview(cx);
    }

    fn wake_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.finder.backend.clone() else {
            return;
        };
        search.wake();
        if self.finder.watching.is_some() {
            return;
        }
        let receiver = search.status();
        self.finder.watching = Some(cx.spawn(async move |this, cx| {
            while let Ok(status) = receiver.recv().await {
                if this
                    .update(cx, |main, cx| main.index_changed(status, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn index_changed(&mut self, status: IndexStatus, cx: &mut Context<Self>) {
        let finished = matches!(status, IndexStatus::Ready { .. })
            && matches!(self.finder.status, IndexStatus::Scanning { .. });
        self.finder.status = status;
        // 清單建完了：之前查到一半的結果重查一次。
        if finished {
            let stale: Vec<u64> = self
                .finder
                .results
                .iter()
                .filter(|(_, r)| r.partial)
                .map(|(&id, _)| id)
                .collect();
            stale.into_iter().for_each(|id| self.run_query(id, cx));
        }
        cx.notify();
    }

    pub(crate) fn run_query(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(search) = self.finder.backend.clone() else {
            return;
        };
        self.wake_search(cx);
        let Some(results) = self.finder.results.get_mut(&id) else {
            return;
        };
        results.pending = true;
        results.error = None;
        let query = Query {
            text: results.text.clone(),
            scope: Scope::Everything,
            limit: LIMIT,
        };
        results.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let answer = search.find(query).recv().await;
            let _ = this.update(cx, |main, cx| match answer {
                Ok(Ok(found)) => main.show_found(id, found, cx),
                Ok(Err(error)) => main.search_failed(id, error_text(&error), cx),
                Err(_) => main.search_failed(id, "搜尋沒有回應。".to_owned(), cx),
            });
        }));
        cx.notify();
    }

    /// 舊的字查到的列已經過期，清掉；畫面改顯示錯誤與重試。
    fn search_failed(&mut self, id: u64, why: String, cx: &mut Context<Self>) {
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(results)) =
            (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
        else {
            return;
        };
        results.pending = false;
        results.stale = false;
        results.total = 0;
        results.partial = false;
        results.error = Some(why.into());
        pane.listing = empty_results(&pane.listing, show_hidden);
        self.sync_preview(cx);
        cx.notify();
    }

    fn show_found(&mut self, id: u64, found: Found, cx: &mut Context<Self>) {
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(results)) =
            (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
        else {
            return;
        };
        results.pending = false;
        results.stale = false;
        results.error = None;
        results.total = found.total;
        results.partial = found.partial;
        let mut listing = empty_results(&pane.listing, show_hidden);
        let mut entries = found.entries;
        for entry in &mut entries {
            // 「類型」欄在搜尋結果裡改放所在資料夾，排序也照它。
            let folder = entry.location.parent().unwrap_or(&entry.location);
            entry.type_name = Arc::from(folder.to_string_lossy().as_ref());
        }
        let selected = pane.listing.selected_paths();
        listing.append(entries);
        listing.refresh();
        listing.select_paths(&selected);
        pane.listing = listing;
        self.fill_sizes(id);
        self.sync_preview(cx);
        cx.notify();
    }

    /// 「開啟所在資料夾」：走過去並選取它。
    pub fn open_containing(&mut self, item: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if fm_core::site::is_key(&item) {
            return;
        }
        let Some(parent) = item.parent().map(Path::to_path_buf) else {
            return;
        };
        let id = self.active_id();
        self.leave_search(id, cx);
        self.go_reveal(Location::Folder(parent), Some(item.clone()), window, cx);
        self.jump = Some((id, item, false));
    }

    /// 從結果走過去之後：目標已經不在就說明，並請索引拿掉。
    pub(crate) fn check_jump(&mut self, id: u64) {
        let Some((pane, target, itself)) = self.jump.clone().filter(|j| j.0 == id) else {
            return;
        };
        let Some(state) = self.ws.pane_by_id(pane) else {
            return;
        };
        let gone = match &state.state {
            LoadState::Failed(error) => error.kind == ErrorKind::NotFound,
            LoadState::Done if !itself => {
                path::folder(&state.location) == target.parent()
                    && target
                        .file_name()
                        .is_some_and(|name| !state.listing.all_names().any(|n| n == name))
            }
            _ => false,
        };
        self.jump = None;
        if gone {
            self.gone(&target);
        }
    }

    pub(crate) fn gone(&mut self, item: &Path) {
        if let Some(search) = &self.finder.backend {
            search.forget(item);
        }
        self.notice = Some(
            format!(
                "「{}」已經不在了，已從搜尋清單拿掉。",
                fm_core::fileops::file_name(item)
            )
            .into(),
        );
    }

    /// 開檔時才發現不在了：也從畫面上的結果拿掉。
    pub(crate) fn drop_result(&mut self, item: &Path, cx: &mut Context<Self>) {
        self.gone(item);
        let again: Vec<u64> = self.finder.results.keys().copied().collect();
        again.into_iter().for_each(|id| self.run_query(id, cx));
    }

    /// 狀態列左邊那句。
    pub(crate) fn results_text(&self, id: u64, shown: usize) -> Option<String> {
        let results = self.finder.results.get(&id)?;
        if results.error.is_some() && !results.pending {
            return Some("搜尋失敗".into());
        }
        if results.pending && results.total == 0 {
            return Some("搜尋中…".into());
        }
        let total = group_digits(results.total as u64);
        let mut text = format!("找到 {total} 個");
        if results.total > shown {
            text.push_str(&format!("，列出前 {} 個", group_digits(shown as u64)));
        }
        if results.pending {
            text.push_str("　搜尋中…");
        }
        Some(text)
    }

    /// 清單上方那一行：索引的狀況。
    pub(crate) fn index_note(&self) -> Option<String> {
        match &self.finder.status {
            IndexStatus::Scanning { items, usable } => {
                let can = if *usable {
                    "現在就可以搜，結果還不完整"
                } else {
                    "等一下就可以搜"
                };
                Some(format!(
                    "正在建立清單，已掃 {} 個；{can}",
                    group_digits(*items)
                ))
            }
            IndexStatus::Failed(why) => Some(format!("清單建不起來：{why}")),
            IndexStatus::Off | IndexStatus::Ready { .. } => None,
        }
    }
}
