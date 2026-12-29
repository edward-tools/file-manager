//! 使用者的指令：導覽、分頁、雙欄、選取、開啟、過濾、釘選。

use std::path::PathBuf;

use fm_core::api::{EntryKind, ErrorKind, Location};
use fm_core::format::error_text;
use fm_core::listing::{Sort, SortColumn};
use fm_core::pane::{ThumbSize, ViewMode};
use fm_core::{path, site};
use gpui_kit::*;

use super::Main;
use crate::theme::row_height;

/// 清單順序要變之前記下的位置。
struct Anchor {
    /// 看得到的游標項目。
    cursor: Option<PathBuf>,
    /// 最上面那個項目；捲在最頂端時不用記。
    top: Option<PathBuf>,
}

fn item_height(view: ViewMode, thumb: ThumbSize) -> f32 {
    match view {
        ViewMode::Details | ViewMode::Compact => row_height(view),
        ViewMode::Thumbnails => crate::ui::cell_height(thumb.pixels()),
    }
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
    fn anchor(&self, id: u64) -> Option<Anchor> {
        let pane = self.ws.pane_by_id(id)?;
        let ui = self.panes.get(&id)?;
        let per_row = ui.per_row.max(1);
        let height = item_height(pane.view, pane.thumb);
        let view = f32::from(ui.size.height);
        let offset = coming_offset(&ui.scroll, height, view);
        let bottom = offset + view;
        let listing = &pane.listing;
        let path = |row: usize| listing.entry(row).map(|e| e.location.clone());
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
    fn keep_in_view(&self, id: u64, anchor: Anchor) {
        let (Some(pane), Some(ui)) = (self.ws.pane_by_id(id), self.panes.get(&id)) else {
            return;
        };
        let per_row = ui.per_row.max(1);
        let row =
            |path: &Option<PathBuf>| path.as_deref().and_then(|p| pane.listing.row_of_path(p));
        if let Some(row) = row(&anchor.cursor) {
            ui.scroll
                .scroll_to_item(row / per_row, ScrollStrategy::Nearest);
        } else if anchor.top.is_some() {
            let row = row(&anchor.top).unwrap_or(0);
            ui.scroll
                .scroll_to_item_strict(row / per_row, ScrollStrategy::Top);
        }
    }

    /// 換了位置之後：畫面狀態歸零、重新監看。
    pub(crate) fn entered(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = UniformListScrollHandle::new();
            ui.probe = None;
            ui.reload_again = false;
            ui.stale = false;
        }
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
        self.ws.pane_mut().navigate(location, reveal);
        self.start_load(id, false, cx);
        self.entered(id, window, cx);
    }

    /// 正在看搜尋結果時，「上一頁、下一頁、上一層」只回到原本的資料夾。
    fn closes_results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let id = self.active_id();
        let showing = self.showing_results(id);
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
        if self.ws.pane_mut().go_back() {
            self.want(&self.ws.pane().location.clone());
            self.address_editing = false;
            self.start_load(id, false, cx);
            self.entered(id, window, cx);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_results(window, cx) {
            return;
        }
        let id = self.active_id();
        if self.ws.pane_mut().go_forward() {
            self.want(&self.ws.pane().location.clone());
            self.address_editing = false;
            self.start_load(id, false, cx);
            self.entered(id, window, cx);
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

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.want(&self.ws.pane().location.clone());
        self.images.retry_failed();
        self.load_places(cx);
        if self.active_showing_results() {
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
            self.reload(id, cx);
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

    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        for id in self.ws.close_tab(index) {
            self.drop_request(id);
            self.panes.remove(&id);
            self.forget_search(id);
        }
        self.tabs_changed(window, cx);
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
        self.save_soon(cx);
        cx.notify();
    }

    /// 游標移動後捲到看得見。
    pub(crate) fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let id = self.active_id();
        let Some(row) = self.ws.pane_mut().listing.move_cursor(delta, extend) else {
            return;
        };
        if let Some(ui) = self.panes.get(&id) {
            ui.scroll
                .scroll_to_item(row / ui.per_row.max(1), ScrollStrategy::Nearest);
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// 上下鍵一次跨幾個項目、一頁有幾個項目。
    pub(crate) fn steps(&self) -> (isize, isize) {
        let pane = self.ws.pane();
        let Some(ui) = self.panes.get(&pane.id) else {
            return (1, 1);
        };
        let per_row = match pane.view {
            ViewMode::Details | ViewMode::Compact => 1,
            ViewMode::Thumbnails => ui.per_row.max(1),
        };
        let height = match pane.view {
            ViewMode::Details | ViewMode::Compact => row_height(pane.view),
            ViewMode::Thumbnails => crate::ui::cell_height(pane.thumb.pixels()),
        };
        let rows = (f32::from(ui.size.height) / height).floor().max(1.0) as usize;
        (per_row as isize, (rows * per_row) as isize)
    }

    /// 左右鍵只有縮圖檢視用得到。
    pub(crate) fn move_sideways(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.ws.pane().view == ViewMode::Thumbnails {
            self.move_cursor(delta, extend, cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.ws.pane_mut().listing.select_all();
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.ws.pane_mut().listing.clear_selection();
        self.sync_preview(cx);
        cx.notify();
    }

    /// 清單上按 Esc：先關預覽，再取消選取，沒有第三件事。
    pub fn cancel_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_open {
            self.close_preview(cx);
        } else if self.active_showing_results() {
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
        self.notice = None;
        let receiver = self.backend.open(&file);
        let found = self.active_showing_results();
        cx.spawn(async move |this, cx| {
            let Ok(Err(error)) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                if found && error.kind == ErrorKind::NotFound {
                    main.drop_result(&file, cx);
                    return;
                }
                main.notice = Some(format!("開啟失敗：{}", error_text(&error)).into());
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
        self.ws.open_tab(location, false);
        self.save_soon(cx);
        cx.notify();
    }

    pub fn open_cursor_in_new_tab(&mut self, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        let entry = self.ws.pane().listing.cursor_entry();
        if let Some(location) = entry.and_then(|e| self.folder_location(self.active_id(), e)) {
            self.open_in_new_tab(location, cx);
        }
    }

    /// Ctrl+Shift+C：選取項目的完整路徑；沒選就複製目前資料夾。
    pub fn copy_path(&mut self, cx: &mut Context<Self>) {
        if self.results_stale(self.active_id()) {
            return;
        }
        if let Some((_, items)) = self.remote_selection(self.active_id()) {
            let paths: Vec<_> = items.into_iter().map(|i| i.path).collect();
            return self.copy_remote_paths(&paths, cx);
        }
        let pane = self.ws.pane();
        let folder = path::folder(&pane.location).map(Into::into);
        self.copy_paths(pane.listing.selected_paths(), folder, cx);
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
        self.notice = Some(format!("已複製 {} 個路徑", paths.len()).into());
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\r\n")));
        cx.notify();
    }

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let location = self.ws.pane().location.clone();
        if location != Location::ThisPc {
            self.settings.toggle_pin(&location);
            self.save_soon(cx);
            cx.notify();
        }
    }
}
