//! 資料夾被別的程式大量改名時，清單上方的提示。

use super::*;

impl App {
    /// 重列有節流：讓時間走一下。
    fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.cx
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            self.settle();
        }
    }

    fn alerted(&mut self) -> bool {
        self.cx
            .update(|window, _| window.try_find(("rename-alert", 0usize)).is_some())
    }

    /// 先有 40 份文件，放到超過觀察時間。
    fn documents(&mut self) {
        for i in 0..40 {
            self.fake
                .demo
                .add_file(Path::new(PROJECT), &format!("doc{i}.docx"));
        }
        self.wait(63);
    }

    fn lock(&mut self, files: std::ops::Range<usize>) {
        for i in files {
            let name = format!("doc{i}.docx");
            self.fake
                .demo
                .rename_outside(Path::new(PROJECT), &name, &format!("{name}.locked"));
        }
        self.wait(3);
    }
}

#[gpui_kit::test]
fn renaming_by_another_program_is_announced_once(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.documents();
    app.lock(0..19);
    assert!(!app.alerted(), "19 個不提示");
    app.lock(19..20);
    assert!(app.alerted());
    app.cx
        .update(|window, cx| window.click(("rename-alert-ok", 0usize), cx));
    app.settle();
    assert!(!app.alerted());
    app.lock(20..40);
    assert!(!app.alerted(), "按過知道了，同資料夾同副檔名不再出現");
}

#[gpui_kit::test]
fn a_background_tab_does_not_count_what_it_did_not_see(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.documents();
    app.keys("ctrl-t");
    app.submit(r"D:\動作測試");
    app.lock(0..30);
    app.keys("ctrl-shift-tab");
    app.wait(3);
    assert!(!app.alerted());
}

#[gpui_kit::test]
fn renaming_done_by_file_explorer_itself_is_not_announced(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.documents();
    app.keys("ctrl-f");
    app.type_text(".docx");
    app.keys("enter ctrl-a f2");
    let input = app.read(|m| match &m.files.dialog {
        Some(fm_app::main_view::Dialog::RenameMany(batch)) => {
            batch.inputs[fm_app::main_view::batch::SUFFIX].clone()
        }
        _ => panic!("批次改名沒打開"),
    });
    input.update_in(&mut app.cx, |input, window, cx| input.focus(window, cx));
    app.settle();
    app.type_text("-v2");
    app.click("batch-ok");
    app.wait(3);
    assert!(!app.alerted());
}

#[gpui_kit::test]
fn what_happened_while_showing_search_results_does_not_count(cx: &mut TestAppContext) {
    let mut app = open_extra(cx, PROJECT, None, |demo, options| {
        options.search = Some(std::sync::Arc::new(demo.search()));
    });
    app.documents();
    app.keys("ctrl-shift-f");
    app.type_text("doc");
    app.wait(3);
    assert!(app.read(|m| m.showing_results(m.active_id())));
    app.lock(0..30);
    app.keys("escape");
    app.wait(3);
    assert!(!app.read(|m| m.showing_results(m.active_id())));
    assert!(!app.alerted());
}

#[gpui_kit::test]
fn what_happened_while_in_another_folder_does_not_count(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.documents();
    app.submit(r"D:\動作測試");
    app.lock(0..30);
    app.keys("alt-left");
    app.wait(3);
    assert!(!app.alerted());
}
