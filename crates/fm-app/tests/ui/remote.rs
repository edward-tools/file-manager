//! AI 連線的畫面。

use fm_app::demo::DemoRemote;
use fm_app::main_view::Dialog;
use fm_core::remote::{LogLine, RemoteEvent};

use super::*;

fn open_remote(cx: &mut TestAppContext, config: Option<PathBuf>) -> (App, Arc<DemoRemote>) {
    let remote = Arc::new(DemoRemote::new(true));
    let backend = remote.clone();
    let app = open_extra(cx, PROJECT, config, move |_, options| {
        options.remote = Some(backend);
    });
    (app, remote)
}

fn config(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

impl App {
    fn ai_window(&mut self) -> bool {
        self.read(|m| matches!(m.files.dialog, Some(Dialog::Ai)))
    }
}

fn open_answer(app: &mut App, remote: &DemoRemote, folder: &str) -> Result<(), String> {
    let done = remote.ask_open(folder.into(), None);
    app.settle();
    done.try_recv().expect("要回覆 AI")
}

#[gpui_kit::test]
fn off_by_default_and_the_window_manages_folders(cx: &mut TestAppContext) {
    let config = config("ui-ai");
    let (mut app, remote) = open_remote(cx, Some(config.clone()));
    assert!(!app.has("ai-status"), "沒開就不顯示狀態");
    assert!(!remote.applied.lock().unwrap().last().unwrap().enabled);
    app.click("ai-button");
    assert!(app.ai_window());
    app.click("ai-on");
    app.click("ai-add");
    let applied = remote.applied.lock().unwrap().last().unwrap().clone();
    assert!(applied.enabled);
    assert_eq!(applied.folders, [PathBuf::from(PROJECT)]);
    // 同一個資料夾不重複加。
    app.click("ai-add");
    assert_eq!(app.read(|m| m.settings.remote.folders.len()), 1);
    assert!(app.has("ai-add-why"), "不能加時要說原因");
    app.click("ai-copy");
    let copied = app.cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(
        copied.starts_with("claude mcp add --scope user fm -- \"")
            && copied.contains("fm-ai.exe")
            && copied.ends_with("\" mcp"),
        "{copied}"
    );
    app.keys("escape");
    assert!(!app.ai_window());
    assert!(app.has("ai-status"));
    app.advance(2_000);
    let (saved, _) = Store::new(&config).load().unwrap();
    assert!(saved.remote.enabled);
    app.click("ai-status");
    app.cx
        .update(|window, cx| window.click(("ai-remove", 0usize), cx));
    app.settle();
    assert!(
        remote
            .applied
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .folders
            .is_empty()
    );
}

#[gpui_kit::test]
fn status_and_only_the_last_fifty_requests(cx: &mut TestAppContext) {
    let (mut app, remote) = open_remote(cx, None);
    app.click("ai-button");
    app.click("ai-on");
    app.keys("escape");
    assert_eq!(app.read(|m| m.ai.clients), 0);
    remote.emit(RemoteEvent::Clients(1));
    for n in 0..60 {
        remote.emit(RemoteEvent::Log(LogLine {
            at: std::time::SystemTime::now(),
            what: format!("第 {n} 個"),
            refused: None,
        }));
    }
    app.settle();
    assert_eq!(app.read(|m| m.ai.clients), 1);
    let (count, newest) = app.read(|m| (m.ai.log.len(), m.ai.log[0].what.clone()));
    assert_eq!((count, newest.as_str()), (50, "第 59 個"));
}

#[gpui_kit::test]
fn ai_can_switch_folders_but_never_interrupts(cx: &mut TestAppContext) {
    let (mut app, remote) = open_remote(cx, None);
    assert_eq!(open_answer(&mut app, &remote, r"D:\相片"), Ok(()));
    assert_eq!(app.location(), r"D:\相片");
    let state = remote.ask_state();
    app.settle();
    let state = state.try_recv().unwrap();
    assert_eq!(state.tabs[0].panes[0].folder.as_deref(), Some(r"D:\相片"));

    for (start, stop) in [("ctrl-f", "escape"), ("ctrl-l", "escape")] {
        app.keys(start);
        assert!(open_answer(&mut app, &remote, PROJECT).is_err(), "{start}");
        app.keys(stop);
    }
    assert_eq!(app.location(), r"D:\相片");
    app.click("ai-button");
    assert!(
        open_answer(&mut app, &remote, PROJECT).is_err(),
        "對話框開著"
    );
    app.keys("escape");
    assert_eq!(open_answer(&mut app, &remote, PROJECT), Ok(()));
}

#[gpui_kit::test]
fn the_whole_command_is_visible_in_a_narrow_window(cx: &mut TestAppContext) {
    let (mut app, _) = open_remote(cx, None);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(520.), gpui_kit::px(600.)));
    // 安裝在很深的資料夾。
    let deep = r"C:\Users\someone\AppData\Local\Programs\檔案總管\很長的版本資料夾名稱\fm-ai.exe";
    let command = format!("claude mcp add --scope user fm -- \"{deep}\" mcp");
    app.main
        .update_in(&mut app.cx, |main, _, _| main.ai.command = command);
    app.click("ai-button");
    let (outer, inner) = app.cx.update(|window, _| {
        (
            window.find("ai-command").bounds(),
            window.find("ai-command-text").bounds(),
        )
    });
    assert!(inner.bottom() <= outer.bottom(), "{inner:?} {outer:?}");
    assert!(inner.right() <= outer.right() && outer.right() <= gpui_kit::px(520.));
}

#[gpui_kit::test]
fn this_pc_cannot_be_added_and_the_window_says_why(cx: &mut TestAppContext) {
    let (mut app, _) = open_remote(cx, None);
    app.click("ai-button");
    assert!(!app.has("ai-add-why"));
    app.keys("escape");
    app.submit("本機");
    app.click("ai-button");
    assert!(app.has("ai-add-why"));
    app.click("ai-add");
    assert!(app.read(|m| m.settings.remote.folders.is_empty()));
}

#[gpui_kit::test]
fn four_switches_show_when_on_and_are_saved(cx: &mut TestAppContext) {
    let config = config("ui-ai-switches");
    let (mut app, remote) = open_remote(cx, Some(config.clone()));
    app.click("ai-button");
    assert!(!app.has("ai-allow-look"), "沒打開不顯示");
    app.click("ai-on");
    for id in [
        "ai-allow-look",
        "ai-allow-create",
        "ai-allow-download",
        "ai-allow-upload",
    ] {
        assert!(app.has(id), "{id}");
    }
    let last = |remote: &DemoRemote| remote.applied.lock().unwrap().last().unwrap().allow;
    assert!(last(&remote).is_default(), "預設全開");
    app.click("ai-allow-upload");
    app.click("ai-allow-create");
    let allow = last(&remote);
    assert!(allow.look && allow.download && !allow.upload && !allow.create);
    app.click("ai-allow-create");
    assert!(last(&remote).create);
    app.advance(2_000);
    let (saved, _) = Store::new(&config).load().unwrap();
    assert!(!saved.remote.allow.upload && saved.remote.allow.create);
}

#[gpui_kit::test]
fn space_records_are_shown_and_can_be_cleared(cx: &mut TestAppContext) {
    let config = config("ui-space-records");
    let scan = fm_core::space_history::Scan {
        folder: r"D:\資料 data".into(),
        ..Default::default()
    };
    fm_core::space_history::keep(&config, &scan).unwrap();
    let (mut app, _remote) = open_remote(cx, Some(config.clone()));
    app.click("ai-button");
    assert!(app.has("space-records"));
    app.click("space-records-clear");
    assert!(!app.has("space-records"));
    assert_eq!(fm_core::space_history::summary(&config).0, 0);
}
