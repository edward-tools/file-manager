//! AI 提議改名、搬移、丟回收筒與要求下載：真的管道、真的引擎；下載用假的下載清單。

use std::sync::Arc;
use std::time::Duration;

use fm_app::demo::DemoDownloads;
use fm_app::main_view::Dialog;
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
        client.ask(&Ask::Job { id, cancel: false })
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
