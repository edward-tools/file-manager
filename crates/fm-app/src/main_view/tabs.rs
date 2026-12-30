//! 拖分頁改順序：按住分頁左右拖，經過哪一個就換到那裡（跟瀏覽器一樣）。

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::*;

use super::Main;

/// 移動這麼遠才算拖。
const START: f32 = 5.;

pub struct TabDrag {
    /// 被拖的那一個現在排第幾。
    index: usize,
    from: Point<Pixels>,
    active: bool,
}

/// 這一格畫面上各分頁的範圍。
pub(crate) type TabBounds = Rc<RefCell<Vec<(Bounds<Pixels>, usize)>>>;

/// 量出分頁的範圍。父元素要是定位的基準。
pub(crate) fn measure(found: &TabBounds, index: usize) -> impl IntoElement + use<> {
    let found = found.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            found.borrow_mut().push((visible, index));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Main {
    pub(crate) fn press_tab(&mut self, index: usize, from: Point<Pixels>, cx: &mut Context<Self>) {
        self.tab_drag = Some(TabDrag {
            index,
            from,
            active: false,
        });
        // 重畫一次才接得到移動。
        cx.notify();
    }

    /// 分頁列擋住了底下元素的滑鼠事件，直接接整個視窗的。
    pub(crate) fn paint_tab_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_drag.is_none() {
            return;
        }
        let this = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.tab_drag_moved(event, window, cx));
            }
        });
        let this = cx.weak_entity();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |main, cx| main.tab_drag_released(cx));
            }
        });
    }

    fn tab_drag_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.tab_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.tab_drag_released(cx);
        }
        if !drag.active {
            let moved = f32::from(event.position.x - drag.from.x);
            if moved.abs() < START {
                return;
            }
            drag.active = true;
            let index = drag.index;
            self.select_tab(index, window, cx);
        }
        let Some(from) = self.tab_drag.as_ref().map(|d| d.index) else {
            return;
        };
        let x = event.position.x;
        // 游標過了某個分頁的一半才換過去，寬度不同也不會來回跳。
        let over = self.tab_bounds.borrow().iter().find_map(|&(bounds, at)| {
            let middle = bounds.center().x;
            let inside = x >= bounds.left() && x < bounds.right();
            (inside && ((at > from && x > middle) || (at < from && x < middle))).then_some(at)
        });
        if let Some(to) = over {
            self.ws.move_tab(from, to);
            if let Some(drag) = &mut self.tab_drag {
                drag.index = to;
            }
            cx.notify();
        }
    }

    fn tab_drag_released(&mut self, cx: &mut Context<Self>) {
        if self.tab_drag.take().is_some_and(|d| d.active) {
            self.save_soon(cx);
            cx.notify();
        }
    }
}
