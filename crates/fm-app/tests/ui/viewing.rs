//! Ctrl＋滾輪換大小、反向選取與選取同類型、雙欄同步瀏覽。

use fm_core::pane::{ThumbSize, ViewMode};
use gpui_kit::{ScrollDelta, ScrollEvent, point};

use fm_app::keys::InvertSelection;

use super::menu::open_shell;
use super::*;

impl App {
    fn wheel(&mut self, lines: f32, modifiers: Modifiers) {
        let at = self.bounds_of(("pane", 0usize)).center();
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., lines)),
            modifiers,
            ..Default::default()
        });
        self.settle();
    }

    fn size_now(&mut self) -> (ViewMode, ThumbSize) {
        self.read(|m| (m.ws.pane().view, m.ws.pane().thumb))
    }
}

#[gpui_kit::test]
fn ctrl_wheel_steps_through_the_sizes(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.read(|m| assert_eq!(m.ws.pane().view, ViewMode::Details));
    let ctrl = Modifiers::control();
    let seen: Vec<_> = (0..5)
        .map(|_| {
            app.wheel(3., ctrl);
            app.size_now()
        })
        .collect();
    use ThumbSize::*;
    use ViewMode::*;
    assert_eq!(seen[0].0, List);
    assert_eq!(seen[1], (Thumbnails, Small));
    assert_eq!(seen[2], (Thumbnails, Medium));
    assert_eq!(seen[3], (Thumbnails, Large));
    // 到頭了就停著。
    assert_eq!(seen[4], (Thumbnails, Large));
    for _ in 0..9 {
        app.wheel(-3., ctrl);
    }
    assert_eq!(app.size_now().0, Details);
    // 觸控板的小量湊滿一格才換。
    app.wheel(0.5, ctrl);
    assert_eq!(app.size_now().0, Details);
    app.wheel(0.5, ctrl);
    assert_eq!(app.size_now().0, List);
    // 這個資料夾自己記住。
    app.submit(HUGE);
    assert_eq!(app.size_now().0, Details);
    app.submit(PROJECT);
    assert_eq!(app.size_now().0, List);
}

#[gpui_kit::test]
fn the_wheel_alone_only_scrolls(cx: &mut TestAppContext) {
    let mut app = open(cx, HUGE);
    app.wheel(-9., Modifiers::default());
    assert_eq!(app.size_now().0, ViewMode::Details);
    let (offset, _) = app.scroll_offset();
    assert!(offset > 0.);
    // 按著 Ctrl 換大小，清單不捲。
    app.wheel(3., Modifiers::control());
    assert_eq!(app.size_now().0, ViewMode::List);
}

const HUGE: &str = r"D:\大量資料";

/// 右鍵某一項 → 選取 → 那一列。
fn from_menu(app: &mut App, item: &str, label: &str) {
    app.right_click_item(item);
    app.click("sub-工具");
    app.click(label);
}

#[gpui_kit::test]
fn invert_and_same_type_are_in_the_right_click_menu(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, r"D:\相片");
    let all = app.names().len();
    app.click_item("IMG_0009.png", ClickOptions::new());
    from_menu(&mut app, "IMG_0009.png", "選取同類型");
    let pngs = app.selected_names();
    assert_eq!(pngs.len(), 240 / 9);
    assert!(pngs.iter().all(|n| n.ends_with(".png")));
    from_menu(&mut app, "IMG_0009.png", "反向選取");
    assert_eq!(app.selected(), all - 240 / 9);
    // 同一套動作也給鍵盤與功能搜尋用。
    app.cx
        .update(|window, cx| window.dispatch_action(Box::new(InvertSelection), cx));
    app.settle();
    assert_eq!(app.selected(), 240 / 9);
}

impl App {
    fn places(&mut self) -> [String; 2] {
        self.read(|m| [0, 1].map(|i| fm_core::path::text_of(&m.ws.tab().panes[i].location)))
    }

    fn press_button(&mut self, id: &'static str) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.settle();
    }
}

#[gpui_kit::test]
fn the_other_pane_follows_into_and_out_of_folders(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\專案");
    app.keys("f9");
    // 預設是關的：另一邊不動。
    app.submit(r"D:\專案\網站");
    let [here, there] = app.places();
    assert_ne!(here, there);
    app.keys("alt-up");
    app.press_button("sync");
    assert!(app.read(|m| m.ws.tab().sync));

    let before = app.places();
    app.submit(r"D:\專案\網站");
    app.settle();
    assert_eq!(app.places(), [r"D:\專案\網站"; 2], "{before:?}");
    app.keys("alt-up");
    app.settle();
    assert_eq!(app.places(), [r"D:\專案"; 2]);
    // 上一頁、下一頁是同樣的上下層，一樣跟著。
    app.keys("alt-left");
    app.settle();
    assert_eq!(app.places(), [r"D:\專案\網站"; 2]);
    // 跳到別的地方不跟。
    app.submit(PHOTOS_ROOT);
    assert_eq!(app.places()[1], r"D:\專案\網站");
}

#[gpui_kit::test]
fn a_missing_folder_leaves_the_other_pane_where_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\專案");
    app.keys("f9");
    app.press_button("sync");
    // 另一欄換到別處（先切過去打路徑，再切回來）。
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.submit(PHOTOS_ROOT);
    app.cx
        .update(|window, cx| window.click(("pane", 0usize), cx));
    app.settle();
    app.submit(r"D:\專案\網站");
    app.settle();
    assert_eq!(app.places(), [r"D:\專案\網站", PHOTOS_ROOT]);
    assert_eq!(app.notice(), "另一邊沒有「網站」資料夾");
}

const PHOTOS_ROOT: &str = r"D:\相片";
