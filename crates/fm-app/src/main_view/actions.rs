//! 使用者的指令：導覽、分頁、雙欄、選取、開啟、過濾、釘選。

use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::api::{Entry, EntryKind, ErrorKind, FmError, Location, Receiver};
use fm_core::format::error_text;
use fm_core::listing::{Sort, SortColumn};
use fm_core::pane::{Pane, ThumbSize, ViewMode};
use fm_core::{path, site};
use gpui_kit::*;

use super::loading::{Arrive, gone_text};
use super::{Main, PaneUi, groups};
use crate::theme::row_height;

/// 捷徑的回覆超過這麼久就在狀態列寫在等哪裡。
const SHORTCUT_SLOW: Duration = Duration::from_millis(500);
/// 最久等多久。
const SHORTCUT_LIMIT: Duration = Duration::from_secs(10);

fn no_reply() -> &'static str {
    fm_core::t!(app_list::actions::no_reply)
}

/// 狀態列放不下時截名稱或路徑的中間，後面的原因才看得到。
pub(crate) fn short(text: &str) -> String {
    const HEAD: usize = 10;
    const TAIL: usize = 14;
    let count = text.chars().count();
    if count <= HEAD + TAIL + 1 {
        return text.to_owned();
    }
    let head: String = text.chars().take(HEAD).collect();
    let tail: String = text.chars().skip(count - TAIL).collect();
    format!("{head}…{tail}")
}

fn cannot_open(link: &Path, reason: &str) -> SharedString {
    let name = link.file_name().unwrap_or(link.as_os_str());
    fm_core::t!(app_list::actions::cannot_open(
        &short(&name.to_string_lossy()),
        reason
    ))
    .into()
}

/// 捷徑指到哪一種東西。
enum Shortcut {
    /// 資料夾；第二個值是目標不在時拿來追的捷徑檔。
    Folder(PathBuf, Option<PathBuf>),
    /// 檔案、程式或讀不懂的。
    Other,
    /// 沒問到，不知道是什麼。
    Unanswered(String),
}

/// 等捷徑的回覆。逾時回 `None`；畫面照常可以做別的。
async fn shortcut_reply<T>(
    this: &WeakEntity<Main>,
    receiver: Receiver<Result<T, FmError>>,
    place: &str,
    here: (u64, u64),
    cx: &mut AsyncApp,
) -> Option<Result<T, FmError>> {
    let executor = cx.background_executor().clone();
    if let Ok(answer) = receiver.recv().with_timeout(SHORTCUT_SLOW, &executor).await {
        return answer.ok();
    }
    let waiting = SharedString::from(fm_core::t!(app_list::actions::waiting(&short(place))));
    // 切走了、或狀態列上已經有別的話，就不蓋掉。
    let _ = this.update(cx, |main, cx| {
        if main.here() == here && main.notice.is_none() {
            main.notice = Some(waiting.clone());
            cx.notify();
        }
    });
    let answer = receiver
        .recv()
        .with_timeout(SHORTCUT_LIMIT - SHORTCUT_SLOW, &executor)
        .await;
    let _ = this.update(cx, |main, cx| {
        if main.notice.as_ref() == Some(&waiting) {
            main.notice = None;
            cx.notify();
        }
    });
    answer.ok()?.ok()
}

fn is_shortcut(file: &Path) -> bool {
    file.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
}

/// 清單順序要變之前記下的位置。
pub(super) struct Anchor {
    /// 看得到的游標項目。
    cursor: Option<PathBuf>,
    /// 最上面那個項目；捲在最頂端時不用記。
    top: Option<PathBuf>,
}

/// 捲動方向上一格多長、看得到多長、現在捲到哪。「清單」是橫的，其他是直的。
pub(crate) fn scroll_extent(view: ViewMode, thumb: ThumbSize, ui: &PaneUi) -> (f32, f32, f32) {
    let handle = ui.scroll.0.borrow().base_handle.clone();
    if view == ViewMode::List {
        let width = f32::from(ui.size.width);
        return (ui.column.max(1.), width, -f32::from(handle.offset().x));
    }
    let height = match view {
        ViewMode::Thumbnails => crate::ui::cell_height(thumb.pixels()),
        view => row_height(view),
    };
    let now = coming_offset(&ui.scroll, height, f32::from(ui.size.height));
    (height, f32::from(ui.size.height), now)
}

/// 捲到第 `row` 個項目看得見。
pub(crate) fn reveal(pane: &Pane, ui: &PaneUi, row: usize, strategy: ScrollStrategy) {
    if !pane.listing.groups().is_empty() {
        return groups::reveal(pane, ui, row, strategy);
    }
    let view = pane.view;
    let line = row / ui.per_row.max(1);
    if view != ViewMode::List {
        return ui.scroll.scroll_to_item(line, strategy);
    }
    let (width, shown, now) = scroll_extent(view, ThumbSize::default(), ui);
    let start = line as f32 * width;
    let next = match strategy {
        ScrollStrategy::Nearest if start >= now && start + width <= now + shown => return,
        ScrollStrategy::Nearest if start > now => start + width - shown,
        ScrollStrategy::Center => start - (shown - width) / 2.,
        _ => start,
    };
    let handle = ui.scroll.0.borrow().base_handle.clone();
    handle.set_offset(point(px(-next.max(0.)), handle.offset().y));
}

/// 下一次重畫後的捲動位置。連打字時兩次變動之間可能還沒重畫，要算進還沒套用的捲動。
fn coming_offset(scroll: &UniformListScrollHandle, height: f32, view: f32) -> f32 {
    let state = scroll.0.borrow();
    let now = -f32::from(state.base_handle.offset().y);
    let Some(pending) = state.deferred_scroll_to_item else {
        return now;
    };
    let start = pending.item_index as f32 * height;
    match pending.strategy {
        ScrollStrategy::Top if pending.scroll_strict => start,
        ScrollStrategy::Nearest if start < now => start,
        ScrollStrategy::Nearest if start + height > now + view => start + height - view,
        _ => now,
    }
}

impl Main {
    /// 哪個分頁、第幾次導覽：晚到的結果只在使用者還在原地時用。
    pub(crate) fn here(&self) -> (u64, u64) {
        (self.active_id(), self.ws.pane().navigation())
    }

    pub(super) fn anchor(&self, id: u64) -> Option<Anchor> {
        let pane = self.ws.pane_by_id(id)?;
        let ui = self.panes.get(&id)?;
        let per_row = ui.per_row.max(1);
        let (height, view, offset) = scroll_extent(pane.view, pane.thumb, ui);
        let bottom = offset + view;
        let listing = &pane.listing;
        let path = |row: usize| listing.entry(row).map(|e| e.location.clone());
        if !listing.groups().is_empty() {
            let layout = groups::layout_for(pane, ui);
            let sideways = layout.metrics.sideways;
            let now = groups::offset(ui, sideways);
            let shown = f32::from(match sideways {
                true => ui.size.width,
                false => ui.size.height,
            });
            let cursor = listing
                .cursor_row()
                .filter(|&row| {
                    let span = layout.span(row);
                    span.is_some_and(|(start, end)| start < now + shown && end > now)
                })
                .and_then(path);
            let top = groups::top_row(pane, ui).and_then(|(row, _)| path(row));
            return Some(Anchor { cursor, top });
        }
        let cursor = listing
            .cursor_row()
            .filter(|row| {
                let start = (row / per_row) as f32 * height;
                start < bottom && start + height > offset
            })
            .and_then(path);
        let top = (offset > 0.0)
            .then(|| (offset / height) as usize * per_row)
            .and_then(path);
        Some(Anchor { cursor, top })
    }

    /// 順序或內容變了之後，讓記下的項目留在畫面上。
    pub(super) fn keep_in_view(&self, id: u64, anchor: Anchor) {
        let (Some(pane), Some(ui)) = (self.ws.pane_by_id(id), self.panes.get(&id)) else {
            return;
        };
        let per_row = ui.per_row.max(1);
        let row =
            |path: &Option<PathBuf>| path.as_deref().and_then(|p| pane.listing.row_of_path(p));
        if let Some(row) = row(&anchor.cursor) {
            reveal(pane, ui, row, ScrollStrategy::Nearest);
        } else if anchor.top.is_some() {
            let row = row(&anchor.top).unwrap_or(0);
            if pane.view == ViewMode::List || !pane.listing.groups().is_empty() {
                reveal(pane, ui, row, ScrollStrategy::Top);
            } else {
                ui.scroll
                    .scroll_to_item_strict(row / per_row, ScrollStrategy::Top);
            }
        }
    }

    /// 換了位置之後：畫面狀態歸零、重新監看。
    pub(crate) fn entered(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // 換了地方就不用再讀原本的照片資料。
        let location = self.ws.pane_by_id(id).map(|p| p.location.clone());
        if let Some(ui) = self.panes.get_mut(&id)
            && ui
                .media
                .as_ref()
                .is_some_and(|m| Some(&m.0) != location.as_ref())
        {
            ui.media = None;
        }
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = UniformListScrollHandle::new();
            ui.probe = None;
            ui.reload_again = false;
            // 舊資料夾還沒更新完的不要了。
            ui.patching = None;
            ui.changed_names.clear();
            ui.changed_all = false;
            ui.watched_at = None;
            ui.later = None;
            ui.stale = false;
        }
        // 換了位置，原本開著的浮動清單就不算了。
        if self.active_id() == id {
            self.popup = None;
        }
        // 這個資料夾上次怎麼看的。「最近」照預設；搜尋結果沿用原本資料夾的。
        if !self.finder.results.contains_key(&id)
            && let Some(pane) = self.ws.pane_by_id_mut(id)
        {
            let view = pane.view;
            pane.recall(&self.settings);
            if pane.view != view
                && let Some(ui) = self.panes.get_mut(&id)
            {
                ui.per_row = 1;
            }
        }
        // 換了位置（含不是資料夾的清單）：回來時重新起算。
        self.forget_names(id);
        self.start_watch(id, cx);
        // 晚到的慢速路徑可能是別欄的：不清它的訊息，也不關任何編輯框。
        if self.active_id() == id {
            self.notice = None;
        }
        self.sync_filter_input(window, cx);
        self.update_title(window);
        self.sync_preview(cx);
        self.save_soon(cx);
        cx.notify();
    }

    /// 走到某個位置（作用欄）。
    pub fn go(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        self.go_reveal(location, None, window, cx);
    }

    pub(crate) fn go_reveal(
        &mut self,
        location: Location,
        reveal: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.active_id();
        self.address_editing = false;
        self.jump = None;
        self.leave_search(id, cx);
        self.sync_filter_input(window, cx);
        self.want(&location);
        let before = self.ws.pane().location.clone();
        self.ws.pane_mut().navigate(location, reveal);
        self.start_load(id, false, cx);
        self.entered(id, window, cx);
        self.follow_move(id, before, window, cx);
    }

    /// 正在看搜尋結果時，「上一頁、下一頁、上一層」只回到原本的資料夾。
    fn closes_results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let id = self.active_id();
        let showing = self.finder.results.contains_key(&id);
        self.leave_search(id, cx);
        self.sync_filter_input(window, cx);
        cx.notify();
        showing
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_results(window, cx) {
            return;
        }
        let id = self.active_id();
        let before = self.ws.pane().location.clone();
        if self.ws.pane_mut().go_back() {
            self.want(&self.ws.pane().location.clone());
            self.address_editing = false;
            self.start_load(id, false, cx);
            self.entered(id, window, cx);
            self.follow_move(id, before, window, cx);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_results(window, cx) {
            return;
        }
        let id = self.active_id();
        let before = self.ws.pane().location.clone();
        if self.ws.pane_mut().go_forward() {
            self.want(&self.ws.pane().location.clone());
            self.address_editing = false;
            self.start_load(id, false, cx);
            self.entered(id, window, cx);
            self.follow_move(id, before, window, cx);
        }
    }

    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_results(window, cx) {
            return;
        }
        if let Some((parent, child)) = path::parent(&self.ws.pane().location) {
            self.go_reveal(parent, Some(child), window, cx);
        }
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        // 遠端搜尋因為要重新登入而停下：「重新整理」回到資料夾重新連線（那句話就是這樣寫的）。
        // 回資料夾時就讀一次了，下面不再讀那一欄。
        let mut reread = None;
        if self.search_needs_login(self.active_id()) {
            self.want(&self.ws.pane().location.clone());
            self.closes_results(window, cx);
            reread = Some(self.active_id());
        }
        if let Some((site, folder)) = self.remote_folder(self.active_id()) {
            self.remote_preview_forget(&site, |p| p.parent().as_ref() == Some(&folder));
        }
        self.want(&self.ws.pane().location.clone());
        self.images.retry_failed();
        self.refresh_tree(cx);
        self.load_places(cx);
        if self.finder.results.contains_key(&self.active_id()) {
            self.run_query(self.active_id(), cx);
        }
        let visible: Vec<(u64, Option<PathBuf>)> = self
            .ws
            .tab()
            .visible()
            .iter()
            .map(|p| (p.id, path::folder(&p.location).map(Into::into)))
            .collect();
        for (id, folder) in visible {
            if let Some(folder) = folder {
                self.images.drop_folder(&folder, cx);
            }
            if reread != Some(id) {
                self.reload(id, cx);
            }
        }
        // 預覽也重讀，即使時間與大小看起來沒變。
        self.drop_preview(cx);
        self.sync_preview(cx);
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let location = self.ws.pane().location.clone();
        self.ws.open_tab(location, true);
        self.tabs_changed(window, cx);
    }

    /// Ctrl+Shift+T：找回剛關掉的分頁。
    pub fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(places) = self.ws.reopen_tab() else {
            return;
        };
        // 遠端分頁回來不自己連線；別的分頁正開著同一台的不受影響。
        let ids = self.ws.tab().panes.each_ref().map(|p| p.id);
        for place in &places {
            let Location::Site { id, .. } = place else {
                continue;
            };
            let elsewhere = self.ws.tabs().iter().flat_map(|t| &t.panes).any(|p| {
                !ids.contains(&p.id)
                    && matches!(&p.location, Location::Site { id: at, .. } if at == id)
            });
            if !elsewhere {
                self.net.live.remove(id);
            }
        }
        self.tabs_changed(window, cx);
    }

    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // 搜尋中的欄借了清單：先還原，記下來的才是原本的排序與檢視。
        if let Some(tab) = self.ws.tabs().get(index) {
            for id in tab.panes.each_ref().map(|p| p.id) {
                self.leave_search(id, cx);
            }
        }
        for id in self.ws.close_tab(index) {
            self.drop_request(id);
            self.panes.remove(&id);
            // 改到一半的名字跟著分頁一起算了，不然拖放會一直鎖著。
            // 副檔名改了、還沒送出的除外：馬上會問「改副檔名？」，回答完自己會丟掉。
            let asking = self
                .files
                .rename
                .as_ref()
                .is_some_and(|r| r.will_ask(&self.rename_input.read(cx).value()));
            if !asking && self.files.rename.as_ref().is_some_and(|r| r.pane == id) {
                self.files.rename = None;
            }
            if self.files.rename_next.as_ref().is_some_and(|n| n.0 == id) {
                self.files.rename_next = None;
            }
            self.forget_search(id);
        }
        self.tabs_changed(window, cx);
    }

    /// Ctrl+N：在目前的資料夾開新視窗。
    pub fn new_window_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = match &self.ws.pane().location {
            Location::ThisPc => PathBuf::from(path::this_pc()),
            Location::Folder(path) if !site::is_key(path) => path.clone(),
            _ => return self.say(fm_core::t!(app_list::actions::no_remote_window), cx),
        };
        let at = window.bounds().origin;
        self.open_window(&folder, (at.x.into(), at.y.into()), cx);
    }

    /// Alt+Enter：選取項目的「內容」，沒選就是目前的資料夾。
    pub fn properties_here(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id();
        if self.remote_pane(id).is_some() {
            return self.say(fm_core::t!(app_list::actions::no_remote_properties), cx);
        }
        if self.in_bin(id) {
            return self.say(super::recycle::not_in_bin(), cx);
        }
        let mut items = self.ws.pane().listing.selected_paths();
        items.retain(|p| !site::is_key(p));
        if items.is_empty()
            && !self.showing_results(id)
            && let Some(folder) = self.folder_of(id)
        {
            items.push(folder);
        }
        if !items.is_empty() {
            self.show_properties(items, cx);
        }
    }

    /// 選單鍵、Shift+F10：在游標那一列上開右鍵選單；沒選東西就是空白處的選單。
    pub fn keyboard_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_typing();
        let listing = &self.ws.pane().listing;
        let cursor = listing
            .cursor_entry()
            .filter(|_| listing.selected_count() > 0)
            .map(|e| (e.location.clone(), e.kind));
        let area = self.panes.get(&self.active_id()).map(|ui| ui.area);
        let area = area.unwrap_or_default();
        let row = self.cursor_bounds.get();
        let at = if cursor.is_some() && area.intersects(&row) {
            point(row.left() + px(24.), row.bottom())
        } else {
            area.origin + point(px(24.), px(8.))
        };
        self.open_menu(at, cursor, window, cx);
    }

    pub fn duplicate_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.duplicate_tab(index);
        self.tabs_changed(window, cx);
    }

    pub fn close_other_tabs(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_tab(keep, window, cx);
        for index in (0..self.ws.tabs().len()).rev() {
            if index != keep {
                self.close_tab(index, window, cx);
            }
        }
    }

    pub fn close_tabs_right(&mut self, of: usize, window: &mut Window, cx: &mut Context<Self>) {
        for index in (of + 1..self.ws.tabs().len()).rev() {
            self.close_tab(index, window, cx);
        }
    }

    /// Ctrl+1～8 到第幾個分頁，Ctrl+9 到最後一個（跟瀏覽器、Windows 一樣）。
    pub fn go_to_tab(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.ws.tabs().len();
        let index = if number == 9 { count - 1 } else { number - 1 };
        if index < count {
            self.select_tab(index, window, cx);
        }
    }

    pub fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == self.ws.active_index() {
            self.focus_pane(window, cx);
            return;
        }
        self.ws.select_tab(index);
        self.tab_switched(window, cx);
    }

    pub fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.cycle(step);
        self.tab_switched(window, cx);
    }

    /// 回到看過的分頁時重新列一次，期間保留原本的清單與選取。
    fn tab_switched(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen: Vec<u64> = self
            .ws
            .tab()
            .visible()
            .iter()
            .filter(|p| self.panes.contains_key(&p.id) && !p.is_loading())
            .map(|p| p.id)
            .collect();
        for id in seen {
            if let Some(ui) = self.panes.get_mut(&id) {
                ui.stale = false;
                if ui.watch_lost {
                    self.start_watch(id, cx);
                }
            }
            self.start_load(id, true, cx);
        }
        self.tabs_changed(window, cx);
    }

    pub(crate) fn tabs_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        self.show_tab(window, cx);
        self.save_soon(cx);
    }

    pub fn toggle_dual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.tab_mut().toggle_dual();
        self.forget_follow();
        self.show_tab(window, cx);
        self.save_soon(cx);
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.apply_show_hidden(!self.ws.show_hidden(), cx);
        self.save_soon(cx);
        cx.notify();
    }

    pub(crate) fn apply_show_hidden(&mut self, show: bool, cx: &mut Context<Self>) {
        let anchors: Vec<(u64, Anchor)> = self
            .panes
            .keys()
            .filter_map(|&id| Some((id, self.anchor(id)?)))
            .collect();
        self.ws.set_show_hidden(show);
        // 子資料夾搜尋要不要進隱藏資料夾變了，重找。
        self.rerun_under(cx);
        for (id, anchor) in anchors {
            self.keep_in_view(id, anchor);
        }
        self.sync_preview(cx);
    }

    pub fn edit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.address_editing = true;
        let text = path::text_of(&self.ws.pane().location);
        self.address.update(cx, |input, cx| {
            let length = text.len();
            input.set_value(text, window, cx);
            input.set_selected_range(0..length, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Ctrl+F：找目前資料夾。
    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_search_scope(false, window, cx);
        self.focus_filter_box(window, cx);
    }

    pub(crate) fn focus_filter_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |input, cx| {
            let length = input.value().len();
            input.set_selected_range(0..length, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub fn apply_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let id = self.active_id();
        let anchor = self.anchor(id);
        self.ws.pane_mut().listing.set_filter(text);
        if let Some(anchor) = anchor {
            self.keep_in_view(id, anchor);
        }
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn sort_by(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        let id = self.active_id();
        let anchor = self.anchor(id);
        let listing = &mut self.ws.pane_mut().listing;
        let sort = if listing.is_ranked() {
            Sort {
                column,
                descending: false,
            }
        } else {
            listing.sort().clicked(column)
        };
        listing.set_sort(sort);
        if let Some(anchor) = anchor {
            self.keep_in_view(id, anchor);
        }
        self.ensure_media(id, cx);
        self.remember_view();
        self.save_soon(cx);
        cx.notify();
    }

    /// 右鍵「排序方式」：每一種檢視都一樣。
    pub fn set_order(&mut self, sort: Sort, cx: &mut Context<Self>) {
        let id = self.active_id();
        let anchor = self.anchor(id);
        self.ws.pane_mut().listing.set_sort(sort);
        if let Some(anchor) = anchor {
            self.keep_in_view(id, anchor);
        }
        self.ensure_media(id, cx);
        self.remember_view();
        self.save_soon(cx);
        cx.notify();
    }

    pub fn set_view(&mut self, view: ViewMode, cx: &mut Context<Self>) {
        self.ws.pane_mut().view = view;
        self.view_changed(cx);
    }

    pub fn set_thumb_size(&mut self, size: ThumbSize, cx: &mut Context<Self>) {
        self.ws.pane_mut().thumb = size;
        self.view_changed(cx);
    }

    fn view_changed(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id();
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = UniformListScrollHandle::new();
            ui.per_row = 1;
        }
        self.ensure_media(id, cx);
        self.remember_view();
        self.save_soon(cx);
        cx.notify();
    }

    /// 游標移動後捲到看得見。
    pub(crate) fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let id = self.active_id();
        self.stop_typing();
        let moved = match self.grouped_step(delta) {
            Some(row) => {
                self.ws.pane_mut().listing.go_to(row, extend);
                Some(row)
            }
            None => self.ws.pane_mut().listing.move_cursor(delta, extend),
        };
        let Some(row) = moved else {
            return;
        };
        if let Some(ui) = self.panes.get(&id) {
            reveal(self.ws.pane(), ui, row, ScrollStrategy::Nearest);
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// 分組時每組最後一行可能不滿：整行的移動要照版面走，不能直接加減列號。
    fn grouped_step(&self, delta: isize) -> Option<usize> {
        let pane = self.ws.pane();
        let ui = self.panes.get(&pane.id)?;
        let per = ui.per_row as isize;
        let lines = matches!(pane.view, ViewMode::Thumbnails | ViewMode::List)
            && per > 1
            && !matches!(delta, isize::MIN | isize::MAX)
            && delta % per == 0;
        if pane.listing.groups().is_empty() || !lines {
            return None;
        }
        let row = pane.listing.cursor_row()?;
        Some(groups::layout_for(pane, ui).step(row, delta / per))
    }

    /// 上下鍵一次跨幾個項目、一頁有幾個項目。
    pub(crate) fn steps(&self) -> (isize, isize) {
        let pane = self.ws.pane();
        let Some(ui) = self.panes.get(&pane.id) else {
            return (1, 1);
        };
        // 「清單」：上下一個，翻頁是看得到的那幾欄。
        if pane.view == ViewMode::List {
            let columns = (f32::from(ui.size.width) / ui.column.max(1.)).floor();
            return (1, (columns.max(1.) as usize * ui.per_row.max(1)) as isize);
        }
        let per_row = match pane.view {
            ViewMode::Thumbnails => ui.per_row.max(1),
            _ => 1,
        };
        let height = match pane.view {
            ViewMode::Thumbnails => crate::ui::cell_height(pane.thumb.pixels()),
            view => row_height(view),
        };
        let rows = (f32::from(ui.size.height) / height).floor().max(1.0) as usize;
        (per_row as isize, (rows * per_row) as isize)
    }

    /// 左右鍵只有縮圖與清單檢視用得到；清單是跳到隔壁欄的同一列。
    pub(crate) fn move_sideways(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        match self.ws.pane().view {
            ViewMode::Thumbnails => self.move_cursor(delta, extend, cx),
            ViewMode::List => {
                let per = self.panes.get(&self.active_id()).map_or(1, |ui| ui.per_row);
                self.move_cursor(delta * per.max(1) as isize, extend, cx);
            }
            ViewMode::Details | ViewMode::Compact => {}
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.ws.pane_mut().listing.select_all();
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn invert_selection(&mut self, cx: &mut Context<Self>) {
        self.stop_typing();
        self.ws.pane_mut().listing.invert_selection();
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn select_same_type(&mut self, cx: &mut Context<Self>) {
        self.stop_typing();
        // 這幾種清單的類型欄放的是位置。
        let id = self.active_id();
        let places = self.showing_results(id) || self.in_bin(id) || self.in_recent(id);
        self.ws.pane_mut().listing.select_same_type(places);
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.stop_typing();
        self.ws.pane_mut().listing.clear_selection();
        self.sync_preview(cx);
        cx.notify();
    }

    /// 清單上按 Esc：先關預覽，再取消選取，沒有第三件事。
    pub fn cancel_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_typing();
        if self.preview_open {
            self.close_preview(cx);
        } else if self.finder.results.contains_key(&self.active_id()) {
            self.leave_search(self.active_id(), cx);
            self.sync_filter_input(window, cx);
            cx.notify();
        } else {
            self.clear_selection(cx);
        }
    }

    /// 雙擊或 Enter。
    pub fn open_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        let Some(entry) = self.ws.pane().listing.cursor_entry().cloned() else {
            return;
        };
        if self.active_in_bin() {
            return self.say(super::recycle::not_in_bin(), cx);
        }
        if let Some(location) = self.recent_remote(&entry.location) {
            return self.go(location, window, cx);
        }
        if entry.remote.is_some() || site::is_key(&entry.location) {
            return self.open_remote(&entry, window, cx);
        }
        if entry.kind == EntryKind::File {
            self.open_file(entry.location, cx);
        } else {
            self.open_folder(entry.location, window, cx);
        }
    }

    pub(crate) fn open_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if site::is_key(&folder) {
            return;
        }
        let found = self.active_showing_results();
        let id = self.active_id();
        self.go(Location::Folder(folder.clone()), window, cx);
        if found {
            self.jump = Some((id, folder, true));
        }
    }

    pub(crate) fn open_file(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        if site::is_key(&file) {
            return;
        }
        if is_shortcut(&file) {
            return self.open_shortcut(file, false, cx);
        }
        self.launch_file(file, cx);
    }

    /// 指向資料夾的捷徑在這裡打開（`new_tab`：開到新分頁）；其他捷徑照舊交給 Windows。
    fn open_shortcut(&mut self, file: PathBuf, new_tab: bool, cx: &mut Context<Self>) {
        self.notice = None;
        let receiver = self.backend.shortcut_target(&file);
        let here = self.here();
        let window = self.window;
        let finder = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let name = file.to_string_lossy().into_owned();
            let found = match shortcut_reply(&this, receiver, &name, here, cx).await {
                Some(Ok(Some((target, Some(true))))) => {
                    Shortcut::Folder(target, Some(file.clone()))
                }
                // 捷徑檔沒記目標是不是資料夾：背景去看（順便追搬走的）。
                Some(Ok(Some((target, None)))) => {
                    let asked = finder.shortcut_find(&file);
                    let place = target.to_string_lossy().into_owned();
                    match shortcut_reply(&this, asked, &place, here, cx).await {
                        Some(Ok(Some((found, true)))) => Shortcut::Folder(found, None),
                        Some(Ok(_)) => Shortcut::Other,
                        Some(Err(error)) => Shortcut::Unanswered(error_text(&error)),
                        None => Shortcut::Unanswered(no_reply().into()),
                    }
                }
                Some(Ok(_)) => Shortcut::Other,
                Some(Err(error)) => Shortcut::Unanswered(error_text(&error)),
                None => Shortcut::Unanswered(no_reply().into()),
            };
            let _ = cx.update_window(window, |_, window, cx| {
                this.update(cx, |main, cx| match found {
                    // 換資料夾只在使用者還在原地時做。
                    Shortcut::Folder(folder, link) => {
                        if main.here() == here {
                            let arrive = Arrive::Shortcut {
                                new_tab,
                                link,
                                from: here,
                            };
                            main.go_shortcut(folder, arrive, window, cx);
                        }
                    }
                    Shortcut::Unanswered(reason) if new_tab => {
                        if main.here() == here {
                            main.notice = Some(cannot_open(&file, &reason));
                            cx.notify();
                        }
                    }
                    Shortcut::Other if new_tab => {}
                    // 開檔案、程式（沒問到的也照原本交給 Windows）不受切分頁影響。
                    Shortcut::Other | Shortcut::Unanswered(_) => {
                        let kept = (main.here() != here).then(|| main.notice.clone());
                        main.launch_file(file, cx);
                        if let Some(notice) = kept {
                            main.notice = notice;
                        }
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }

    /// 捷徑指向的資料夾不在原位：背景追一次，追到就開，追不到才說找不到。不改寫捷徑檔。
    pub(crate) fn find_moved(
        &mut self,
        link: PathBuf,
        missing: String,
        new_tab: bool,
        here: (u64, u64),
        cx: &mut Context<Self>,
    ) {
        let receiver = self.backend.shortcut_find(&link);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let found = shortcut_reply(&this, receiver, &missing, here, cx).await;
            let _ = cx.update_window(window, |_, window, cx| {
                this.update(cx, |main, cx| {
                    if main.here() != here {
                        return;
                    }
                    match found {
                        Some(Ok(Some((folder, true)))) => {
                            let arrive = Arrive::Shortcut {
                                new_tab,
                                link: None,
                                from: here,
                            };
                            main.go_shortcut(folder, arrive, window, cx);
                        }
                        Some(Ok(_)) => {
                            main.notice = Some(gone_text(&missing).into());
                            cx.notify();
                        }
                        // 沒問到不等於不見了。
                        other => {
                            let reason = match other {
                                Some(Err(error)) => error_text(&error),
                                _ => no_reply().into(),
                            };
                            main.notice = Some(cannot_open(&link, &reason));
                            cx.notify();
                        }
                    }
                })
            });
        })
        .detach();
    }

    fn launch_file(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        self.notice = None;
        let receiver = self.backend.open(&file);
        let found = self.active_showing_results();
        cx.spawn(async move |this, cx| {
            let Ok(answer) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                let Err(error) = answer else {
                    main.note_recent(&Location::Folder(file), true, cx);
                    return;
                };
                if found && error.kind == ErrorKind::NotFound {
                    main.drop_result(&file, cx);
                    return;
                }
                main.notice =
                    Some(fm_core::t!(app_list::actions::open_failed(&error_text(&error))).into());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 資料夾開到新分頁，目前的分頁不動。
    pub fn open_in_new_tab(&mut self, location: Location, cx: &mut Context<Self>) {
        if path::folder(&location).is_some_and(site::is_key) {
            return;
        }
        self.want(&location);
        // 新分頁不算一次導覽，這裡記。
        self.note_recent(&location, false, cx);
        self.ws.open_tab(location, false);
        self.settle_panes();
        self.save_soon(cx);
        cx.notify();
    }

    pub fn open_cursor_in_new_tab(&mut self, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        if let Some(entry) = self.ws.pane().listing.cursor_entry().cloned() {
            self.entry_to_new_tab(&entry, cx);
        }
    }

    /// Ctrl+Enter、中鍵：資料夾（含指向資料夾的捷徑）開到新分頁。
    pub(crate) fn entry_to_new_tab(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        if self.active_in_bin() {
            return;
        }
        if entry.kind == EntryKind::Folder
            && let Some(location) = self.recent_remote(&entry.location)
        {
            self.open_in_new_tab(location, cx);
        } else if let Some(location) = self.folder_location(self.active_id(), entry) {
            self.open_in_new_tab(location, cx);
        } else if entry.kind == EntryKind::File
            && entry.remote.is_none()
            && !site::is_key(&entry.location)
            && is_shortcut(&entry.location)
        {
            self.open_shortcut(entry.location.clone(), true, cx);
        }
    }

    /// Ctrl+Shift+C：選取項目的完整路徑；沒選就複製目前資料夾。
    pub fn copy_path(&mut self, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        if self.active_in_bin() {
            return;
        }
        if let Some((_, items)) = self.remote_selection(self.active_id()) {
            let paths: Vec<_> = items.into_iter().map(|i| i.path).collect();
            return self.copy_remote_paths(&paths, cx);
        }
        let pane = self.ws.pane();
        let folder = path::folder(&pane.location).map(Into::into);
        let mut items = pane.listing.selected_paths();
        if self.in_recent(pane.id) && !self.finder.results.contains_key(&pane.id) {
            // 「最近」本身不是路徑：沒選就不複製。
            if !items.is_empty() {
                let items = self.recent_targets(items);
                self.copy_paths(items, None, cx);
            }
            return;
        }
        items.retain(|p| !site::is_key(p));
        self.copy_paths(items, folder, cx);
    }

    /// 沒有指定項目就複製 `folder`（「本機」與伺服器複製網址列文字）。
    pub(crate) fn copy_paths(
        &mut self,
        items: Vec<PathBuf>,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let mut paths: Vec<String> = items
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if paths.is_empty() {
            paths.push(folder.map_or_else(
                || path::text_of(&self.ws.pane().location),
                |f| f.to_string_lossy().into_owned(),
            ));
        }
        // 剪貼簿換成文字了，剪下的東西不會再貼得出來。
        self.files.cut = None;
        self.net.clip = None;
        self.notice = Some(fm_core::t!(app_list::actions::copied_paths(paths.len())).into());
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\r\n")));
        cx.notify();
    }

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let location = self.ws.pane().location.clone();
        if !matches!(
            location,
            Location::ThisPc | Location::Recent | Location::RecycleBin
        ) {
            self.settings.toggle_pin(&location);
            self.save_soon(cx);
            cx.notify();
        }
    }
}
