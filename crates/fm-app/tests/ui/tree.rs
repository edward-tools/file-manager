//! 側欄的資料夾樹。示範資料裡 `D:\` 是常用位置的第 6 個（`place-5`）。

use std::time::Instant;

use fm_core::ops::Request;

use gpui_kit::{Modifiers, MouseButton};

use super::*;

const D: &str = "arrow-place-5";

impl App {
    fn there(&mut self, id: &str) -> bool {
        let id = id.to_owned();
        self.cx.update(|window, _| window.try_find(id).is_some())
    }

    /// 「重試」按鈕的序號跟畫在第幾個有關。
    fn retry(&mut self) -> Option<usize> {
        (0..200usize).find(|&n| {
            self.cx
                .update(|window, _| window.try_find(("tree-retry", n)).is_some())
        })
    }

    fn sidebar_has_focus(&mut self) -> bool {
        self.cx
            .update(|window, cx| self.main.read(cx).sidebar_focused(window))
    }

    fn watching(&self, folder: &str) -> usize {
        self.fake.demo.watching(Path::new(folder))
    }
}

#[gpui_kit::test]
fn a_drive_opens_one_level_and_closing_stops_watching(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(!app.there(r"node-D:\>D:\相片"), "沒按就不讀");
    app.click(D);
    assert!(app.there(r"node-D:\>D:\相片") && app.there(r"node-D:\>D:\專案"));
    assert!(!app.there(r"node-D:\>D:\pagefile-demo.sys"), "只列資料夾");
    assert!(
        !app.there(r"node-D:\>D:\System Volume Information"),
        "隱藏的照設定"
    );
    assert_eq!(app.location(), PROJECT, "按箭頭不換位置");
    assert_eq!(app.watching(r"D:\"), 1);
    app.keys("ctrl-h");
    assert!(app.there(r"node-D:\>D:\System Volume Information"));
    app.click(D);
    assert!(!app.there(r"node-D:\>D:\相片"));
    assert_eq!(app.watching(r"D:\"), 0, "收起來就不再監看");
}

#[gpui_kit::test]
fn a_folder_without_subfolders_loses_its_arrow(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    let arrow = r"arrow-node-D:\>D:\空資料夾";
    assert!(app.there(arrow), "還沒讀過的先給箭頭");
    app.click(arrow);
    assert!(!app.there(arrow));
    assert_eq!(app.watching(r"D:\空資料夾"), 0);
}

#[gpui_kit::test]
fn refreshing_gives_an_empty_folder_its_arrow_back(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    let arrow = r"arrow-node-D:\>D:\空資料夾";
    app.click(arrow);
    assert!(!app.there(arrow));
    app.keys("f5");
    assert!(app.there(arrow), "裡面可能新增了子資料夾");
}

#[gpui_kit::test]
fn a_folder_that_can_no_longer_be_watched_does_not_keep_old_rows(cx: &mut TestAppContext) {
    let folder = PathBuf::from(r"D:\專案");
    let mut app = open(cx, r"D:\相片");
    app.click(D);
    app.fake.hold.lock().unwrap().insert(folder.clone());
    app.fake.lose_watch.lock().unwrap().insert(folder.clone());
    app.click(r"arrow-node-D:\>D:\專案");
    // 第一次讀到一個子資料夾；接著監看中斷，再讀一次讀不到。
    let mut child = app.read(|m| m.ws.pane().listing.all_entries()[0].clone());
    child.kind = fm_core::api::EntryKind::Folder;
    child.location = folder.join("子");
    let first = app.fake.sender();
    first.try_send(ListEvent::Batch(vec![child])).unwrap();
    first.try_send(ListEvent::Done).unwrap();
    app.settle();
    let again = app.fake.sender();
    again
        .try_send(ListEvent::Failed(FmError {
            kind: ErrorKind::Unreachable,
            message: "裝置不見了".into(),
            code: None,
        }))
        .unwrap();
    app.settle();
    assert!(!app.there(r"node-D:\>D:\專案\子"), "不停在舊內容");
    assert!(app.retry().is_some(), "要有重試");
}

#[gpui_kit::test]
fn a_folder_that_cannot_be_read_says_why_and_retries(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    app.fake.fail_once.lock().unwrap().insert(r"D:\專案".into());
    app.click(r"arrow-node-D:\>D:\專案");
    let retry = app.retry().expect("要有重試");
    app.cx
        .update(|window, cx| window.click(("tree-retry", retry), cx));
    app.settle();
    assert!(app.retry().is_none());
    assert!(app.watching(r"D:\專案") >= 1);
}

#[gpui_kit::test]
fn a_tree_folder_opens_like_the_other_side_items(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    app.click(r"node-D:\>D:\相片");
    assert_eq!(app.location(), r"D:\相片");
    let listed = app
        .cx
        .update(|window, cx| app.main.read(cx).list_focused(window));
    assert!(listed, "按一下焦點還在清單");
    app.right_click_part(r"node-D:\>D:\專案");
    assert_eq!(
        app.menu(),
        ["開啟", "在新分頁開啟", "-", "展開到目前資料夾"]
    );
    app.click("在新分頁開啟");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 2);
    assert_eq!(app.location(), r"D:\相片");
}

#[gpui_kit::test]
fn the_keyboard_walks_the_tree(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\");
    app.keys("shift-tab");
    assert!(app.sidebar_has_focus());
    // 停在目前位置（D 槽），→ 展開、再 → 進第一個子資料夾。
    app.keys("right");
    assert!(app.there(r"node-D:\>D:\相片"));
    app.keys("right enter");
    let first = app.location();
    assert!(first.starts_with(r"D:\") && first.len() > 3, "{first}");
    assert!(app.sidebar_has_focus(), "Enter 開啟後還在側欄");
    app.keys("down enter");
    assert_ne!(app.location(), first);
    // ← 回上一層的那一列，再 ← 收起來。
    app.keys("left left");
    assert!(!app.there(r"node-D:\>D:\相片"));
    app.keys("tab");
    assert!(!app.sidebar_has_focus());
    app.keys("f6");
    assert!(app.sidebar_has_focus());
    app.keys("escape");
    assert!(!app.sidebar_has_focus());
}

#[gpui_kit::test]
fn the_tree_expands_to_the_current_folder_only_when_asked(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(!app.there(r"node-D:\>D:\專案"), "換資料夾不會自己展開");
    app.main
        .update(&mut app.cx, |m, cx| m.expand_to_current(None, cx));
    app.settle();
    app.settle();
    assert!(app.there(&format!(r"node-D:\>{PROJECT}")));
}

#[gpui_kit::test]
fn a_new_folder_shows_up_in_the_open_branch(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\");
    app.click(D);
    // 按過箭頭焦點在側欄，Esc 回清單。
    app.keys("escape ctrl-shift-n");
    app.keys("enter");
    app.fake.demo.touch(Path::new(r"D:\"));
    app.advance(2_000);
    assert!(app.there(r"node-D:\>D:\新增資料夾"));
}

#[gpui_kit::test]
fn renaming_an_expanded_folder_lets_go_of_it_first(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\");
    app.click(D);
    app.click(r"arrow-node-D:\>D:\相片");
    app.pick("相片");
    app.keys("f2");
    app.type_text("舊相片");
    app.keys("enter");
    app.advance(2_000);
    assert_eq!(app.watching(r"D:\相片"), 0);
    assert!(app.there(r"node-D:\>D:\舊相片") && !app.there(r"node-D:\>D:\相片"));
}

#[gpui_kit::test]
fn five_thousand_folders_only_draw_what_is_near(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    let template = app
        .fake
        .entries(r"D:\")
        .into_iter()
        .find(|e| &*e.display == "相片")
        .unwrap();
    let parent = Path::new(r"D:\大量資料");
    app.fake.hold.lock().unwrap().insert(parent.into());
    app.click(r"arrow-node-D:\>D:\大量資料");
    let entries: Vec<Entry> = (0..5000)
        .map(|n| {
            let name = format!("資料夾{n:04}");
            let mut entry = template.clone();
            entry.name = name.clone().into();
            entry.display = name.clone().into();
            entry.sort_key = name.as_bytes().into();
            entry.location = parent.join(&name);
            entry
        })
        .collect();
    let sender = app.fake.sender();
    sender.try_send(ListEvent::Batch(entries)).unwrap();
    let began = Instant::now();
    sender.try_send(ListEvent::Done).unwrap();
    app.settle();
    println!("展開 5000 個：{:?}", began.elapsed());
    let node = |n: usize| format!(r"node-D:\>D:\大量資料\資料夾{n:04}");
    assert!(app.there(&node(0)));
    assert!(!app.there(&node(4999)), "遠的不畫");
    // 讓側欄的游標停在一列之後會消失的（隱藏資料夾），F6 才會重找；
    // 目前位置不在樹上，所以每一列都要看過。
    app.keys("ctrl-h");
    app.click(r"arrow-node-D:\>D:\System Volume Information");
    app.keys("ctrl-h escape");
    let began = Instant::now();
    app.keys("shift-tab");
    let found = began.elapsed();
    println!("找目前位置：{found:?}");
    assert!(found < std::time::Duration::from_millis(500), "{found:?}");
    let began = Instant::now();
    app.keys("end");
    app.settle();
    println!("跳到最後一列：{:?}", began.elapsed());
    // 最後一列是「新增連線」上面的那一台或磁碟；往回走到最後一個資料夾。
    for _ in 0..12 {
        app.keys("up");
    }
    let began = Instant::now();
    app.cx.update(|window, cx| window.render_frame(cx));
    println!("重畫一次：{:?}", began.elapsed());
}

impl App {
    fn right_click_part(&mut self, id: &str) {
        let id = id.to_owned();
        let at = self
            .cx
            .update(|window, _| window.find(id).bounds().center());
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.settle();
    }
}

#[gpui_kit::test]
fn files_can_be_dropped_on_a_tree_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\");
    app.click(D);
    let from = app.center("pagefile-demo.sys");
    let to = app
        .cx
        .update(|window, _| window.find(r"node-D:\>D:\相片").bounds().center());
    app.hold_drag(from, to, Modifiers::default());
    app.up(to, Modifiers::default());
    let prepared = app.ops.prepared();
    assert!(
        matches!(prepared.first(), Some(Request::Move { into, .. }) if into == Path::new(r"D:\相片")),
        "{prepared:?}"
    );
}

#[gpui_kit::test]
fn disconnecting_a_drive_lets_go_of_its_branches(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let place = app.read(|m| m.places.iter().position(|p| &*p.display == "home (Z:)"));
    app.click(&format!("arrow-place-{}", place.unwrap()));
    assert_eq!(app.watching(r"Z:\"), 1);
    app.side_place("home (Z:)");
    app.click("中斷連線");
    assert_eq!(app.watching(r"Z:\"), 0, "中斷前要放掉");
}

const SHARE: &str = r"node-\\nas>\\nas\home";

impl App {
    fn expand_here(&mut self) {
        let main = self.main.clone();
        self.cx
            .update(|_, cx| main.update(cx, |m, cx| m.expand_to_current(None, cx)));
        self.settle();
    }
}

#[gpui_kit::test]
fn a_server_is_the_parent_of_its_shares(cx: &mut TestAppContext) {
    let mut app = open(cx, r"\\nas\home\Drive");
    app.expand_here();
    assert!(app.there(SHARE), "連 \\\\nas 一起打開");
    assert!(app.watching(r"\\nas\home") >= 1);
    // 從 Drive 一路按 ←：到共用、收起共用、回到 \\nas、收起 \\nas。
    app.keys("shift-tab left left left left");
    assert!(!app.there(SHARE));
    assert_eq!(app.watching(r"\\nas\home"), 0);
}

#[gpui_kit::test]
fn closing_a_server_stops_reading_what_was_open_under_it(cx: &mut TestAppContext) {
    let mut app = open(cx, r"\\nas\home\Drive");
    app.expand_here();
    assert!(app.watching(r"\\nas\home") >= 1);
    app.go_elsewhere();
    app.click("arrow-place-7");
    assert!(!app.there(SHARE));
    assert_eq!(app.watching(r"\\nas\home"), 0, "收起來就不再監看");
}

impl App {
    fn go_elsewhere(&mut self) {
        self.submit(PROJECT);
        assert_eq!(self.location(), PROJECT);
    }
}

#[gpui_kit::test]
fn nested_pins_do_not_share_row_ids(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\相片\2026");
    let main = app.main.clone();
    app.cx.update(|_, cx| {
        main.update(cx, |m, cx| {
            for folder in [r"D:\相片", r"D:\相片\2026"] {
                m.settings
                    .toggle_pin(&fm_core::api::Location::Folder(folder.into()));
            }
            cx.notify();
        })
    });
    app.settle();
    let pins = app.read(|m| m.settings.pins.len());
    app.click(&format!("arrow-pin-{}", pins - 2));
    app.click(&format!("arrow-pin-{}", pins - 1));
    app.click(r"arrow-node-p-D:\相片>D:\相片\2026");
    let inner = app.read(|m| {
        let listing = &m.ws.pane().listing;
        listing
            .all_entries()
            .iter()
            .find(|e| e.kind == fm_core::api::EntryKind::Folder)
            .map(|e| e.display.to_string())
    });
    if let Some(inner) = inner {
        assert!(app.there(&format!(r"node-p-D:\相片>D:\相片\2026\{inner}")));
        assert!(app.there(&format!(r"node-p-D:\相片\2026>D:\相片\2026\{inner}")));
    }
}

/// 一次跳很遠之後，畫面上該有的列要直接畫出來，不用等下一次別的重繪。
#[gpui_kit::test]
fn jumping_far_leaves_no_blank(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click(D);
    let huge = Path::new(r"D:\大量資料");
    app.fake.hold.lock().unwrap().insert(huge.into());
    app.click(r"arrow-node-D:\>D:\大量資料");
    let template = app.read(|m| m.ws.pane().listing.all_entries()[0].clone());
    let entries = (0..500)
        .map(|n| {
            let name = format!("資料夾{n:04}");
            let mut entry = template.clone();
            entry.kind = fm_core::api::EntryKind::Folder;
            entry.display = name.clone().into();
            entry.sort_key = name.as_bytes().into();
            entry.location = huge.join(&name);
            entry.name = name.into();
            entry
        })
        .collect();
    let sender = app.fake.sender();
    sender.try_send(ListEvent::Batch(entries)).unwrap();
    sender.try_send(ListEvent::Done).unwrap();
    app.settle();
    app.cx.simulate_keystrokes("end");
    app.cx.run_until_parked();
    assert!(app.there(r"node-D:\>D:\大量資料\資料夾0499"));
}
