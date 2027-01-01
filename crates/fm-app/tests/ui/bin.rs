//! 資源回收筒。示範資料一開始有三個項目。

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use fm_app::demo::DemoRemote;
use fm_app::main_view::Dialog;
use fm_core::ops::Request;
use gpui_kit::Modifiers;

const BIN: &str = "資源回收筒";
const DECK: &str = "舊版簡報.pptx";

fn open_bin(cx: &mut TestAppContext) -> App {
    let mut app = open(cx, PROJECT);
    app.click("recycle-bin");
    assert_eq!(app.location(), BIN);
    app
}

impl App {
    fn asking(&mut self) -> Option<(usize, bool)> {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Purge(ask)) => Some((ask.items.len(), ask.all)),
            _ => None,
        })
    }

    /// 清單上方那一列的按鈕。
    fn bar(&mut self, name: &'static str) {
        self.cx
            .update(|window, cx| window.click((name, 0usize), cx));
        self.settle();
    }

    fn bar_has(&mut self, name: &'static str) -> bool {
        self.cx
            .update(|window, _| window.try_find((name, 0usize)).is_some())
    }

    fn pick_binned(&mut self, name: &str) {
        self.click_item(name, ClickOptions::new());
    }
}

#[gpui_kit::test]
fn the_sidebar_item_lists_what_was_deleted(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    assert_eq!(app.names().len(), 3);
    let place = app.read(|m| {
        let listing = &m.ws.pane().listing;
        let row = (0..listing.len())
            .find(|&r| listing.entry(r).unwrap().display.as_ref() == DECK)
            .unwrap();
        listing.entry(row).unwrap().type_name.to_string()
    });
    assert_eq!(place, r"D:\工作");
    assert!(app.bar_has("bin-restore") && app.bar_has("bin-purge") && app.bar_has("bin-empty"));
    app.keys("ctrl-a");
    assert_eq!(app.selected(), 3, "可以多選");
}

#[gpui_kit::test]
fn restoring_puts_it_back_and_says_where(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    app.pick_binned(DECK);
    app.bar("bin-restore");
    assert_eq!(app.names().len(), 2);
    assert_eq!(app.toast(), r"已還原 1 個到 D:\工作");
    app.keys("ctrl-z");
    assert_eq!(app.names().len(), 3, "復原＝再丟回去");
}

#[gpui_kit::test]
fn delete_asks_first_and_enter_means_cancel(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    app.pick_binned(DECK);
    for key in ["delete", "shift-delete"] {
        app.keys(key);
        assert_eq!(app.asking(), Some((1, false)), "{key}");
        app.keys("escape");
        assert_eq!(app.asking(), None);
        assert_eq!(app.names().len(), 3, "Enter 是取消");
    }
    app.keys("delete escape");
    assert_eq!(app.names().len(), 3);
    app.keys("delete");
    app.click("purge-ok");
    assert_eq!(app.names().len(), 2);
    assert_eq!(app.toast(), "已永久刪除 1 個");
}

#[gpui_kit::test]
fn emptying_takes_everything_even_what_the_filter_hides(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    app.keys("ctrl-f");
    app.type_text("簡報");
    assert_eq!(app.names().len(), 1);
    app.bar("bin-empty");
    assert_eq!(app.asking(), Some((3, true)));
    app.click("dialog-cancel");
    app.bar("bin-empty");
    app.click("purge-ok");
    app.keys("escape");
    assert!(app.names().is_empty());
    app.bar("bin-empty");
    assert_eq!(app.asking(), None, "空的不跳確認");
    assert!(
        app.notice().contains("資源回收筒是空的"),
        "{}",
        app.notice()
    );
}

#[gpui_kit::test]
fn a_bin_shown_empty_can_still_be_emptied_of_what_arrived_since(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    let mut entry = app.read(|m| m.ws.pane().listing.all_entries()[0].clone());
    app.bar("bin-empty");
    app.click("purge-ok");
    assert!(app.names().is_empty());
    entry.name = "別人丟的.txt".into();
    entry.display = "別人丟的.txt".into();
    entry.location = PathBuf::from(r"D:\別人的回收筒\$R9");
    app.fake.bin_more.lock().unwrap().push(entry);
    app.bar("bin-empty");
    assert_eq!(app.asking(), Some((1, true)));
}

#[gpui_kit::test]
fn nothing_can_be_opened_renamed_copied_or_pasted_there(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    app.pick_binned(DECK);
    app.keys("enter");
    assert_eq!(app.location(), BIN);
    assert!(app.notice().contains("還原"), "{}", app.notice());
    app.keys("f2");
    assert!(app.read(|m| m.files.rename.is_none()));
    for key in ["ctrl-c", "ctrl-x", "ctrl-v", "ctrl-shift-n", "ctrl-shift-c"] {
        app.keys(key);
        assert_eq!(app.names().len(), 3, "{key}");
        assert_eq!(app.asking(), None);
    }
    assert!(app.cx.read_from_clipboard().is_none(), "沒有寫進剪貼簿");

    app.keys("space");
    assert!(app.read(|m| m.preview.is_none()), "不打開來預覽");
    app.keys("space");
    app.keys("alt-enter");
    assert!(app.notice().contains("還原"), "沒有「內容」");

    let at = app.center(DECK);
    app.press(at, MouseButton::Right, 1);
    let usable = app.read(|m| {
        let menu = m.files.menu.as_ref().expect("沒有選單");
        m.menu_groups(menu)
            .into_iter()
            .flatten()
            .filter(|row| row.actionable())
            .map(|row| row.label.to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(usable, ["還原", "永久刪除", "清空資源回收筒", "選取"]);
    let all = app.menu();
    for greyed in ["開啟", "剪下", "複製", "改名"] {
        assert!(all.iter().any(|label| label == greyed), "{greyed} 要列出來");
    }
}

#[gpui_kit::test]
fn restoring_onto_a_taken_name_asks(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    // 新增、丟掉、再新增一個同名的：原位置就被占了。
    app.keys("alt-left ctrl-shift-n");
    app.keys("escape");
    app.keys("delete");
    assert!(!app.names().iter().any(|n| n == "新增資料夾"), "先丟掉");
    app.keys("ctrl-shift-n");
    app.keys("escape");
    app.click("recycle-bin");
    app.pick_binned("新增資料夾");
    app.bar("bin-restore");
    assert!(
        app.read(|m| matches!(m.files.dialog, Some(Dialog::Conflicts { .. }))),
        "同名要問"
    );
    app.keys("escape");
    assert_eq!(app.names().len(), 4, "取消就什麼都不動");
}

#[gpui_kit::test]
fn the_tab_is_remembered_and_the_keyboard_reaches_the_buttons(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    let saved = app.read(|m| fm_core::settings::SavedLocation::from(&m.ws.pane().location));
    assert_eq!(
        fm_core::api::Location::from(&saved),
        fm_core::api::Location::RecycleBin
    );
    app.keys("alt-left");
    assert_eq!(app.location(), PROJECT);
    app.keys("alt-right");
    assert_eq!(app.location(), BIN);
}

#[gpui_kit::test]
fn ai_tools_see_nothing_of_the_bin(cx: &mut TestAppContext) {
    let remote = Arc::new(DemoRemote::new(true));
    let backend = remote.clone();
    let mut app = open_extra(cx, PROJECT, None, move |_, options| {
        options.remote = Some(backend);
    });
    app.click("recycle-bin");
    app.keys("ctrl-a");
    assert_eq!(app.selected(), 3);
    let state = remote.ask_state();
    app.settle();
    let state = state.try_recv().unwrap();
    let pane = &state.tabs[0].panes[0];
    assert_eq!(pane.folder, None);
    assert!(pane.selected.is_empty());
}

#[gpui_kit::test]
fn dragging_files_onto_the_sidebar_item_deletes_them(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\動作測試");
    // 示範資料裡有些檔案故意丟不掉，挑一個一般的。
    let name = "會取代的.txt".to_owned();
    let from = app.center(&name);
    let to = app.bounds_of("recycle-bin").center();
    app.hold_drag(from, to, Modifiers::default());
    assert_eq!(
        app.drag_text().as_deref(),
        Some("把 1 個項目丟進資源回收筒")
    );
    app.up(to, Modifiers::default());
    assert!(matches!(
        app.requests().pop(),
        Some(Request::Recycle { items }) if items.len() == 1
    ));
    assert!(!app.names().contains(&name));
    app.keys("ctrl-z");
    assert!(app.names().contains(&name), "可以復原");
}

#[gpui_kit::test]
fn the_sidebar_menu_empties_the_bin_without_opening_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.right_click_on("recycle-bin");
    assert_eq!(app.menu(), ["開啟", "在新分頁開啟", "-", "清空資源回收筒"]);
    app.click("清空資源回收筒");
    assert_eq!(app.asking(), Some((3, true)));
    assert_eq!(app.location(), PROJECT);
    app.keys("escape");
    app.right_click_on("recycle-bin");
    app.click("清空資源回收筒");
    app.click("purge-ok");
    assert_eq!(app.toast(), "已永久刪除 3 個");
    app.right_click_on("recycle-bin");
    app.click("清空資源回收筒");
    assert_eq!(app.asking(), None);
    assert_eq!(app.notice(), "資源回收筒是空的。");
}

#[gpui_kit::test]
fn an_open_bin_follows_what_fm_deletes_and_restores(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\動作測試");
    app.keys("f9");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.click("recycle-bin");
    let count = |app: &mut App, pane: usize| app.read(|m| m.ws.tab().panes[pane].listing.len());
    assert_eq!(count(&mut app, 1), 3);
    app.cx
        .update(|window, cx| window.click(("pane", 0usize), cx));
    app.settle();
    let left = count(&mut app, 0);
    let name = "會取代的.txt".to_owned();
    app.click_item(&name, ClickOptions::new());
    app.keys("delete");
    assert_eq!(count(&mut app, 1), 4, "刪掉的馬上出現");
    app.keys("ctrl-z");
    assert_eq!(count(&mut app, 1), 3, "復原之後少掉");
    assert_eq!(count(&mut app, 0), left);
}

/// 清單讀進來之後別的程式又丟了一個。
fn dropped_in_by_someone_else(app: &mut App) {
    let mut entry = app.read(|m| m.ws.pane().listing.all_entries()[0].clone());
    entry.name = "別人丟的.txt".into();
    entry.display = "別人丟的.txt".into();
    entry.location = PathBuf::from(r"D:\別人的回收筒\$R9");
    app.fake.bin_more.lock().unwrap().push(entry);
}

#[gpui_kit::test]
fn emptying_reads_the_bin_again_before_asking(cx: &mut TestAppContext) {
    let mut app = open_bin(cx);
    dropped_in_by_someone_else(&mut app);
    assert_eq!(app.names().len(), 3, "分頁上還是舊清單");
    app.bar("bin-empty");
    assert_eq!(app.asking(), Some((4, true)));
    assert_eq!(app.names().len(), 4, "清單一起換新");
}

#[gpui_kit::test]
fn a_bin_that_cannot_be_read_is_said_not_taken_for_empty(cx: &mut TestAppContext) {
    let message = "讀不到 E: 的資源回收筒（存取被拒）。";
    let mut app = open(cx, PROJECT);
    *app.fake.bin_trouble.lock().unwrap() = Some(message.into());
    app.click("recycle-bin");
    assert_eq!(app.names().len(), 3, "讀得到的照列");
    assert!(app.read(|m| m.ws.pane().is_partial()));
    app.bar("bin-empty");
    assert_eq!(app.asking(), Some((3, true)));
    let missing = app.read(|m| match &m.files.dialog {
        Some(Dialog::Purge(ask)) => ask.missing.clone(),
        _ => None,
    });
    assert_eq!(missing.as_deref(), Some(message));
    app.keys("escape");
    // 側欄的清空也一樣寫明。
    app.right_click_on("recycle-bin");
    app.click("清空資源回收筒");
    assert!(
        app.cx
            .update(|window, _| window.try_find("purge-missing").is_some())
    );
    app.keys("escape");
    *app.fake.bin_trouble.lock().unwrap() = None;
    app.cx
        .update(|window, cx| window.click(("retry-banner", 0usize), cx));
    app.settle();
    assert!(!app.read(|m| m.ws.pane().is_partial()), "重試之後就好了");
}

impl App {
    fn right_click_on(&mut self, id: &'static str) {
        let at = self.bounds_of(id).center();
        self.press(at, MouseButton::Right, 1);
    }
}
