//! 清單直接打字跳到檔名。

use std::time::Duration;

use super::*;

/// 游標停在哪個名稱上。
pub(super) fn at(app: &mut App) -> String {
    app.read(|m| {
        m.ws.pane()
            .listing
            .cursor_entry()
            .map(|e| e.display.to_string())
            .unwrap_or_default()
    })
}

fn wait(app: &mut App) {
    app.cx
        .background_executor
        .advance_clock(Duration::from_secs(2));
}

#[gpui_kit::test]
fn typing_selects_by_the_start_of_the_name(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("r e a d");
    assert_eq!(at(&mut app), "README.md");
    assert_eq!(app.selected(), 1);
    // 停一下就重新算。
    wait(&mut app);
    app.keys("m a i");
    assert_eq!(at(&mut app), "main.rs");
    // 沒有符合的：停在原地。
    app.keys("z z z");
    assert_eq!(at(&mut app), "main.rs");
}

#[gpui_kit::test]
fn the_same_letter_again_goes_to_the_next_one(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let c: Vec<String> = app
        .names()
        .into_iter()
        .filter(|n| n.to_lowercase().starts_with('c'))
        .collect();
    assert!(c.len() >= 3, "{c:?}");
    for expected in c.iter().chain(c.first()) {
        app.keys("c");
        assert_eq!(&at(&mut app), expected);
    }
}

#[gpui_kit::test]
fn space_is_part_of_the_name_only_while_typing(cx: &mut TestAppContext) {
    let mut app = open(cx, r"C:\Users\demo\Documents");
    app.type_text("預算");
    assert_eq!(at(&mut app), "預算 2027.xlsx");
    app.keys("space 2");
    assert_eq!(at(&mut app), "預算 2027.xlsx");
    assert!(!app.read(|m| m.preview_open));
    // 停下來之後的空白鍵照舊是預覽。
    wait(&mut app);
    app.keys("space");
    assert!(app.read(|m| m.preview_open));
    app.keys("space");
    // 用方向鍵選過別的，也算沒在打字。
    app.keys("r down space");
    assert!(app.read(|m| m.preview_open));
}

#[gpui_kit::test]
fn an_input_method_jumps_only_when_the_word_is_finished(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("down");
    let before = at(&mut app);
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.replace_and_mark_text_in_range(None, "ㄅㄠ", None, w, cx)
    });
    app.settle();
    // 組字中：不跳、空白不開預覽、Enter 不開啟、方向鍵不動。
    app.keys("space enter down backspace");
    assert_eq!(at(&mut app), before);
    assert!(!app.read(|m| m.preview_open));
    assert_eq!(app.location(), PROJECT);
    assert!(app.fake.demo.opened.lock().unwrap().is_empty());
    app.cx
        .update(|window, _| assert!(window.try_find("composing-note").is_some()));
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.replace_text_in_range(None, "報價", w, cx)
    });
    app.settle();
    assert_eq!(at(&mut app), "報價單.csv");
    app.cx
        .update(|window, _| assert!(window.try_find("composing-note").is_none()));
}

#[gpui_kit::test]
fn typing_works_in_every_view_and_not_in_the_filter_box(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\一萬個檔案");
    assert_eq!(app.names().len(), 10_000);
    for (view, typed) in [
        ("view-details", "report_0099"),
        ("view-compact", "invoice_0049"),
        ("view-thumbs", "draft_0089"),
    ] {
        app.click(view);
        wait(&mut app);
        app.type_text(typed);
        assert!(at(&mut app).starts_with(typed), "{view}: {}", at(&mut app));
        // 捲到看得到。
        let (offset, height) = app.scroll_offset();
        assert!(offset > 0. && height > 0., "{view}");
    }
    // 過濾框裡打字是過濾，不是跳。
    app.keys("ctrl-f");
    let before = at(&mut app);
    app.type_text("zzz");
    assert_eq!(app.filter_text(), "zzz");
    assert_ne!(at(&mut app), "zzz", "{before}");
}

fn compose(app: &mut App, text: &str) {
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.replace_and_mark_text_in_range(None, text, None, w, cx)
    });
    app.settle();
}

fn commit(app: &mut App, text: &str) {
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.replace_text_in_range(None, text, w, cx)
    });
    app.settle();
}

/// 組字的提示框沒了，清單的按鍵也不再被吃掉。
fn list_answers_again(app: &mut App) {
    app.cx
        .update(|window, _| assert!(window.try_find("composing-note").is_none()));
    app.keys("home down");
    assert_eq!(app.read(|m| m.ws.pane().listing.cursor_row()), Some(1));
    app.keys("ctrl-c");
    assert!(app.read(|m| m.files.cut.is_none()));
    app.keys("space");
    assert!(app.read(|m| m.preview_open));
    app.keys("space");
    wait(app);
}

#[gpui_kit::test]
fn a_composition_left_behind_does_not_keep_eating_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    // 過濾框。
    compose(&mut app, "ㄅ");
    let filter = app.read(|m| m.filter.clone());
    filter.update_in(&mut app.cx, |input, w, cx| input.focus(w, cx));
    app.settle();
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.focus_pane(w, cx));
    app.settle();
    list_answers_again(&mut app);
    // 網址列。
    compose(&mut app, "ㄅ");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.edit_address(w, cx));
    app.settle();
    app.keys("escape");
    list_answers_again(&mut app);
    // 換到另一欄。
    app.keys("f9");
    compose(&mut app, "ㄅ");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    list_answers_again(&mut app);
    // 換資料夾（工具列、側欄）。
    compose(&mut app, "ㄅ");
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.go(Location::Folder(r"D:\相片".into()), w, cx)
    });
    app.settle();
    list_answers_again(&mut app);
    app.keys("enter");
}

#[gpui_kit::test]
fn a_slow_input_method_keeps_what_was_already_typed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    compose(&mut app, "ㄅ");
    commit(&mut app, "cargo.");
    assert_eq!(at(&mut app), "Cargo.lock");
    // 下一個字拆碼拆了很久。
    compose(&mut app, "ㄆ");
    wait(&mut app);
    compose(&mut app, "ㄆㄇ");
    wait(&mut app);
    commit(&mut app, "t");
    assert_eq!(at(&mut app), "Cargo.toml");
    // 對照：沒在組字時停一下就重新算。
    wait(&mut app);
    app.keys("r");
    assert_eq!(at(&mut app), "README.md");
}

/// 清單由測試一批一批送；`first` 是先到的、`rest` 是後到的。
fn loading(cx: &mut TestAppContext) -> (App, Vec<Entry>, Vec<Entry>) {
    let fake = fake();
    fake.hold.lock().unwrap().insert(PROJECT.into());
    let (rest, first): (Vec<Entry>, Vec<Entry>) = fake
        .entries(PROJECT)
        .into_iter()
        .partition(|e| *e.name == *"README.md");
    let app = open_fake(cx, fake, Some(PROJECT), None);
    (app, first, rest)
}

fn send(app: &mut App, events: Vec<ListEvent>) {
    let sender = app.fake.sender();
    for event in events {
        sender.try_send(event).unwrap();
    }
    app.cx
        .background_executor
        .advance_clock(Duration::from_millis(50));
    app.settle();
}

#[gpui_kit::test]
fn typing_while_the_folder_loads_finds_it_when_it_arrives(cx: &mut TestAppContext) {
    let (mut app, first, rest) = loading(cx);
    send(&mut app, vec![ListEvent::Batch(first)]);
    app.keys("r e a d");
    wait(&mut app);
    send(&mut app, vec![ListEvent::Batch(rest), ListEvent::Done]);
    assert_eq!(at(&mut app), "README.md");
}

#[gpui_kit::test]
fn a_late_find_does_not_override_what_the_user_did_since(cx: &mut TestAppContext) {
    let (mut app, first, rest) = loading(cx);
    send(&mut app, vec![ListEvent::Batch(first)]);
    app.keys("r e a d");
    app.keys("down");
    let chosen = at(&mut app);
    send(&mut app, vec![ListEvent::Batch(rest), ListEvent::Done]);
    assert_eq!(at(&mut app), chosen);
}

#[gpui_kit::test]
fn starting_a_new_composition_drops_the_late_find(cx: &mut TestAppContext) {
    let (mut app, first, rest) = loading(cx);
    send(&mut app, vec![ListEvent::Batch(first)]);
    app.keys("r e a d");
    let before = at(&mut app);
    compose(&mut app, "ㄅ");
    send(&mut app, vec![ListEvent::Batch(rest), ListEvent::Done]);
    assert_eq!(at(&mut app), before);
}

#[gpui_kit::test]
fn a_late_find_is_replaced_by_newer_typing_or_dropped_when_done(cx: &mut TestAppContext) {
    let (mut app, first, rest) = loading(cx);
    send(&mut app, vec![ListEvent::Batch(first)]);
    app.keys("r e a d");
    wait(&mut app);
    app.keys("m a i");
    send(&mut app, vec![ListEvent::Batch(rest)]);
    assert_eq!(at(&mut app), "main.rs");
    send(&mut app, vec![ListEvent::Done]);
    assert_eq!(at(&mut app), "main.rs");
}

#[gpui_kit::test]
fn escape_or_a_click_on_blank_space_ends_the_typing(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("r escape space");
    assert!(app.read(|m| m.preview_open));
    app.keys("escape");
    app.keys("r");
    app.cx.update(|window, cx| {
        let bounds = window.find(("pane", 0usize)).bounds();
        let at = bounds.bottom_left() + gpui_kit::point(gpui_kit::px(60.), gpui_kit::px(-6.));
        window.drag(at, at, cx);
    });
    app.settle();
    assert!(
        !app.main
            .read_with(&app.cx, |m, _| m.ws.pane().listing.selected_count() > 0)
    );
    // 空白處之後打的字重新算：`m` 找 main.rs，不是接成 `rm`。
    app.keys("m");
    assert!(
        at(&mut app).to_lowercase().starts_with('m'),
        "{}",
        at(&mut app)
    );
}
