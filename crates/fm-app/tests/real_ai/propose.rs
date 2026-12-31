//! AI 提議改名、搬移、丟回收筒與要求下載：真的管道、真的引擎；下載用假的下載清單。

use std::sync::Arc;
use std::time::Duration;

use fm_app::demo::DemoDownloads;
use fm_app::main_view::Dialog;
use fm_app::main_view::plan_words::notes as notes_of;
use fm_core::ai_job::JobStatus;
use fm_core::download::{Command, Downloads, ItemState};
use fm_core::remote::{AiSwitch, Answer, Ask, Proposed, Refusal, RenameItem};
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;

use super::{App, Sandbox, job_of};

fn switch(app: &mut App, which: AiSwitch) {
    app.main
        .update(&mut app.cx, |m, cx| m.toggle_ai_switch(which, cx));
    app.step();
}

fn start(cx: &mut TestAppContext, name: &str, files: &[(&str, &str)]) -> App {
    let sandbox = Sandbox::new(name);
    for (path, content) in files {
        sandbox.file(path, content);
    }
    let mut app = App::open(cx, sandbox);
    // 正式程式啟動時做的：設定資料夾不給 AI 寫、動作紀錄寫在那裡。
    app.remote.follow(app.sandbox.root.join(".config"));
    app.allow();
    switch(&mut app, AiSwitch::Propose);
    app
}

fn asking(app: &mut App) -> bool {
    app.dialog(|d| matches!(d, Dialog::AiAsk(_)))
}

/// 問了之後要停在對照表前面。
fn asked(app: &mut App, ask: Ask) -> u64 {
    let answer = app.ask(ask);
    let job = job_of(&answer);
    assert_eq!(job.status, JobStatus::WaitingUser, "{job:?}");
    let id = job.id;
    app.surface();
    assert!(asking(app));
    id
}

fn press(app: &mut App, id: &'static str) {
    app.arm();
    app.cx.update(|window, cx| window.click(id, cx));
    app.step();
}

fn untick(app: &mut App, row: usize) {
    app.arm();
    app.cx
        .update(|window, cx| window.click(("ai-ask-row", row), cx));
    app.step();
}

fn proposed(app: &mut App, id: u64) -> (JobStatus, Proposed) {
    let info = app.finished(id);
    match info.result.as_deref() {
        Some(Answer::Proposed(p)) => (info.status, p.clone()),
        other => panic!("{:?} {other:?}", info.status),
    }
}

fn settle(app: &mut App) {
    app.until("引擎收工", |m| {
        m.files.running.is_empty() && m.files.preparing.is_empty()
    });
}

fn undo(app: &mut App) {
    let main = app.main.clone();
    app.until("可以復原", |m| m.next_undo().is_some());
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.undo_last(window, cx)));
    app.step();
    settle(app);
}

fn renames(app: &App, items: &[(&str, &str)]) -> Ask {
    Ask::ProposeRename {
        items: items
            .iter()
            .map(|(path, name)| RenameItem {
                path: app.sandbox.text(path),
                name: (*name).into(),
            })
            .collect(),
    }
}

fn moves(app: &App, paths: &[&str], into: &str, replace: bool) -> Ask {
    Ask::ProposeMove {
        paths: paths.iter().map(|p| app.sandbox.text(p)).collect(),
        into: app.sandbox.text(into),
        replace,
    }
}

fn trash(app: &App, paths: &[&str]) -> Ask {
    Ask::ProposeTrash {
        paths: paths.iter().map(|p| app.sandbox.text(p)).collect(),
    }
}

fn refused(answer: &Answer) -> bool {
    matches!(
        answer,
        Answer::Error {
            code: Refusal::NotAllowed,
            ..
        }
    )
}

#[gpui_kit::test]
fn renaming_waits_for_ok_keeps_to_ticked_rows_and_can_be_undone(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-rename",
        &[
            ("work/a.txt", "a"),
            ("work/b.txt", "b"),
            ("work/c.txt", "c"),
        ],
    );
    let items = [
        ("work/a.txt", "A2.txt"),
        ("work/b.txt", "B2.txt"),
        ("work/c.txt", "C2.txt"),
    ];
    let untouched = |app: &App| {
        for (path, _) in items {
            assert!(app.sandbox.path(path).is_file(), "{path}");
        }
    };

    // 取消（按鈕、Esc、直接按 Enter）：什麼都沒動。
    for way in ["dialog-cancel", "escape", "enter"] {
        let ask_now = renames(&app, &items);
        let id = asked(&mut app, ask_now);
        untouched(&app);
        match way {
            "dialog-cancel" => press(&mut app, "dialog-cancel"),
            key => {
                app.arm();
                app.cx.simulate_keystrokes(key);
                app.step();
            }
        }
        let (status, result) = proposed(&mut app, id);
        assert_eq!(status, JobStatus::Cancelled, "{way}");
        assert_eq!((result.done_total, result.unchecked_total), (0, 3));
        untouched(&app);
    }

    // 剛跳出來就按確定：不算。
    let ask_now = renames(&app, &items);
    let id = asked(&mut app, ask_now);
    app.cx.update(|window, cx| window.click("ai-ask-ok", cx));
    app.cx.run_until_parked();
    assert!(asking(&mut app));
    untouched(&app);

    // 取消勾選中間那一項再按確定。
    untick(&mut app, 1);
    press(&mut app, "ai-ask-ok");
    let (status, result) = proposed(&mut app, id);
    assert_eq!(status, JobStatus::Done, "{result:?}");
    assert_eq!((result.done_total, result.failed_total), (2, 0));
    assert_eq!(result.unchecked, [app.sandbox.text("work/b.txt")]);
    assert!(!result.complete);
    settle(&mut app);
    assert!(app.sandbox.path("work/A2.txt").is_file());
    assert!(app.sandbox.path("work/b.txt").is_file());
    assert!(!app.sandbox.path("work/B2.txt").exists());
    assert!(app.sandbox.path("work/C2.txt").is_file());

    // Ctrl+Z 是使用者自己按的那一套。
    undo(&mut app);
    untouched(&app);
    app.close();
}

#[gpui_kit::test]
fn moving_replaces_only_what_the_table_said_and_can_be_undone(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-move",
        &[
            ("work/a.txt", "new-a"),
            ("work/b.txt", "new-b"),
            ("work/c.txt", "c"),
            ("work/to/a.txt", "old-a"),
        ],
    );
    let files = ["work/a.txt", "work/b.txt", "work/c.txt"];

    let ask_now = moves(&app, &files, "work/to", true);
    let id = asked(&mut app, ask_now);
    assert_eq!(app.sandbox.read("work/to/a.txt"), "old-a");
    untick(&mut app, 2);
    // 視窗開著的時候才出現的同名檔：表上沒寫會取代，就另外取名。
    app.sandbox.file("work/to/b.txt", "late-b");
    press(&mut app, "ai-ask-ok");
    let (status, result) = proposed(&mut app, id);
    assert_eq!(status, JobStatus::Done, "{result:?}");
    assert_eq!(result.done_total, 2, "{result:?}");
    settle(&mut app);
    assert_eq!(app.sandbox.read("work/to/a.txt"), "new-a");
    assert_eq!(app.sandbox.read("work/to/b.txt"), "late-b");
    assert_eq!(app.sandbox.read("work/to/b (2).txt"), "new-b");
    assert!(app.sandbox.path("work/c.txt").is_file());

    undo(&mut app);
    assert_eq!(app.sandbox.read("work/a.txt"), "new-a");
    assert_eq!(app.sandbox.read("work/b.txt"), "new-b");
    assert_eq!(app.sandbox.read("work/to/a.txt"), "old-a");

    // 沒給 replace：兩個都留。
    let ask_now = moves(&app, &["work/a.txt"], "work/to", false);
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    assert_eq!(proposed(&mut app, id).0, JobStatus::Done);
    settle(&mut app);
    assert_eq!(app.sandbox.read("work/to/a.txt"), "old-a");
    assert_eq!(app.sandbox.read("work/to/a (2).txt"), "new-a");
    app.close();
}

#[gpui_kit::test]
fn recycling_waits_for_ok_and_can_be_undone(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-trash",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask_now = trash(&app, &["work/a.txt", "work/b.txt"]);
    let id = asked(&mut app, ask_now);
    assert!(app.sandbox.path("work/a.txt").is_file());
    untick(&mut app, 1);
    press(&mut app, "ai-ask-ok");
    let (status, result) = proposed(&mut app, id);
    assert_eq!(status, JobStatus::Done, "{result:?}");
    assert_eq!((result.done_total, result.unchecked_total), (1, 1));
    assert_eq!(result.done[0].to, None);
    settle(&mut app);
    assert!(!app.sandbox.path("work/a.txt").exists());
    assert!(app.sandbox.path("work/b.txt").is_file());
    undo(&mut app);
    assert_eq!(app.sandbox.read("work/a.txt"), "a");
    app.close();
}

#[gpui_kit::test]
fn outside_and_blocked_places_are_refused_without_a_window(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-scope",
        &[
            ("work/a.txt", "a"),
            ("work/sub/s.txt", "s"),
            ("outside/o.txt", "o"),
        ],
    );
    let bad = |app: &App| {
        vec![
            trash(app, &["outside/o.txt"]),
            trash(app, &["work/a.txt", "outside/o.txt"]),
            trash(app, &["work"]),
            renames(app, &[("outside/o.txt", "x.txt")]),
            moves(app, &["work/a.txt"], "outside", false),
            moves(app, &["outside/o.txt"], "work", false),
            // 改名走現有的批次改名：一次只能同一個資料夾。
            renames(app, &[("work/a.txt", "x.txt"), ("work/sub/s.txt", "y.txt")]),
        ]
    };
    for ask in bad(&app) {
        let answer = app.ask(ask.clone());
        assert!(
            matches!(answer, Answer::Error { .. }),
            "{ask:?}: {answer:?}"
        );
    }
    assert!(!asking(&mut app));
    // 整個測試資料夾都允許了：設定資料夾與裝著它的資料夾照樣不行。
    let root = app.sandbox.root.clone();
    app.main.update(&mut app.cx, |m, _| {
        m.settings.remote.folders.push(root);
    });
    switch(&mut app, AiSwitch::Look);
    switch(&mut app, AiSwitch::Look);
    app.sandbox.file("more/m.txt", "m");
    for ask in [
        trash(&app, &[".config/settings.json"]),
        trash(&app, &[".config"]),
        renames(&app, &[(".config/settings.json", "x.json")]),
        moves(&app, &["work/a.txt"], ".config", false),
        moves(&app, &[".config/settings.json"], "work", false),
    ] {
        let answer = app.ask(ask.clone());
        assert!(refused(&answer), "{ask:?}: {answer:?}");
    }
    assert!(!asking(&mut app));
    assert!(app.sandbox.path(".config/settings.json").is_file());
    assert!(app.sandbox.path("work/a.txt").is_file());
    assert!(app.sandbox.path("outside/o.txt").is_file());
    app.close();
}

#[gpui_kit::test]
fn an_unanswered_or_withdrawn_proposal_does_nothing(cx: &mut TestAppContext) {
    let mut app = start(cx, "propose-waiting", &[("work/a.txt", "a")]);
    let ask = |app: &App| trash(app, &["work/a.txt"]);

    // AI 自己取消。
    let ask_now = ask(&app);
    let id = asked(&mut app, ask_now);
    app.job(id, true);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("視窗收掉", |m| m.files.dialog.is_none());

    // 使用者把開關關掉。
    let ask_now = ask(&app);
    let id = asked(&mut app, ask_now);
    switch(&mut app, AiSwitch::Propose);
    app.until("視窗收掉", |m| m.files.dialog.is_none());
    let ask_now = ask(&app);
    let answer = app.ask(ask_now);
    assert!(refused(&answer), "{answer:?}");
    switch(&mut app, AiSwitch::Propose);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);

    // 十分鐘沒回答。
    let ask_now = ask(&app);
    let id = asked(&mut app, ask_now);
    app.cx.executor().advance_clock(Duration::from_secs(601));
    app.step();
    let (status, result) = proposed(&mut app, id);
    assert_eq!(status, JobStatus::Cancelled);
    assert_eq!(result.unchecked_total, 1);
    assert!(!result.notes.is_empty());
    assert!(!asking(&mut app));
    assert!(app.sandbox.path("work/a.txt").is_file());

    // 視窗開著的時候檔案被改了：那一項不做。
    let ask_now = ask(&app);
    let id = asked(&mut app, ask_now);
    app.sandbox.file("work/a.txt", "changed");
    press(&mut app, "ai-ask-ok");
    let (_, result) = proposed(&mut app, id);
    assert_eq!(
        (result.done_total, result.failed_total),
        (0, 1),
        "{result:?}"
    );
    assert_eq!(app.sandbox.read("work/a.txt"), "changed");
    app.close();
}

fn download(app: &App, url: &str, into: &str) -> Ask {
    Ask::DownloadUrl {
        url: url.into(),
        into: app.sandbox.text(into),
    }
}

fn started(engine: &DemoDownloads) -> usize {
    engine
        .commands()
        .iter()
        .filter(|c| matches!(c, Command::Start(_)))
        .count()
}

#[gpui_kit::test]
fn a_url_is_downloaded_only_after_ok(cx: &mut TestAppContext) {
    let engine = Arc::new(DemoDownloads::new(true));
    let sandbox = Sandbox::new("ai-fetch");
    sandbox.file("work/a.txt", "a");
    sandbox.file("outside/o.txt", "o");
    let downloads = Some(engine.clone() as Arc<dyn Downloads>);
    let mut app = App::open_full(cx, sandbox, None, downloads);
    app.remote.follow(app.sandbox.root.join(".config"));
    app.allow();
    let url = "https://example.com/files/a.zip?token=Very-Secret-77";

    // 預設是關的。
    let answer = app.ask(download(&app, url, "work"));
    assert!(refused(&answer), "{answer:?}");
    switch(&mut app, AiSwitch::Fetch);

    for bad in [
        download(&app, url, "outside"),
        download(&app, url, ".config"),
        download(&app, "https://me:pw@example.com/a.zip", "work"),
        download(&app, "ftp://example.com/a.zip", "work"),
    ] {
        let answer = app.ask(bad.clone());
        assert!(
            matches!(answer, Answer::Error { .. }),
            "{bad:?}: {answer:?}"
        );
    }

    let ask_now = download(&app, url, "work");
    let id = asked(&mut app, ask_now);
    assert_eq!(started(&engine), 0, "按確定前什麼都沒送出");
    press(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    assert_eq!(started(&engine), 0);

    let ask_now = download(&app, url, "work");
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    assert_eq!(started(&engine), 1);
    let new = engine
        .commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Start(new) => Some(new),
            _ => None,
        })
        .unwrap();
    assert_eq!(new.url, url);
    assert_eq!(new.folder, app.sandbox.path("work"));
    assert_eq!(new.options, Default::default());
    let mut item = app.main.read_with(&app.cx, |m, _| m.loads.items[0].clone());
    item.state = ItemState::Done;
    item.done = 1234;
    item.file = Some(new.folder.join("a.zip"));
    engine.set(item);
    app.step();
    let info = app.finished(id);
    assert_eq!(info.status, JobStatus::Done, "{info:?}");
    match info.result.as_deref() {
        Some(Answer::Fetched(f)) => {
            assert_eq!(f.size, 1234);
            assert_eq!(f.file, app.sandbox.text("work/a.zip"));
        }
        other => panic!("{other:?}"),
    }

    // AI 取消下載中的：停掉。
    let ask_now = download(&app, url, "work");
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    app.job(id, true);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("停掉下載", |_| {
        engine
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Cancel { .. }))
    });

    // 紀錄只有主機與檔名。
    let log = app.sandbox.read(".config/ai-log.jsonl");
    assert!(log.contains("example.com/a.zip"), "{log}");
    assert!(!log.contains("Very-Secret-77"), "{log}");
    assert!(!log.contains("token"), "{log}");
    app.close();
}

#[gpui_kit::test]
fn the_log_says_whether_the_user_confirmed(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-log",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask_now = trash(&app, &["work/a.txt"]);
    let id = asked(&mut app, ask_now);
    press(&mut app, "dialog-cancel");
    app.finished(id);
    let ask_now = trash(&app, &["work/b.txt"]);
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    app.finished(id);
    let log = app.sandbox.read(".config/ai-log.jsonl");
    let lines: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let seen: Vec<_> = lines
        .iter()
        .map(|l| {
            (
                l["tool"].as_str().unwrap(),
                l["result"].as_str().unwrap(),
                l["confirmed"] == true,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("propose_trash", "cancelled", false),
            ("propose_trash", "done", true)
        ],
        "{log}"
    );
    app.close();
}

#[gpui_kit::test]
fn swaps_and_unusable_names_are_marked_and_only_those_fail(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "propose-bad-names",
        &[
            ("work/a.txt", "a"),
            ("work/b.txt", "b"),
            ("work/c.txt", "c"),
            ("work/d.txt", "d"),
            ("work/e.txt", "e"),
        ],
    );
    let long = format!("{}.txt", "x".repeat(260));
    // a、b 對調；c 的新名稱是保留字；d 太長；e 正常。
    let ask_now = renames(
        &app,
        &[
            ("work/a.txt", "b.txt"),
            ("work/b.txt", "a.txt"),
            ("work/c.txt", "CON.txt"),
            ("work/d.txt", &long),
            ("work/e.txt", "e2.txt"),
        ],
    );
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    let (status, result) = proposed(&mut app, id);
    assert_eq!(status, JobStatus::Done, "{result:?}");
    assert_eq!(
        (result.done_total, result.failed_total),
        (1, 4),
        "{result:?}"
    );
    settle(&mut app);
    assert!(app.sandbox.path("work/e2.txt").is_file());
    assert_eq!(app.sandbox.read("work/a.txt"), "a");

    // 取消勾選讓出名稱的那一項：只有要接手那個名稱的失敗。
    let ask_now = renames(
        &app,
        &[
            ("work/b.txt", "c.txt"),
            ("work/c.txt", "c2.txt"),
            ("work/d.txt", "d2.txt"),
        ],
    );
    let id = asked(&mut app, ask_now);
    untick(&mut app, 1);
    press(&mut app, "ai-ask-ok");
    let (_, result) = proposed(&mut app, id);
    let counts = (
        result.done_total,
        result.failed_total,
        result.unchecked_total,
    );
    assert_eq!(counts, (1, 1, 1), "{result:?}");
    settle(&mut app);
    assert!(app.sandbox.path("work/d2.txt").is_file());

    // 一項都沒勾：「確定」按不下去。
    let ask_now = renames(&app, &[("work/b.txt", "b2.txt")]);
    let id = asked(&mut app, ask_now);
    untick(&mut app, 0);
    press(&mut app, "ai-ask-ok");
    assert!(asking(&mut app));
    press(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    let log = app.sandbox.read(".config/ai-log.jsonl");
    assert!(log.contains("\"result\":\"partial\""), "{log}");
    app.close();
}

#[gpui_kit::test]
fn a_paused_or_unfinished_download_is_said_as_it_is(cx: &mut TestAppContext) {
    let engine = Arc::new(DemoDownloads::new(true));
    let sandbox = Sandbox::new("ai-fetch-pause");
    sandbox.file("work/a.txt", "a");
    let downloads = Some(engine.clone() as Arc<dyn Downloads>);
    let mut app = App::open_full(cx, sandbox, None, downloads);
    app.allow();
    switch(&mut app, AiSwitch::Fetch);
    let ask_now = download(&app, "https://example.com/big.zip", "work");
    let id = asked(&mut app, ask_now);
    press(&mut app, "ai-ask-ok");
    let mut item = app.main.read_with(&app.cx, |m, _| m.loads.items[0].clone());
    item.state = ItemState::Paused;
    engine.set(item);
    app.step();
    let info = app.job(id, false);
    assert_eq!(info.status, JobStatus::WaitingUser, "{info:?}");
    assert!(
        info.message.as_deref().unwrap().contains("暫停"),
        "{info:?}"
    );

    app.main
        .update(&mut app.cx, |m, cx| m.toggle_ai_switch(AiSwitch::Look, cx));
    app.cx
        .update(|window, cx| app.main.update(cx, |m, cx| m.close_downloading(window, cx)));
    // 視窗收掉了，直接向管道問結果。
    let pipe = app.pipe.clone();
    let asking = std::thread::spawn(move || {
        let mut client = super::Client::new(Some(pipe)).unwrap();
        client.assume_running(|| false);
        client.ask(&Ask::Job {
            id,
            cancel: false,
            wait_seconds: None,
            again: false,
        })
    });
    while !asking.is_finished() {
        app.cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let Answer::Job(info) = asking.join().unwrap() else {
        panic!("沒有回工作");
    };
    assert_eq!(info.status, JobStatus::Failed, "{info:?}");
    let said = format!("{:?}", info.result);
    assert!(said.contains("還在下載清單裡"), "{said}");
    assert!(
        !engine
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Cancel { .. })),
        "下載項目不能被取消"
    );
}

#[gpui_kit::test]
fn a_move_into_a_folder_swapped_after_ok_does_nothing(cx: &mut TestAppContext) {
    let mut app = start(cx, "propose-swapped", &[("work/a.txt", "a")]);
    std::fs::create_dir_all(app.sandbox.path("work/to")).unwrap();
    std::fs::create_dir_all(app.sandbox.path("outside")).unwrap();
    let ask_now = moves(&app, &["work/a.txt"], "work/to", false);
    let id = asked(&mut app, ask_now);
    std::fs::remove_dir(app.sandbox.path("work/to")).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(app.sandbox.path("work/to"))
        .arg(app.sandbox.path("outside"))
        .output()
        .unwrap();
    assert!(made.status.success());
    press(&mut app, "ai-ask-ok");
    assert_eq!(app.finished(id).status, JobStatus::Failed);
    settle(&mut app);
    assert!(app.sandbox.path("work/a.txt").is_file());
    assert!(!app.sandbox.path("outside/a.txt").exists());
    std::fs::remove_dir(app.sandbox.path("work/to")).unwrap();
    app.close();
}

fn listed(app: &mut App) -> Vec<fm_core::remote::UndoItem> {
    match app.ask(Ask::UndoList) {
        Answer::Undos(list) => list.items,
        other => panic!("{other:?}"),
    }
}

fn undone(app: &mut App, id: u64) -> fm_core::remote::Undone {
    let info = app.finished(id);
    match info.result.as_deref() {
        Some(Answer::Undone(done)) => done.clone(),
        other => panic!("{:?} {other:?}", info.status),
    }
}

#[gpui_kit::test]
fn the_ai_puts_back_what_it_did_after_the_user_says_ok(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "ai-undo",
        &[("work/a.txt", "a"), ("work/b.txt", "b"), ("work/to/x", "x")],
    );
    let ask = renames(&app, &[("work/a.txt", "A2.txt")]);
    let renamed = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    proposed(&mut app, renamed);
    settle(&mut app);
    let ask = trash(&app, &["work/b.txt"]);
    let trashed = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    proposed(&mut app, trashed);
    settle(&mut app);

    let items = listed(&mut app);
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0].tool, "propose_trash", "新的在前");
    assert!(items.iter().all(|i| i.at_ms.is_some()));

    // 不按確定就不動。
    let ask = Ask::Undo { id: items[0].id };
    let id = asked(&mut app, ask);
    press(&mut app, "dialog-cancel");
    assert!(!undone(&mut app, id).complete);
    assert!(!app.sandbox.path("work/b.txt").exists());

    let ask = Ask::Undo { id: items[0].id };
    let id = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    let done = undone(&mut app, id);
    assert!(done.complete && done.done_total == 1, "{done:?}");
    assert_eq!(app.sandbox.read("work/b.txt"), "b");
    settle(&mut app);

    // 原位置後來又有了同名的：不取代，寫原因。
    app.sandbox.file("work/a.txt", "new one");
    let left = listed(&mut app);
    assert_eq!(left.len(), 1, "復原過的不再列");
    let ask = Ask::Undo { id: left[0].id };
    let id = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    let done = undone(&mut app, id);
    assert!(!done.complete && done.done_total == 0, "{done:?}");
    assert_eq!(done.failed_total, 1, "{done:?}");
    assert!(!done.failed[0].reason.is_empty(), "{done:?}");
    assert_eq!(app.sandbox.read("work/a.txt"), "new one");
    assert_eq!(app.sandbox.read("work/A2.txt"), "a");

    let log = app.sandbox.read(".config/ai-log.jsonl");
    assert!(
        log.contains(r#""tool":"undo""#) && log.contains(r#""undone":"#),
        "{log}"
    );
    app.close();
}

fn plan_of(app: &mut App, id: u64) -> fm_core::ai_plan::PlanReport {
    let info = app.finished(id);
    match info.result.as_deref() {
        Some(Answer::Plan(report)) => report.clone(),
        other => panic!("{:?} {other:?}", info.status),
    }
}

/// 建資料夾、搬兩個進去、其中一個改名、壓縮。
fn tidy(app: &App) -> Ask {
    use fm_core::ai_plan::AskStep;
    let text = |p: &str| app.sandbox.text(p);
    Ask::ProposePlan {
        steps: vec![
            AskStep::NewFolder {
                path: text("work/new"),
            },
            AskStep::Move {
                paths: vec![text("work/a.txt"), text("work/b.txt")],
                into: text("work/new"),
                replace: false,
            },
            AskStep::Rename {
                items: vec![RenameItem {
                    path: text("work/new/a.txt"),
                    name: "c.txt".into(),
                }],
            },
            AskStep::Compress {
                output: text("work/new.zip"),
                sources: vec![text("work/new")],
                replace: false,
            },
        ],
    }
}

fn planned(app: &mut App, ask: Ask) -> u64 {
    let answer = app.ask(ask);
    let id = job_of(&answer).id;
    // 先在背景看壓縮檔裡面有什麼，表才跳出來。
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    assert_eq!(app.job(id, false).status, JobStatus::WaitingUser);
    id
}

fn confirm_plan(app: &mut App) {
    app.arm();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.answer_plan(true, window, cx)));
    app.step();
}

#[gpui_kit::test]
fn one_ok_runs_the_whole_plan_and_each_step_can_be_undone(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-ok", &[("work/a.txt", "a"), ("work/b.txt", "b")]);
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    assert!(!app.sandbox.path("work/new").exists(), "按確定之前不動");
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert!(report.complete, "{report:?}");
    assert_eq!(report.steps_done, 4);
    assert_eq!(app.sandbox.read("work/new/c.txt"), "a");
    assert_eq!(app.sandbox.read("work/new/b.txt"), "b");
    assert!(app.sandbox.path("work/new.zip").is_file());
    settle(&mut app);

    let items = listed(&mut app);
    assert_eq!(items.len(), 4, "{items:?}");
    let ask = Ask::Undo { id: items[1].id };
    let undo_id = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    assert!(undone(&mut app, undo_id).complete);
    assert_eq!(app.sandbox.read("work/new/a.txt"), "a", "改名復原了");
    app.close();
}

#[gpui_kit::test]
fn a_change_after_ok_stops_the_plan_and_says_what_was_not_done(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-stop", &[("work/a.txt", "a"), ("work/b.txt", "b")]);
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    // 視窗開著時別人改了要搬的檔。
    app.sandbox.file("work/b.txt", "somebody else");
    confirm_plan(&mut app);
    let main = app.main.clone();
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let run = app.main.read_with(&app.cx, |m, _| m.ai.plans[0].id);
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.answer_plan_question(run, false, window, cx))
    });
    let report = plan_of(&mut app, id);
    assert!(!report.complete);
    assert_eq!(
        (report.steps_done, report.steps_total),
        (1, 4),
        "{report:?}"
    );
    assert!(report.steps[1].reason.is_some());
    assert_eq!(app.sandbox.read("work/b.txt"), "somebody else");
    assert!(!app.sandbox.path("work/new.zip").exists());
    app.close();
}

#[gpui_kit::test]
fn the_stop_button_leaves_the_rest_undone(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-halt", &[("work/a.txt", "a"), ("work/b.txt", "b")]);
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    app.sandbox.file("work/b.txt", "somebody else");
    confirm_plan(&mut app);
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let main = app.main.clone();
    let run = app.main.read_with(&app.cx, |m, _| m.ai.plans[0].id);
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.stop_plan(run, window, cx)));
    let info = app.finished(id);
    assert_eq!(info.status, JobStatus::Cancelled, "{info:?}");
    let Some(Answer::Plan(report)) = info.result.as_deref() else {
        panic!("{info:?}");
    };
    assert_eq!(report.steps_done, 1);
    assert!(app.sandbox.path("work/b.txt").is_file());
    assert!(!app.sandbox.path("work/new.zip").exists());
    app.close();
}

/// 復原的視窗開著時又排進別的詢問：按確定照樣要做到，紀錄不可以不見。
#[gpui_kit::test]
fn an_undo_is_done_even_with_another_question_queued(cx: &mut TestAppContext) {
    super::DEMO_SHELL.set(true);
    let mut app = start(
        cx,
        "ai-undo-queued",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask = renames(&app, &[("work/a.txt", "A2.txt")]);
    let renamed = asked(&mut app, ask);
    press(&mut app, "ai-ask-ok");
    proposed(&mut app, renamed);
    settle(&mut app);
    let items = listed(&mut app);

    let id = asked(&mut app, Ask::Undo { id: items[0].id });
    // 使用者這邊的視窗（不是 AI 的，關掉前一個就馬上接著跳）。
    let file = app.sandbox.path("work/b.txt");
    let main = app.main.clone();
    app.arm();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.show_holders(file, window, cx)));
    press(&mut app, "ai-ask-ok");
    assert!(undone(&mut app, id).complete);
    assert!(app.sandbox.path("work/a.txt").is_file());
    app.close();
}

fn steps(steps: Vec<fm_core::ai_plan::AskStep>) -> Ask {
    Ask::ProposePlan { steps }
}

fn extract(app: &App, archive: &str, into: &str, replace: bool) -> fm_core::ai_plan::AskStep {
    fm_core::ai_plan::AskStep::Extract {
        archive: app.sandbox.text(archive),
        into: Some(app.sandbox.text(into)),
        replace,
    }
}

fn notes(app: &App, step: usize) -> Option<String> {
    app.main.read_with(&app.cx, |m, _| {
        m.files.dialog.as_ref().and_then(|d| match d {
            Dialog::AiPlan(form) => notes_of(&form.sheet, step, 0).note,
            _ => None,
        })
    })
}

fn answer(app: &mut App, yes: bool) {
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let main = app.main.clone();
    let run = app.main.read_with(&app.cx, |m, _| m.ai.plans[0].id);
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.answer_plan_question(run, yes, window, cx)));
}

/// 解壓縮勾了取代：表上列得出會取代哪些，列了的才取代。
#[gpui_kit::test]
fn extracting_with_replace_names_what_it_replaces(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-replace", &[("work/out/pack/a.txt", "old")]);
    app.sandbox.zip(
        "work/pack.zip",
        None,
        &[("a.txt", "new a"), ("b.txt", "new b")],
    );
    let ask = steps(vec![extract(&app, "work/pack.zip", "work/out", true)]);
    let id = planned(&mut app, ask);
    let note = notes(&app, 0).unwrap();
    assert!(note.contains("a.txt") && !note.contains("b.txt"), "{note}");
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/pack/a.txt"), "new a");
    app.close();
}

/// 表開著時目的地多了同名檔：停下來問，照做是另外取名，一個都不取代。
#[gpui_kit::test]
fn extracting_never_replaces_a_file_the_table_did_not_name(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-extra", &[("work/out/pack/a.txt", "old")]);
    app.sandbox.zip(
        "work/pack.zip",
        None,
        &[("a.txt", "new a"), ("b.txt", "new b")],
    );
    let ask = steps(vec![extract(&app, "work/pack.zip", "work/out", true)]);
    let id = planned(&mut app, ask);
    app.sandbox.file("work/out/pack/b.txt", "mine");
    confirm_plan(&mut app);
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let question = app
        .main
        .read_with(&app.cx, |m, _| {
            m.ai.plans[0].question.as_ref().map(|q| q.0.clone())
        })
        .unwrap();
    assert!(question.contains("整步一個檔都不取代"), "{question}");
    assert!(question.contains("pack (2)"), "{question}");
    answer(&mut app, true);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/pack/b.txt"), "mine");
    assert_eq!(app.sandbox.read("work/out/pack/a.txt"), "old");
    assert_eq!(app.sandbox.read("work/out/pack (2)/a.txt"), "new a");
    app.close();
}

fn question(app: &mut App) -> String {
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let asked = app.main.read_with(&app.cx, |m, _| {
        m.ai.plans[0].question.as_ref().map(|q| q.0.clone())
    });
    asked.unwrap()
}

/// 按確定之後壓縮檔被換掉：停下來問，寫明不取代；照做解的是現在的內容。
#[gpui_kit::test]
fn an_archive_swapped_after_ok_replaces_nothing(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-swapped", &[("work/out/pack/a.txt", "old")]);
    let first = [("a.txt", "new a"), ("b.txt", "new b")];
    app.sandbox.zip("work/pack.zip", None, &first);
    let ask = steps(vec![extract(&app, "work/pack.zip", "work/out", true)]);
    let id = planned(&mut app, ask);
    let other = [("a.txt", "swapped a"), ("c.txt", "swapped c")];
    app.sandbox.zip("work/pack.zip", None, &other);
    confirm_plan(&mut app);
    let said = question(&mut app);
    assert!(
        said.contains("被改過") && said.contains("pack (2)"),
        "{said}"
    );
    assert!(said.contains("整步一個檔都不取代"), "{said}");
    answer(&mut app, true);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/pack/a.txt"), "old");
    assert_eq!(app.sandbox.read("work/out/pack (2)/a.txt"), "swapped a");
    assert_eq!(app.sandbox.read("work/out/pack (2)/c.txt"), "swapped c");
    app.close();
}

/// 按確定之後名稱才被占走：問句寫新名稱，也寫後面哪一步跟著改；照做後面用的是新的那個。
#[gpui_kit::test]
fn a_name_taken_after_ok_is_asked_with_what_follows(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let mut app = start(cx, "plan-taken-late", &[("work/a.txt", "a")]);
    let ask = steps(vec![
        AskStep::Compress {
            output: app.sandbox.text("work/z.zip"),
            sources: vec![app.sandbox.text("work/a.txt")],
            replace: false,
        },
        rename(&app, "work/z.zip", "q.zip"),
    ]);
    let id = planned(&mut app, ask);
    app.sandbox.file("work/z.zip", "somebody else");
    confirm_plan(&mut app);
    let said = question(&mut app);
    assert!(said.contains("已經有「z.zip」"), "{said}");
    assert!(said.contains("存成「z (2).zip」"), "{said}");
    assert!(
        said.contains("第 2 步") && said.matches("z (2).zip").count() == 2,
        "{said}"
    );
    answer(&mut app, true);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/z.zip"), "somebody else");
    assert!(app.sandbox.path("work/q.zip").is_file());
    app.close();
}

/// 要丟的資料夾裡面有檔案後來被改過：先問；停在這裡就沒丟。
#[gpui_kit::test]
fn a_change_inside_a_folder_is_noticed(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-inside", &[("work/dir/in/a.txt", "a")]);
    let id = {
        let ask = steps(vec![bin(&app, "work/dir")]);
        planned(&mut app, ask)
    };
    app.sandbox.file("work/dir/in/a.txt", "edited meanwhile");
    confirm_plan(&mut app);
    let said = question(&mut app);
    assert!(said.contains("dir") && said.contains("改"), "{said}");
    answer(&mut app, false);
    assert_eq!(plan_of(&mut app, id).steps_done, 0);
    assert_eq!(app.sandbox.read("work/dir/in/a.txt"), "edited meanwhile");
    app.close();
}

/// 計畫自己壓的又要解開取代：開表時寫不取代，做到那一步先列出會取代的再問。
#[gpui_kit::test]
fn an_archive_made_by_the_plan_asks_before_it_replaces(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let mut app = start(
        cx,
        "plan-x-made",
        &[
            ("work/a.txt", "new a"),
            ("work/b.txt", "new b"),
            ("work/out/pack/a.txt", "old"),
        ],
    );
    let ask = steps(vec![
        AskStep::Compress {
            output: app.sandbox.text("work/pack.zip"),
            sources: vec![
                app.sandbox.text("work/a.txt"),
                app.sandbox.text("work/b.txt"),
            ],
            replace: false,
        },
        extract(&app, "work/pack.zip", "work/out", true),
    ]);
    let id = planned(&mut app, ask);
    let note = notes(&app, 1).unwrap();
    assert!(note.contains("pack (2)") && note.contains("那時"), "{note}");
    confirm_plan(&mut app);
    let said = question(&mut app);
    assert!(
        said.contains(r"pack\a.txt") && !said.contains("b.txt"),
        "{said}"
    );
    assert_eq!(app.sandbox.read("work/out/pack/a.txt"), "old");
    answer(&mut app, true);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/pack/a.txt"), "new a");
    assert_eq!(app.sandbox.read("work/out/pack/b.txt"), "new b");
    assert!(!app.sandbox.path("work/out/pack (2)").exists());
    app.close();
}

/// 要壓的就是允許資料夾本身：它的上層不在允許名單裡也做得成。
#[gpui_kit::test]
fn an_allowed_folder_itself_can_be_packed(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let files = [("work/a.txt", "a"), ("other/b.txt", "b")];
    let mut app = start(cx, "plan-allowed-itself", &files);
    let other = app.sandbox.path("other");
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.remote.folders.push(other);
        cx.notify();
    });
    switch(&mut app, AiSwitch::Look);
    switch(&mut app, AiSwitch::Look);
    let ask = steps(vec![AskStep::Compress {
        output: app.sandbox.text("work/all.zip"),
        sources: vec![app.sandbox.text("other")],
        replace: false,
    }]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert!(report.complete, "{report:?}");
    assert!(app.sandbox.path("work/all.zip").is_file());
    app.close();
}

/// 前一步剛做出來的壓縮檔，後一步同名壓縮不取代。
#[gpui_kit::test]
fn a_zip_made_by_an_earlier_step_is_not_replaced(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let mut app = start(
        cx,
        "plan-zip-twice",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let zip = |app: &App, from: &str| AskStep::Compress {
        output: app.sandbox.text("work/z.zip"),
        sources: vec![app.sandbox.text(from)],
        replace: true,
    };
    let ask = steps(vec![zip(&app, "work/a.txt"), zip(&app, "work/b.txt")]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert!(app.sandbox.path("work/z.zip").is_file());
    assert!(app.sandbox.path("work/z (2).zip").is_file());
    app.close();
}

fn rename(app: &App, path: &str, name: &str) -> fm_core::ai_plan::AskStep {
    fm_core::ai_plan::AskStep::Rename {
        items: vec![RenameItem {
            path: app.sandbox.text(path),
            name: name.into(),
        }],
    }
}

fn bin(app: &App, path: &str) -> fm_core::ai_plan::AskStep {
    fm_core::ai_plan::AskStep::Trash {
        paths: vec![app.sandbox.text(path)],
    }
}

/// 第 `step` 步第一項現在會不會做。
fn on(app: &App, step: usize) -> bool {
    app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::AiPlan(form)) => form.sheet.on(step, 0),
        _ => panic!("沒有計畫的表"),
    })
}

fn untick_step(app: &mut App, step: usize) {
    app.main
        .update(&mut app.cx, |m, cx| m.toggle_plan_item(step, 0, cx));
}

/// 解壓縮不取代（另外取名）：後面寫原本名稱的指原本的檔案，取消解壓也不影響。
#[gpui_kit::test]
fn after_extracting_under_another_name_the_old_name_means_the_old_file(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-name", &[("work/out/x.txt", "mine")]);
    app.sandbox
        .zip("work/x.zip", None, &[("x.txt", "from zip")]);
    let ask = steps(vec![
        extract(&app, "work/x.zip", "work/out", false),
        rename(&app, "work/out/x.txt", "y.txt"),
    ]);
    let id = planned(&mut app, ask);
    let note = notes(&app, 0).unwrap();
    assert!(note.contains("x (2).txt"), "{note}");
    assert!(notes(&app, 1).unwrap().contains("原本就在"));
    untick_step(&mut app, 0);
    assert!(on(&app, 1));
    untick_step(&mut app, 0);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/y.txt"), "mine");
    assert_eq!(app.sandbox.read("work/out/x (2).txt"), "from zip");
    app.close();
}

/// 本來就叫「x (2).txt」的不是「x.txt」的另名。
#[gpui_kit::test]
fn a_file_really_called_x_2_is_not_taken_for_x(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-two", &[("work/out/x.txt", "mine")]);
    app.sandbox
        .zip("work/x.zip", None, &[("x (2).txt", "other")]);
    let ask = steps(vec![
        extract(&app, "work/x.zip", "work/out", false),
        rename(&app, "work/out/x.txt", "y.txt"),
    ]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/y.txt"), "mine");
    assert_eq!(app.sandbox.read("work/out/x (2).txt"), "other");
    app.close();
}

/// 解壓縮會取代那個檔：後面指解壓出來的，取消解壓就連帶取消。
#[gpui_kit::test]
fn a_step_on_a_file_the_extraction_replaces_goes_with_the_extraction(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-over", &[("work/out/x.txt", "mine")]);
    app.sandbox
        .zip("work/x.zip", None, &[("x.txt", "from zip")]);
    let ask = steps(vec![
        extract(&app, "work/x.zip", "work/out", true),
        bin(&app, "work/out/x.txt"),
    ]);
    let id = planned(&mut app, ask);
    assert!(notes(&app, 1).unwrap().contains("第 1 步"));
    untick_step(&mut app, 0);
    assert!(!on(&app, 1), "原有的檔不可以被丟掉");
    untick_step(&mut app, 0);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert!(!app.sandbox.path("work/out/x.txt").exists());
    app.close();
}

/// 開表時不存在、解壓才做出來：指解壓出來的（包了一層且另外取名的也是）。
#[gpui_kit::test]
fn a_path_only_the_archive_makes_follows_the_folder_it_is_extracted_to(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-x-new", &[("work/out/pack/keep.txt", "mine")]);
    app.sandbox.zip(
        "work/pack.zip",
        None,
        &[("a.txt", "new a"), ("b.txt", "new b")],
    );
    let ask = steps(vec![
        extract(&app, "work/pack.zip", "work/out", false),
        rename(&app, "work/out/pack/b.txt", "c.txt"),
    ]);
    let id = planned(&mut app, ask);
    assert!(notes(&app, 1).unwrap().contains("第 1 步"));
    untick_step(&mut app, 0);
    assert!(!on(&app, 1));
    untick_step(&mut app, 0);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/out/pack (2)/c.txt"), "new b");
    assert_eq!(app.sandbox.read("work/out/pack/keep.txt"), "mine");
    app.close();
}

/// 會被取代的超過五個：表上全部看得到。
#[gpui_kit::test]
fn every_file_that_will_be_replaced_is_named(cx: &mut TestAppContext) {
    let names: Vec<String> = (1..=8).map(|n| format!("f{n}.txt")).collect();
    let mut app = start(cx, "plan-x-many", &[]);
    for name in &names {
        app.sandbox.file(&format!("work/out/pack/{name}"), "old");
    }
    let entries: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "new")).collect();
    app.sandbox.zip("work/pack.zip", None, &entries);
    let ask = steps(vec![extract(&app, "work/pack.zip", "work/out", true)]);
    planned(&mut app, ask);
    let note = notes(&app, 0).unwrap();
    assert!(names.iter().all(|n| note.contains(n.as_str())), "{note}");
    app.close();
}

/// 取消「丟掉舊 zip」：壓縮照樣能做，另外取的名字寫在表上。
#[gpui_kit::test]
fn leaving_out_the_old_zips_removal_lets_the_new_one_take_another_name(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let mut app = start(
        cx,
        "plan-zip-freed",
        &[("work/a.txt", "a"), ("work/z.zip", "old")],
    );
    let ask = steps(vec![
        bin(&app, "work/z.zip"),
        AskStep::Compress {
            output: app.sandbox.text("work/z.zip"),
            sources: vec![app.sandbox.text("work/a.txt")],
            replace: false,
        },
    ]);
    let id = planned(&mut app, ask);
    assert_eq!(notes(&app, 1), None);
    untick_step(&mut app, 0);
    assert!(on(&app, 1));
    let note = notes(&app, 1).unwrap();
    assert!(note.contains("z (2).zip"), "{note}");
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert_eq!(report.steps_done, 1, "{report:?}");
    assert_eq!(app.sandbox.read("work/z.zip"), "old");
    assert!(app.sandbox.path("work/z (2).zip").is_file());
    app.close();
}

/// 計畫自己改了子檔名，下一步改父資料夾名：不停下來問。
#[gpui_kit::test]
fn renaming_a_folder_after_renaming_inside_it_does_not_ask(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-parent", &[("work/dir/a.txt", "a")]);
    let ask = steps(vec![
        rename(&app, "work/dir/a.txt", "b.txt"),
        rename(&app, "work/dir", "dir2"),
    ]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    assert_eq!(app.sandbox.read("work/dir2/b.txt"), "a");
    app.close();
}

/// 搬走照片、丟掉空的資料夾、壓縮目的地：丟掉的那個之後不用在。
#[gpui_kit::test]
fn a_folder_the_plan_itself_removed_does_not_stop_later_steps(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let mut app = start(
        cx,
        "plan-gone",
        &[("work/batch/p.jpg", "p"), ("work/photos/q.jpg", "q")],
    );
    let text = |p: &str| app.sandbox.text(p);
    let ask = steps(vec![
        AskStep::Move {
            paths: vec![text("work/batch/p.jpg")],
            into: text("work/photos"),
            replace: false,
        },
        AskStep::Trash {
            paths: vec![text("work/batch")],
        },
        AskStep::Compress {
            output: text("work/photos.zip"),
            sources: vec![text("work/photos")],
            replace: false,
        },
    ]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert!(report.complete, "{report:?}");
    assert!(app.sandbox.path("work/photos.zip").is_file());
    app.close();
}

/// 計畫停下來問的時候關視窗：照「還在做事」詢問；選停止後關閉，計畫停下並記到做到哪。
#[gpui_kit::test]
fn closing_while_a_plan_is_asking_asks_first_and_then_stops_it(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "plan-close",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    app.sandbox.file("work/b.txt", "somebody else");
    confirm_plan(&mut app);
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let closed = app
        .main
        .update_in(&mut app.cx, |m, window, cx| m.request_close(window, cx));
    assert!(!closed);
    app.step();
    assert!(app.dialog(|d| matches!(d, Dialog::Closing)));
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.close_when_done(true, window, cx)));
    let _ = id;
    // 視窗關掉之後只能推時間，不能再畫。
    let start = std::time::Instant::now();
    while !app.cx.cx.windows().is_empty() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "視窗沒關"
        );
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        app.cx.run_until_parked();
    }
    assert!(!app.sandbox.path("work/new.zip").exists());
    assert_eq!(app.sandbox.read("work/b.txt"), "somebody else");
    let log = app.sandbox.read(".config/ai-log.jsonl");
    let last = log.lines().last().unwrap();
    assert!(
        last.contains(r#""tool":"propose_plan""#) && last.contains(r#""result":"partial""#),
        "{last}"
    );
}

/// 整個計畫只復原一步：紀錄裡那一行還不算已復原；全部復原完才標。
#[gpui_kit::test]
fn undoing_one_step_of_a_plan_does_not_mark_the_whole_plan_undone(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "plan-undo-one",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask = steps(vec![
        rename(&app, "work/a.txt", "c.txt"),
        rename(&app, "work/b.txt", "d.txt"),
    ]);
    let id = planned(&mut app, ask);
    confirm_plan(&mut app);
    assert!(plan_of(&mut app, id).complete);
    let marked = |app: &App| {
        app.sandbox
            .read(".config/ai-log.jsonl")
            .lines()
            .filter(|l| l.contains("\"undone\":"))
            .count()
    };
    // 每一步各記各的：先復原的是最後做的第 2 步。
    for (left, count, step) in [(1, 0, 2), (0, 1, 1)] {
        let entry = listed(&mut app)[0].id;
        let job = asked(&mut app, Ask::Undo { id: entry });
        press(&mut app, "ai-ask-ok");
        undone(&mut app, job);
        settle(&mut app);
        assert_eq!(listed(&mut app).len(), left);
        assert_eq!(marked(&app), count);
        let log = app.sandbox.read(".config/ai-log.jsonl");
        let last = log.lines().last().unwrap();
        let said = format!(r#""undone_step":{step}"#);
        assert!(
            last.contains(&said) && last.contains("undone_plan"),
            "{last}"
        );
    }
    app.close();
}

/// 某一步還在檢查時選「停止後關閉」：計畫結案、視窗關得掉。
#[gpui_kit::test]
fn closing_while_a_step_is_being_checked_ends_the_plan(cx: &mut TestAppContext) {
    let mut app = start(cx, "plan-close-check", &[("work/src/a.txt", "a")]);
    // 檔案多一點，引擎檢查要花一陣子。
    for n in 0..4000 {
        app.sandbox.file(&format!("work/src/{n}.txt"), "x");
    }
    let ask = steps(vec![fm_core::ai_plan::AskStep::Compress {
        output: app.sandbox.text("work/z.zip"),
        sources: vec![app.sandbox.text("work/src")],
        replace: false,
    }]);
    planned(&mut app, ask);
    app.arm();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.answer_plan(true, window, cx)));
    let mut checking = false;
    for _ in 0..50 {
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        checking = app.cx.update(|window, cx| {
            main.update(cx, |m, cx| {
                let found = !m.files.preparing.is_empty();
                if found {
                    m.close_when_done(true, window, cx);
                }
                found
            })
        });
        if checking {
            break;
        }
    }
    assert!(checking, "沒有停在檢查中");
    let start = std::time::Instant::now();
    while !app.cx.cx.windows().is_empty() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "視窗沒關"
        );
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        app.cx.run_until_parked();
    }
    let log = app.sandbox.read(".config/ai-log.jsonl");
    assert!(
        log.lines()
            .any(|l| l.contains(r#""tool":"propose_plan""#) && l.contains("cancelled")),
        "{log}"
    );
}

/// 中間一步做不成：後面不做，前面做完的可以復原。
#[gpui_kit::test]
fn a_failed_step_stops_the_rest_and_the_done_ones_can_be_undone(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt;
    let mut app = start(cx, "plan-fail", &[("work/a.txt", "a"), ("work/b.txt", "b")]);
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    // 別的程式開著要搬的檔、不讓人動（內容沒變）。
    let held: Vec<_> = ["work/a.txt", "work/b.txt"]
        .map(|p| {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(app.sandbox.path(p))
                .unwrap()
        })
        .into();
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    drop(held);
    assert!(!report.complete && report.steps_done == 1, "{report:?}");
    assert!(!app.sandbox.path("work/new.zip").exists());
    settle(&mut app);
    let items = listed(&mut app);
    assert_eq!(items.len(), 1, "{items:?}");
    let undo_id = asked(&mut app, Ask::Undo { id: items[0].id });
    press(&mut app, "ai-ask-ok");
    assert!(undone(&mut app, undo_id).complete);
    assert!(!app.sandbox.path("work/new").exists());
    app.close();
}

/// 10 分鐘沒人回答就算了（推時間，不真的等）：勾選表與停下來問都一樣。
#[gpui_kit::test]
fn a_plan_nobody_answers_gives_up_after_ten_minutes(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        "plan-timeout",
        &[("work/a.txt", "a"), ("work/b.txt", "b")],
    );
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    app.cx.executor().advance_clock(Duration::from_secs(601));
    app.step();
    let info = app.finished(id);
    assert_eq!(info.status, JobStatus::Cancelled, "{info:?}");
    assert!(!app.sandbox.path("work/new").exists());

    app.surface();
    let ask = tidy(&app);
    let id = planned(&mut app, ask);
    app.sandbox.file("work/b.txt", "somebody else");
    confirm_plan(&mut app);
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    app.cx.executor().advance_clock(Duration::from_secs(601));
    let report = plan_of(&mut app, id);
    assert!(!report.complete && report.steps_done == 1, "{report:?}");
    assert!(report.steps[1].reason.is_some(), "{report:?}");
    assert!(!app.sandbox.path("work/new.zip").exists());
    app.close();
}

/// 「硬碟快滿了」第一步要的各磁碟剩多少，`state` 查得到。
#[gpui_kit::test]
fn state_tells_how_much_space_each_drive_has_left(cx: &mut TestAppContext) {
    let mut app = start(cx, "state-drives", &[("work/a.txt", "a")]);
    let started = std::time::Instant::now();
    loop {
        let Answer::State(state) = app.ask(Ask::State) else {
            panic!("應該回狀態");
        };
        if state
            .drives
            .iter()
            .any(|d| d.total > 0 && d.free <= d.total)
        {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{state:?}");
        app.step();
    }
    app.close();
}

fn renamed(app: &App, items: &[(&str, &str)]) -> fm_core::ai_plan::AskStep {
    fm_core::ai_plan::AskStep::Rename {
        items: items
            .iter()
            .map(|(path, name)| RenameItem {
                path: app.sandbox.text(path),
                name: (*name).into(),
            })
            .collect(),
    }
}

/// 按確定時做不成的那一項，之後名稱空出來也不會自己做。
#[gpui_kit::test]
fn a_rename_that_was_off_when_ok_was_pressed_stays_off(cx: &mut TestAppContext) {
    let files = [
        ("work/a.txt", "a"),
        ("work/b.txt", "b"),
        ("work/d.txt", "d"),
    ];
    let mut app = start(cx, "plan-locked", &files);
    let ask = steps(vec![
        bin(&app, "work/a.txt"),
        renamed(&app, &[("work/b.txt", "a.txt"), ("work/d.txt", "e.txt")]),
    ]);
    let id = planned(&mut app, ask);
    untick_step(&mut app, 0);
    assert!(!on(&app, 1));
    std::fs::rename(
        app.sandbox.path("work/a.txt"),
        app.sandbox.path("elsewhere.txt"),
    )
    .unwrap();
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert_eq!(report.steps[1].done.len(), 1, "{report:?}");
    assert_eq!(app.sandbox.read("work/b.txt"), "b");
    assert_eq!(app.sandbox.read("work/e.txt"), "d");
    assert!(!app.sandbox.path("work/a.txt").exists());
    app.close();
}

/// 互相交換名稱：表上寫做不成，同一步其他的照做。
#[gpui_kit::test]
fn swapping_names_is_shown_as_not_done(cx: &mut TestAppContext) {
    let files = [
        ("work/a.txt", "a"),
        ("work/b.txt", "b"),
        ("work/d.txt", "d"),
    ];
    let mut app = start(cx, "plan-swap", &files);
    let swap = [
        ("work/a.txt", "b.txt"),
        ("work/b.txt", "a.txt"),
        ("work/d.txt", "e.txt"),
    ];
    let ask = steps(vec![renamed(&app, &swap)]);
    let id = planned(&mut app, ask);
    let blocked = app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::AiPlan(form)) => notes_of(&form.sheet, 0, 0).blocked,
        _ => None,
    });
    assert!(blocked.unwrap().contains("交換"));
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert_eq!(report.steps[0].done.len(), 1, "{report:?}");
    assert_eq!(app.sandbox.read("work/a.txt"), "a");
    assert_eq!(app.sandbox.read("work/b.txt"), "b");
    assert_eq!(app.sandbox.read("work/e.txt"), "d");
    app.close();
}

/// 換不成名稱：後面丟掉、壓縮都跟著不做，表上寫明；原本的檔都還在。
#[gpui_kit::test]
fn nothing_after_a_swap_touches_the_wrong_file(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let files = [
        ("work/a.txt", "a"),
        ("work/b.txt", "b"),
        ("work/d.txt", "d"),
    ];
    let mut app = start(cx, "plan-after-swap", &files);
    let swap = [("work/a.txt", "b.txt"), ("work/b.txt", "a.txt")];
    let ask = steps(vec![
        renamed(&app, &swap),
        bin(&app, "work/a.txt"),
        AskStep::Compress {
            output: app.sandbox.text("work/z.zip"),
            sources: vec![app.sandbox.text("work/b.txt")],
            replace: false,
        },
        renamed(&app, &[("work/d.txt", "e.txt")]),
    ]);
    let id = planned(&mut app, ask);
    let words = |app: &App, at: usize| {
        app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
            Some(Dialog::AiPlan(form)) => notes_of(&form.sheet, at, 0).blocked,
            _ => None,
        })
    };
    for at in [1, 2] {
        assert!(!on(&app, at));
        assert!(words(&app, at).unwrap().contains("第 1 步有做不成"));
    }
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    let why = report.steps[1].reason.clone().unwrap_or_default();
    assert!(why.contains("第 1 步"), "{report:?}");
    assert_eq!(app.sandbox.read("work/a.txt"), "a");
    assert_eq!(app.sandbox.read("work/b.txt"), "b");
    assert_eq!(app.sandbox.read("work/e.txt"), "d");
    assert!(!app.sandbox.path("work/z.zip").exists());
    app.close();
}

/// 網路位置不能取代（跟平常一樣）：要求取代的壓縮、解壓縮都另外取名，表上寫明原因。
#[gpui_kit::test]
fn replacing_on_a_network_place_saves_under_another_name(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let old = [
        ("share/k.zip", "old"),
        ("share/pack/a.txt", "old"),
        ("work/s.txt", "s"),
    ];
    let mut app = start(cx, "plan-network", &old);
    app.sandbox.zip(
        "work/pack.zip",
        None,
        &[("a.txt", "new a"), ("b.txt", "new b")],
    );
    let share = app.sandbox.text("share");
    let (drive, rest) = share.split_once(":\\").unwrap();
    let share = format!(r"\\localhost\{drive}$\{rest}");
    assert!(std::fs::metadata(&share).is_ok(), "這台機器連不到 {share}");
    app.main.update(&mut app.cx, |m, _| {
        m.settings.remote.folders.push(share.clone().into())
    });
    // 切兩次：設定存好、套用。
    switch(&mut app, AiSwitch::Propose);
    switch(&mut app, AiSwitch::Propose);
    let ask = steps(vec![
        AskStep::Compress {
            output: format!(r"{share}\k.zip"),
            sources: vec![app.sandbox.text("work/s.txt")],
            replace: true,
        },
        AskStep::Extract {
            archive: app.sandbox.text("work/pack.zip"),
            into: Some(share),
            replace: true,
        },
    ]);
    let id = planned(&mut app, ask);
    for (at, name) in ["k (2).zip", "pack (2)"].into_iter().enumerate() {
        let note = notes(&app, at).unwrap();
        assert!(note.contains(name) && note.contains("網路位置"), "{note}");
    }
    confirm_plan(&mut app);
    let report = plan_of(&mut app, id);
    assert!(report.complete, "{report:?}");
    assert_eq!(app.sandbox.read("share/k.zip"), "old");
    assert_eq!(app.sandbox.read("share/pack/a.txt"), "old");
    assert!(app.sandbox.path("share/k (2).zip").is_file());
    assert_eq!(app.sandbox.read("share/pack (2)/a.txt"), "new a");
    app.close();
}
