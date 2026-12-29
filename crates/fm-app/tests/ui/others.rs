//! 「顯示其他選項」：滑到才問、讀取中、逾時可重試、子選單、執行、不出現的地方。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DemoShell, DemoShellMenu, MenuCall, demo_entries};
use fm_app::main_view::SubMenu;
use fm_core::shell_menu::{MenuFailure, ShellEntries};
use gpui_kit::MouseButton;

use super::*;

const OPENER: &str = "sub-顯示其他選項";

fn open_others(cx: &mut TestAppContext, start: &str) -> (App, Arc<DemoShellMenu>) {
    let others = Arc::new(DemoShellMenu::default());
    let given = others.clone();
    let fake = fake();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    let app = open_tuned(cx, fake, ops, true, Some(start), None, move |_, options| {
        options.shell = Some(Arc::new(DemoShell::default()));
        options.shell_menu = Some(given);
    });
    (app, others)
}

fn queries(others: &DemoShellMenu) -> Vec<fm_core::shell_menu::MenuQuery> {
    others
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            MenuCall::Query(q) => Some(q),
            _ => None,
        })
        .collect()
}

fn invokes(others: &DemoShellMenu) -> Vec<(u64, u32)> {
    others
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            MenuCall::Invoke(token, id) => Some((token, id)),
            _ => None,
        })
        .collect()
}

impl App {
    fn others_list(&mut self) -> Vec<String> {
        self.submenu(SubMenu::Others)
    }

    /// 鍵盤走到「顯示其他選項」並打開。
    fn enter_others(&mut self) {
        for _ in 0..30 {
            if self.cursor().0.as_deref() == Some(OPENER) {
                break;
            }
            self.keys("down");
        }
        self.keys("right");
    }
}

#[gpui_kit::test]
fn nothing_is_asked_until_the_submenu_opens(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.right_click_item("main.rs");
    assert!(app.menu().contains(&"顯示其他選項 >".to_owned()));
    assert!(queries(&others).is_empty());
    app.hover_on(OPENER);
    app.advance(400);
    let asked = queries(&others);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].items, [Path::new(PROJECT).join("main.rs")]);
    assert_eq!(asked[0].folder.as_deref(), Some(Path::new(PROJECT)));
    assert!(!asked[0].extended);
    assert_eq!(
        app.others_list(),
        [
            "用示範編輯器開啟",
            "示範壓縮工具 >",
            "-",
            "一律保留在此裝置上",
            "只在線上時可用",
            "還原舊版(V)",
            "-",
            "掃描這個檔案",
        ]
    );
    // 收起再打開不會重問。
    app.keys("escape");
    app.hover_on(OPENER);
    app.advance(400);
    assert_eq!(queries(&others).len(), 1);
}

#[gpui_kit::test]
fn a_slow_answer_shows_loading_and_the_menu_still_works(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    others.hold.store(true, SeqCst);
    app.right_click_item("main.rs");
    app.enter_others();
    assert_eq!(app.others_list(), ["讀取中…"]);
    // 主選單照常移動、其他子選單照常打開。
    app.keys("left down");
    assert_eq!(app.cursor().0.as_deref(), Some("sub-複製路徑"));
    app.keys("up right");
    let sender = others.waiting.lock().unwrap()[0].clone();
    sender
        .try_send(Ok(ShellEntries {
            token: 9,
            items: demo_entries(),
            unreadable: 0,
        }))
        .unwrap();
    app.settle();
    // 用鍵盤打開的：清單到了反白停在第一項。
    assert_eq!(app.cursor().1.as_deref(), Some("other-0"));
    app.keys("enter");
    assert_eq!(invokes(&others), [(9, 1)]);
    assert!(app.read(|m| m.files.menu.is_none()));
}

#[gpui_kit::test]
fn a_timeout_or_crash_says_so_and_can_be_retried(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    for (failure, said) in [
        (MenuFailure::Timeout, "其他程式沒有回應"),
        (MenuFailure::Crashed, "某個程式的右鍵外掛當掉了"),
    ] {
        *others.fail.lock().unwrap() = Some(failure);
        app.right_click_item("main.rs");
        app.enter_others();
        assert_eq!(app.others_list(), [said, "重試"]);
        app.click("others-retry");
        assert!(app.others_list().contains(&"掃描這個檔案".to_owned()));
        app.keys("escape escape");
        assert!(app.read(|m| m.files.menu.is_none()));
    }
    assert_eq!(queries(&others).len(), 4);
}

#[gpui_kit::test]
fn nested_submenus_work_with_the_keyboard(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.right_click_item("main.rs");
    app.enter_others();
    app.keys("down");
    assert_eq!(app.cursor().1.as_deref(), Some("other-7"));
    app.keys("right");
    assert_eq!(
        app.read(|m| m.files.menu.as_ref().unwrap().nav.deeper.len()),
        1
    );
    assert!(app.bounds_of("context-submenu").size.width > gpui_kit::px(0.));
    // 第三層的「壓縮並寄出」再開第四層。
    app.keys("down down right down enter");
    assert_eq!(invokes(&others), [(7, 22)]);

    app.right_click_item("main.rs");
    app.enter_others();
    app.keys("down right left");
    assert_eq!(
        app.read(|m| m.files.menu.as_ref().unwrap().nav.deeper.len()),
        0
    );
    assert_eq!(app.cursor().1.as_deref(), Some("other-7"));
    app.keys("enter escape");
    assert_eq!(app.cursor().1.as_deref(), Some("other-7"));
    // 停用的項目跳過；上下移到別列會收掉更深的子選單。
    app.keys("down down down");
    assert_eq!(app.cursor().1.as_deref(), Some("other-13"));
    app.keys("escape escape");
    assert!(app.read(|m| m.files.menu.is_none()));
}

#[gpui_kit::test]
fn nested_submenus_work_with_the_mouse(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.right_click_item("main.rs");
    app.hover_on(OPENER);
    app.advance(400);
    app.hover_on("other-7");
    app.advance(400);
    app.hover_on("other-6");
    app.advance(400);
    assert_eq!(
        app.read(|m| m.files.menu.as_ref().unwrap().nav.deeper.len()),
        2
    );
    app.hover_on("other-4");
    app.click("other-4");
    assert_eq!(invokes(&others), [(7, 21)]);

    // 停用的按了沒事。
    app.right_click_item("main.rs");
    app.hover_on(OPENER);
    app.advance(400);
    app.hover_on("other-11");
    app.click("other-11");
    assert!(invokes(&others).len() == 1 && app.has("context-menu"));
}

#[gpui_kit::test]
fn several_items_blank_space_and_shift(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.pick("main.rs");
    app.click_item("Cargo.toml", ctrl());
    let at = app.center("Cargo.toml");
    app.press(at, MouseButton::Right, 1);
    app.enter_others();
    assert_eq!(queries(&others)[0].items.len(), 2);
    app.keys("escape escape");

    let view = app.cx.update(|window, _| window.viewport_size());
    let blank = gpui_kit::point(view.width / 2., view.height - gpui_kit::px(80.));
    app.press(blank, MouseButton::Right, 1);
    app.enter_others();
    let asked = queries(&others);
    assert!(asked[1].items.is_empty());
    assert_eq!(asked[1].folder.as_deref(), Some(Path::new(PROJECT)));
    app.keys("escape escape");

    let at = app.center("main.rs");
    app.cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::shift());
    app.cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::shift());
    app.settle();
    app.enter_others();
    assert!(queries(&others)[2].extended);
}

#[gpui_kit::test]
fn a_failed_command_is_reported_and_other_items_release(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.right_click_item("main.rs");
    app.enter_others();
    *others.fail.lock().unwrap() = Some(MenuFailure::Changed);
    app.keys("enter");
    let said = app.read(|m| m.notice.as_ref().map(ToString::to_string));
    assert!(said.unwrap_or_default().contains("檔案已經變了"));
    // 改用我們自己的項目：工作行程可以把那份選單丟掉。
    app.right_click_item("main.rs");
    app.click("剪下");
    assert_eq!(others.calls().last(), Some(&MenuCall::Release));
}

#[gpui_kit::test]
fn the_first_level_stays_within_fourteen_rows(cx: &mut TestAppContext) {
    let (mut app, _) = open_others(cx, PROJECT);
    app.pick("main.rs");
    app.keys("ctrl-c f9");
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.tab_mut().active = 0;
        cx.notify();
    });
    app.settle();
    app.right_click_item("Cargo.toml");
    let menu = app.menu();
    assert!(menu.iter().filter(|l| *l != "-").count() <= 14, "{menu:?}");
    assert!(menu.contains(&"顯示其他選項 >".to_owned()), "{menu:?}");
}

#[gpui_kit::test]
fn a_narrow_window_keeps_every_level_inside(cx: &mut TestAppContext) {
    let (mut app, _) = open_others(cx, PROJECT);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(620.), gpui_kit::px(300.)));
    app.settle();
    let view = app.cx.update(|window, _| window.viewport_size());
    let row = app.bounds_of("item-0-0");
    let at = gpui_kit::point(view.width - gpui_kit::px(40.), row.center().y);
    app.press(at, MouseButton::Right, 1);
    app.enter_others();
    app.keys("down right down down right");
    for id in ["context-menu", "context-submenu"] {
        let area = app.bounds_of(id);
        assert!(
            area.left() >= gpui_kit::px(0.) && area.right() <= view.width,
            "{area:?}"
        );
        assert!(
            area.top() >= gpui_kit::px(0.) && area.bottom() <= view.height,
            "{area:?}"
        );
    }
    for level in 0..2usize {
        let id = gpui_kit::ElementId::from(("context-nested", level));
        let area = app.bounds_of(id);
        assert!(
            area.left() >= gpui_kit::px(0.) && area.right() <= view.width,
            "{area:?}"
        );
        assert!(
            area.top() >= gpui_kit::px(0.) && area.bottom() <= view.height,
            "{area:?}"
        );
    }
}

#[gpui_kit::test]
fn search_results_and_this_pc_blank_have_no_entry(cx: &mut TestAppContext) {
    let (mut app, _) = open_others(cx, PROJECT);
    app.submit("本機");
    let view = app.cx.update(|window, _| window.viewport_size());
    let blank = gpui_kit::point(view.width / 2., view.height - gpui_kit::px(60.));
    app.press(blank, MouseButton::Right, 1);
    if app.has("context-menu") {
        assert!(!app.has(OPENER));
    }
}

/// 關掉選單或跳出對話框就放掉外掛（它可能還開著檔案）；按下它的項目不可以先放掉。
#[gpui_kit::test]
fn closing_the_menu_releases_the_others(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    let last = |others: &DemoShellMenu| others.calls().last().cloned();

    app.right_click_item("main.rs");
    app.enter_others();
    app.keys("escape escape");
    assert_eq!(last(&others), Some(MenuCall::Release));

    // 還在讀取中就關掉。
    others.hold.store(true, SeqCst);
    app.right_click_item("main.rs");
    app.enter_others();
    assert_eq!(app.others_list(), ["讀取中…"]);
    app.keys("escape escape");
    assert_eq!(last(&others), Some(MenuCall::Release));
    others.hold.store(false, SeqCst);

    // 選單開著時跳出對話框。
    app.pick("main.rs");
    app.click_item("Cargo.toml", ctrl());
    let at = app.center("Cargo.toml");
    app.press(at, MouseButton::Right, 1);
    app.enter_others();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.rename_selection(window, cx)));
    app.settle();
    assert!(app.read(|m| m.files.menu.is_none() && m.files.dialog.is_some()));
    assert_eq!(last(&others), Some(MenuCall::Release));
}

#[gpui_kit::test]
fn running_an_item_does_not_release_it_first(cx: &mut TestAppContext) {
    let (mut app, others) = open_others(cx, PROJECT);
    app.right_click_item("main.rs");
    app.hover_on(OPENER);
    app.advance(400);
    app.click("other-0");
    assert!(matches!(
        others.calls().as_slice(),
        [MenuCall::Query(_), MenuCall::Invoke(7, 1)]
    ));
}
