//! 「工具 ▸」：項目什麼時候出現、各視窗走完整套流程、Git 標記。

use fm_core::ops::Request;
use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DEMO_TOOLS, DemoShell, DemoTools};
use fm_app::main_view::toolbox::{Load, ToolDialog};
use fm_app::main_view::{Dialog, SubMenu};
use fm_core::tools::{GitMark, Tools};

use super::*;

const LEFT_DIR: &str = r"D:\工具示範\左邊";
const RIGHT_DIR: &str = r"D:\工具示範\右邊";

fn open_tools(cx: &mut TestAppContext, start: &str) -> (App, Arc<DemoTools>) {
    let fake = fake();
    let tools = Arc::new(fake.demo.tools());
    let given = tools.clone();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    let app = open_tuned(cx, fake, ops, true, Some(start), None, move |_, options| {
        options.shell = Some(Arc::new(DemoShell::default()));
        options.tools = Some(given as Arc<dyn Tools>);
    });
    (app, tools)
}

impl App {
    /// 選幾個、右鍵、點「工具 ▸」裡的一項。
    fn use_tool(&mut self, names: &[&str], item: &str) {
        self.pick_all(names);
        self.right_click_item(names[0]);
        self.choose("工具", item);
    }

    fn pick_all(&mut self, names: &[&str]) {
        self.click_item(names[0], ClickOptions::new());
        for name in &names[1..] {
            self.click_item(name, ctrl());
        }
    }

    fn tool_items(&mut self, names: &[&str]) -> Vec<String> {
        self.pick_all(names);
        self.right_click_item(names[0]);
        let items = self.submenu(SubMenu::Tools);
        self.keys("escape");
        items
    }

    fn tool<R>(&mut self, read: impl FnOnce(&ToolDialog) -> R) -> R {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Tool(tool)) => read(tool),
            _ => panic!("沒有工具視窗"),
        })
    }

    fn no_dialog(&mut self) -> bool {
        self.read(|m| m.files.dialog.is_none())
    }

    fn shows_id(&mut self, id: &str) -> bool {
        let id = id.to_owned();
        self.cx.update(|window, _| window.try_find(id).is_some())
    }
}

#[gpui_kit::test]
fn tools_show_only_when_they_apply(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    let has = |items: &[String], label: &str| items.iter().any(|i| i == label);

    let one_text = app.tool_items(&["舊版.txt"]);
    assert!(has(&one_text, "文字編碼轉換…"), "{one_text:?}");
    assert!(has(&one_text, "分割…"));
    assert!(!has(&one_text, "比對這兩個檔案"));
    assert!(!has(&one_text, "找重複檔案"));
    assert!(!has(&one_text, "合併…"));
    assert!(!has(&one_text, "圖片轉檔、縮放、旋轉…"));
    assert!(!has(&one_text, "比較兩邊資料夾"), "單欄不列");

    let two = app.tool_items(&["舊版.txt", "新版.txt"]);
    assert!(has(&two, "比對這兩個檔案"), "{two:?}");
    assert!(has(&two, "找重複檔案"));
    assert!(!has(&two, "分割…"));

    let pictures = app.tool_items(&["照片 (1).jpg", "照片 (2).jpg"]);
    assert!(has(&pictures, "圖片轉檔、縮放、旋轉…"), "{pictures:?}");

    let part = app.tool_items(&["備份.iso.001"]);
    assert!(has(&part, "合併…"), "{part:?}");
    assert!(!has(&part, "分割…"));
}

#[gpui_kit::test]
fn duplicates_are_listed_unchecked_and_only_checked_ones_are_recycled(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(
        &["照片 (1).jpg", "照片 (2).jpg", "照片的備份.jpg"],
        "找重複檔案",
    );
    let (groups, checked) = app.tool(|t| match t {
        ToolDialog::Duplicates(form) => {
            let view = form.state.ready().expect("有結果");
            (view.report.groups.len(), view.checked.len())
        }
        _ => panic!(),
    });
    assert_eq!((groups, checked), (1, 0), "預設不勾");

    app.click("dup-newer");
    assert!(!app.shows_id("dup-empties"));
    app.click("dup-recycle");
    assert!(app.no_dialog());
    let left: Vec<String> = app
        .names()
        .into_iter()
        .filter(|n| n.starts_with("照片"))
        .collect();
    assert_eq!(left.len(), 1, "每組留一個：{left:?}");

    app.keys("ctrl-z");
    assert_eq!(
        app.names().iter().filter(|n| n.starts_with("照片")).count(),
        3
    );
}

#[gpui_kit::test]
fn a_running_search_can_be_cancelled(cx: &mut TestAppContext) {
    let (mut app, tools) = open_tools(cx, DEMO_TOOLS);
    tools.hold.store(true, SeqCst);
    app.use_tool(&["左邊", "右邊"], "找重複檔案");
    assert!(app.shows_id("tool-progress"));
    assert!(
        app.tool(|t| matches!(t, ToolDialog::Duplicates(f) if matches!(f.state, Load::Working(_))))
    );
    app.click("dialog-cancel");
    assert!(app.no_dialog());
    assert_eq!(tools.cancelled(), 1, "後端要知道不用做了");
}

#[gpui_kit::test]
fn comparing_two_folders_copies_the_checked_ones(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, RIGHT_DIR);
    app.keys("f9");
    app.submit(LEFT_DIR);
    app.use_tool(&["只在左.log"], "比較兩邊資料夾");
    let (visible, total) = app.tool(|t| match t {
        ToolDialog::Compare(form) => {
            assert_eq!(form.left, Path::new(LEFT_DIR));
            assert_eq!(form.right, Path::new(RIGHT_DIR));
            let view = form.state.ready().expect("有結果");
            (view.visible.len(), view.report.rows.len())
        }
        _ => panic!(),
    });
    assert!(visible < total, "相同的預設收起來 {visible}/{total}");

    app.click("compare-all");
    app.click("compare-to-right");
    assert!(
        app.no_dialog() || app.read(|m| matches!(m.files.dialog, Some(Dialog::Conflicts { .. })))
    );
    // 內容不同的撞名，走一般的衝突視窗。
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Conflicts { .. }))));
}

#[gpui_kit::test]
fn comparing_two_files_steps_through_the_differences(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(&["舊版.txt", "新版.txt"], "比對這兩個檔案");
    let at = |app: &mut App| {
        app.tool(|t| match t {
            ToolDialog::Diff(form) => form.at,
            _ => panic!(),
        })
    };
    assert_eq!(at(&mut app), 0);
    app.click("diff-next");
    assert_eq!(at(&mut app), 1);
    app.click("diff-next");
    app.click("diff-next");
    assert_eq!(at(&mut app), 2, "到底就停住");
    app.click("diff-previous");
    assert_eq!(at(&mut app), 1);
    app.keys("escape");
    assert!(app.no_dialog());
}

#[gpui_kit::test]
fn converting_pictures_writes_new_files_and_checks_the_numbers(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(&["直拍照片.jpg"], "圖片轉檔、縮放、旋轉…");
    app.click("image-size-2");
    app.click("image-ok");
    assert!(app.shows_id("image-error"), "寬高都空白");
    app.click("image-size-0");
    app.click("image-format-2");
    app.click("image-ok");
    assert!(app.no_dialog());
    let names = app.names();
    assert!(names.iter().any(|n| n == "直拍照片.png"), "{names:?}");
    assert!(names.iter().any(|n| n == "直拍照片.jpg"), "原檔還在");
}

#[gpui_kit::test]
fn encoding_warns_about_lost_characters_before_saving(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(&["舊系統匯出-big5.txt"], "文字編碼轉換…");
    assert!(!app.shows_id("encode-unmappable"));
    app.click("encode-to-4");
    assert!(app.shows_id("encode-unmappable"));
    app.click("encode-ok");
    assert!(app.no_dialog());
    let names = app.names();
    assert!(
        names.iter().any(|n| n == "舊系統匯出-big5 (2).txt"),
        "{names:?}"
    );
}

#[gpui_kit::test]
fn splitting_and_joining(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(&["大影片.mp4"], "分割…");
    app.click("split-size-2");
    app.click("split-ok");
    assert!(app.no_dialog());
    let names = app.names();
    for name in ["大影片.mp4.001", "大影片.mp4.003", "大影片.mp4.sha256"] {
        assert!(names.iter().any(|n| n == name), "{names:?}");
    }

    app.use_tool(&["缺片.bin.001"], "合併…");
    assert!(app.shows_id("join-missing"));
    app.click("join-ok");
    assert!(!app.no_dialog(), "缺片不能合併");
    app.click("dialog-cancel");

    app.use_tool(&["備份.iso.001"], "合併…");
    app.click("join-ok");
    assert!(app.no_dialog());
    assert!(app.names().iter().any(|n| n == "備份.iso"));
}

#[gpui_kit::test]
fn a_git_folder_shows_branch_and_marks(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, PROJECT);
    let (text, readme, crates, other) = app.read(|m| {
        let pane = m.active_id();
        (
            m.git_text(pane),
            m.git_mark(pane, "README.md"),
            m.git_mark(pane, "crates"),
            m.git_mark(pane, "Cargo.toml"),
        )
    });
    assert_eq!(text.as_deref(), Some("Git：main · 改 2 · 新 1 · 未追蹤 1"));
    assert_eq!(readme, Some(GitMark::Changed));
    assert_eq!(crates, Some(GitMark::Inside));
    assert_eq!(other, None);
    assert!(app.shows_id("git-status"));
    let pane = app.read(|m| m.active_id());
    let marked = app.row("README.md");
    let plain = app.row("Cargo.toml");
    assert!(
        app.shows_id(&format!("git-{pane}-{marked}")),
        "清單上要看得到"
    );
    assert!(!app.shows_id(&format!("git-{pane}-{plain}")));

    app.submit(DEMO_TOOLS);
    assert!(!app.shows_id("git-status"), "離開專案就不顯示");
}

/// 按下回收之後，核對期間清單再怎麼變，這一次回收的還是按下那一刻勾的。
#[gpui_kit::test]
fn the_list_is_fixed_when_recycling_duplicates_is_pressed(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, DEMO_TOOLS);
    app.use_tool(
        &["照片 (1).jpg", "照片 (2).jpg", "照片的備份.jpg"],
        "找重複檔案",
    );
    app.click("dup-newer");
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.recycle_duplicates(w, cx);
        match &mut m.files.dialog {
            Some(Dialog::Tool(ToolDialog::Duplicates(form))) => match &mut form.state {
                Load::Ready(view) => view.checked.extend([(0, 0)]),
                _ => panic!("沒有結果"),
            },
            _ => panic!("沒有工具視窗"),
        }
    });
    app.settle();
    let left = app.names().iter().filter(|n| n.starts_with("照片")).count();
    assert_eq!(left, 1, "按下時沒勾的那一個不可以被回收");
}

#[gpui_kit::test]
fn the_largest_files_can_be_opened_where_they_are_or_recycled(cx: &mut TestAppContext) {
    let (mut app, _) = open_tools(cx, r"D:\工具示範");
    app.use_tool(&["左邊", "右邊"], "找最大的檔案");
    let files = app.tool(|t| match t {
        ToolDialog::Largest(form) => match &form.state {
            Load::Ready(view) => view.report.files.clone(),
            _ => panic!("還沒好"),
        },
        _ => panic!("不是這個視窗"),
    });
    assert!(files.len() > 1);
    assert!(files.windows(2).all(|w| w[0].size >= w[1].size), "大的在前");

    // 勾第一個丟回收筒。
    app.click("largest-0");
    app.click("largest-recycle");
    assert!(app.no_dialog());
    let requests = app.requests();
    let Some(Request::Recycle { items }) = requests.last() else {
        panic!("沒有送出回收：{requests:?}");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, files[0].path);

    // 開啟所在位置。
    app.use_tool(&["左邊", "右邊"], "找最大的檔案");
    let first = app.tool(|t| match t {
        ToolDialog::Largest(form) => match &form.state {
            Load::Ready(view) => view.report.files[0].path.clone(),
            _ => panic!("還沒好"),
        },
        _ => panic!("不是這個視窗"),
    });
    app.click("largest-open-0");
    assert!(app.no_dialog());
    let parent = first.parent().unwrap().display().to_string();
    assert_eq!(app.location(), parent);
}
