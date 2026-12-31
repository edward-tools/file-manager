//! 分頁：拖曳改順序、右鍵選單、Ctrl+1～9。

use std::sync::atomic::Ordering::SeqCst;

use fm_core::pane::ViewMode;

use gpui_kit::{MouseButton, MouseMoveEvent, SharedString, point, px};

use super::*;

fn folders(app: &mut App) -> Vec<String> {
    app.read(|m| {
        m.ws.tabs()
            .iter()
            .map(|t| fm_core::path::text_of(&t.pane().location))
            .collect()
    })
}

/// 三個分頁：專案、spec、本機；停在第一個。
fn three(cx: &mut TestAppContext) -> App {
    let mut app = open(cx, PROJECT);
    app.click_item("spec", ClickOptions::new());
    app.keys("ctrl-enter");
    app.keys("ctrl-t");
    app.submit("本機");
    app.keys("ctrl-1");
    app
}

fn spec() -> String {
    format!(r"{PROJECT}\spec")
}

#[gpui_kit::test]
fn ctrl_number_goes_to_that_tab_and_nine_to_the_last(cx: &mut TestAppContext) {
    let mut app = three(cx);
    let active = |app: &mut App| app.read(|m| m.ws.active_index());
    for (keys, expected) in [("ctrl-2", 1), ("ctrl-9", 2), ("ctrl-1", 0), ("ctrl-7", 0)] {
        app.keys(keys);
        assert_eq!(active(&mut app), expected, "{keys}");
    }
}

#[gpui_kit::test]
fn a_tab_is_dragged_to_a_new_place(cx: &mut TestAppContext) {
    let mut app = three(cx);
    let before = folders(&mut app);
    let from = app.bounds_of(("tab", 0usize)).center();
    let to = app.bounds_of(("tab", 2usize));
    let to = point(to.right() - px(20.), to.center().y);
    app.cx.update(|window, cx| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
    });
    app.settle();
    app.cx.update(|window, cx| {
        let moved = MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        };
        window.dispatch_event(moved.to_platform_input(), cx);
    });
    app.settle();
    app.cx.update(|window, cx| {
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
    app.settle();
    let after = folders(&mut app);
    assert_eq!(after, [&before[1..], &before[..1]].concat());
    // 拖的那一個是目前的分頁。
    assert_eq!(app.read(|m| m.ws.active_index()), 2);
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn the_tab_menu_duplicates_and_closes(cx: &mut TestAppContext) {
    let mut app = three(cx);
    let menu_on = |app: &mut App, index: usize| {
        let at = app.bounds_of(("tab", index)).center();
        app.press(at, MouseButton::Right, 1);
    };
    menu_on(&mut app, 1);
    assert_eq!(
        app.menu(),
        [
            "複製分頁",
            "-",
            "關閉分頁",
            "關閉其他分頁",
            "關閉右側的分頁"
        ]
    );
    app.click("複製分頁");
    assert_eq!(
        folders(&mut app),
        [PROJECT.to_owned(), spec(), spec(), "本機".to_owned()]
    );
    assert_eq!(app.read(|m| m.ws.active_index()), 2);
    menu_on(&mut app, 1);
    app.click("關閉右側的分頁");
    assert_eq!(folders(&mut app), [PROJECT.to_owned(), spec()]);
    menu_on(&mut app, 1);
    assert_eq!(
        app.menu(),
        [
            "複製分頁",
            "找回剛關掉的分頁",
            "-",
            "關閉分頁",
            "關閉其他分頁"
        ]
    );
    app.click("關閉其他分頁");
    assert_eq!(folders(&mut app), [spec()]);
    menu_on(&mut app, 0);
    assert_eq!(
        app.menu(),
        ["複製分頁", "找回剛關掉的分頁", "-", "關閉分頁"]
    );
}

#[gpui_kit::test]
fn a_column_fits_its_content_and_hidden_files_have_a_switch(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let width = |app: &mut App| app.read(|m| m.settings.columns.size);
    let before = width(&mut app);
    let at = app.bounds_of(("resize", 3usize)).center();
    app.press(at, MouseButton::Left, 2);
    let fitted = width(&mut app);
    assert!(fitted < before, "{before} -> {fitted}");

    let count = app.names().len();
    app.click("show-hidden");
    assert!(app.names().len() > count);
    app.click("show-hidden");
    assert_eq!(app.names().len(), count);
}

#[gpui_kit::test]
fn a_usb_stick_is_ejected_from_the_sidebar_and_its_tabs_move_away(cx: &mut TestAppContext) {
    let mut app = open_extra(cx, PROJECT, None, |demo, _| {
        demo.usb.store(true, SeqCst);
        demo.usb_busy.store(true, SeqCst);
    });
    let eject = |app: &mut App| {
        let id = usb(app).expect("側欄要有隨身碟");
        let at = app.bounds_of(SharedString::from(id)).center();
        app.press(at, MouseButton::Right, 1);
        app.click("退出");
    };

    let id = usb(&mut app).unwrap();
    app.click(&id);
    // 有程式在用：說明原因，分頁放回原處。
    eject(&mut app);
    assert!(app.notice().contains("正在使用"), "{}", app.notice());
    assert_eq!(app.location(), r"E:\");

    eject(&mut app);
    assert!(app.notice().contains("可以拔掉"), "{}", app.notice());
    assert_eq!(app.location(), fm_core::path::this_pc());
    assert_eq!(usb(&mut app), None);
}

/// 側欄上隨身碟那一項的代號。
fn usb(app: &mut App) -> Option<String> {
    app.read(|m| {
        let at = m.places.iter().position(|p| p.display.contains("隨身碟"));
        at.map(|at| format!("place-{at}"))
    })
}

#[gpui_kit::test]
fn the_list_view_fills_columns_and_the_arrows_walk_them(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\大量資料");
    app.click("view-list");
    let per = app.read(|m| m.panes[&m.active_id()].per_row);
    assert!(per > 5, "{per}");
    let cursor = |app: &mut App| app.read(|m| m.ws.pane().listing.cursor_row());
    app.keys("down");
    assert_eq!(cursor(&mut app), Some(0));
    app.keys("right");
    assert_eq!(cursor(&mut app), Some(per));
    app.keys("down");
    assert_eq!(cursor(&mut app), Some(per + 1));
    app.keys("left");
    assert_eq!(cursor(&mut app), Some(1));
    app.keys("shift-right");
    assert_eq!(app.selected(), per + 1);
    // 走到很遠的地方會捲過去，點得到那一格。
    app.keys("end");
    let last = cursor(&mut app).unwrap();
    assert!(app.has(&format!("item-0-{last}")));
    assert!(!app.has("item-0-0"));
    app.keys("home f2");
    assert!(app.has("rename-box"));
    app.keys("escape");
    assert!(app.read(|m| m.ws.pane().view == ViewMode::List));
}

#[gpui_kit::test]
fn closing_a_tab_in_the_middle_of_renaming_lets_go_of_the_name(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click("new-tab");
    app.pick("main.rs");
    app.keys("f2");
    assert!(app.has("rename-box"));
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.close_tab(1, w, cx));
    app.settle();
    assert!(app.read(|m| m.files.rename.is_none()));
}

#[gpui_kit::test]
fn the_list_view_measures_its_column_only_when_the_names_change(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\大量資料");
    app.click("view-list");
    let measures = |app: &mut App| app.read(|m| m.panes[&m.active_id()].measures);
    let before = measures(&mut app);
    assert!(before > 0);
    app.keys("end home down right ctrl-a");
    app.settle();
    assert_eq!(measures(&mut app), before);
    app.keys("ctrl-f");
    app.type_text("1");
    assert!(measures(&mut app) > before);
}

#[gpui_kit::test]
fn a_closed_tab_comes_back_with_the_keyboard_and_the_tab_menu(cx: &mut TestAppContext) {
    let mut app = three(cx);
    let before = folders(&mut app);
    app.keys("ctrl-2");
    app.keys("ctrl-w");
    assert_eq!(folders(&mut app).len(), 2);
    app.keys("ctrl-shift-t");
    assert_eq!(folders(&mut app), before);
    assert_eq!(app.read(|m| m.ws.active_index()), 1);

    app.keys("ctrl-w");
    let at = app.bounds_of(("tab", 0usize)).center();
    app.press(at, MouseButton::Right, 1);
    app.click("找回剛關掉的分頁");
    assert_eq!(folders(&mut app), before);
}

fn quick_names(app: &mut App) -> Vec<String> {
    let main = app.main.clone();
    app.cx.update(|_, cx| {
        let items = main.read(cx).quick_items(cx);
        items.into_iter().map(|i| i.name).collect()
    })
}

#[gpui_kit::test]
fn ctrl_p_finds_by_a_middle_piece_and_goes_there(cx: &mut TestAppContext) {
    let mut app = three(cx);
    app.keys("ctrl-1");
    app.keys("ctrl-p");
    assert!(app.has("dialog"));
    let all = quick_names(&mut app);
    assert!(all.len() > 2, "{all:?}");
    app.type_text("(c:");
    assert_eq!(quick_names(&mut app), ["系統 (C:)"]);
    app.keys("enter");
    assert!(!app.has("dialog"));
    assert_eq!(app.location(), r"C:\");

    // 打不到東西時按 Enter 什麼都不做；Esc 關掉。
    app.keys("ctrl-p");
    app.type_text("zzzz");
    assert!(app.has("quick-none"));
    app.keys("enter");
    assert!(app.has("dialog"));
    app.keys("escape");
    assert!(!app.has("dialog"));
    assert_eq!(app.location(), r"C:\");
}

#[gpui_kit::test]
fn ctrl_enter_opens_a_new_tab_and_the_arrows_pick(cx: &mut TestAppContext) {
    let mut app = three(cx);
    app.keys("ctrl-1");
    app.keys("ctrl-p");
    app.type_text("(");
    let found = quick_names(&mut app);
    assert!(found.len() >= 2, "{found:?}");
    app.keys("down");
    app.keys("ctrl-enter");
    assert_eq!(folders(&mut app).len(), 4);
    assert_eq!(app.location(), PROJECT);

    // 開著的分頁：Enter 就切過去。
    app.keys("ctrl-p");
    let at = app.bounds_of(("quick-item", 0usize)).center();
    app.press(at, MouseButton::Left, 1);
    assert_eq!(app.read(|m| m.ws.active_index()), 1);
}

#[gpui_kit::test]
fn ctrl_p_calls_network_places_what_the_sidebar_does(cx: &mut TestAppContext) {
    use fm_app::main_view::quick::QuickKind;

    let mut app = open(cx, PROJECT);
    app.keys("ctrl-p");
    let main = app.main.clone();
    let items = app.cx.update(|_, cx| main.read(cx).quick_items(cx));
    let kind = |name: &str| items.iter().find(|i| i.name == name).map(|i| i.kind);
    assert_eq!(kind("home (Z:)"), Some(QuickKind::Network));
    assert_eq!(kind("nas"), Some(QuickKind::Network));
    assert_eq!(kind("系統 (C:)"), Some(QuickKind::Drive));
}
