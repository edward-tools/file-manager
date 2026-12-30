//! 視窗內拖放：按下、超過 5 像素才算拖、放下走原本的檢查與動手流程。
//!
//! 不用 GPUI 的 `on_drag`：它 2 像素就起拖，而且東西掛在列的編號上，
//! 清單重排後同一個編號是別的檔案。這裡在按下的當下就把東西固定住。
//! 放下的地方由畫面每一格登記的範圍決定，使用者看到框在哪就放到哪。
//! 能不能放、搬移還是複製的規則在 `fm_core::drag`。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use fm_core::api::{Location, PlaceKind};
use fm_core::drag::{self, Action, Dragged, DropPlace, Keys};
use fm_core::fileops;
use fm_core::net::RemotePath;
use fm_core::path;
use fm_core::site;
use gpui_kit::*;

use super::Main;

/// 移動這麼遠才算拖。
const START: f32 = 5.;
/// 停在分頁上這麼久就切過去。
const DWELL: Duration = Duration::from_millis(700);
/// 離清單上下緣這麼近就捲動。
const EDGE: f32 = 28.;
const SCROLL_STEP: f32 = 12.;
const SCROLL_EVERY: Duration = Duration::from_millis(30);

/// 按住已選取的項目時先不改選取，放開而沒拖才做。
#[derive(Clone, Copy)]
pub(crate) enum OnRelease {
    Select,
    Toggle,
    Extend { keep: bool },
}

pub struct Drag {
    /// 來源的欄。
    pane: u64,
    /// 按到的那一個。
    file: PathBuf,
    from: Point<Pixels>,
    what: Dragged,
    later: Option<OnRelease>,
    /// 按到沒選取的列：只拖它，起拖時選取也收成這一個。
    only_row: bool,
    /// 已經超過起拖距離。
    active: bool,
    /// 游標旁那句話目前是照哪個地方寫的。
    shown: Option<DropPlace>,
    scroll: Option<Task<()>>,
    dwell: Option<(usize, Task<()>)>,
}

/// 這一格畫面上可以放的範圍；後登記的蓋在前面。
pub(crate) type Zones = Rc<RefCell<Vec<(Bounds<Pixels>, DropPlace)>>>;

/// 量出所在元素的範圍並登記成可以放的地方。父元素要是定位的基準。
pub(crate) fn zone(zones: &Zones, place: DropPlace) -> impl IntoElement + use<> {
    let zones = zones.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            zones.borrow_mut().push((visible, place));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// 拖曳時一個地方的樣子。
pub(crate) struct DragView {
    pub text: SharedString,
    pub allowed: Option<Action>,
}

impl Main {
    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.active)
    }

    /// 游標旁那句話（沒在拖就沒有）。
    pub fn drag_text(&self, window: &Window) -> Option<SharedString> {
        self.drag_view(window).map(|view| view.text)
    }

    /// 按下左鍵：記住要拖什麼。`what` 是空的就不能拖。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn press_drag(
        &mut self,
        pane: u64,
        file: &Path,
        from: Point<Pixels>,
        was_selected: bool,
        row: usize,
        later: Option<OnRelease>,
    ) {
        self.drag = None;
        // 舊的搜尋結果、正在改名的：不能拖。
        if self.files.rename.is_some() || self.results_stale(pane) {
            return;
        }
        let listing = &self.ws.pane().listing;
        let what = match self.remote_pane(pane) {
            // 遠端的清單只拿伺服器給的位置；斷線時只能看。
            Some(site) => {
                let items = if !self.net.live.contains(&site) {
                    Vec::new()
                } else if was_selected {
                    listing
                        .selected_entries()
                        .filter_map(|e| e.remote.as_deref().cloned())
                        .collect()
                } else {
                    listing
                        .entry(row)
                        .and_then(|e| e.remote.as_deref().cloned())
                        .into_iter()
                        .collect()
                };
                Dragged::Remote { site, items }
            }
            None => {
                let items = if was_selected {
                    fileops::targets(listing)
                } else {
                    listing
                        .entry(row)
                        .filter(|e| {
                            matches!(
                                e.kind,
                                fm_core::api::EntryKind::File | fm_core::api::EntryKind::Folder
                            ) && !site::is_key(&e.location)
                        })
                        .map(|e| fm_core::ops::Target {
                            path: e.location.clone(),
                            id: e.id,
                        })
                        .into_iter()
                        .collect()
                };
                Dragged::Local {
                    items,
                    copy_only: self.showing_results(pane),
                }
            }
        };
        if what.count() == 0 && later.is_none() {
            return;
        }
        self.drag = Some(Drag {
            pane,
            file: file.to_path_buf(),
            from,
            what,
            later,
            only_row: !was_selected,
            active: false,
            shown: None,
            scroll: None,
            dwell: None,
        });
    }

    /// 放棄拖曳，什麼都不做，選取也保持原樣。
    pub fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn drag_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else {
            return;
        };
        // 在視窗外放開之類的，沒收到放開事件。
        if event.pressed_button != Some(MouseButton::Left) {
            return self.cancel_drag(cx);
        }
        if drag.active {
            cx.notify();
            return;
        }
        let moved = event.position - drag.from;
        if f32::from(moved.x).hypot(f32::from(moved.y)) >= START {
            self.start_drag(window, cx);
        }
    }

    fn start_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        if drag.what.count() == 0 {
            self.drag = None;
            return;
        }
        drag.active = true;
        drag.later = None;
        let (pane, file, only_row) = (drag.pane, drag.file.clone(), drag.only_row);
        drag.scroll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SCROLL_EVERY).await;
                if this
                    .update_in(cx, |main, window, cx| main.scroll_at_edge(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        if only_row && self.active_id() == pane {
            let listing = &mut self.ws.pane_mut().listing;
            if let Some(row) = listing.row_of_path(&file)
                && !(listing.is_selected(row) && listing.selected_count() == 1)
            {
                listing.click(row);
                self.sync_preview(cx);
            }
        }
        cx.notify();
    }

    /// 放開左鍵。
    fn drag_released(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        let Some(drag) = self.drag.take() else {
            return;
        };
        cx.notify();
        if !drag.active {
            return self.select_on_release(&drag, cx);
        }
        let Some(place) = self.place_at(event.position) else {
            return;
        };
        let keys = keys_of(event.modifiers);
        let Some(action) = drag::decide(&drag.what, &place, keys, &self.mapped_drives()) else {
            return;
        };
        self.drop_on(drag.pane, drag.what, place, action, window, cx);
    }

    fn drop_on(
        &mut self,
        pane: u64,
        what: Dragged,
        place: DropPlace,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (what, place) {
            (
                Dragged::Local { items, .. },
                DropPlace::Remote {
                    site,
                    path: Some(into),
                    ..
                },
            ) => {
                let items = items.into_iter().map(|t| t.path).collect();
                self.upload(items, site, into, cx);
            }
            (Dragged::Remote { site, items }, DropPlace::Folder { path: into, .. }) => {
                self.download(site, items, into, cx);
            }
            (
                Dragged::Remote { site, items },
                DropPlace::Remote {
                    path: Some(into), ..
                },
            ) => self.remote_move(site, items, into, cx),
            (what, DropPlace::Folder { path: into, .. }) => {
                if self.ready(cx).is_none() {
                    return;
                }
                let Some(request) = drag::request(what, into, action) else {
                    return;
                };
                let mut op = self.new_op(pane, request);
                op.reveal = false;
                self.submit(op, window, cx);
            }
            _ => {}
        }
    }

    /// 放到某個遠端資料夾；`path` 不知道時用這個連線列過的起始位置。
    pub(crate) fn remote_place(
        &self,
        site: &str,
        path: Option<RemotePath>,
        name: Option<String>,
    ) -> DropPlace {
        let path = path.or_else(|| {
            let start = RemotePath::parse(&self.site(site)?.start);
            start.or_else(|| self.net.homes.get(site).cloned())
        });
        DropPlace::Remote {
            site: site.to_owned(),
            name: name.unwrap_or_else(|| self.site_name(site)),
            live: self.net.live.contains(site),
            path,
        }
    }

    fn select_on_release(&mut self, drag: &Drag, cx: &mut Context<Self>) {
        let Some(later) = drag.later else {
            return;
        };
        if self.active_id() != drag.pane {
            return;
        }
        let listing = &mut self.ws.pane_mut().listing;
        let Some(row) = listing.row_of_path(&drag.file) else {
            return;
        };
        match later {
            OnRelease::Select => listing.click(row),
            OnRelease::Toggle => listing.toggle(row),
            OnRelease::Extend { keep } => listing.extend_to(row, keep),
        }
        self.sync_preview(cx);
    }

    fn place_at(&self, at: Point<Pixels>) -> Option<DropPlace> {
        let zones = self.drop_zones.borrow();
        let found = zones.iter().rev().find(|(bounds, _)| bounds.contains(&at));
        found.map(|(_, place)| place.clone())
    }

    /// 對應到網路的磁碟代號也算 NAS。
    fn mapped_drives(&self) -> Vec<PathBuf> {
        self.places
            .iter()
            .filter(|p| p.kind == PlaceKind::Network)
            .filter_map(|p| path::folder(&p.location).map(Path::to_path_buf))
            .collect()
    }

    /// 這一欄空白處要放到哪。「本機」、伺服器、搜尋結果不能放。
    pub(crate) fn pane_place(&self, index: usize) -> Option<DropPlace> {
        let pane = &self.ws.tab().panes[index];
        if self.showing_results(pane.id) {
            return None;
        }
        let folder = match &pane.location {
            Location::Folder(folder) => folder,
            Location::Site { id, path } => {
                let name = path.as_ref().map(|_| self.title_of(&pane.location));
                return Some(self.remote_place(id, path.clone(), name));
            }
            _ => return None,
        };
        // 清單裡的項目跟這個資料夾在同一顆磁碟。
        let listing = &pane.listing;
        let volume = (0..listing.len())
            .filter_map(|row| listing.entry(row))
            .find(|e| !e.flags.link)
            .and_then(|e| e.id)
            .map(|id| id.volume);
        Some(DropPlace::Folder {
            path: folder.clone(),
            volume,
            link: false,
        })
    }

    /// 游標旁那句話，以及現在放下去會怎樣。
    pub(crate) fn drag_view(&self, window: &Window) -> Option<DragView> {
        let drag = self.drag.as_ref().filter(|d| d.active)?;
        let place = drag.shown.as_ref();
        let keys = keys_of(window.modifiers());
        let allowed = place.and_then(|p| drag::decide(&drag.what, p, keys, &self.mapped_drives()));
        let mut text = drag::label(&drag.what, place, allowed);
        if allowed.is_some() && place.is_some_and(|p| drag::cannot_copy(&drag.what, p, keys)) {
            text.push_str("（主機內不能複製）");
        }
        Some(DragView {
            text: text.into(),
            allowed,
        })
    }

    /// 畫面畫到最後：接滑鼠事件、框出要放的地方、換游標。
    pub(crate) fn paint_drag(&mut self, accent: Hsla, window: &mut Window, cx: &mut Context<Self>) {
        self.paint_tab_drag(window, cx);
        let Some(drag) = &self.drag else {
            return;
        };
        // 又按了一下：上一次的放開沒收到，舊的作廢（新的按下在這之後才記）。
        let this = cx.weak_entity();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.cancel_drag(cx));
            }
        });
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.drag_moved(event, window, cx));
            }
        });
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.drag_released(event, window, cx));
            }
        });
        if !drag.active {
            return;
        }
        let at = window.mouse_position();
        let zones = self.drop_zones.borrow();
        let found = zones.iter().rev().find(|(bounds, _)| bounds.contains(&at));
        let keys = keys_of(window.modifiers());
        let mapped = self.mapped_drives();
        let action = found.and_then(|(_, place)| drag::decide(&drag.what, place, keys, &mapped));
        if let (Some((bounds, _)), Some(_)) = (found, action) {
            window.paint_quad(quad(
                *bounds,
                px(4.),
                accent.opacity(0.14),
                px(2.),
                accent,
                BorderStyle::Solid,
            ));
        }
        window.set_window_cursor_style(match (found, action) {
            (_, Some(Action::Copy)) => CursorStyle::DragCopy,
            (Some((_, DropPlace::Folder { .. } | DropPlace::Remote { .. })), None) => {
                CursorStyle::OperationNotAllowed
            }
            _ => CursorStyle::Arrow,
        });
        let place = found.map(|(_, place)| place.clone());
        if place != drag.shown {
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |main, cx| main.hover_changed(place, window, cx));
            });
        }
    }

    fn hover_changed(
        &mut self,
        place: Option<DropPlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.ws.active_index();
        let Some(drag) = self.drag.as_mut().filter(|d| d.active) else {
            return;
        };
        match place {
            Some(DropPlace::Tab(index)) if index != current => {
                if drag.dwell.as_ref().is_none_or(|(tab, _)| *tab != index) {
                    let task = cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(DWELL).await;
                        let _ = this.update_in(cx, |main, window, cx| {
                            if main.dragging() {
                                main.select_tab(index, window, cx);
                            }
                        });
                    });
                    drag.dwell = Some((index, task));
                }
            }
            _ => drag.dwell = None,
        }
        drag.shown = place;
        cx.notify();
    }

    /// 停在清單上下緣就捲動。
    fn scroll_at_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging() {
            return;
        }
        let at = window.mouse_position();
        for pane in self.ws.tab().visible() {
            let Some(ui) = self.panes.get(&pane.id) else {
                continue;
            };
            let area = ui.area;
            let sideways = pane.view == fm_core::pane::ViewMode::List;
            let outside = if sideways {
                at.y < area.top() || at.y > area.bottom()
            } else {
                at.x < area.left() || at.x > area.right()
            };
            if outside {
                continue;
            }
            let (above, below) = if sideways {
                (at.x - area.left(), area.right() - at.x)
            } else {
                (at.y - area.top(), area.bottom() - at.y)
            };
            let step = if above >= px(-EDGE) && above < px(EDGE) {
                px(SCROLL_STEP)
            } else if below >= px(-EDGE) && below < px(EDGE) {
                px(-SCROLL_STEP)
            } else {
                continue;
            };
            let handle = ui.scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            let (now, limit) = if sideways {
                (&mut offset.x, handle.max_offset().x)
            } else {
                (&mut offset.y, handle.max_offset().y)
            };
            let next = (*now + step).min(px(0.)).max(-limit);
            if next != *now {
                *now = next;
                handle.set_offset(offset);
                cx.notify();
            }
        }
    }
}

fn keys_of(modifiers: Modifiers) -> Keys {
    Keys {
        ctrl: modifiers.control,
        shift: modifiers.shift,
    }
}
