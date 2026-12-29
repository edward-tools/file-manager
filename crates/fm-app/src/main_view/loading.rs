//! 列目錄、監看、常用位置。

use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, ListEvent, Location, Receiver, WatchEvent};
use fm_core::format::error_text;
use fm_core::pane::LoadState;
use fm_core::path;
use gpui_kit::*;

use super::Main;
use crate::theme::row_height;

/// 後面還有批次時，隔一下再處理，避免每批都重排重畫。
const DRAIN_PAUSE: Duration = Duration::from_millis(30);
const LOST_NOTICE: &str = "這個資料夾已經看不到了，停止自動更新。";

fn lost() -> ListEvent {
    ListEvent::Failed(FmError {
        kind: ErrorKind::Other,
        message: "讀取中斷。".into(),
        code: None,
    })
}

impl Main {
    pub(crate) fn start_load(&mut self, id: u64, reload: bool, cx: &mut Context<Self>) {
        // 清單借給搜尋結果用的時候不重列，離開搜尋時補做。
        if self.showing_results(id) {
            return;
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
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return true;
        };
        let Some(ui) = self.panes.get_mut(&id) else {
            return true;
        };
        // 重新列出會整批換掉，先記住畫面最上面那一項。
        let per_row = ui.per_row.max(1);
        let item_height = match pane.view {
            fm_core::pane::ViewMode::Details | fm_core::pane::ViewMode::Compact => {
                row_height(pane.view)
            }
            fm_core::pane::ViewMode::Thumbnails => crate::ui::cell_height(pane.thumb.pixels()),
        };
        let offset = -f32::from(ui.scroll.0.borrow().base_handle.offset().y);
        let top = (offset > 0.0)
            .then(|| (offset / item_height) as usize * per_row)
            .and_then(|row| pane.listing.entry(row))
            .map(|entry| entry.name.clone());
        let had_rows = !pane.listing.is_empty();

        let applied = pane.apply(events);

        if applied.finished
            && had_rows
            && let Some(row) = top.and_then(|name| pane.listing.row_of_name(&name))
        {
            ui.scroll
                .scroll_to_item_strict(row / per_row, ScrollStrategy::Top);
        }
        if let Some(row) = applied.revealed
            && !std::mem::take(&mut ui.keep_scroll)
        {
            ui.scroll
                .scroll_to_item(row / per_row, ScrollStrategy::Center);
        }
        if applied.finished {
            // 失敗的話清單上已經寫了原因，不再自動重列，也不再多講一句。
            let done = matches!(pane.state, LoadState::Done);
            if std::mem::take(&mut ui.lost_pending) && done && active {
                self.notice = Some(LOST_NOTICE.into());
            }
            if std::mem::take(&mut ui.reload_again) && done {
                if visible {
                    let this = cx.entity();
                    cx.defer(move |cx| this.update(cx, |main, cx| main.start_load(id, true, cx)));
                } else {
                    ui.stale = true;
                }
            }
        }
        if applied.finished {
            self.fill_sizes(id);
            self.check_jump(id);
            self.refresh_git(id, cx);
        }
        if active {
            self.sync_preview(cx);
        }
        cx.notify();
        applied.finished
    }

    pub(crate) fn start_watch(&mut self, id: u64, cx: &mut Context<Self>) {
        let watched = self
            .ws
            .pane_by_id(id)
            .and_then(|pane| path::folder(&pane.location));
        // 正在被改名、搬走或丟掉的資料夾先不監看，做完再接回。
        if self.showing_results(id) || watched.is_some_and(|folder| self.is_held(folder)) {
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
                        event = next;
                    }
                    let lost = matches!(event, WatchEvent::Lost);
                    let alive = this
                        .update(cx, |main, cx| main.folder_changed(id, lost, cx))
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

    pub(crate) fn folder_changed(&mut self, id: u64, lost: bool, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder_of(id) {
            self.sizes_changed(&folder);
        }
        let visible = self.is_visible(id);
        let active = self.ws.pane().id == id;
        let Some(pane) = self.ws.pane_by_id(id) else {
            return;
        };
        let Some(ui) = self.panes.get_mut(&id) else {
            return;
        };
        ui.watch_lost |= lost;
        // 背景分頁只記下來，切回來才重列。
        if !visible {
            ui.stale = true;
            return;
        }
        if lost {
            match pane.state {
                LoadState::Done if active => self.notice = Some(LOST_NOTICE.into()),
                LoadState::Done => {}
                LoadState::Failed(_) => return,
                _ => ui.lost_pending = true,
            }
            cx.notify();
        }
        if pane.is_loading() {
            ui.reload_again = true;
        } else {
            self.start_load(id, true, cx);
        }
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
        let receiver = self.backend.list(&location);
        let waiting = SharedString::from(format!("等待回應：{}", path::text_of(&location)));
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
                main.finish_probe(id, location, receiver, first, window, cx);
            });
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.probe = Some(task);
        }
        cx.notify();
    }

    fn finish_probe(
        &mut self,
        id: u64,
        location: Location,
        receiver: Receiver<ListEvent>,
        first: ListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let ListEvent::Failed(error) = &first
            && matches!(
                error.kind,
                ErrorKind::NotFound | ErrorKind::Unsupported | ErrorKind::Other
            )
        {
            self.notice = Some(
                format!(
                    "開不了「{}」：{}",
                    path::text_of(&location),
                    error_text(error)
                )
                .into(),
            );
            cx.notify();
            return;
        }
        self.leave_search(id, cx);
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        pane.navigate(location, None);
        pane.begin_load(false);
        self.entered(id, window, cx);
        self.consume(id, receiver, vec![first], cx);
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
                        main.notice = Some(format!("常用位置讀不到：{}", error.message).into());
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
