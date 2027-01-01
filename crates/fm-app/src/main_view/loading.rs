//! 列目錄、監看、常用位置。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, ListEvent, Location, NameNow, Receiver, WatchEvent};
use fm_core::format::error_text;
use fm_core::pane::{LoadState, Pane};
use fm_core::path;
use gpui_kit::*;

use super::actions::short;
use super::{Main, PaneUi};

/// 後面還有批次時，隔一下再處理，避免每批都重排重畫。
const DRAIN_PAUSE: Duration = Duration::from_millis(30);
/// 累積到超過這麼多個名稱就整個重列。
const MAX_NAMES: usize = 256;
/// 資料夾一直在變（下載中、記錄檔、編譯輸出）時，列完之後隔多久才再列一次。
const BUSY_GAP: Duration = Duration::from_secs(1);
fn lost_notice() -> &'static str {
    fm_core::t!(app_list::loading::lost)
}

/// 兩次監看事件併成一次：看不到了最優先，其次整個重列。
fn merged(first: WatchEvent, next: WatchEvent) -> WatchEvent {
    match (first, next) {
        (WatchEvent::Lost, _) | (_, WatchEvent::Lost) => WatchEvent::Lost,
        (WatchEvent::Names(mut names), WatchEvent::Names(more)) => {
            names.extend(more);
            WatchEvent::Names(names)
        }
        _ => WatchEvent::Changed,
    }
}

/// 清單換內容之前記下某一列畫在哪裡，換完放回原處。
struct Mark {
    /// 那一列的名稱與它離捲動起點多遠（負的是它在畫面中間）。
    at: Option<(OsString, f32)>,
}

impl Mark {
    /// 畫面最上面那一項；在最頂端時不記（新的項目照常出現在上面）。
    fn top(pane: &Pane, ui: &PaneUi) -> Self {
        let at = super::groups::top_row(pane, ui)
            .and_then(|(row, part)| Some((pane.listing.entry(row)?.name.clone(), part)));
        Self { at }
    }

    /// 有改名框、而且看得到的話記它那一列，否則記最上面那一列。
    fn keep(pane: &Pane, ui: &PaneUi, editing: Option<&Path>) -> Self {
        let held = editing.and_then(|path| {
            let layout = super::groups::layout_for(pane, ui);
            let sideways = layout.metrics.sideways;
            let row = pane.listing.row_of_path(path)?;
            let part = super::groups::offset(ui, sideways) - layout.span(row)?.0;
            let shown = if sideways {
                ui.size.width
            } else {
                ui.size.height
            };
            let visible = part <= 0. && -part < f32::from(shown);
            visible.then(|| (pane.listing.entry(row).map(|e| e.name.clone()), part))
        });
        match held {
            Some((Some(name), part)) => Self {
                at: Some((name, part)),
            },
            _ => Self::top(pane, ui),
        }
    }

    fn restore(&self, pane: &Pane, ui: &PaneUi) {
        let Some((name, part)) = &self.at else {
            return;
        };
        let Some(row) = pane.listing.row_of_name(name) else {
            return;
        };
        let layout = super::groups::layout_for(pane, ui);
        if let Some((start, _)) = layout.span(row) {
            super::groups::set_offset(ui, layout.metrics.sideways, start + part);
        }
    }
}

/// 列得出來之後要做什麼。
pub(crate) enum Arrive {
    /// 網址列打的路徑。
    Address,
    /// 捷徑指向的資料夾；`link` 是捷徑檔，目標不在時拿它追一次，追過就是 `None`。
    Shortcut {
        new_tab: bool,
        link: Option<PathBuf>,
        /// 按下捷徑時的分頁與導覽次數。
        from: (u64, u64),
    },
}

pub(crate) fn gone_text(place: &str) -> String {
    fm_core::t!(app_list::loading::shortcut_gone(place))
}

fn lost() -> ListEvent {
    ListEvent::Failed(FmError {
        kind: ErrorKind::Other,
        message: fm_core::t!(app_list::loading::read_interrupted).into(),
        code: None,
    })
}

impl Main {
    pub(crate) fn start_load(&mut self, id: u64, reload: bool, cx: &mut Context<Self>) {
        // 清單借給搜尋結果用的時候不重列，離開搜尋時補做。
        if self.finder.results.contains_key(&id) {
            return;
        }
        if self.in_recent(id) {
            self.show_recent(id, reload, cx);
            // 別的視窗可能記了新的。
            self.load_recent(cx);
            return;
        }
        // 依日期分組的「今天」照這次列目錄的時間算。
        if let Some(pane) = self.ws.pane_by_id_mut(id) {
            pane.listing.set_date_cuts(super::groups::date_cuts());
        }
        // 整個重列就包含了還沒更新的那些。
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.changed_names.clear();
            ui.changed_all = false;
            ui.patching = None;
            // 換了地方就不用再讀原本的；同一個資料夾重列讓它讀完。
            let location = self.ws.pane_by_id(id).map(|p| &p.location);
            if ui.media.as_ref().is_some_and(|m| Some(&m.0) != location) {
                ui.media = None;
            }
        }
        // 前一次還沒回來的遠端清單不要了。
        self.drop_request(id);
        self.drop_git_if_moved(id);
        let receiver = match self.ws.pane_by_id(id).map(|p| &p.location) {
            None => return,
            // 沒有要求連線的遠端分頁不會自己連。
            Some(Location::Site { .. }) => match self.request_list(id, cx) {
                Some(receiver) => receiver,
                None => {
                    if let Some(ui) = self.panes.get_mut(&id) {
                        ui.load = None;
                    }
                    return;
                }
            },
            Some(location) => self.backend.list(location),
        };
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        pane.begin_load(reload);
        self.consume(id, receiver, Vec::new(), cx);
        cx.notify();
    }

    /// 使用者要求重新列出（重試、同一路徑再按 Enter、切回分頁）：斷掉的監看也接回來。
    pub(crate) fn reload(&mut self, id: u64, cx: &mut Context<Self>) {
        self.start_watch(id, cx);
        self.start_load(id, true, cx);
    }

    /// 回到畫面上的欄：補做看不到時欠下的事。
    pub(crate) fn catch_up(&mut self, id: u64, cx: &mut Context<Self>) {
        let loading = self.ws.pane_by_id(id).is_some_and(|p| p.is_loading());
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        let stale = std::mem::take(&mut ui.stale);
        if ui.watch_lost {
            self.start_watch(id, cx);
        }
        if !stale {
            return;
        }
        if !loading {
            self.start_load(id, true, cx);
        } else if let Some(ui) = self.panes.get_mut(&id) {
            ui.reload_again = true;
        }
    }

    /// 畫面上少掉的資料夾，它的逐檔圖示丟掉。
    pub(crate) fn leave_folders(&mut self, cx: &mut Context<Self>) {
        let now: Vec<std::path::PathBuf> = self
            .ws
            .tab()
            .visible()
            .iter()
            .filter_map(|p| path::folder(&p.location).map(Into::into))
            .collect();
        for folder in std::mem::replace(&mut self.shown, now) {
            if !self.shown.contains(&folder) {
                self.images.leave(&folder, cx);
            }
        }
    }

    pub(crate) fn is_visible(&self, id: u64) -> bool {
        self.ws.tab().visible().iter().any(|p| p.id == id)
    }

    fn consume(
        &mut self,
        id: u64,
        receiver: Receiver<ListEvent>,
        first: Vec<ListEvent>,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |this, cx| {
            let mut events = first;
            loop {
                if events.is_empty() {
                    events.push(receiver.recv().await.unwrap_or_else(|_| lost()));
                }
                while let Ok(event) = receiver.try_recv() {
                    events.push(event);
                }
                let batch = std::mem::take(&mut events);
                let finished = this
                    .update(cx, |main, cx| main.apply_events(id, batch, cx))
                    .unwrap_or(true);
                if finished {
                    break;
                }
                cx.background_executor().timer(DRAIN_PAUSE).await;
            }
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.load = Some(task);
        }
    }

    /// 回傳是否已經列完。
    fn apply_events(&mut self, id: u64, events: Vec<ListEvent>, cx: &mut Context<Self>) -> bool {
        let visible = self.is_visible(id);
        let active = self.ws.pane().id == id;
        let editing = self.editing_in(id);
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return true;
        };
        let Some(ui) = self.panes.get_mut(&id) else {
            return true;
        };
        // 重新列出會整批換掉，先記住畫面最上面那一項。
        let now = cx.background_executor().now();
        let had_rows = !pane.listing.is_empty();
        let was_grouped = !pane.listing.groups().is_empty();
        let mark = Mark::keep(pane, ui, editing.as_deref());

        let applied = pane.apply(events);

        // 原本就有分組：換上新清單時照分組的位置放回去；第一次列出不用。
        if applied.finished && (was_grouped || had_rows) {
            mark.restore(pane, ui);
        }
        if let Some(row) = applied.revealed
            && !std::mem::take(&mut ui.keep_scroll)
        {
            super::actions::reveal(pane, ui, row, ScrollStrategy::Center);
        }
        if applied.finished {
            // 失敗的話清單上已經寫了原因，不再自動重列，也不再多講一句。
            let done = matches!(pane.state, LoadState::Done);
            if std::mem::take(&mut ui.lost_pending) && done && active {
                self.notice = Some(lost_notice().into());
            }
            // 重列的間隔從列完起算。
            if std::mem::take(&mut ui.paced_load) {
                ui.watched_at = Some(now);
            }
            // 這一次讀失敗，途中收到的變更照樣要再列；資料夾已經不見的就不用了。
            if std::mem::take(&mut ui.reload_again) && (done || !ui.watch_lost) {
                if visible {
                    let this = cx.entity();
                    cx.defer(move |cx| this.update(cx, |main, cx| main.reload_paced(id, cx)));
                } else {
                    ui.stale = true;
                }
            }
        }
        // 走到一個資料夾並列出來了，記到「最近」。
        let visited = (applied.finished
            && matches!(pane.state, LoadState::Done)
            && pane.navigation() > ui.noted)
            .then(|| {
                ui.noted = pane.navigation();
                pane.location.clone()
            });
        if let Some(location) = visited {
            self.note_recent(&location, false, cx);
        }
        if applied.finished {
            // 列不出來（離線、不見了）的期間發生什麼不知道。
            match self.ws.pane_by_id(id).map(|p| &p.state) {
                Some(LoadState::Done) => self.watch_renames(id, cx),
                _ => self.forget_names(id),
            }
        }
        self.listing_changed(id, applied.finished, cx);
        applied.finished
    }

    /// 這一欄正在改名的那個檔：清單換內容時讓它留在原來的位置。
    fn editing_in(&self, id: u64) -> Option<PathBuf> {
        let renaming = self.files.rename.as_ref().filter(|r| r.pane == id);
        renaming.map(|r| r.target.path.clone())
    }

    /// 清單的內容變了（列出一批，或只更新幾項）之後要跟著做的事。
    fn listing_changed(&mut self, id: u64, finished: bool, cx: &mut Context<Self>) {
        self.find_again(id, finished);
        if finished {
            self.fill_sizes(id);
            self.check_jump(id, cx);
            self.finish_select(id);
            self.refresh_git(id, cx);
            self.ensure_media(id, cx);
        }
        self.this_pc_listed(id, finished, cx);
        if self.ws.pane().id == id {
            self.sync_preview(cx);
        }
        cx.notify();
    }

    /// 只重讀有變的那幾個名稱；問不到就整個重列。
    fn patch(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(folder) = self.folder_of(id) else {
            return self.start_load(id, true, cx);
        };
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        let names = std::mem::take(&mut ui.changed_names);
        let asked = self.ws.pane_by_id(id).map(|p| p.navigation());
        let receiver = self
            .backend
            .stat_names(&folder, names.into_iter().collect());
        let task = cx.spawn(async move |this, cx| {
            let found = receiver.recv().await;
            let _ = this.update(cx, |main, cx| {
                // 回來之前換了地方、開始搜尋：問的是舊清單，丟掉。
                let now = main.ws.pane_by_id(id).map(|p| p.navigation());
                if now != asked || !main.patchable(id) {
                    return main.drop_patch(id, cx);
                }
                match found {
                    Ok(Ok(changes)) => main.apply_patch(id, changes, cx),
                    _ => main.start_load(id, true, cx),
                }
            });
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.patching = Some(task);
        }
    }

    fn drop_patch(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        ui.patching = None;
        if ui.changed_all || !ui.changed_names.is_empty() {
            self.reload_paced(id, cx);
        }
    }

    fn apply_patch(&mut self, id: u64, changes: Vec<NameNow>, cx: &mut Context<Self>) {
        let editing = self.editing_in(id);
        let now = cx.background_executor().now();
        let (Some(pane), Some(ui)) = (self.ws.pane_by_id_mut(id), self.panes.get_mut(&id)) else {
            return;
        };
        ui.patching = None;
        let mark = Mark::keep(pane, ui, editing.as_deref());
        let revealed = pane.patch(changes);
        mark.restore(pane, ui);
        if let Some(row) = revealed
            && !std::mem::take(&mut ui.keep_scroll)
        {
            super::actions::reveal(pane, ui, row, ScrollStrategy::Center);
        }
        ui.watched_at = Some(now);
        let again = ui.changed_all || !ui.changed_names.is_empty();
        self.watch_renames(id, cx);
        self.listing_changed(id, true, cx);
        if again {
            self.reload_paced(id, cx);
        }
    }

    pub(crate) fn start_watch(&mut self, id: u64, cx: &mut Context<Self>) {
        let watched = self
            .ws
            .pane_by_id(id)
            .and_then(|pane| path::folder(&pane.location));
        // 正在被改名、搬走或丟掉的資料夾先不監看，做完再接回。
        if self.finder.results.contains_key(&id)
            || watched.is_some_and(|folder| self.is_held(folder))
        {
            if let Some(ui) = self.panes.get_mut(&id) {
                ui.watch = None;
                ui.watch_lost = true;
            }
            return;
        }
        let task = watched.map(|folder| {
            let receiver = self.backend.watch(folder);
            cx.spawn(async move |this, cx| {
                while let Ok(mut event) = receiver.recv().await {
                    while let Ok(next) = receiver.try_recv() {
                        event = merged(event, next);
                    }
                    let lost = matches!(event, WatchEvent::Lost);
                    let alive = this
                        .update(cx, |main, cx| main.watched(id, event, cx))
                        .is_ok();
                    if lost || !alive {
                        break;
                    }
                }
            })
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.watch = task;
            ui.watch_lost = false;
            ui.lost_pending = false;
        }
    }

    /// 監看送來的事件：知道是哪些名稱就記下來，之後只更新它們。
    fn watched(&mut self, id: u64, event: WatchEvent, cx: &mut Context<Self>) {
        let lost = matches!(event, WatchEvent::Lost);
        match event {
            WatchEvent::Names(names) => {
                if let Some(ui) = self.panes.get_mut(&id) {
                    ui.changed_names.extend(names);
                    ui.changed_all |= ui.changed_names.len() > MAX_NAMES;
                }
                self.changed(id, false, cx);
            }
            _ => self.folder_changed(id, lost, cx),
        }
    }

    /// 資料夾變了、但不知道是哪些：整個重列。
    pub(crate) fn folder_changed(&mut self, id: u64, lost: bool, cx: &mut Context<Self>) {
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.changed_all = true;
        }
        self.changed(id, lost, cx);
    }

    fn changed(&mut self, id: u64, lost: bool, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder_of(id) {
            self.sizes_changed(&folder);
        }
        let visible = self.is_visible(id);
        // 看不到或斷掉的期間發生什麼不知道。
        if lost || !visible {
            self.forget_names(id);
        }
        let active = self.ws.pane().id == id;
        let Some(pane) = self.ws.pane_by_id(id) else {
            return;
        };
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        ui.watch_lost |= lost;
        if lost {
            ui.later = None;
        }
        // 背景分頁只記下來，切回來才重列。
        if !visible {
            ui.stale = true;
            return;
        }
        if lost {
            match pane.state {
                LoadState::Done if active => self.notice = Some(lost_notice().into()),
                LoadState::Done => {}
                LoadState::Failed(_) => return,
                _ => ui.lost_pending = true,
            }
            cx.notify();
        }
        if lost {
            self.reload_changed(id, cx);
        } else {
            self.reload_paced(id, cx);
        }
    }

    /// 偶爾變一下馬上重列；連續一直變的話改成列完隔 `BUSY_GAP` 再列，最後一次變化不會漏掉。
    fn reload_paced(&mut self, id: u64, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        // 看不到或正在列的先記著，列完再回到這裡。
        if !self.is_visible(id) || self.ws.pane_by_id(id).is_some_and(|p| p.is_loading()) {
            return self.reload_changed(id, cx);
        }
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        // 已經排好下一次了；正在更新的做完會再回到這裡。
        if ui.later.is_some() || ui.patching.is_some() {
            return;
        }
        let since = ui.watched_at.map(|at| now.saturating_duration_since(at));
        ui.streak = match since {
            Some(since) if since < BUSY_GAP => ui.streak.saturating_add(1),
            _ => 0,
        };
        match since {
            // 改名、存檔這種連續兩三下的不算忙。
            Some(since) if ui.streak >= 2 => {
                let timer = cx.background_executor().timer(BUSY_GAP - since);
                ui.later = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |main, cx| {
                        if let Some(ui) = main.panes.get_mut(&id) {
                            ui.later = None;
                        }
                        main.reload_changed(id, cx);
                    });
                }));
            }
            _ => self.reload_changed(id, cx),
        }
    }

    /// 資料夾變了要重列：看不到就先記著，正在列就列完再一次。
    fn reload_changed(&mut self, id: u64, cx: &mut Context<Self>) {
        let visible = self.is_visible(id);
        let loading = self.ws.pane_by_id(id).is_some_and(|p| p.is_loading());
        let patchable = self.patchable(id);
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        if !visible {
            ui.stale = true;
        } else if loading {
            ui.reload_again = true;
        } else if !ui.changed_all && !ui.changed_names.is_empty() && patchable {
            // 正在更新的話，做完會接著更新這一批。
            if ui.patching.is_none() {
                self.patch(id, cx);
            }
        } else {
            ui.paced_load = true;
            self.start_load(id, true, cx);
        }
    }

    /// 清單現在是一個列完的本機資料夾，可以只更新其中幾項。
    fn patchable(&self, id: u64) -> bool {
        !self.finder.results.contains_key(&id)
            && !self.in_recent(id)
            && self.ws.pane_by_id(id).is_some_and(|p| {
                matches!(p.location, Location::Folder(_)) && matches!(p.state, LoadState::Done)
            })
    }

    /// 網址列按 Enter。路徑不存在就說明，停在原地。
    pub(crate) fn submit_address(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submit_remote(text, window, cx) {
            return;
        }
        let location = match path::parse(text, |name| std::env::var(name).ok()) {
            Ok(location) => location,
            Err(message) => {
                self.notice = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.address_editing = false;
        self.notice = None;
        self.focus_pane(window, cx);
        let id = self.active_id();
        // 每一欄只認最後一次輸入的路徑。
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.probe = None;
        }
        if location == self.ws.pane().location {
            self.leave_search(id, cx);
            self.sync_filter_input(window, cx);
            self.reload(id, cx);
            return;
        }
        // 「最近」不是資料夾，沒有東西可以先列列看，直接開。
        if matches!(location, Location::Recent | Location::RecycleBin) {
            return self.go(location, window, cx);
        }
        self.probe_location(location, Arrive::Address, window, cx);
    }

    /// 從捷徑走到資料夾：跟網址列一樣先確認開得了，離線的 NAS 只顯示「等待回應」。
    pub(crate) fn go_shortcut(
        &mut self,
        folder: PathBuf,
        arrive: Arrive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = folder.to_string_lossy();
        // `\\伺服器` 這種要當成伺服器列共用資料夾。
        let location =
            path::parse(&text, |_| None).unwrap_or_else(|_| Location::Folder(folder.clone()));
        self.probe_location(location, arrive, window, cx);
    }

    /// 先列列看，有結果才換過去。
    fn probe_location(
        &mut self,
        location: Location,
        arrive: Arrive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.active_id();
        let receiver = self.backend.list(&location);
        let waiting = SharedString::from(fm_core::t!(app_list::loading::waiting(&path::text_of(
            &location
        ))));
        let task = cx.spawn_in(window, async move |this, cx| {
            // 「等待回應」不算成功，等到真的有結果才換位置。
            let first = loop {
                let event = receiver.recv().await.unwrap_or_else(|_| lost());
                if !matches!(event, ListEvent::Slow) {
                    break event;
                }
                let shown = this.update(cx, |main, cx| {
                    if main.ws.pane().id == id {
                        main.notice = Some(waiting.clone());
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            };
            let _ = this.update_in(cx, |main, window, cx| {
                if main.notice.as_ref() == Some(&waiting) {
                    main.notice = None;
                    cx.notify();
                }
                main.finish_probe((id, arrive), location, receiver, first, window, cx);
            });
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.probe = Some(task);
        }
        cx.notify();
    }

    fn finish_probe(
        &mut self,
        (id, arrive): (u64, Arrive),
        location: Location,
        receiver: Receiver<ListEvent>,
        first: ListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 捷徑的結果：使用者已經切走或去了別的地方就整個不要。
        if let Arrive::Shortcut { from, .. } = &arrive
            && *from != self.here()
        {
            return;
        }
        let new_tab = matches!(arrive, Arrive::Shortcut { new_tab: true, .. });
        // 開新分頁的捷徑：任何失敗都在原地說明，不開出打不開的分頁。
        if let ListEvent::Failed(error) = &first
            && (new_tab
                || matches!(
                    error.kind,
                    ErrorKind::NotFound | ErrorKind::Unsupported | ErrorKind::Other
                ))
        {
            let place = path::text_of(&location);
            let gone =
                matches!(arrive, Arrive::Shortcut { .. }) && error.kind == ErrorKind::NotFound;
            // 目標不在原位：先追一次。
            if gone
                && let Arrive::Shortcut {
                    new_tab,
                    link: Some(link),
                    from,
                } = arrive
            {
                return self.find_moved(link, place, new_tab, from, cx);
            }
            self.notice = Some(
                match gone {
                    true => gone_text(&place),
                    false => fm_core::t!(app_list::loading::cannot_open(
                        &short(&place),
                        &error_text(error)
                    )),
                }
                .into(),
            );
            cx.notify();
            return;
        }
        if new_tab {
            return self.open_in_new_tab(location, cx);
        }
        self.want(&location);
        self.jump = None;
        self.leave_search(id, cx);
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        let before = pane.location.clone();
        pane.navigate(location, None);
        pane.begin_load(false);
        self.entered(id, window, cx);
        self.consume(id, receiver, vec![first], cx);
        self.follow_move(id, before, window, cx);
    }

    /// 重列常用位置，每個磁碟的容量都重問（啟動、F5）。
    pub(crate) fn load_places(&mut self, cx: &mut Context<Self>) {
        let want = PlacesWant {
            all: true,
            changed: None,
        };
        self.query_places(want, cx);
    }

    /// 磁碟清單變了；`mask` 是指到的磁碟代號，不知道是哪個就是 0。
    pub(crate) fn drives_changed(&mut self, mask: u32, cx: &mut Context<Self>) {
        let want = PlacesWant {
            all: false,
            changed: Some(mask),
        };
        self.query_places(want, cx);
    }

    /// 同時最多一個查詢；查詢中再要的併成一次，做完再查。
    fn query_places(&mut self, want: PlacesWant, cx: &mut Context<Self>) {
        if self.places_busy {
            let next = self.places_next.get_or_insert_default();
            next.all |= want.all;
            if let Some(mask) = want.changed {
                next.changed = Some(next.changed.unwrap_or(0) | mask);
            }
            return;
        }
        self.places_busy = true;
        // 啟動與 F5 全部重讀名稱；磁碟變動只重讀指到的。
        let reread = if want.all {
            u32::MAX
        } else {
            want.changed.unwrap_or(0)
        };
        let receiver = self.backend.places(reread);
        cx.spawn(async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update(cx, |main, cx| {
                main.places_busy = false;
                match result {
                    Ok(Ok(places)) => {
                        let before = main.listed_names();
                        main.places = places;
                        if let Some(mask) = want.changed {
                            main.drives_relisted(&before, mask, cx);
                        }
                        if want.all {
                            main.refresh_disks(cx);
                        }
                    }
                    Ok(Err(error)) => {
                        main.notice = Some(
                            fm_core::t!(app_list::loading::places_unreadable(&error.message))
                                .into(),
                        );
                    }
                    Err(_) => {}
                }
                if let Some(next) = main.places_next.take() {
                    main.query_places(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 一次常用位置查詢回來後要做什麼。
#[derive(Default)]
pub(crate) struct PlacesWant {
    /// 每個磁碟的容量都重問。
    all: bool,
    /// 因為磁碟變動：通知指到的磁碟代號。
    changed: Option<u32>,
}
