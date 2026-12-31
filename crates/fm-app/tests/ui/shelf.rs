//! 暫存籃：加進去、整籃複製／搬移／壓縮、找不到的、移出。

use fm_app::main_view::Dialog;
use fm_app::main_view::shelf::ShelfAction;
use fm_core::ops::Request;
use fm_core::shelf::ShelfItem;
use gpui_kit::{point, px};

use super::*;

const ACTIONS: &str = r"D:\動作測試";
const DEST: &str = r"D:\動作測試\目的地";

impl App {
    fn add_to_shelf(&mut self, name: &str) {
        self.right_click_item(name);
        self.click("加到暫存籃");
    }

    fn shelf_len(&mut self) -> usize {
        self.read(|m| m.shelf.items.len())
    }
}

fn last(app: &App) -> Request {
    app.requests().pop().expect("沒有送出動作")
}

#[gpui_kit::test]
fn files_from_two_folders_are_copied_and_moved_together(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    assert!(!app.has("shelf"), "空的時候不佔地方");
    app.add_to_shelf("使用中.docx");
    app.add_to_shelf("使用中.docx");
    assert_eq!(app.shelf_len(), 1, "同一個只收一次");
    app.submit(PROJECT);
    let other = app.names().into_iter().find(|n| n.contains('.')).unwrap();
    app.add_to_shelf(&other);
    assert!(app.has("shelf"));
    assert_eq!(app.shelf_len(), 2);

    app.submit(DEST);
    app.click("shelf-copy");
    let Request::Copy { items, into } = last(&app) else {
        panic!("不是複製");
    };
    assert_eq!((items.len(), into), (2, DEST.into()));
    // 複製完籃子照舊。
    assert_eq!(app.shelf_len(), 2);
    app.click("shelf-compress");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Pack(_)))));
    app.keys("escape");

    app.click("shelf-move");
    let Request::Move { items, .. } = last(&app) else {
        panic!("不是搬移");
    };
    assert_eq!(items.len(), 2);
    // 剛剛複製過，目的地有同名的：照平常的同名視窗問。
    while app.read(|m| m.files.dialog.is_some()) {
        app.keys("escape");
    }
    app.click("shelf-clear");
    assert!(!app.has("shelf"));
}

#[gpui_kit::test]
fn a_missing_item_is_marked_and_the_rest_still_go(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.add_to_shelf("使用中.docx");
    let gone = ShelfItem::Local(r"D:\動作測試\已經刪掉.txt".into());
    let main = app.main.clone();
    let added = gone.clone();
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.shelf_add(vec![added], window, cx));
    });
    app.settle();
    assert!(app.read(|m| m.shelf.missing(&gone)));
    app.submit(DEST);
    app.click("shelf-copy");
    let Request::Copy { items, .. } = last(&app) else {
        panic!("不是複製");
    };
    assert_eq!(items.len(), 1);
    // 一個一個移出。
    let at = app.bounds_of(("shelf-remove", 1usize)).center();
    app.press(at, MouseButton::Left, 1);
    assert_eq!(app.shelf_len(), 1);
}

#[gpui_kit::test]
fn things_added_while_checking_are_not_part_of_that_action(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.add_to_shelf("使用中.docx");
    app.submit(DEST);
    let main = app.main.clone();
    let late = ShelfItem::Local(r"D:\動作測試\會取代的.txt".into());
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| {
            m.shelf_run(ShelfAction::Copy, window, cx);
            // 還在看東西在不在時，別的視窗又放了一個。
            m.shelf_add(vec![late], window, cx);
        });
    });
    app.settle();
    let Request::Copy { items, .. } = last(&app) else {
        panic!("不是複製");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(app.shelf_len(), 2);
}

#[gpui_kit::test]
fn dragging_onto_the_status_bar_fills_the_shelf(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let from = app.at(0, "使用中.docx");
    let size = app.cx.update(|window, _| window.viewport_size());
    let status = point(size.width * 0.6, size.height - px(14.));
    app.hold_drag(from, status, Default::default());
    app.up(status, Default::default());
    assert_eq!(app.shelf_len(), 1);
    assert!(app.requests().is_empty(), "只記位置");
    // 有東西之後拖到那一條上面。
    let from = app.at(0, "不確定.dat");
    let bar = app.bounds_of("shelf").center();
    app.hold_drag(from, bar, Default::default());
    assert_eq!(app.drag_text().as_deref(), Some("把 1 個項目放進暫存籃"));
    app.up(bar, Default::default());
    assert_eq!(app.shelf_len(), 2);
}

#[gpui_kit::test]
fn what_was_moved_away_leaves_the_shelf(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let name = app.names().into_iter().find(|n| n.contains('.')).unwrap();
    app.add_to_shelf(&name);
    app.submit(DEST);
    app.click("shelf-move");
    assert!(matches!(last(&app), Request::Move { .. }));
    assert!(!app.has("shelf"), "做成就拿掉");
}

#[gpui_kit::test]
fn a_move_that_is_cancelled_or_fails_keeps_the_item(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    // 示範資料裡「使用中」開頭的檔案搬不動。
    app.add_to_shelf("使用中.docx");
    app.add_to_shelf("會取代的.txt");
    app.submit(DEST);
    app.click("shelf-move");
    assert!(app.read(|m| m.files.dialog.is_some()), "目的地有同名的要問");
    app.keys("escape");
    assert_eq!(app.shelf_len(), 2);
    app.click("shelf-move");
    app.click("all-keep");
    app.click("dialog-continue");
    let left = app.read(|m| m.shelf.items.clone());
    let locked = ShelfItem::Local(r"D:\動作測試\使用中.docx".into());
    assert_eq!(left, [locked], "搬走的離開，沒搬成的留著");
}

#[gpui_kit::test]
fn a_slow_place_that_has_not_answered_still_goes(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.add_to_shelf("使用中.docx");
    let slow = ShelfItem::Local(r"\\offline\公用\還沒回應.txt".into());
    let main = app.main.clone();
    let added = slow.clone();
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.shelf_add(vec![added], window, cx));
    });
    app.settle();
    assert!(!app.read(|m| m.shelf.missing(&slow)));
    app.submit(DEST);
    app.click("shelf-copy");
    let Request::Copy { items, .. } = last(&app) else {
        panic!("不是複製");
    };
    assert_eq!(items.len(), 2);
}

#[gpui_kit::test]
fn what_one_window_puts_on_the_shelf_is_written_for_the_others(cx: &mut TestAppContext) {
    let config = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("shelf-two-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let mut first = open_with(cx, Some(ACTIONS), Some(config.clone()));
    first.add_to_shelf("使用中.docx");
    first.add_to_shelf("不確定.dat");
    let mut second = open_with(cx, Some(ACTIONS), Some(config));
    assert_eq!(second.shelf_len(), 2);
}
