//! AI 寫進「啟動」資料夾：跳視窗、按允許才寫。用測試自己建的資料夾代替，不碰真正的。

use std::fs;
use std::sync::Arc;

use fm_app::demo::DemoDownloads;
use fm_app::main_view::Dialog;
use fm_app::main_view::plan_words::notes as notes_of;
use fm_core::ai_job::JobStatus;
use fm_core::download::{Command, Downloads};
use fm_core::remote::{AiSwitch, Answer, Ask, Refusal, RenameItem};
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;

use super::{App, Sandbox, bmp, job_of, refused};

/// 不在允許範圍裡的假「啟動」資料夾。
const OUT: &str = "Start Up Folder";
/// 在允許範圍裡的假「啟動」資料夾（所有使用者那一種）：放來源檔案用。
const ALL: &str = "work/All Users Startup";

fn open(cx: &mut TestAppContext, sandbox: Sandbox, downloads: Option<Arc<dyn Downloads>>) -> App {
    for (folder, all_users) in [(OUT, false), (ALL, true)] {
        fs::create_dir_all(sandbox.path(folder)).unwrap();
        fm_win::keep_out::protect_startup(&sandbox.path(folder), all_users);
    }
    let mut app = App::open_full(cx, sandbox, None, downloads);
    app.remote.follow(app.sandbox.root.join(".config"));
    app.allow();
    for which in [AiSwitch::Propose, AiSwitch::Fetch] {
        app.main
            .update(&mut app.cx, |m, cx| m.toggle_ai_switch(which, cx));
        app.step();
    }
    app
}

/// 問了之後停在視窗；回工作編號。
fn asked(app: &mut App, ask: Ask) -> u64 {
    let answer = app.ask(ask);
    let id = job_of(&answer).id;
    app.until("啟動資料夾的視窗", |m| {
        matches!(m.files.dialog, Some(Dialog::AiAsk(_))) && !m.ai_window_held()
    });
    assert_eq!(app.job(id, false).status, JobStatus::WaitingUser);
    assert!(
        app.cx
            .update(|window, _| window.try_find("ai-ask-startup").is_some()),
        "沒有警告那一行"
    );
    id
}

fn answer(app: &mut App, ask: Ask, yes: bool) -> (JobStatus, Option<Answer>) {
    let id = asked(app, ask);
    app.arm();
    let button = if yes { "ai-ask-ok" } else { "dialog-cancel" };
    app.cx.update(|window, cx| window.click(button, cx));
    app.step();
    let info = app.finished(id);
    (info.status, info.result.map(|r| *r))
}

fn listing(app: &App, folder: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(app.sandbox.path(folder))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 取消：`folder` 一個檔都沒多；允許：正好多出 `added`。
fn both(app: &mut App, ask: Ask, folder: &str, added: &[&str]) {
    let before = listing(app, folder);
    let (status, result) = answer(app, ask.clone(), false);
    assert_eq!(status, JobStatus::Cancelled, "{ask:?}");
    let said = format!("{result:?}");
    assert!(said.contains("沒有允許"), "{ask:?}: {said}");
    assert_eq!(listing(app, folder), before, "{ask:?}");

    let (status, result) = answer(app, ask.clone(), true);
    assert_eq!(status, JobStatus::Done, "{ask:?}: {result:?}");
    let mut want = before;
    want.extend(added.iter().map(|a| (*a).to_string()));
    want.sort();
    assert_eq!(listing(app, folder), want, "{ask:?}: {result:?}");
}

fn extract(app: &App, archive: &str, into: &str) -> Ask {
    Ask::Extract {
        archive: app.sandbox.text(archive),
        into: Some(app.sandbox.text(into)),
        replace: false,
    }
}

fn compress(app: &App, output: &str) -> Ask {
    Ask::Compress {
        output: app.sandbox.text(output),
        sources: vec![app.sandbox.text("work/a.txt")],
        replace: false,
    }
}

#[gpui_kit::test]
fn every_ai_write_into_a_startup_folder_asks_first(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("startup");
    sandbox.file("work/a.txt", "a");
    sandbox.file("work/move me.txt", "m");
    sandbox.zip(
        "work/pack.zip",
        None,
        &[("run.bat", "r"), ("tool/t.txt", "t")],
    );
    let mut app = open(cx, sandbox, None);
    fs::write(app.sandbox.path(&format!("{ALL}/p.bmp")), bmp(4, 2)).unwrap();
    app.sandbox.file(&format!("{ALL}/t.txt"), "中文\r\n");
    fs::write(
        app.sandbox.path(&format!("{ALL}/big.bin")),
        vec![7; 3 << 19],
    )
    .unwrap();
    app.sandbox.file(&format!("{ALL}/old.txt"), "o");

    let ask = extract(&app, "work/pack.zip", OUT);
    both(&mut app, ask, OUT, &["run.bat", "tool"]);
    let ask = compress(&app, &format!("{OUT}/c.zip"));
    both(&mut app, ask, OUT, &["c.zip"]);
    let ask = Ask::Image {
        sources: vec![app.sandbox.text(&format!("{ALL}/p.bmp"))],
        to: Some("png".into()),
        percent: None,
        width: None,
        height: None,
        rotate: None,
        flip: None,
        quality: None,
    };
    both(&mut app, ask, ALL, &["p.png"]);
    let ask = Ask::Encode {
        file: app.sandbox.text(&format!("{ALL}/t.txt")),
        to: "big5".into(),
        from: None,
        newline: None,
    };
    let before = listing(&app, ALL);
    let (status, _) = answer(&mut app, ask.clone(), false);
    assert_eq!(status, JobStatus::Cancelled);
    assert_eq!(listing(&app, ALL), before);
    assert_eq!(answer(&mut app, ask, true).0, JobStatus::Done);
    assert_eq!(listing(&app, ALL).len(), before.len() + 1);
    let ask = Ask::Split {
        file: app.sandbox.text(&format!("{ALL}/big.bin")),
        mb: 1,
    };
    both(
        &mut app,
        ask,
        ALL,
        &["big.bin.001", "big.bin.002", "big.bin.sha256"],
    );
    fs::remove_file(app.sandbox.path(&format!("{ALL}/big.bin"))).unwrap();
    let ask = Ask::Join {
        file: app.sandbox.text(&format!("{ALL}/big.bin.001")),
    };
    both(&mut app, ask, ALL, &["big.bin"]);

    let ask = Ask::ProposeRename {
        items: vec![RenameItem {
            path: app.sandbox.text(&format!("{ALL}/old.txt")),
            name: "new.bat".into(),
        }],
    };
    let (status, _) = answer(&mut app, ask.clone(), false);
    assert_eq!(status, JobStatus::Cancelled);
    assert!(app.sandbox.path(&format!("{ALL}/old.txt")).exists());
    assert_eq!(answer(&mut app, ask, true).0, JobStatus::Done);
    assert!(app.sandbox.path(&format!("{ALL}/new.bat")).exists());
    let ask = Ask::ProposeMove {
        paths: vec![app.sandbox.text("work/move me.txt")],
        into: app.sandbox.text(OUT),
        replace: false,
    };
    both(&mut app, ask, OUT, &["move me.txt"]);
    assert!(!app.sandbox.path("work/move me.txt").exists());

    // 紀錄寫得出有問過、允許或取消。
    let log = app.sandbox.read(".config/ai-log.jsonl");
    let startup: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("\"startup\":true"))
        .collect();
    for tool in ["extract", "compress", "image", "propose_move"] {
        let of: Vec<&&str> = startup
            .iter()
            .filter(|l| l.contains(&format!("\"{tool}\"")))
            .collect();
        assert!(
            of.iter().any(|l| l.contains("\"confirmed\":false")),
            "{log}"
        );
        assert!(of.iter().any(|l| l.contains("\"confirmed\":true")), "{log}");
    }
    app.close();
}

#[gpui_kit::test]
fn a_url_saved_into_startup_keeps_the_name_shown(cx: &mut TestAppContext) {
    let engine = Arc::new(DemoDownloads::new(true));
    let sandbox = Sandbox::new("startup-fetch");
    sandbox.file("work/a.txt", "a");
    let mut app = open(cx, sandbox, Some(engine.clone() as Arc<dyn Downloads>));
    let into = app.sandbox.text(OUT);
    let ask = |url: &str| Ask::DownloadUrl {
        url: url.into(),
        into: into.clone(),
    };
    let started = || {
        engine
            .commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::Start(new) => Some(new),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let nameless = app.ask(ask("https://example.com/"));
    assert!(matches!(nameless, Answer::Error { .. }), "{nameless:?}");

    let (status, _) = answer(&mut app, ask("https://example.com/f/run.exe?k=1"), false);
    assert_eq!(status, JobStatus::Cancelled);
    assert!(started().is_empty());

    let id = asked(&mut app, ask("https://example.com/f/run.exe"));
    app.arm();
    app.cx.update(|window, cx| window.click("ai-ask-ok", cx));
    app.step();
    let new = started().pop().unwrap();
    let ai = new.ai.as_ref().unwrap();
    assert_eq!(ai.forced_name(), Some("run.exe"));
    assert_eq!(ai.folder, app.sandbox.path(OUT));
    assert_eq!(new.folder, app.sandbox.path(OUT));
    app.job(id, true);
    app.close();
}

#[gpui_kit::test]
fn links_ask_too_and_the_rest_is_still_refused_without_a_window(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("startup-refuse");
    sandbox.file("work/a.txt", "a");
    sandbox.zip("work/sneaky.zip", None, &[("All Users Startup/x.bat", "x")]);
    let mut app = open(cx, sandbox, None);
    app.sandbox.file(&format!("{ALL}/keep.txt"), "k");
    fs::create_dir_all(app.sandbox.path("work/guarded")).unwrap();
    fm_win::keep_out::protect(&app.sandbox.path("work/guarded"));

    // 接合點與短檔名通到啟動資料夾：一樣問。
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(app.sandbox.path("work/link"))
        .arg(app.sandbox.path(OUT))
        .output()
        .unwrap();
    assert!(made.status.success());
    let mut ways = vec!["work/link/j.zip".to_string()];
    // 磁碟沒開短檔名時這個名稱不存在，也就寫不到那裡。
    if app.sandbox.path("STARTU~1").exists() {
        ways.push("STARTU~1/s.zip".into());
    }
    for output in ways {
        let ask = compress(&app, &output);
        let (status, _) = answer(&mut app, ask, false);
        assert_eq!(status, JobStatus::Cancelled, "{output}");
        assert!(listing(&app, OUT).is_empty(), "{output}");
    }
    fs::remove_dir(app.sandbox.path("work/link")).unwrap();

    let all = app.sandbox.text(ALL);
    for ask in [
        compress(&app, "work/guarded/g.zip"),
        compress(&app, "outside/o.zip"),
        Ask::ProposeTrash {
            paths: vec![app.sandbox.text(&format!("{ALL}/keep.txt"))],
        },
        Ask::ProposeMove {
            paths: vec![app.sandbox.text(&format!("{ALL}/keep.txt"))],
            into: app.sandbox.text("work"),
            replace: false,
        },
        Ask::ProposeMove {
            paths: vec![all.clone()],
            into: app.sandbox.text(OUT),
            replace: false,
        },
        Ask::ProposeRename {
            items: vec![RenameItem {
                path: all,
                name: "gone".into(),
            }],
        },
    ] {
        let answer = app.ask(ask.clone());
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{ask:?}: {answer:?}");
        assert!(!app.dialog(|d| matches!(d, Dialog::AiAsk(_))), "{ask:?}");
    }
    // 解壓縮到別處、裡面的項目會跑進啟動資料夾：不問，那一項不做。
    let ask = extract(&app, "work/sneaky.zip", "work");
    let answer = app.ask(ask);
    assert!(!app.dialog(|d| matches!(d, Dialog::AiAsk(_))));
    assert_eq!(listing(&app, ALL), ["keep.txt"], "{answer:?}");

    // AI 寫入的開關關著：照舊拒絕，不問。
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Create, cx)
    });
    app.step();
    let ask = compress(&app, &format!("{OUT}/off.zip"));
    let answer = app.ask(ask);
    assert_eq!(refused(&answer), Refusal::NotAllowed, "{answer:?}");
    assert!(!app.dialog(|d| matches!(d, Dialog::AiAsk(_))));
    app.close();
}

#[gpui_kit::test]
fn split_lists_the_real_names_when_the_base_name_is_taken(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("startup-split");
    let mut app = open(cx, sandbox, None);
    // 已經有一組同名分割片：新的一組整組改名，視窗上列的就是改過的名字。
    app.sandbox.file(&format!("{ALL}/big.bin.001"), "old");
    fs::write(
        app.sandbox.path(&format!("{ALL}/big.bin")),
        vec![7; 3 << 19],
    )
    .unwrap();
    let ask = Ask::Split {
        file: app.sandbox.text(&format!("{ALL}/big.bin")),
        mb: 1,
    };
    both(
        &mut app,
        ask,
        ALL,
        &["big (2).bin.001", "big (2).bin.002", "big (2).bin.sha256"],
    );
    app.close();
}

/// 清單讀不完整（要密碼才看得到檔名）的壓縮檔：列不出會多什麼，不准解到「啟動」資料夾。
#[gpui_kit::test]
fn an_archive_that_cannot_be_listed_is_refused(cx: &mut TestAppContext) {
    use fm_core::archive::{Compress, Level, PackFormat, Secret};
    use fm_core::ops::{FileOps as _, OpEvent, Request, Target};

    let sandbox = Sandbox::new("startup-locked");
    sandbox.file("work/a.txt", "a");
    let mut app = open(cx, sandbox, None);
    let request = Request::Compress(Compress {
        items: vec![Target {
            path: app.sandbox.path("work/a.txt"),
            id: None,
        }],
        into: app.sandbox.path("work"),
        name: "locked.7z".into(),
        format: PackFormat::SevenZ,
        level: Level::Normal,
        password: Some(Secret::new("pw-91")),
        replace: false,
    });
    let plan = app
        .engine
        .prepare(request)
        .recv_blocking()
        .unwrap()
        .unwrap();
    let job = app.engine.start(plan, Vec::new());
    while !matches!(job.events.recv_blocking().unwrap(), OpEvent::Finished(_)) {}
    assert!(app.sandbox.path("work/locked.7z").is_file());

    let answer = app.ask(extract(&app, "work/locked.7z", OUT));
    assert!(
        matches!(&answer, Answer::Error { message, .. } if message.contains("看不到壓縮檔裡有什麼")),
        "{answer:?}"
    );
    assert!(listing(&app, OUT).is_empty());
    app.close();
}

#[gpui_kit::test]
fn a_taken_download_name_is_listed_already_numbered(cx: &mut TestAppContext) {
    let engine = Arc::new(DemoDownloads::new(true));
    let sandbox = Sandbox::new("startup-taken");
    let mut app = open(cx, sandbox, Some(engine.clone() as Arc<dyn Downloads>));
    app.sandbox.file(&format!("{OUT}/tool.exe"), "old");
    let ask = Ask::DownloadUrl {
        url: "https://example.com/tool.exe".into(),
        into: app.sandbox.text(OUT),
    };
    asked(&mut app, ask);
    app.arm();
    app.cx.update(|window, cx| window.click("ai-ask-ok", cx));
    app.step();
    let names: Vec<_> = engine
        .commands()
        .iter()
        .filter_map(|c| match c {
            Command::Start(new) => new.ai.as_ref()?.forced_name().map(str::to_owned),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["tool (1).exe"]);
}

#[gpui_kit::test]
fn a_plan_that_writes_into_startup_says_so_and_one_ok_allows_the_listed_ones(
    cx: &mut TestAppContext,
) {
    use fm_core::ai_plan::AskStep;

    let sandbox = Sandbox::new("startup-plan");
    for name in ["a", "m", "left"] {
        sandbox.file(&format!("work/{name}.txt"), name);
    }
    sandbox.zip(
        "work/pack.zip",
        None,
        &[("run.bat", "r"), ("tool/t.txt", "t")],
    );
    let mut app = open(cx, sandbox, None);
    let text = |app: &App, p: &str| app.sandbox.text(p);
    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::NewFolder {
                path: text(&app, &format!("{OUT}/sub")),
            },
            AskStep::Move {
                paths: vec![text(&app, "work/m.txt"), text(&app, "work/left.txt")],
                into: text(&app, &format!("{OUT}/sub")),
                replace: false,
            },
            AskStep::Compress {
                output: text(&app, &format!("{OUT}/c.zip")),
                sources: vec![text(&app, "work/a.txt")],
                replace: false,
            },
            AskStep::Extract {
                archive: text(&app, "work/pack.zip"),
                into: Some(text(&app, OUT)),
                replace: false,
            },
        ],
    };
    let planned = |app: &mut App| {
        let answer = app.ask(ask.clone());
        let job = job_of(&answer);
        let id = job.id;
        app.until("計畫的表", |m| {
            matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
        });
        for step in 0_usize..4 {
            assert!(
                app.cx
                    .update(|window, _| window.try_find(("plan-startup", step)).is_some()),
                "第 {step} 步沒有提醒"
            );
        }
        id
    };

    let id = planned(&mut app);
    app.arm();
    app.cx
        .update(|window, cx| window.click("dialog-cancel", cx));
    app.step();
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    assert!(listing(&app, OUT).is_empty());

    let id = planned(&mut app);
    // 第二步的第二個不勾：它不搬，也不在允許的名單裡。
    app.main
        .update(&mut app.cx, |m, cx| m.toggle_plan_item(1, 1, cx));
    app.arm();
    app.cx.update(|window, cx| window.click("plan-ok", cx));
    app.step();
    let info = app.finished(id);
    let report = match info.result.as_deref() {
        Some(Answer::Plan(report)) => report.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(report.steps_done, 4, "{report:?}");
    assert_eq!(listing(&app, OUT), ["c.zip", "run.bat", "sub", "tool"]);
    assert_eq!(listing(&app, &format!("{OUT}/sub")), ["m.txt"]);
    assert!(app.sandbox.path("work/left.txt").is_file());
    app.close();
}

/// 「啟動」裡已經有同名的：表上寫明會取代哪個、另外取什麼名字，做出來的就是那些。
#[gpui_kit::test]
fn a_plan_into_a_taken_startup_folder_writes_only_what_the_table_says(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;

    let sandbox = Sandbox::new("startup-plan-taken");
    sandbox.file("work/a.txt", "a");
    sandbox.zip("work/pack.zip", None, &[("run.bat", "new"), ("t.txt", "t")]);
    let mut app = open(cx, sandbox, None);
    app.sandbox.file(&format!("{OUT}/run.bat"), "old");
    app.sandbox.file(&format!("{OUT}/c.zip"), "old zip");
    let text = |p: &str| app.sandbox.text(p);
    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::Compress {
                output: text(&format!("{OUT}/c.zip")),
                sources: vec![text("work/a.txt")],
                replace: false,
            },
            AskStep::Extract {
                archive: text("work/pack.zip"),
                into: Some(text(OUT)),
                replace: true,
            },
        ],
    };
    let id = job_of(&app.ask(ask)).id;
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    let notes: Vec<String> = app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::AiPlan(form)) => (0..2)
            .map(|at| notes_of(&form.sheet, at, 0).note.unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    });
    assert!(notes[0].contains("c (2).zip"), "{notes:?}");
    assert!(notes[1].contains("run.bat"), "{notes:?}");
    app.arm();
    app.cx.update(|window, cx| window.click("plan-ok", cx));
    app.step();
    let info = app.finished(id);
    let report = match info.result.as_deref() {
        Some(Answer::Plan(report)) => report.clone(),
        other => panic!("{other:?}"),
    };
    assert!(report.complete, "{report:?}");
    assert_eq!(
        listing(&app, OUT),
        ["c (2).zip", "c.zip", "run.bat", "t.txt"]
    );
    assert_eq!(app.sandbox.read(&format!("{OUT}/c.zip")), "old zip");
    assert_eq!(app.sandbox.read(&format!("{OUT}/run.bat")), "new");
    app.close();
}
