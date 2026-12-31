//! 跟別的程式互相拖檔案、貼上「還不是檔案」的內容。
//!
//! 拖出去交給 Windows 的標準拖放，原檔不由我們刪；對方回報搬走了才重讀畫面。
//! 拖進來照 Windows 的說法：一般是複製，按 Shift 是搬移；實際動手走原本的
//! 檢查與動手流程（同名會問、可復原）。

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fm_core::api::FmError;
use fm_core::drag::{self, Action, Dragged, DropPlace, Keys};
use fm_core::external::{Arrival, DropSink, Effect, Incoming, Offer, Step};
use fm_core::ops::{FileOps, Progress, Request, Target};
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::Main;
use super::drag::Drag;
use fm_core::format::error_text;

/// 暫存資料夾裡的內容；沒有人要用了就交還。
pub(crate) struct Staged {
    ops: Arc<dyn FileOps>,
    dir: Option<PathBuf>,
}

impl Staged {
    pub(crate) fn new(ops: Arc<dyn FileOps>, dir: PathBuf) -> Self {
        Self {
            ops,
            dir: Some(dir),
        }
    }

    /// 排進遠端傳輸的：傳完才能刪，留到下次啟動時清。
    pub(crate) fn keep(mut self) {
        self.dir = None;
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            self.ops.discard_staging(dir);
        }
    }
}

/// 放下了、內容還在背景讀的一份。丟掉＝不要了。
pub struct Receiving {
    pub key: u64,
    pub(crate) title: SharedString,
    pub(crate) show: bool,
    pub(crate) progress: Progress,
    cancel: Arc<AtomicBool>,
    /// 使用者不要了：畫面上收起來，等背景清乾淨（通道關掉）才拿掉。
    pub(crate) cancelled: bool,
    _task: Task<()>,
    _timer: Task<()>,
}

impl Receiving {
    fn give_up(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancelled = true;
    }
}

impl Drop for Receiving {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// 剪貼簿裡的虛擬檔案：（暫存的路徑，剪貼簿序號，暫存資料夾）。
pub(crate) type Virtual = Result<Option<(Vec<PathBuf>, u32, Staged)>, FmError>;

fn failed(message: &str) -> FmError {
    FmError {
        kind: fm_core::api::ErrorKind::Other,
        message: message.into(),
        code: None,
    }
}

/// 放下的當時決定好的去處。
struct Destination {
    place: DropPlace,
    pane: u64,
    action: Action,
    count: usize,
    copy_only: bool,
}

/// 拖出去之前確認檔案還在，最久等這麼久（離線的網路路徑不讓畫面卡住）。
const CHECK_PATIENCE: std::time::Duration = std::time::Duration::from_millis(400);

/// 游標不在視窗裡。
pub(crate) fn away() -> Point<Pixels> {
    point(px(-1.), px(-1.))
}

struct Sink {
    window: AnyWindowHandle,
    main: WeakEntity<Main>,
    cx: AsyncApp,
}

impl Sink {
    fn with<R>(
        &self,
        f: impl FnOnce(&mut Main, &mut Window, &mut Context<Main>) -> R,
    ) -> Option<R> {
        let mut cx = self.cx.clone();
        cx.update_window(self.window, |_, window, cx| {
            self.main.update(cx, |main, cx| f(main, window, cx)).ok()
        })
        .ok()
        .flatten()
    }
}

/// 實體像素換成畫面的座標。
fn logical(x: i32, y: i32, window: &Window) -> Point<Pixels> {
    let scale = window.scale_factor();
    point(px(x as f32 / scale), px(y as f32 / scale))
}

impl DropSink for Sink {
    fn over(&self, offer: &Offer, x: i32, y: i32, keys: Keys) -> Effect {
        self.with(|main, window, cx| {
            let at = logical(x, y, window);
            main.external_over(offer, at, keys, window, cx)
        })
        .unwrap_or(Effect::None)
    }

    fn leave(&self) {
        self.with(|main, _, cx| main.external_leave(cx));
    }

    fn link_over(&self, _: i32, _: i32) -> bool {
        self.with(|main, _, _| main.takes_links()).unwrap_or(false)
    }

    fn link_dropped(&self, url: &str, _: i32, _: i32) {
        self.with(|main, window, cx| main.link_dropped(url, window, cx));
    }

    fn dropped(
        &self,
        offer: &Offer,
        x: i32,
        y: i32,
        keys: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect {
        self.with(|main, window, cx| {
            let at = logical(x, y, window);
            main.external_drop(offer, at, keys, content, window, cx)
        })
        .unwrap_or(Effect::None)
    }
}

fn effect(action: Option<Action>) -> Effect {
    match action {
        Some(Action::Copy) => Effect::Copy,
        Some(Action::Move) => Effect::Move,
        None => Effect::None,
    }
}

impl Main {
    /// 讓這個視窗接得住別的程式拖來的東西。
    pub(crate) fn accept_drops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(exchange) = self.exchange.clone() else {
            return;
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        self.hwnd = handle.hwnd.get();
        let sink = Sink {
            window: Window::window_handle(window),
            main: cx.weak_entity(),
            cx: cx.to_async(),
        };
        exchange.register(self.hwnd, Rc::new(sink));
    }

    /// 拖曳中游標出了視窗：交給系統的拖放。只有本機資料夾與搜尋結果的項目。
    pub(crate) fn hand_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(exchange) = self.exchange.clone() else {
            return;
        };
        let Some(drag) = self.drag.as_mut().filter(|d| d.active && !d.outside) else {
            return;
        };
        let Dragged::Local { items, copy_only } = &drag.what else {
            return;
        };
        let paths: Vec<PathBuf> = items.iter().map(|t| t.path.clone()).collect();
        let copy_only = *copy_only;
        drag.outside = true;
        drag.pointer = Some((away(), Keys::default()));
        let hwnd = self.hwnd;
        // 系統的拖放自己跑訊息迴圈：要在沒有借著任何畫面狀態的地方呼叫。
        cx.spawn_in(window, async move |this, cx| {
            // 搜尋結果與「最近」的清單可能過期：先看東西還在不在。
            if copy_only {
                let (send, found) = async_channel::bounded(2);
                let (check, list) = (exchange.clone(), paths.clone());
                let answer = send.clone();
                let _check = cx.background_spawn(async move {
                    let _ = answer.try_send(check.missing(&list));
                });
                let timer = cx.background_executor().timer(CHECK_PATIENCE);
                let _patience = cx.background_spawn(async move {
                    timer.await;
                    let _ = send.try_send(Vec::new());
                });
                let missing = found.recv().await.unwrap_or_default();
                // 這段時間放開滑鼠或取消了，就不要再交出去。
                let still = this.update(cx, |main, cx| {
                    let still = main.drag.as_ref().is_some_and(|d| d.outside);
                    if still && !missing.is_empty() {
                        main.drag = None;
                        main.not_dragged(&missing, cx);
                    }
                    still && missing.is_empty()
                });
                if !still.unwrap_or(false) {
                    return;
                }
            }
            let done = exchange.drag_out(hwnd, &paths, copy_only);
            let _ = this.update(cx, |main, cx| main.handed_back(done, cx));
        })
        .detach();
        cx.notify();
    }

    /// 要拖出去的東西已經不在了：拿掉紀錄與結果，說清楚沒有拖出去。
    fn not_dragged(&mut self, missing: &[PathBuf], cx: &mut Context<Self>) {
        let Some(first) = missing.first() else {
            return;
        };
        let name = fm_core::fileops::file_name(first);
        let more = match missing.len() {
            1 => String::new(),
            n => fm_core::t!(app_list::external::and_more(n)),
        };
        for item in missing {
            self.drop_result(item, cx);
        }
        self.say(
            fm_core::t!(app_list::external::already_gone(&name, &more)),
            cx,
        );
    }

    fn handed_back(&mut self, done: Effect, cx: &mut Context<Self>) {
        self.drag = None;
        if done == Effect::Move {
            self.reload_all(cx);
        }
        cx.notify();
    }

    /// 別的程式（或自己拖出去又拖回來）停在視窗上。
    pub fn external_over(
        &mut self,
        offer: &Offer,
        at: Point<Pixels>,
        keys: Keys,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Effect {
        // 上一份還在收：這一個不能放（顯示禁止的游標）。
        if self.files.dialog.is_some()
            || self.files.menu.is_some()
            || !self.files.receiving.is_empty()
        {
            return Effect::None;
        }
        if !self
            .drag
            .as_ref()
            .is_some_and(|d| d.active && d.pointer.is_some())
        {
            let what = Dragged::External {
                count: offer.count,
                paths: offer.paths.clone(),
                copy_only: offer.copy_only,
            };
            let mut drag = Drag::external(self.active_id(), what);
            drag.scroll = Some(self.edge_scrolling(window, cx));
            self.drag = Some(drag);
        }
        if let Some(drag) = &mut self.drag {
            drag.pointer = Some((at, keys));
        }
        cx.notify();
        let taking = self.place_at(at) == Some(DropPlace::RecycleBin);
        match effect(self.would(at, keys)) {
            Effect::Move if taking => Effect::Take,
            other => other,
        }
    }

    pub fn external_leave(&mut self, cx: &mut Context<Self>) {
        match &mut self.drag {
            // 自己拖出去的還在系統手上。
            Some(drag) if drag.outside => drag.pointer = Some((away(), Keys::default())),
            Some(drag) if drag.pointer.is_some() => self.drag = None,
            _ => {}
        }
        cx.notify();
    }

    /// 現在放在 `at` 會怎樣。
    fn would(&self, at: Point<Pixels>, keys: Keys) -> Option<Action> {
        let drag = self.drag.as_ref()?;
        let place = self.place_at(at)?;
        drag::decide(&drag.what, &place, keys, &self.mapped_drives())
    }

    /// 放下了。回傳實際做的事。
    pub fn external_drop(
        &mut self,
        offer: &Offer,
        at: Point<Pixels>,
        keys: Keys,
        content: Result<Arrival, FmError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Effect {
        let drag = self.drag.take();
        cx.notify();
        let staged = match &content {
            Ok(Arrival::Ready(incoming)) => self.staged(incoming),
            _ => None,
        };
        if self.files.dialog.is_some()
            || self.files.menu.is_some()
            || !self.files.receiving.is_empty()
        {
            return Effect::None;
        }
        let Some(place) = self.place_at(at) else {
            return Effect::None;
        };
        // 自己拖出去又拖回來：照視窗內拖放的規則做。
        if let Some(drag) = drag.filter(|d| d.outside) {
            let action = drag::decide(&drag.what, &place, keys, &self.mapped_drives());
            if let Some(action) = action {
                let before = self.spring_before();
                self.drop_on(drag.pane, drag.what, place, action, window, cx);
                self.spring_dropped(before);
            }
            return effect(action);
        }
        let content = match content {
            Ok(content) => content,
            Err(error) => {
                self.say(
                    fm_core::t!(app_list::external::not_added(&error_text(&error))),
                    cx,
                );
                return Effect::None;
            }
        };
        let paths = match &content {
            Arrival::Ready(incoming) => incoming.paths.clone(),
            Arrival::Coming(_) => offer.paths.clone(),
        };
        let what = Dragged::External {
            count: offer.count,
            paths: paths.clone(),
            copy_only: offer.copy_only,
        };
        let Some(action) = drag::decide(&what, &place, keys, &self.mapped_drives()) else {
            return Effect::None;
        };
        if place == DropPlace::Shelf {
            self.shelf_add_paths(paths, window, cx);
            return effect(Some(action));
        }
        let taking = place == DropPlace::RecycleBin;
        let to = Destination {
            place,
            pane: self.active_id(),
            action,
            count: offer.count,
            copy_only: offer.copy_only,
        };
        let before = self.spring_before();
        let taken = match content {
            Arrival::Ready(_) => self.take_in(to, paths, staged, window, cx),
            Arrival::Coming(receiving) => {
                // 不能放的（或現在不能動檔案）就不收；丟掉 `receiving`，背景自己停。
                let fits = match &to.place {
                    DropPlace::Folder { .. } => self.ready(cx).is_some(),
                    DropPlace::Remote { path, .. } => path.is_some(),
                    _ => false,
                };
                if fits {
                    self.await_incoming(receiving, to, window, cx);
                }
                fits
            }
        };
        self.spring_dropped(before);
        match effect(taken.then_some(action)) {
            Effect::Move if taking => Effect::Take,
            other => other,
        }
    }

    fn staged(&self, incoming: &Incoming) -> Option<Staged> {
        let dir = incoming.staging.clone()?;
        Some(Staged::new(self.files.ops.clone()?, dir))
    }

    /// 內容到手了：照放下時決定的做。
    fn take_in(
        &mut self,
        to: Destination,
        paths: Vec<PathBuf>,
        staged: Option<Staged>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match to.place {
            DropPlace::RecycleBin => {
                if self.ready(cx).is_none() {
                    return false;
                }
                self.recycle(to.pane, targets(&paths), window, cx);
            }
            DropPlace::Folder { path: into, .. } => {
                if self.ready(cx).is_none() {
                    return false;
                }
                let what = Dragged::External {
                    count: to.count,
                    paths,
                    copy_only: to.copy_only,
                };
                let Some(request) = drag::request(what, into, to.action) else {
                    return false;
                };
                let mut op = self.new_op(to.pane, request);
                op.reveal = false;
                op.staged = staged;
                self.submit(op, window, cx);
            }
            DropPlace::Remote {
                site,
                path: Some(into),
                ..
            } => {
                if let Some(staged) = staged {
                    staged.keep();
                }
                self.upload(paths, site, into, cx);
            }
            _ => return false,
        }
        true
    }

    /// 內容在背景讀：下方工作列顯示進度，讀完接著做。
    fn await_incoming(
        &mut self,
        receiving: fm_core::external::Receiving,
        to: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = fm_core::t!(app_list::external::receiving(to.count)).into();
        self.await_steps(
            receiving,
            title,
            window,
            cx,
            |main, result, window, cx| match result {
                Some(Ok(incoming)) => {
                    let staged = main.staged(&incoming);
                    let before = main.spring_before();
                    main.take_in(to, incoming.paths, staged, window, cx);
                    main.spring_dropped(before);
                }
                Some(Err(error)) => main.say(
                    fm_core::t!(app_list::external::not_added(&error_text(&error))),
                    cx,
                ),
                None => {}
            },
        );
    }

    /// 等背景讀完。`done` 一定會叫一次；取消了給 `None`（那時背景已經清乾淨）。
    fn await_steps(
        &mut self,
        receiving: fm_core::external::Receiving,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Main, Option<Result<Incoming, FmError>>, &mut Window, &mut Context<Main>)
        + 'static,
    ) {
        self.files.next_key += 1;
        let key = self.files.next_key;
        let steps = receiving.steps;
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = loop {
                match steps.recv().await {
                    Ok(Step::Progress(progress)) => {
                        let _ = this.update(cx, |main, cx| {
                            if let Some(found) = main.receiving_mut(key) {
                                found.progress = progress;
                                cx.notify();
                            }
                        });
                    }
                    Ok(Step::Done(result)) => break Some(result),
                    Err(_) => break None,
                }
            };
            let _ = this.update_in(cx, |main, window, cx| {
                let cancelled = main.receiving_mut(key).is_none_or(|r| r.cancelled);
                main.files.receiving.retain(|r| r.key != key);
                let result = if cancelled {
                    // 取消之前就做完的：暫存的那一份交還。
                    if let Some(Ok(incoming)) = &result {
                        drop(main.staged(incoming));
                    }
                    None
                } else {
                    Some(result.unwrap_or_else(|| {
                        Err(failed(fm_core::t!(app_list::external::receive_interrupted)))
                    }))
                };
                done(main, result, window, cx);
                cx.notify();
                main.close_if_done(window, cx);
            });
        });
        let timer = self.after(super::jobs::SHOW_AFTER, cx, move |main| {
            if let Some(found) = main.receiving_mut(key) {
                found.show = true;
            }
        });
        self.files.receiving.push(Receiving {
            key,
            title,
            show: false,
            progress: Progress::default(),
            cancel: receiving.cancel,
            cancelled: false,
            _task: task,
            _timer: timer,
        });
        cx.notify();
    }

    fn receiving_mut(&mut self, key: u64) -> Option<&mut Receiving> {
        self.files.receiving.iter_mut().find(|r| r.key == key)
    }

    /// 不收了：寫到一半的由背景清掉。
    pub(crate) fn cancel_receiving(
        &mut self,
        key: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(found) = self.receiving_mut(key) {
            found.give_up();
        }
        cx.notify();
        self.close_if_done(window, cx);
    }

    /// 全部不收了（要關視窗）。
    pub(crate) fn cancel_all_receiving(&mut self) {
        self.files.receiving.iter_mut().for_each(Receiving::give_up);
    }

    /// 剪貼簿裡還不是檔案的內容（郵件附件）；沒有是 `None`。
    pub(crate) fn with_virtual(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Main, Virtual, &mut Window, &mut Context<Main>) + 'static,
    ) {
        let Some(ops) = self.files.ops.clone() else {
            return then(self, Ok(None), window, cx);
        };
        let receiver = ops.virtual_clipboard();
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update_in(cx, |main, window, cx| match result {
                Ok(Ok(Some(Arrival::Ready(incoming)))) => {
                    let found = main.pasted(incoming);
                    then(main, Ok(found), window, cx);
                }
                Ok(Ok(Some(Arrival::Coming(receiving)))) => {
                    main.await_steps(
                        receiving,
                        fm_core::t!(app_list::external::receiving_paste).into(),
                        window,
                        cx,
                        |main, result, window, cx| {
                            let found = match result {
                                Some(Ok(incoming)) => Ok(main.pasted(incoming)),
                                Some(Err(error)) => Err(error),
                                None => Err(failed(fm_core::t!(app_list::external::cancelled))),
                            };
                            then(main, found, window, cx);
                        },
                    );
                }
                Ok(Ok(None)) | Err(_) => then(main, Ok(None), window, cx),
                Ok(Err(error)) => then(main, Err(error), window, cx),
            });
        })
        .detach();
    }

    fn pasted(&self, incoming: Incoming) -> Option<(Vec<PathBuf>, u32, Staged)> {
        let staged = self.staged(&incoming)?;
        Some((incoming.paths, incoming.sequence, staged))
    }

    /// 貼上時剪貼簿沒有檔案清單：看是不是郵件附件那一類。
    pub(crate) fn paste_virtual(
        &mut self,
        mut op: super::jobs::Op,
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.pasting += 1;
        self.with_virtual(window, cx, move |main, found, window, cx| {
            main.files.pasting -= 1;
            match found {
                Ok(Some((paths, _, staged))) => {
                    op.request = Request::Copy {
                        items: targets(&paths),
                        into,
                    };
                    op.staged = Some(staged);
                    main.submit(op, window, cx);
                }
                Ok(None) => main.say(fm_core::t!(app_list::external::clipboard_empty), cx),
                Err(error) => main.say(
                    fm_core::t!(app_list::external::not_pasted(&error_text(&error))),
                    cx,
                ),
            }
            main.close_if_done(window, cx);
        });
    }
}

fn targets(paths: &[PathBuf]) -> Vec<Target> {
    paths
        .iter()
        .map(|path: &PathBuf| Target {
            path: Path::to_path_buf(path),
            id: None,
        })
        .collect()
}
