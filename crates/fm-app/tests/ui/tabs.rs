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
    assert_eq!(app.menu(), ["複製分頁", "-", "關閉分頁", "關閉其他分頁"]);
    app.click("關閉其他分頁");
    assert_eq!(folders(&mut app), [spec()]);
    menu_on(&mut app, 0);
    assert_eq!(app.menu(), ["複製分頁", "-", "關閉分頁"]);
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
