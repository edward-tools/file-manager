//! 批次改名視窗。

use fm_app::main_view::Dialog;
use fm_app::main_view::batch;
use fm_core::ops::{Blocked, FileOps as _, Request, Target};
use gpui_kit::component::input::InputState;

use super::*;

const ACTIONS: &str = r"D:\動作測試";
const DOCS: [&str; 2] = ["Cargo.lock", "Cargo.toml"];

impl App {
    fn select_two(&mut self) {
        self.click_item(DOCS[0], ClickOptions::new());
        self.click_item(DOCS[1], ctrl());
    }

    fn batch_open(&mut self) -> bool {
        self.read(|m| matches!(m.files.dialog, Some(Dialog::RenameMany(_))))
    }

    fn batch_input(&mut self, index: usize) -> Entity<InputState> {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::RenameMany(batch)) => batch.inputs[index].clone(),
            _ => panic!("批次改名沒打開"),
        })
    }

    fn fill(&mut self, index: usize, text: &str) {
        let input = self.batch_input(index);
        let text = text.to_owned();
        input.update_in(&mut self.cx, |input, window, cx| input.focus(window, cx));
        self.settle();
        self.keys("ctrl-a backspace");
        self.type_text(&text);
    }

    fn preview(&mut self) -> (Vec<String>, bool) {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::RenameMany(batch)) => (
                batch
                    .preview
                    .rows
                    .iter()
                    .map(|r| r.new.to_string_lossy().into_owned())
                    .collect(),
                batch.preview.ready(),
            ),
            _ => panic!("批次改名沒打開"),
        })
    }

    fn batch_requests(&self) -> Vec<Vec<String>> {
        let text = |n: &std::ffi::OsString| n.to_string_lossy().into_owned();
        self.ops
            .prepared()
            .into_iter()
            .filter_map(|r| match r {
                Request::RenameMany { names, .. } => Some(names.iter().map(text).collect()),
                _ => None,
            })
            .collect()
    }
}

#[gpui_kit::test]
fn f2_on_one_renames_inline_and_on_two_opens_the_window(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2");
    assert!(!app.batch_open());
    app.keys("escape");
    app.select_two();
    app.keys("f2");
    assert!(app.batch_open());
    app.keys("escape");
    app.right_click_item(DOCS[0]);
    app.click("改名");
    assert!(app.batch_open());
}

#[gpui_kit::test]
fn preview_follows_the_rules_and_only_changes_are_sent(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.select_two();
    app.keys("f2");
    assert!(!app.preview().1, "什麼都沒改就不能確定");
    app.fill(batch::FIND, "lock");
    app.fill(batch::WITH, "鎖");
    // 只改主檔名：副檔名的 lock 不動。
    assert!(!app.preview().1);
    app.click("batch-stem");
    assert_eq!(
        app.preview(),
        (vec!["Cargo.鎖".into(), DOCS[1].into()], true)
    );
    app.click("batch-ok");
    assert!(!app.batch_open());
    assert_eq!(app.batch_requests(), [["Cargo.鎖"]]);
    assert!(app.names().contains(&"Cargo.鎖".to_owned()));
    app.keys("ctrl-z");
    assert!(app.names().contains(&"Cargo.lock".to_owned()));
}

#[gpui_kit::test]
fn case_can_be_respected_and_affixes_added(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.select_two();
    app.keys("f2");
    app.fill(batch::FIND, "cargo");
    app.fill(batch::WITH, "貨");
    assert_eq!(app.preview().0[0], "貨.lock");
    app.click("batch-case");
    assert_eq!(app.preview().0[0], "Cargo.lock");
    app.click("batch-affix");
    app.fill(batch::PREFIX, "舊-");
    app.fill(batch::SUFFIX, "-備份");
    assert_eq!(app.preview().0[0], "舊-Cargo-備份.lock");
}

#[gpui_kit::test]
fn numbering_follows_the_screen_and_problems_block_ok(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    // 名稱倒序：畫面上 toml 在前。
    let pane = app.read(|m| m.ws.tab().active);
    app.cx
        .update(|window, cx| window.click(("sort", pane * 10), cx));
    app.settle();
    app.click_item(DOCS[0], ClickOptions::new());
    app.click_item(DOCS[1], ctrl());
    app.keys("f2");
    app.click("batch-number");
    app.fill(batch::NAME, "檔");
    app.fill(batch::START, "7");
    app.fill(batch::DIGITS, "3");
    assert_eq!(
        app.preview().0,
        ["檔007.toml".to_owned(), "檔008.lock".to_owned()]
    );
    app.fill(batch::NAME, "a:");
    assert!(!app.preview().1);
    app.click("batch-ok");
    app.keys("enter");
    assert!(app.batch_open(), "有問題就不能送出");
    assert!(app.batch_requests().is_empty());
}

#[gpui_kit::test]
fn escape_cancels_and_keys_stay_in_the_window(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.select_two();
    app.keys("f2");
    let before = app.ops.prepared().len();
    app.keys("delete ctrl-x ctrl-v ctrl-z ctrl-shift-n f2 ctrl-l ctrl-t");
    assert_eq!(app.ops.prepared().len(), before);
    assert!(app.batch_open());
    app.keys("escape");
    assert!(!app.batch_open());
    // 焦點回到清單：方向鍵移動游標。
    app.keys("down");
    assert_eq!(app.selected(), 1);
}

#[gpui_kit::test]
fn enter_while_composing_does_not_confirm(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.select_two();
    app.keys("f2");
    app.click("batch-affix");
    app.fill(batch::PREFIX, "x");
    let input = app.batch_input(batch::PREFIX);
    input.update_in(&mut app.cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, "ㄓ", None, window, cx);
    });
    app.settle();
    app.keys("enter escape");
    assert!(app.batch_open());
    assert!(app.batch_requests().is_empty());
}

fn target(name: &str) -> Target {
    Target {
        path: Path::new(ACTIONS).join(name),
        id: None,
    }
}

/// 示範的批次改名：先讓出名字的先做，互換做不到。
#[test]
fn demo_orders_chains_and_refuses_swaps() {
    let demo = DemoBackend::instant();
    let ops = demo.file_ops();
    let prepare = |from: [&str; 2], to: [&str; 2]| {
        let request = Request::RenameMany {
            items: from.map(target).to_vec(),
            names: to.map(Into::into).to_vec(),
        };
        ops.prepare(request).try_recv().unwrap().unwrap()
    };
    let big = "大型備份.zip";
    let replaced = "會取代的.txt";
    let swapped = prepare([big, replaced], [replaced, big]);
    let blocked: &Vec<Blocked> = &swapped.blocked;
    assert_eq!(blocked.len(), 2);
    let chained = prepare([big, replaced], [replaced, "讓出來.txt"]);
    assert!(chained.blocked.is_empty());
}
