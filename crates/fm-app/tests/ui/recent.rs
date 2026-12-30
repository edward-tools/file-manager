//! 側欄的「最近」。

use fm_app::demo::DemoRemote;
use fm_core::recent::{FILE_NAME, Recent, RecentItem};
use fm_core::settings::SavedLocation;

use super::*;

fn config(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// 開檔案、去幾個資料夾。
fn use_things(app: &mut App) {
    app.submit(r"D:\專案\網站\spec");
    app.pick("M1-唯讀版規格.md");
    app.keys("enter");
    app.submit(r"D:\相片");
}

impl App {
    fn recent(&mut self) -> Vec<String> {
        self.read(|m| {
            m.recent
                .list
                .items
                .iter()
                .map(|i| match &i.at {
                    SavedLocation::Folder(path) => path.clone(),
                    other => format!("{other:?}"),
                })
                .collect()
        })
    }

    fn open_recent(&mut self) {
        self.click("recent");
    }
}

#[gpui_kit::test]
fn lists_opened_files_and_visited_folders_newest_first(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    use_things(&mut app);
    let listed = app.listed();
    app.open_recent();
    assert_eq!(app.location(), "最近");
    // 組清單不向後端要任何資料夾。
    assert_eq!(app.listed(), listed);
    assert_eq!(app.names(), ["相片", "M1-唯讀版規格.md", "spec"]);
    let place = app.read(|m| m.ws.pane().listing.entry(1).unwrap().type_name.to_string());
    assert_eq!(place, r"D:\專案\網站\spec");
    // 只能看與開啟。
    app.pick("spec");
    app.keys("f2 delete");
    assert!(app.read(|m| m.files.dialog.is_none() && m.files.rename.is_none()));
    app.keys("enter");
    assert_eq!(app.location(), r"D:\專案\網站\spec");
    // 上一頁回到「最近」，剛去過的排第一。
    app.keys("alt-left");
    assert_eq!(app.location(), "最近");
    assert_eq!(app.names()[0], "spec");
}

#[gpui_kit::test]
fn can_be_cleared_and_turned_off(cx: &mut TestAppContext) {
    let folder = config("ui-recent-off");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    use_things(&mut app);
    app.advance(2_000);
    assert!(folder.join(FILE_NAME).exists());
    // 寫到磁碟的不是明文。
    let bytes = std::fs::read(folder.join(FILE_NAME)).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("網站"));
    app.open_recent();
    app.cx
        .update(|window, cx| window.click(("recent-clear", 0usize), cx));
    app.settle();
    // 先問一次，按了才清。
    assert!(app.read(|m| matches!(m.files.dialog, Some(fm_app::main_view::Dialog::ClearRecent))));
    assert!(!app.recent().is_empty());
    app.click("recent-clear-ok");
    assert!(app.names().is_empty());
    assert!(app.recent().is_empty());
    assert!(!folder.join(FILE_NAME).exists());
    app.cx
        .update(|window, cx| window.click(("recent-record", 0usize), cx));
    app.settle();
    app.submit(r"D:\相片");
    assert!(app.recent().is_empty());
    app.open_recent();
    app.cx
        .update(|window, cx| window.click(("recent-record", 0usize), cx));
    app.settle();
    app.submit(r"D:\相片");
    assert_eq!(app.recent(), [r"D:\相片"]);
    app.advance(2_000);
    let (saved, _) = Store::new(&folder).load().unwrap();
    assert!(!saved.recent_off);
}

#[gpui_kit::test]
fn offline_entries_show_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.main.update(&mut app.cx, |m, _| {
        let at = SavedLocation::Folder(r"\\192.0.2.1\share\報告.docx".into());
        let item = RecentItem::now(at, true);
        m.recent.list = Recent { items: vec![item] };
    });
    let listed = app.listed();
    app.open_recent();
    assert_eq!(app.names(), ["報告.docx"]);
    assert_eq!(app.listed(), listed);
}

#[gpui_kit::test]
fn the_ai_tools_never_see_it(cx: &mut TestAppContext) {
    let remote = Arc::new(DemoRemote::new(true));
    let backend = remote.clone();
    let folder = config("ui-recent-ai");
    let mut app = open_extra(cx, PROJECT, Some(folder), move |_, options| {
        options.remote = Some(backend);
    });
    use_things(&mut app);
    app.open_recent();
    app.pick("M1-唯讀版規格.md");
    let state = remote.ask_state();
    app.settle();
    let state = state.try_recv().unwrap();
    let pane = &state.tabs[0].panes[0];
    assert_eq!(pane.folder, None);
    assert!(pane.selected.is_empty());
    let text = format!("{state:?}");
    assert!(
        !text.contains("M1-唯讀版規格") && !text.contains("相片"),
        "{text}"
    );
}

#[gpui_kit::test]
fn pages_that_are_not_folders_show_no_folder_status(cx: &mut TestAppContext) {
    let mut app = open_extra(cx, PROJECT, None, |demo, options| {
        options.tools = Some(Arc::new(demo.tools()) as Arc<dyn fm_core::tools::Tools>);
    });
    assert!(app.has("git-status") && app.has("disk-free"));
    app.open_recent();
    assert!(!app.has("git-status") && !app.has("disk-free"));
}
