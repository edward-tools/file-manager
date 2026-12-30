//! 滑鼠框選：從空白處按住拉出一個框，碰到的項目就選起來。
//!
//! 「空白處」照內建檔案總管：清單下面沒有項目的地方、格子之間，以及沒選取那一列
//! 名稱以外的部分（詳細檢視的日期、類型、大小欄）。按在名稱、圖示、縮圖上是拖檔案。
//! 框到哪些只照版面算（`fm_core::layout`），沒畫出來的列也一樣選得到。

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use fm_core::layout::{Layout, Rect};
use fm_core::pane::ViewMode;
use gpui_kit::*;

use super::Main;
use super::groups::layout_for;

/// 移動這麼遠才算框選。
const START: f32 = 4.;
/// 離清單邊緣這麼近（或超出去）就捲動。
const EDGE: f32 = 24.;
const SCROLL_EVERY: Duration = Duration::from_millis(30);
/// 每次最少、最多捲多少；拉得越外面捲越快。
const SCROLL_MIN: f32 = 6.;
const SCROLL_MAX: f32 = 60.;

pub struct Marquee {
    pane: u64,
    /// 第幾次導覽：換了資料夾就不算了。
    navigation: u64,
    /// 按下的位置（視窗座標）。
    from: Point<Pixels>,
    /// 按下的位置（內容座標，捲動後不變）。
    anchor: (f32, f32),
    at: Point<Pixels>,
    /// 按著 Ctrl、Shift：原本選的留著。
    keep: HashSet<PathBuf>,
    active: bool,
    scroll: Option<Task<()>>,
}

impl Main {
    /// 正在框選中（已經拉出框）。
    pub fn selecting(&self) -> bool {
        self.marquee.as_ref().is_some_and(|m| m.active)
    }

    /// 這一欄現在的版面。
    pub(crate) fn layout_of(&self, pane: u64) -> Option<Layout> {
        Some(layout_for(
            self.ws.pane_by_id(pane)?,
            self.panes.get(&pane)?,
        ))
    }

    /// 捲動位置（往下、往右捲是正的）。
    fn scrolled(&self, pane: u64) -> (f32, f32) {
        let Some(ui) = self.panes.get(&pane) else {
            return (0., 0.);
        };
        let offset = ui.scroll.0.borrow().base_handle.offset();
        (-f32::from(offset.x), -f32::from(offset.y))
    }

    fn content_point(&self, pane: u64, at: Point<Pixels>) -> (f32, f32) {
        let area = self.panes.get(&pane).map(|ui| ui.area).unwrap_or_default();
        let (x, y) = self.scrolled(pane);
        (
            f32::from(at.x - area.left()) + x,
            f32::from(at.y - area.top()) + y,
        )
    }

    /// 在作用欄的空白處按下：先記著，拉開了才算框選。
    pub(crate) fn press_marquee(&mut self, at: Point<Pixels>, keep: HashSet<PathBuf>) {
        self.marquee = None;
        // 改名中點空白處是結束改名，清單可能馬上重排。
        if self.files.rename.is_some() {
            return;
        }
        let pane = self.ws.pane();
        let (id, navigation) = (pane.id, pane.navigation());
        self.marquee = Some(Marquee {
            pane: id,
            navigation,
            from: at,
            anchor: self.content_point(id, at),
            at,
            keep,
            active: false,
            scroll: None,
        });
    }

    /// 清單區（列以外）按下左鍵。
    pub(crate) fn press_blank(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let keep = match event.modifiers.control || event.modifiers.shift {
            true => self
                .ws
                .pane()
                .listing
                .selected_paths()
                .into_iter()
                .collect(),
            false => {
                self.clear_selection(cx);
                HashSet::new()
            }
        };
        self.stop_typing();
        self.press_marquee(event.position, keep);
        cx.notify();
    }

    /// 放棄框選，選取保持現在的樣子。
    pub fn end_marquee(&mut self, cx: &mut Context<Self>) {
        if let Some(marquee) = self.marquee.take()
            && marquee.active
        {
            self.sync_preview(cx);
            cx.notify();
        }
    }

    /// Esc：回到框選前的樣子。
    pub(crate) fn cancel_marquee(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(marquee) = self.marquee.take() else {
            return false;
        };
        if !marquee.active {
            return false;
        }
        if self.active_id() == marquee.pane {
            self.ws
                .pane_mut()
                .listing
                .select_frame(&marquee.keep, &[], false);
        }
        self.sync_preview(cx);
        cx.notify();
        true
    }

    fn marquee_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(marquee) = self.marquee.as_mut() else {
            return;
        };
        // 在別的地方放開、沒收到放開事件。
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end_marquee(cx);
        }
        marquee.at = event.position;
        if !marquee.active {
            let moved = event.position - marquee.from;
            if f32::from(moved.x).hypot(f32::from(moved.y)) < START {
                return;
            }
            marquee.active = true;
            marquee.scroll = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(SCROLL_EVERY).await;
                    if this.update(cx, |main, cx| main.marquee_scroll(cx)).is_err() {
                        break;
                    }
                }
            }));
            // 按在某一列的空白欄：原本那一下的拖檔案不算。
            self.drag = None;
        }
        self.marquee_select(cx);
    }

    /// 照現在的框重新選。
    fn marquee_select(&mut self, cx: &mut Context<Self>) {
        let Some(marquee) = self.marquee.as_ref().filter(|m| m.active) else {
            return;
        };
        let (pane, navigation) = (marquee.pane, marquee.navigation);
        let current = self.ws.pane();
        if current.id != pane || current.navigation() != navigation {
            self.marquee = None;
            return;
        }
        let Some(layout) = self.layout_of(pane) else {
            return;
        };
        // 框限制在清單區裡：拉到外面（另一欄、側欄）不會多選。
        let area = self.panes.get(&pane).map(|ui| ui.area).unwrap_or_default();
        let at = marquee.at.max(&area.origin).min(&area.bottom_right());
        let here = self.content_point(pane, at);
        let up = match layout.metrics.sideways {
            true => here.0 < marquee.anchor.0,
            false => here.1 < marquee.anchor.1,
        };
        let frame = Rect::between(marquee.anchor, here);
        let mut rows = Vec::new();
        layout.hits(frame, |row| rows.push(row));
        self.ws
            .pane_mut()
            .listing
            .select_frame(&marquee.keep, &rows, up);
        cx.notify();
    }

    /// 框選中轉滾輪：捲動清單、框跟著變大；游標在清單外面也一樣。
    fn marquee_wheel(&mut self, delta: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(marquee) = self.marquee.as_ref().filter(|m| m.active) else {
            return false;
        };
        let pane = marquee.pane;
        let sideways = self
            .ws
            .pane_by_id(pane)
            .is_some_and(|p| p.view == ViewMode::List);
        let step = match sideways {
            true => delta.x + delta.y,
            false => delta.y,
        };
        if self.scroll_list(pane, sideways, step) {
            self.marquee_select(cx);
        }
        true
    }

    /// 清單捲 `step`（正的是往開頭）。回傳有沒有動。
    fn scroll_list(&self, pane: u64, sideways: bool, step: Pixels) -> bool {
        let Some(ui) = self.panes.get(&pane) else {
            return false;
        };
        let handle = ui.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let (now, limit) = if sideways {
            (&mut offset.x, handle.max_offset().x)
        } else {
            (&mut offset.y, handle.max_offset().y)
        };
        let next = (*now + step).min(px(0.)).max(-limit);
        let moved = next != *now;
        if moved {
            *now = next;
            handle.set_offset(offset);
        }
        moved
    }

    /// 停在清單邊緣或外面就捲動，框跟著變大。
    fn marquee_scroll(&mut self, cx: &mut Context<Self>) {
        let Some(marquee) = self.marquee.as_ref().filter(|m| m.active) else {
            return;
        };
        let (pane, at) = (marquee.pane, marquee.at);
        let Some(ui) = self.panes.get(&pane) else {
            return;
        };
        let area = ui.area;
        let sideways = self
            .ws
            .pane_by_id(pane)
            .is_some_and(|p| p.view == ViewMode::List);
        let (from, to, pointer) = match sideways {
            true => (area.left(), area.right(), at.x),
            false => (area.top(), area.bottom(), at.y),
        };
        let speed = |depth: Pixels| (f32::from(depth) / 2.).clamp(SCROLL_MIN, SCROLL_MAX);
        let step = if pointer < from + px(EDGE) {
            px(speed(from + px(EDGE) - pointer))
        } else if pointer > to - px(EDGE) {
            px(-speed(pointer - (to - px(EDGE))))
        } else {
            return;
        };
        if self.scroll_list(pane, sideways, step) {
            self.marquee_select(cx);
        }
    }

    /// 畫面畫到最後：接滑鼠事件、畫出框。
    pub(crate) fn paint_marquee(
        &mut self,
        accent: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(marquee) = &self.marquee else {
            return;
        };
        // 又按了一下：上一次的放開沒收到。
        let this = cx.weak_entity();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.end_marquee(cx));
            }
        });
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.marquee_moved(event, window, cx));
            }
        });
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                let _ = this.update(cx, |main, cx| main.end_marquee(cx));
            }
        });
        if !marquee.active {
            return;
        }
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let delta = event.delta.pixel_delta(window.line_height());
                let taken = this.update(cx, |main, cx| main.marquee_wheel(delta, cx));
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                    window.refresh();
                }
            }
        });
        let Some(area) = self.panes.get(&marquee.pane).map(|ui| ui.area) else {
            return;
        };
        let (x, y) = self.scrolled(marquee.pane);
        let anchor = area.origin + point(px(marquee.anchor.0 - x), px(marquee.anchor.1 - y));
        let frame =
            Bounds::from_corners(anchor.min(&marquee.at), anchor.max(&marquee.at)).intersect(&area);
        window.paint_quad(quad(
            frame,
            px(2.),
            accent.opacity(0.16),
            px(1.),
            accent,
            BorderStyle::Solid,
        ));
    }
}
