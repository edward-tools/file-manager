//! 滑鼠框選：四種檢視、Ctrl 加選、邊緣捲動、遠端資料夾、一萬個檔案。

use std::time::{Duration, Instant};

use fm_core::pane::ViewMode;
use gpui_kit::{Bounds, Modifiers, point, px};

use super::*;

const PHOTOS: &str = r"D:\相片";
const MANY: &str = r"D:\一萬個檔案";

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

impl App {
    fn view(&mut self, view: ViewMode) {
        self.main.update(&mut self.cx, |m, cx| m.set_view(view, cx));
        self.settle();
    }

    fn item_bounds(&mut self, row: usize) -> Bounds<Pixels> {
        self.bounds_of(gpui_kit::SharedString::from(format!("item-0-{row}")))
    }

    /// 清單區下面沒有項目的地方。
    fn below(&mut self) -> Point<Pixels> {
        self.blank(0)
    }

    fn selecting(&mut self) -> bool {
        self.read(|m| m.selecting())
    }

    fn selected_rows(&mut self) -> Vec<usize> {
        self.read(|m| {
            let listing = &m.ws.pane().listing;
            (0..listing.len())
                .filter(|&row| listing.is_selected(row))
                .collect()
        })
    }
}

#[gpui_kit::test]
fn dragging_from_below_selects_the_rows_it_crosses(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let count = app.names().len();
    let from = app.below();
    let to = app.item_bounds(count - 3).center();
    app.hold_drag(from, to, NONE);
    assert!(app.selecting());
    assert!(app.drag_text().is_none());
    assert_eq!(app.selected_rows(), [count - 3, count - 2, count - 1]);
    // 框縮回去，選的跟著少。
    let back = app.item_bounds(count - 1).center();
    app.move_to(back, NONE);
    assert_eq!(app.selected_rows(), [count - 1]);
    app.move_to(to, NONE);
    app.up(to, NONE);
    assert!(!app.selecting());
    assert_eq!(app.selected(), 3);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn ctrl_adds_to_what_was_selected(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let count = app.names().len();
    let first_name = app.names()[0].clone();
    app.click_item(&first_name, ClickOptions::new());
    let from = app.below();
    let to = app.item_bounds(count - 2).center();
    app.hold_drag(from, to, Modifiers::control());
    app.up(to, Modifiers::control());
    assert_eq!(app.selected_rows(), [0, count - 2, count - 1]);
    // 沒按 Ctrl 就換成框到的。
    app.hold_drag(from, to, NONE);
    app.up(to, NONE);
    assert_eq!(app.selected_rows(), [count - 2, count - 1]);
}

#[gpui_kit::test]
fn the_date_column_starts_a_box_but_the_name_drags_the_file(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let first = app.item_bounds(1);
    // 名稱欄右邊（日期、大小欄）。
    let blank = point(first.right() - px(60.), first.center().y);
    let to = app.item_bounds(4).center();
    app.hold_drag(blank, to, NONE);
    assert!(app.selecting());
    assert_eq!(app.selected_rows(), [1, 2, 3, 4]);
    app.up(to, NONE);
    assert!(app.requests().is_empty());
    // 名稱上拉是拖檔案。
    let first_name = app.names()[0].clone();
    app.click_item(&first_name, ClickOptions::new());
    let name = point(first.left() + px(40.), first.center().y);
    app.hold_drag(name, to, NONE);
    assert!(!app.selecting());
    assert!(app.drag_text().is_some());
    app.keys("escape");
    app.up(to, NONE);
    // 已經選取的那一列，從日期欄拉也是拖檔案。
    let row = app.item_bounds(2);
    let blank = point(row.right() - px(60.), row.center().y);
    app.press(blank, MouseButton::Left, 1);
    app.hold_drag(blank, to, NONE);
    assert!(!app.selecting());
    assert!(app.drag_text().is_some());
}

#[gpui_kit::test]
fn a_plain_click_on_the_date_column_still_selects(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let row = app.item_bounds(2);
    let at = point(row.right() - px(60.), row.center().y);
    app.press(at, MouseButton::Left, 1);
    assert_eq!(app.selected_rows(), [2]);
}

#[gpui_kit::test]
fn escape_puts_the_old_selection_back(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let first_name = app.names()[0].clone();
    app.click_item(&first_name, ClickOptions::new());
    let from = app.below();
    let to = app.item_bounds(3).center();
    app.hold_drag(from, to, Modifiers::control());
    assert!(app.selected() > 1);
    app.keys("escape");
    assert!(!app.selecting());
    assert_eq!(app.selected_rows(), [0]);
}

#[gpui_kit::test]
fn thumbnails_select_by_both_directions(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.view(ViewMode::Thumbnails);
    let per = app.read(|m| m.panes[&m.active_id()].per_row);
    assert!(per >= 3);
    // 第二行第一格左邊的空白。
    let cell = app.item_bounds(per);
    let from = point(cell.left() + px(3.), cell.center().y);
    let second = app.item_bounds(1).center();
    app.hold_drag(from, second, NONE);
    assert_eq!(app.selected_rows(), [0, 1, per, per + 1]);
    app.up(second, NONE);
    // 縮圖本身拉的是檔案。
    let third = app.item_bounds(2).center();
    app.hold_drag(third, second, NONE);
    assert!(!app.selecting());
    assert!(app.drag_text().is_some());
}

#[gpui_kit::test]
fn the_list_view_selects_down_columns(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.view(ViewMode::List);
    // 第一欄第三列名稱右邊的空白。
    let cell = app.item_bounds(2);
    let from = point(cell.right() - px(3.), cell.center().y);
    let to = app.item_bounds(1).origin + point(px(30.), px(6.));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.selected_rows(), [1, 2]);
    // 框拉到第二欄。
    let per = app.read(|m| m.panes[&m.active_id()].per_row);
    let next = app.item_bounds(per + 1).origin + point(px(20.), px(6.));
    app.move_to(next, NONE);
    assert_eq!(app.selected_rows(), [1, 2, per + 1, per + 2]);
    app.up(next, NONE);
}

#[gpui_kit::test]
fn compact_and_remote_folders_work_too(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.view(ViewMode::Compact);
    let count = app.names().len();
    let from = app.below();
    let to = app.item_bounds(count - 2).center();
    app.hold_drag(from, to, NONE);
    app.up(to, NONE);
    assert_eq!(app.selected(), 2);
}

#[gpui_kit::test]
fn holding_past_the_edge_scrolls_and_keeps_selecting(cx: &mut TestAppContext) {
    let mut app = open(cx, MANY);
    let first = app.item_bounds(0);
    let from = point(first.right() - px(60.), first.center().y);
    let area = app.bounds_of(("pane", 0usize));
    let outside = point(from.x, area.bottom() + px(120.));
    app.hold_drag(from, outside, NONE);
    let shown = app.selected();
    for _ in 0..40 {
        app.cx
            .background_executor
            .advance_clock(Duration::from_millis(30));
        app.settle();
    }
    let (offset, _) = app.scroll_offset();
    assert!(offset > 500., "{offset}");
    assert!(app.selected() > shown + 10, "{} {shown}", app.selected());
    assert_eq!(app.selected_rows()[0], 0);
    app.up(outside, NONE);
    assert!(!app.selecting());
}

#[gpui_kit::test]
fn the_wheel_scrolls_while_a_box_is_held(cx: &mut TestAppContext) {
    let mut app = open(cx, MANY);
    let first = app.item_bounds(0);
    let from = point(first.right() - px(60.), first.center().y);
    let to = point(from.x, first.center().y + px(90.));
    app.hold_drag(from, to, NONE);
    let shown = app.selected();
    app.cx.simulate_event(gpui_kit::ScrollEvent {
        position: to,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-600.))),
        modifiers: NONE,
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    });
    app.settle();
    let (offset, _) = app.scroll_offset();
    assert!((offset - 600.).abs() < 1., "{offset}");
    assert!(app.selected() > shown + 10, "{} {shown}", app.selected());
    assert_eq!(app.selected_rows()[0], 0);
    app.up(to, NONE);
}

/// `cargo test -p fm-app --test ui ten_thousand -- --nocapture`
#[gpui_kit::test]
fn ten_thousand_files_are_quick_to_box(cx: &mut TestAppContext) {
    let mut app = open(cx, MANY);
    let count = app.names().len();
    assert!(count >= 10_000);
    app.keys("end");
    let last = app.item_bounds(count - 3);
    let from = point(last.right() - px(60.), last.center().y);
    app.down(from, NONE);
    app.move_to(from + point(px(-9.), px(-9.)), NONE);
    // 捲回最上面，框一路拉到第一列：一萬個全框到。
    app.main.update(&mut app.cx, |m, _| {
        let handle = m.panes[&m.active_id()]
            .scroll
            .0
            .borrow()
            .base_handle
            .clone();
        handle.set_offset(point(px(0.), px(0.)));
    });
    app.settle();
    let top = app.item_bounds(0).center();
    let started = Instant::now();
    app.cx.simulate_mouse_move(top, MouseButton::Left, NONE);
    let moved = started.elapsed();
    app.settle();
    assert_eq!(app.selected(), count - 2);
    println!("框選 {} 個：移動一次 {moved:?}（含重畫）", count - 2);
    app.up(top, NONE);
}
