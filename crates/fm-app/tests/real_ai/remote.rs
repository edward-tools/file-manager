//! AI 操作遠端連線：要求從管道進來、經真的畫面做完；遠端是只在記憶體裡的 `DemoServers`。

use std::thread::JoinHandle;

use fm_ai::mcp;
use fm_app::demo::DemoServers;
use fm_core::net::{
    Command as Net, Decision, Event, FailKind, ItemReport, ItemState, Protocol, RemoteKind, Site,
    Work,
};
use fm_core::remote::{AiSwitch, RemotePage, SiteAdded, SiteView, Transferred};
use fm_core::settings::Store;

use super::*;

const NOTHING: &str = "沒有";

fn open(cx: &mut TestAppContext, name: &str, instant: bool) -> (App, Arc<DemoServers>) {
    let sandbox = Sandbox::new(name);
    sandbox.file("work/a.txt", "a");
    sandbox.file("work/b.txt", "b");
    sandbox.file("work/dir/inner.txt", "inner");
    sandbox.file("outside/secret.txt", NOTHING);
    let servers = Arc::new(DemoServers::new(instant));
    let mut app = App::open_with(cx, sandbox, Some(servers.clone()));
    app.allow();
    (app, servers)
}

fn add(name: &str, host: &str) -> Ask {
    Ask::RemoteAdd {
        name: name.into(),
        host: host.into(),
        user: "demo".into(),
        port: None,
        protocol: Some("sftp".into()),
        key: None,
        agent: false,
        start: None,
        direct: false,
    }
}

pub(super) fn add_agent(name: &str, host: &str) -> Ask {
    let Ask::RemoteAdd {
        name, host, user, ..
    } = add(name, host)
    else {
        unreachable!()
    };
    Ask::RemoteAdd {
        name,
        host,
        user,
        port: None,
        protocol: Some("sftp".into()),
        key: None,
        agent: true,
        start: None,
        direct: false,
    }
}

fn list(connection: &str) -> Ask {
    Ask::RemoteList {
        connection: connection.into(),
        folder: None,
        offset: 0,
    }
}

fn added(answer: Answer) -> SiteAdded {
    match answer {
        Answer::Added(added) => added,
        other => panic!("{other:?}"),
    }
}

/// 加一筆，並當作使用者已經看過（第一次使用的詢問另外測）。
pub(super) fn allowed(app: &mut App, ask: Ask) -> SiteAdded {
    let added = added(app.ask(ask));
    let id = added.site.id.clone();
    other_window(app, |sites| {
        for site in sites.iter_mut().filter(|s| s.id == id) {
            site.ai_added = false;
        }
    });
    added
}

fn sites(app: &mut App) -> Vec<SiteView> {
    match app.ask(Ask::RemoteSites) {
        Answer::Sites(list) => list.sites,
        other => panic!("{other:?}"),
    }
}

fn page(answer: Answer) -> RemotePage {
    match answer {
        Answer::Remote(page) => page,
        other => panic!("{other:?}"),
    }
}

fn transferred(answer: Answer) -> Transferred {
    match answer {
        Answer::Transferred(done) => done,
        other => panic!("{other:?}"),
    }
}

fn message(answer: &Answer) -> &str {
    match answer {
        Answer::Error { message, .. } => message,
        other => panic!("{other:?}"),
    }
}

fn result(info: JobInfo) -> Answer {
    *info.result.expect("沒有結果")
}

fn ask_dialog(app: &mut App) -> Option<bool> {
    app.surface();
    app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::Ask(form)) => Some(form.ai),
        _ => None,
    })
}

fn click(app: &mut App, id: &'static str) {
    app.arm();
    app.cx.update(|window, cx| window.click(id, cx));
    app.step();
}

fn has(app: &mut App, id: &'static str) -> bool {
    app.cx.update(|window, _| window.try_find(id).is_some())
}

fn location(app: &mut App) -> Location {
    app.main
        .read_with(&app.cx, |m, _| m.ws.pane().location.clone())
}

/// 在別的執行緒問，畫面照跑，直到 `until` 成立（回答還沒來）。
fn begin(app: &mut App, ask: Ask, until: impl Fn(&mut App) -> bool) -> JoinHandle<Answer> {
    let pipe = app.pipe.clone();
    let asked = thread::spawn(move || {
        let mut client = Client::new(Some(pipe)).unwrap();
        client.assume_running(|| false);
        client.ask(&ask)
    });
    let start = Instant::now();
    while !until(app) {
        assert!(start.elapsed() < Duration::from_secs(30), "等不到");
        assert!(!asked.is_finished(), "提早回覆了");
        app.step();
    }
    asked
}

fn join(app: &mut App, asked: JoinHandle<Answer>) -> Answer {
    let start = Instant::now();
    while !asked.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(60), "沒有回覆");
        app.step();
    }
    asked.join().unwrap()
}

fn prepared(servers: &DemoServers) -> Vec<Work> {
    servers
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Net::Prepare { work, .. } => Some(work),
            _ => None,
        })
        .collect()
}

fn decisions(servers: &DemoServers) -> Vec<Vec<Decision>> {
    servers
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Net::Start { decisions, .. } => Some(decisions),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn a_connection_is_added_once_and_the_user_confirms_the_host(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-add", true);
    assert!(sites(&mut app).is_empty());
    let first = allowed(&mut app, add_agent("NAS", "new.example"));
    assert!(!first.existed);
    assert_eq!((first.site.port, first.site.login.as_str()), (22, "agent"));
    let before = location(&mut app);

    // 第一次連：AI 收到在等使用者，視窗多一行「AI 要求連線」。
    let waiting = app.ask(list("NAS"));
    let job = job_of(&waiting);
    assert_eq!(job.status, JobStatus::WaitingUser);
    assert_eq!(ask_dialog(&mut app), Some(true));
    assert!(has(&mut app, "ask-ai"));
    let id = job.id;
    click(&mut app, "ask-trust");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Done);
    let found = page(result(done));
    assert_eq!(found.folder, "/home/demo");
    assert_eq!(found.site.id, first.site.id);
    // 資料夾在前；讀不出名稱的不列，數量寫在 note。
    assert_eq!(found.entries[0].kind, RemoteKind::Folder);
    assert!(
        found
            .entries
            .iter()
            .all(|e| e.path.starts_with("/home/demo/"))
    );
    assert_eq!(found.total as usize, found.entries.len());
    assert!(found.note.unwrap().contains("1 個"));
    assert_eq!(location(&mut app), before, "使用者的分頁沒有被切走");

    // 主機、埠、帳號、類型都一樣再加一次（名稱不同）：回原本那筆。
    let again = allowed(
        &mut app,
        Ask::RemoteAdd {
            name: "另一個名字".into(),
            host: "NEW.example".into(),
            user: "demo".into(),
            port: None,
            protocol: Some("sftp".into()),
            key: None,
            agent: true,
            start: None,
            direct: false,
        },
    );
    assert!(again.existed);
    assert_eq!(again.site.id, first.site.id);
    let all = sites(&mut app);
    assert_eq!(all.len(), 1);
    assert!(all[0].connected);

    // 類型寫不對、名稱找不到。
    let mut wrong = add("錯", "x.example");
    if let Ask::RemoteAdd { protocol, .. } = &mut wrong {
        *protocol = Some("http".into());
    }
    assert_eq!(refused(&app.ask(wrong)), Refusal::BadRequest);
    let missing = app.ask(list("沒有這個"));
    assert_eq!(refused(&missing), Refusal::BadRequest);
    assert!(message(&missing).contains("remote_sites"));
    // 兩筆同名：請改用 id。
    allowed(&mut app, add_agent("NAS", "other.example"));
    let twice = app.ask(list("NAS"));
    assert!(message(&twice).contains("id"), "{twice:?}");
    assert_eq!(page(app.ask(list(&first.site.id))).site.id, first.site.id);
    app.close();
}

#[gpui_kit::test]
fn a_password_is_typed_in_the_window_and_cancel_ends_the_job(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-password", true);
    let site = allowed(&mut app, add("密碼", "pass.example")).site;
    assert_eq!(site.login, "password");
    let waiting = app.ask(list("密碼"));
    let id = job_of(&waiting).id;
    app.surface();
    app.main.update_in(&mut app.cx, |m, window, cx| {
        let Some(Dialog::Ask(form)) = &m.files.dialog else {
            panic!("沒有詢問視窗");
        };
        assert!(form.ai);
        let input = form.inputs[0].clone();
        input.update(cx, |input, cx| input.set_value(PASSWORD, window, cx));
        m.answer_secrets(window, cx);
    });
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Done, "{done:?}");
    page(result(done));
    let all = sites(&mut app);
    app.said.push(format!("{all:?}"));
    app.no_password_anywhere();

    // 使用者按取消 → 工作取消。
    allowed(&mut app, add("取消", "pass2.example"));
    let waiting = app.ask(list("取消"));
    let id = job_of(&waiting).id;
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);

    // AI 自己取消：詢問視窗一起收掉。
    let waiting = app.ask(list("取消"));
    let id = job_of(&waiting).id;
    assert_eq!(ask_dialog(&mut app), Some(true));
    assert_eq!(app.job(id, true).status, JobStatus::Cancelled);
    app.until("詢問視窗收掉", |m| m.files.dialog.is_none());

    // 連不上、身分變了：工作有結果，不會一直在做。
    allowed(&mut app, add_agent("離線", "offline.example"));
    let offline = app.ask(list("離線"));
    assert_eq!(refused(&offline), Refusal::Failed);
    assert!(message(&offline).contains("連不上"));
    allowed(&mut app, add_agent("換了", "changed.example"));
    let changed = app.ask(list("換了"));
    assert!(message(&changed).contains("身分"), "{changed:?}");
    assert!(app.dialog(|d| matches!(d, Dialog::Identity { .. })));

    // 使用者開著別的視窗：AI 的列出照做。
    allowed(&mut app, add_agent("開著", "open.example"));
    page(app.ask(list("開著")));
    assert!(app.dialog(|d| matches!(d, Dialog::Identity { .. })));
    app.close();
}

#[gpui_kit::test]
fn download_and_upload_stay_inside_the_allowed_folders(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-transfer", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let work = app.sandbox.text("work");
    let download = |into: String| Ask::RemoteDownload {
        connection: "站".into(),
        paths: vec![
            "/home/demo/報告.pdf".into(),
            "/home/demo/文件".into(),
            "/home/demo/沒有這個".into(),
        ],
        into,
    };
    let outside = app.ask(download(app.sandbox.text("outside")));
    assert_eq!(refused(&outside), Refusal::NotAllowed);
    let upload = |sources: Vec<String>| Ask::RemoteUpload {
        connection: "站".into(),
        sources,
        into: "/home/demo/備份".into(),
        replace: false,
    };
    let secret = app.sandbox.text("outside/secret.txt");
    let inside = app.sandbox.text("work/a.txt");
    let outside = app.ask(upload(vec![inside.clone(), secret]));
    assert_eq!(refused(&outside), Refusal::NotAllowed);
    assert!(prepared(&servers).is_empty());

    let done = transferred(app.ask(download(work.clone())));
    let works = prepared(&servers);
    let Work::Download { items, into } = &works[0] else {
        panic!("{works:?}");
    };
    assert_eq!(into.to_str().unwrap(), work);
    let kinds: Vec<RemoteKind> = items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [RemoteKind::File, RemoteKind::Folder]);
    // 同名（示範裡的報告.pdf）一律另外取名。
    assert_eq!(decisions(&servers), [vec![Decision::KeepBoth]]);
    assert_eq!(done.outputs_total, 2);
    assert_eq!(done.failed_total, 1);
    assert_eq!(done.failed[0].path, "/home/demo/沒有這個");
    assert!(!done.complete);

    let sources = vec![inside, app.sandbox.text("work/dir")];
    let first = transferred(app.ask(upload(sources.clone())));
    assert!(first.complete, "{first:?}");
    assert_eq!(
        first.outputs,
        ["/home/demo/備份/a.txt", "/home/demo/備份/dir"]
    );
    let second = transferred(app.ask(upload(sources.clone())));
    assert_eq!(second.skipped, sources);
    assert!(second.outputs.is_empty() && !second.complete);
    assert_eq!(
        decisions(&servers).last().unwrap(),
        &[Decision::Skip, Decision::Skip]
    );
    // 遠端資料夾不存在：示範引擎的檢查不管這個，這裡只看失敗時工作有結果。
    servers.fail_next_prepare();
    let failed = app.ask(upload(sources));
    assert_eq!(refused(&failed), Refusal::Failed);
    app.close();
}

#[gpui_kit::test]
fn a_transfer_shows_progress_and_can_be_cancelled(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-cancel", false);
    allowed(&mut app, add_agent("站", "open.example"));
    let before = location(&mut app);
    let big = |app: &App| Ask::RemoteDownload {
        connection: "站".into(),
        paths: vec!["/home/demo/旅行影片.mp4".into()],
        into: app.sandbox.text("work"),
    };
    let moving = |app: &mut App| {
        app.main.read_with(&app.cx, |m, _| {
            m.ai_remote_jobs()
                .iter()
                .any(|j| j.info().progress.is_some_and(|p| p.bytes_done > 0))
        })
    };
    // 傳輸清單上的「取消」。
    let ask = big(&app);
    let asked = begin(&mut app, ask, moving);
    let id = app.main.read_with(&app.cx, |m, _| m.ai_remote_jobs()[0].id);
    app.cx.update(|window, cx| {
        window.click(("cancel-ai-transfer", id as usize), cx);
    });
    let answer = join(&mut app, asked);
    let info = job_of(&answer);
    assert_eq!(info.status, JobStatus::Cancelled, "{info:?}");
    assert_eq!(location(&mut app), before);

    // 「AI 連線」關掉：進行中的停，引擎收到取消。
    let ask = big(&app);
    let asked = begin(&mut app, ask, moving);
    let cancels = |servers: &DemoServers| {
        servers
            .commands()
            .iter()
            .filter(|c| matches!(c, Net::Cancel { .. }))
            .count()
    };
    let had = cancels(&servers);
    app.main
        .update(&mut app.cx, |m, cx| m.set_ai_enabled(false, cx));
    app.until("引擎收到取消", |m| m.ai_remote_jobs().is_empty());
    assert!(cancels(&servers) > had);
    join(&mut app, asked);
    app.close();
}

#[gpui_kit::test]
fn state_describes_a_remote_tab(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-state", true);
    let open_one = allowed(&mut app, add_agent("站", "open.example")).site;
    let slow = allowed(&mut app, add_agent("慢", "slow.example")).site;
    let state = |app: &mut App| match app.ask(Ask::State) {
        Answer::State(state) => state,
        other => panic!("{other:?}"),
    };
    // 還不知道位置。
    let id = slow.id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.step();
    let pane = state(&mut app).tabs[0].panes[0].clone();
    let remote = pane.remote.unwrap();
    assert_eq!((pane.folder, remote.path), (None, None));
    assert_eq!(remote.name.as_deref(), Some("慢"));

    let id = open_one.id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    app.main.update(&mut app.cx, |m, cx| m.select_all(cx));
    app.step();
    let pane = state(&mut app).tabs[0].panes[0].clone();
    let remote = pane.remote.clone().unwrap();
    assert_eq!(remote.id, open_one.id);
    assert_eq!(remote.path.as_deref(), Some("/home/demo"));
    assert!(pane.selected.contains(&"/home/demo/報告.pdf".to_owned()));
    // 名稱讀不出來的那一項給不了路徑。
    assert!(pane.selected_partial);
    assert_eq!(pane.selected_outside, 0);

    // 只關下載：名稱與 id 照給，選取與「沒給完」都不透露。
    set_switch(&mut app, AiSwitch::Download);
    let pane = state(&mut app).tabs[0].panes[0].clone();
    assert!(!pane.selected_partial);
    assert!(pane.selected.is_empty());
    let remote = pane.remote.unwrap();
    assert_eq!(
        (remote.id.as_str(), remote.path),
        (open_one.id.as_str(), None)
    );
    assert_eq!(remote.name.as_deref(), Some("站"));
    // 下載與上傳都關：遠端欄位整個不給。
    set_switch(&mut app, AiSwitch::Upload);
    let pane = state(&mut app).tabs[0].panes[0].clone();
    assert!(pane.remote.is_none(), "{:?}", pane.remote);
    assert!(!pane.selected_partial && pane.selected.is_empty());
    set_switch(&mut app, AiSwitch::Download);
    set_switch(&mut app, AiSwitch::Upload);
    let pane = state(&mut app).tabs[0].panes[0].clone();
    assert!(pane.remote.is_some());

    // 斷線之後、MCP 這條路也一樣有內容，不是沒有說明的錯誤。
    let id = open_one.id.clone();
    app.main.update(&mut app.cx, |m, cx| m.disconnect(&id, cx));
    app.step();
    let pipe = app.pipe.clone();
    let spoken = thread::spawn(move || {
        let mut client = Client::new(Some(pipe)).unwrap();
        client.assume_running(|| false);
        let line = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","#,
            r#""params":{"name":"state","arguments":{}}}"#,
            "\n"
        );
        let mut out = Vec::new();
        mcp::serve(
            line.as_bytes(),
            &mut out,
            |a, task| client.ask_task(a, task),
            |_, _| unreachable!(),
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    });
    while !spoken.is_finished() {
        app.step();
    }
    let spoken = spoken.join().unwrap();
    assert!(spoken.contains(r#""isError":false"#), "{spoken}");
    assert!(spoken.contains("/home/demo/報告.pdf"), "{spoken}");
    app.close();
}

fn rename(path: &str, name: &str) -> Ask {
    Ask::RemoteRename {
        connection: "站".into(),
        path: path.into(),
        name: name.into(),
    }
}

fn delete(paths: &[&str]) -> Ask {
    Ask::RemoteDelete {
        connection: "站".into(),
        paths: paths.iter().map(|p| (*p).into()).collect(),
    }
}

fn moved(path: &str, into: &str, replace: bool) -> Ask {
    Ask::RemoteMove {
        connection: "站".into(),
        paths: vec![path.into()],
        into: into.into(),
        replace,
    }
}

fn changed(answer: Answer) -> Transferred {
    match answer {
        Answer::Changed(done) => done,
        other => panic!("{other:?}"),
    }
}

/// 確認視窗上寫的全部文字；沒有視窗是 `None`。
fn card(app: &mut App) -> Option<String> {
    app.surface();
    on_screen(app)
}

/// 現在畫面上的確認視窗（不等）。
fn on_screen(app: &mut App) -> Option<String> {
    app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::AiConfirm(c)) => Some(format!(
            "{}\n{}\n{}\n[{}]",
            c.title,
            c.lines.join("\n"),
            c.warnings.join("\n"),
            c.button
        )),
        _ => None,
    })
}

/// 問一件要確認的事，回工作編號與視窗上的字。
fn asked(app: &mut App, ask: Ask) -> (u64, String) {
    let answer = app.ask(ask);
    let job = job_of(&answer);
    assert_eq!(job.status, JobStatus::WaitingUser, "{job:?}");
    let id = job.id;
    let text = card(app).expect("沒有確認視窗");
    (id, text)
}

fn confirmed(app: &mut App, ask: Ask) -> (String, Transferred) {
    let (id, text) = asked(app, ask);
    click(app, "ai-confirm-ok");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Done, "{done:?}");
    (text, changed(result(done)))
}

fn starts(servers: &DemoServers) -> usize {
    decisions(servers).len()
}

#[gpui_kit::test]
fn changes_on_the_server_happen_only_after_the_window_says_yes(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-confirm", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let id = site.id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    let has = |at: &str| servers.has(&site.id, at);

    let (text, done) = confirmed(&mut app, rename("/home/demo/readme.txt", "說明.txt"));
    assert!(
        text.contains("連線：站（SFTP　demo@open.example:22）"),
        "{text}"
    );
    assert!(text.contains("原本：/home/demo/readme.txt"), "{text}");
    assert!(text.contains("改成：/home/demo/說明.txt"), "{text}");
    assert_eq!(done.outputs, ["/home/demo/說明.txt"]);
    assert!(done.complete && has("/home/demo/說明.txt") && !has("/home/demo/readme.txt"));
    // 使用者開著的那一欄跟著更新。
    app.until("清單更新", |m| {
        m.ws.pane()
            .listing
            .all_entries()
            .iter()
            .any(|e| e.name.to_string_lossy() == "說明.txt")
    });

    let (text, done) = confirmed(&mut app, delete(&["/home/demo/說明.txt"]));
    assert!(done.complete, "{done:?}");
    assert!(
        text.contains("刪掉救不回來") && text.contains("1 個檔案、0 個資料夾"),
        "{text}"
    );
    assert_eq!(done.outputs, ["/home/demo/說明.txt"]);
    assert!(!has("/home/demo/說明.txt"));

    let (text, done) = confirmed(
        &mut app,
        delete(&["/home/demo/文件", "/home/demo/沒有這個"]),
    );
    assert!(text.contains("/home/demo/文件（資料夾"), "{text}");
    assert!(text.contains("2 個檔案、1 個資料夾"), "{text}");
    assert_eq!(done.outputs, ["/home/demo/文件"]);
    assert_eq!(done.failed[0].path, "/home/demo/沒有這個");
    assert!(!done.complete && !has("/home/demo/文件/合約.docx"));

    // 取消、Esc、直接按 Enter：伺服器完全沒變。
    let before = starts(&servers);
    for way in ["dialog-cancel", "escape", "enter"] {
        for ask in [
            delete(&["/home/demo/報告.pdf"]),
            rename("/home/demo/報告.pdf", "x.pdf"),
            moved("/home/demo/報告.pdf", "/home/demo/備份", false),
        ] {
            let (id, _) = asked(&mut app, ask);
            if way == "dialog-cancel" {
                click(&mut app, way);
            } else {
                app.arm();
                app.cx.simulate_keystrokes(way);
                app.step();
            }
            assert_eq!(app.finished(id).status, JobStatus::Cancelled, "{way}");
            assert_eq!(card(&mut app), None, "{way}");
        }
    }
    assert_eq!(starts(&servers), before);
    assert!(has("/home/demo/報告.pdf"));

    // 使用者開著別的視窗：排隊，不蓋掉。
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.show_ai_settings(window, cx));
    app.step();
    let answer = app.ask(delete(&["/home/demo/報告.pdf"]));
    let id = job_of(&answer).id;
    assert_eq!(job_of(&answer).status, JobStatus::WaitingUser);
    assert!(app.dialog(|d| matches!(d, Dialog::Ai)));
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.cancel_dialog(window, cx));
    app.step();
    assert!(card(&mut app).is_some());
    // AI 自己取消：視窗一起收掉。
    assert_eq!(app.job(id, true).status, JobStatus::Cancelled);
    app.until("視窗收掉", |m| m.files.dialog.is_none());

    // 「AI 連線」關掉：一樣收掉，什麼都沒做。
    asked(&mut app, delete(&["/home/demo/報告.pdf"]));
    app.main
        .update(&mut app.cx, |m, cx| m.set_ai_enabled(false, cx));
    app.until("視窗收掉", |m| {
        m.files.dialog.is_none() && m.ai_remote_jobs().is_empty()
    });
    assert_eq!(starts(&servers), before);
    assert!(has("/home/demo/報告.pdf"));
    app.close();
}

#[gpui_kit::test]
fn what_changed_while_asking_is_not_touched(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-changed", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let before = starts(&servers);
    let stale = |app: &mut App, ask: Ask, change: &dyn Fn()| {
        let (id, _) = asked(app, ask);
        change();
        click(app, "ai-confirm-ok");
        let done = app.finished(id);
        assert_eq!(done.status, JobStatus::Failed, "{done:?}");
        let answer = result(done);
        assert!(message(&answer).contains("變了"), "{answer:?}");
    };
    // 檔案大小變了。
    stale(&mut app, delete(&["/home/demo/readme.txt"]), &|| {
        servers.add(&site.id, "/home/demo/readme.txt", 99)
    });
    // 資料夾裡多了一個檔案。
    stale(&mut app, delete(&["/home/demo/文件"]), &|| {
        servers.add(&site.id, "/home/demo/文件/新的.txt", 1)
    });
    // 目的地冒出同名的。
    stale(
        &mut app,
        moved("/home/demo/readme.txt", "/home/demo/備份", true),
        &|| servers.add(&site.id, "/home/demo/備份/readme.txt", 5),
    );
    assert_eq!(starts(&servers), before);

    // 新名稱已經有人用：不做，也不跳視窗。
    let taken = changed(app.ask(rename("/home/demo/readme.txt", "報告.pdf")));
    assert_eq!(taken.failed[0].reason, "已經有同名的項目。");
    assert!(!taken.complete && card(&mut app).is_none());
    assert_eq!(starts(&servers), before);
    assert!(servers.has(&site.id, "/home/demo/readme.txt"));
    // 路徑與名稱寫錯。
    for bad in [
        rename("/home/demo/a", "b/c"),
        rename("/", "x"),
        delete(&["/"]),
        delete(&[]),
        delete(&["/a/.."]),
    ] {
        assert_eq!(refused(&app.ask(bad)), Refusal::BadRequest);
    }
    app.close();
}

#[gpui_kit::test]
fn moving_and_overwriting_are_confirmed_too(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-replace", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let has = |at: &str| servers.has(&site.id, at);

    let (text, done) = confirmed(
        &mut app,
        moved("/home/demo/readme.txt", "/home/demo/備份", false),
    );
    assert!(text.contains("從：/home/demo/readme.txt"), "{text}");
    assert!(text.contains("搬到：/home/demo/備份"), "{text}");
    assert_eq!(done.outputs, ["/home/demo/備份/readme.txt"]);
    assert!(has("/home/demo/備份/readme.txt") && !has("/home/demo/readme.txt"));

    // 同名、沒有要覆蓋：略過，沒有可以問的。
    servers.add(&site.id, "/home/demo/readme.txt", 7);
    let kept = changed(app.ask(moved("/home/demo/readme.txt", "/home/demo/備份", false)));
    assert_eq!(kept.skipped, ["/home/demo/readme.txt"]);
    assert!(card(&mut app).is_none() && has("/home/demo/readme.txt"));

    let (text, done) = confirmed(
        &mut app,
        moved("/home/demo/readme.txt", "/home/demo/備份", true),
    );
    assert!(
        text.contains("會蓋掉：/home/demo/備份/readme.txt"),
        "{text}"
    );
    assert!(done.complete && !has("/home/demo/readme.txt"));
    assert_eq!(decisions(&servers).last().unwrap(), &[Decision::Replace]);

    let upload = |app: &App, replace| Ask::RemoteUpload {
        connection: "站".into(),
        sources: vec![app.sandbox.text("work/a.txt")],
        into: "/home/demo/備份".into(),
        replace,
    };
    let ask = upload(&app, false);
    assert!(transferred(app.ask(ask)).complete);
    let before = starts(&servers);
    let ask = upload(&app, true);
    let (id, text) = asked(&mut app, ask);
    assert!(text.contains("會蓋掉：/home/demo/備份/a.txt"), "{text}");
    assert!(text.contains("[覆蓋]"), "{text}");
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    assert_eq!(starts(&servers), before);
    let ask = upload(&app, true);
    let (id, _) = asked(&mut app, ask);
    click(&mut app, "ai-confirm-ok");
    let done = app.finished(id);
    let done = transferred(result(done));
    assert!(done.complete, "{done:?}");
    assert_eq!(decisions(&servers).last().unwrap(), &[Decision::Replace]);
    app.close();
}

/// 真的 `fm-net.exe` 對一台不准改名與刪除的 SFTP。
///
/// 測試伺服器：帳號 `demo`、金鑰放在 `target/fmai/key`、起始資料夾 `/home/demo/data`，
/// sshd 設 `Subsystem sftp internal-sftp -P rename,posix-rename,remove,rmdir,hardlink`。
/// 跑法：先 `cargo build -p fm-net`，再
/// `cargo test -p fm-app --test real_ai -- --ignored no_permission`。
#[gpui_kit::test]
#[ignore = "需要 127.0.0.1:43222 的測試 SFTP"]
fn no_permission_is_said_plainly(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("remote-denied");
    let engine = Path::new(env!("CARGO_BIN_EXE_fm")).with_file_name("fm-net.exe");
    let key = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(r"target\fmai\key");
    let servers = Arc::new(fm_win::WindowsServers::with_program(
        engine,
        sandbox.root.join(".config"),
    ));
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();
    allowed(
        &mut app,
        Ask::RemoteAdd {
            name: "站".into(),
            host: "127.0.0.1".into(),
            user: "demo".into(),
            port: Some(43222),
            protocol: Some("sftp".into()),
            key: Some(key.to_str().unwrap().into()),
            agent: false,
            start: Some("/home/demo/data".into()),
            direct: false,
        },
    );
    let waiting = app.ask(list("站"));
    let id = job_of(&waiting).id;
    app.until("主機指紋", |m| {
        matches!(m.files.dialog, Some(Dialog::Ask(_)))
    });
    click(&mut app, "ask-trust");
    let names = |answer: Answer| -> Vec<(String, Option<u64>)> {
        page(answer)
            .entries
            .into_iter()
            .map(|e| (e.path, e.size))
            .collect()
    };
    let done = app.finished(id);
    let before = names(result(done));
    assert_eq!(before.len(), 4, "{before:?}");

    let data = |name: &str| format!("/home/demo/data/{name}");
    for (ask, verb) in [
        (rename(&data("a.txt"), "z.txt"), "改名"),
        (delete(&[&data("b.txt"), &data("sub")]), "刪除"),
        (moved(&data("a.txt"), &data("dest"), false), "搬移"),
    ] {
        let answer = app.ask(ask);
        let id = job_of(&answer).id;
        app.until("確認視窗", |m| {
            matches!(m.files.dialog, Some(Dialog::AiConfirm(_)))
        });
        click(&mut app, "ai-confirm-ok");
        let done = app.finished(id);
        assert_eq!(done.status, JobStatus::Done, "{done:?}");
        let out = changed(result(done));
        println!("{}", serde_json::to_string(&out).unwrap());
        assert!(!out.complete && out.outputs.is_empty(), "{out:?}");
        for failed in &out.failed {
            assert!(
                failed.reason.contains(&format!("這個帳號不能{verb}")),
                "{failed:?}"
            );
        }
        assert!(!out.failed.is_empty());
    }
    assert_eq!(names(app.ask(list("站"))), before);
    app.close();
}

fn typed(name: &str, host: &str, protocol: Option<&str>, agent: bool) -> Ask {
    Ask::RemoteAdd {
        name: name.into(),
        host: host.into(),
        user: "demo".into(),
        port: None,
        protocol: protocol.map(str::to_owned),
        key: None,
        agent,
        start: None,
        direct: false,
    }
}

fn type_password(app: &mut App) {
    app.arm();
    app.main.update_in(&mut app.cx, |m, window, cx| {
        let Some(Dialog::Ask(form)) = &m.files.dialog else {
            panic!("沒有詢問視窗");
        };
        let input = form.inputs[0].clone();
        input.update(cx, |input, cx| input.set_value(PASSWORD, window, cx));
        m.answer_secrets(window, cx);
    });
    app.step();
}

#[gpui_kit::test]
fn ftp_is_added_and_the_user_is_warned_when_it_first_connects(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-ftp", true);
    let ftp = allowed(&mut app, typed("舊主機", "ftp.example", Some("ftp"), false));
    assert!(!ftp.existed);
    assert_eq!((ftp.site.protocol, ftp.site.port), (Protocol::Ftp, 21));
    let waiting = app.ask(list("舊主機"));
    let id = job_of(&waiting).id;
    assert_eq!(ask_dialog(&mut app), Some(true));
    click(&mut app, "ask-trust");
    type_password(&mut app);
    page(result(app.finished(id)));
    let accepted = app
        .main
        .read_with(&app.cx, |m, _| m.settings.sites[0].plain_accepted);
    assert!(accepted, "同意過就記下來");

    // 「自動」只跟「自動」或自動認出來的比；手動選的類型另外加。
    let auto = allowed(&mut app, typed("自動", "ftp.example", None, false));
    assert!(!auto.existed);
    // 明確指定的類型照類型比；登入方式不同不算另一筆。
    let again = allowed(&mut app, typed("x", "FTP.example", Some("ftp"), false));
    assert!(again.existed);
    let sftp = allowed(&mut app, typed("金鑰", "open.example", Some("sftp"), true));
    let password = allowed(&mut app, typed("密碼", "open.example", Some("sftp"), false));
    assert!(password.existed);
    assert_eq!(password.site.id, sftp.site.id);

    // 自動認出來的那一筆：之後不給類型再加，回同一筆。
    let found = allowed(&mut app, typed("認", "found.example", None, true));
    page(app.ask(list("認")));
    let same = allowed(&mut app, typed("認二", "found.example", None, true));
    assert!(same.existed);
    assert_eq!(same.site.id, found.site.id);
    assert_eq!(same.site.protocol, Protocol::Sftp);
    app.close();
}

#[gpui_kit::test]
fn a_connection_repointed_while_asking_is_not_touched(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-repoint", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let before = starts(&servers);
    for field in ["host", "port", "user", "protocol"] {
        let (id, text) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
        assert!(text.contains("連線：站（SFTP　"), "{field}: {text}");
        let target = site.id.clone();
        app.main.update(&mut app.cx, |m, cx| {
            m.change_sites(
                |sites| {
                    let found = sites.iter_mut().find(|s| s.id == target).unwrap();
                    match field {
                        "host" => found.host = "other.example".into(),
                        "port" => found.port += 1,
                        "user" => found.user = "amy".into(),
                        _ => found.protocol = Protocol::FtpsExplicit,
                    }
                },
                cx,
            )
        });
        click(&mut app, "ai-confirm-ok");
        let done = app.finished(id);
        assert_eq!(done.status, JobStatus::Failed, "{field}: {done:?}");
        let answer = result(done);
        assert!(message(&answer).contains("連線設定變了"), "{answer:?}");
    }
    assert_eq!(starts(&servers), before);
    assert!(servers.has(&site.id, "/home/demo/readme.txt"));
    app.close();
}

#[gpui_kit::test]
fn the_window_says_exactly_what_will_happen(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-card", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;

    // 深處的檔案改了、件數沒變：不做。
    let inner = "/home/demo/文件/合約.docx";
    let before = starts(&servers);
    let (id, _) = asked(&mut app, delete(&["/home/demo/文件"]));
    servers.add(&site.id, inner, 1);
    click(&mut app, "ai-confirm-ok");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    assert_eq!(starts(&servers), before);

    // 按了確定、重新核對中取消：不動手。
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    // 按下去和取消在同一拍：引擎核對的結果回來之前工作已經取消。
    let main = app.main.clone();
    app.arm();
    app.cx.update(|window, cx| {
        window.click("ai-confirm-ok", cx);
        main.read(cx).ai_remote_jobs()[0].cancel();
    });
    app.step();
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    let main = app.main.clone();
    app.arm();
    app.cx.update(|window, cx| {
        window.click("ai-confirm-ok", cx);
        main.update(cx, |m, cx| m.set_ai_enabled(false, cx));
    });
    app.until("工作收掉", |m| m.ai_remote_jobs().is_empty());
    assert_eq!(starts(&servers), before);
    assert!(servers.has(&site.id, "/home/demo/readme.txt"), "{id}");
    app.allow();

    // 全部都只能略過（同名資料夾）：不跳視窗，寫原因。
    app.sandbox.file("work/文件", "x");
    let kept = transferred(app.ask(Ask::RemoteUpload {
        connection: "站".into(),
        sources: vec![app.sandbox.text("work/文件")],
        into: "/home/demo".into(),
        replace: true,
    }));
    assert!(card(&mut app).is_none() && !kept.complete, "{kept:?}");
    assert_eq!(kept.skipped.len(), 1);
    assert_eq!(kept.notes, ["資料夾不能取代。"]);

    // 父資料夾和裡面的項目一起給：只數一次；每個資料夾寫裡面有什麼；反轉字元看得出來。
    let odd = "/home/demo/文件/a\u{202e}fdp.exe";
    servers.add(&site.id, odd, 3);
    servers.add(&site.id, "/home/demo/b\u{202e}cod.exe", 3);
    let (id, text) = asked(
        &mut app,
        delete(&[inner, "/home/demo/文件", "/home/demo/b\u{202e}cod.exe"]),
    );
    assert!(text.contains("永久刪除 2 個項目"), "{text}");
    assert!(
        text.contains("/home/demo/文件（資料夾，裡面有 3 個檔案、0 個資料夾"),
        "{text}"
    );
    assert!(text.contains("4 個檔案、1 個資料夾"), "{text}");
    assert!(text.contains("b⟨U+202E⟩cod.exe"), "{text}");
    assert!(!text.contains('\u{202e}'), "{text}");
    click(&mut app, "ai-confirm-ok");
    let done = changed(result(app.finished(id)));
    assert!(done.complete, "{done:?}");
    assert_eq!(done.outputs.len(), 2);
    assert!(
        done.notes.iter().any(|n| n.contains("合約.docx")),
        "{done:?}"
    );

    // 標題不算會略過的。
    servers.add(&site.id, "/home/demo/readme.txt", 7);
    servers.add(&site.id, "/home/demo/備份/readme.txt", 7);
    let (id, text) = asked(
        &mut app,
        Ask::RemoteMove {
            connection: "站".into(),
            paths: vec!["/home/demo/readme.txt".into(), "/home/demo/報告.pdf".into()],
            into: "/home/demo/備份".into(),
            replace: false,
        },
    );
    assert!(text.contains("搬移 1 個項目"), "{text}");
    assert!(
        text.contains("readme.txt（目的地已經有同名的，略過）"),
        "{text}"
    );
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.close();
}

/// 另一個視窗：同一個設定資料夾的另一份清單。
fn other_window(app: &App, change: impl FnOnce(&mut Vec<Site>)) {
    Store::new(app.sandbox.root.join(".config"))
        .update_sites(change)
        .unwrap();
}

fn told_hosts(servers: &DemoServers) -> Vec<String> {
    servers
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Net::Site { site } => Some(site.host),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn another_window_repointing_the_connection_stops_the_request(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-windows", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let before = starts(&servers);
    let repoint = |app: &App, host: &str| {
        other_window(app, |sites| sites[0].host = host.into());
    };
    let changed_answer = |app: &mut App, id: u64| {
        let done = app.finished(id);
        assert_eq!(done.status, JobStatus::Failed, "{done:?}");
        let answer = result(done);
        assert!(message(&answer).contains("連線設定變了"), "{answer:?}");
        // 工作先記成失敗，確認視窗下一輪畫面才收掉。
        app.until("確認視窗收掉", |m| {
            !matches!(m.files.dialog, Some(Dialog::AiConfirm(_)))
        });
    };

    // 按確定的時候才發現。
    let (id, text) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    assert!(text.contains("@open.example:22"), "{text}");
    repoint(&app, "one.open.example");
    click(&mut app, "ai-confirm-ok");
    changed_answer(&mut app, id);
    assert_eq!(told_hosts(&servers).last().unwrap(), "one.open.example");

    // 等確認時別的要求讓這個視窗重讀了清單：引擎一起換掉，工作不做。
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    repoint(&app, "two.open.example");
    assert_eq!(sites(&mut app)[0].host, "two.open.example");
    assert_eq!(told_hosts(&servers).last().unwrap(), "two.open.example");
    changed_answer(&mut app, id);
    assert_eq!(starts(&servers), before);

    // 重新要求：畫面、設定、引擎是同一台。
    let (id, text) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    assert!(text.contains("@two.open.example:22"), "{text}");
    assert_eq!(told_hosts(&servers).last().unwrap(), "two.open.example");
    click(&mut app, "ai-confirm-ok");
    assert_eq!(app.finished(id).status, JobStatus::Done);
    app.close();
}

#[gpui_kit::test]
fn another_window_detecting_the_type_does_not_stop_the_request(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-windows-auto", true);
    allowed(&mut app, typed("站", "plain.example", None, false));
    // 這個視窗還是「自動」、正在問使用者。
    let waiting = app.ask(list("站"));
    let id = job_of(&waiting).id;
    assert_eq!(ask_dialog(&mut app), Some(true));
    other_window(&app, |sites| {
        sites[0].protocol = Protocol::Ftp;
        sites[0].port = 21;
        sites[0].detected = true;
        sites[0].plain_accepted = true;
    });
    assert_eq!(sites(&mut app)[0].protocol, Protocol::Ftp);
    assert_eq!(app.job(id, false).status, JobStatus::WaitingUser);
    click(&mut app, "ask-trust");
    type_password(&mut app);
    page(result(app.finished(id)));
    app.close();
}

#[gpui_kit::test]
fn editing_the_host_here_drops_a_confirmation_not_yet_shown(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-edit-queued", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let before = starts(&servers);
    // 使用者正在改這筆連線：確認視窗排在後面。
    app.main.update_in(&mut app.cx, |m, window, cx| {
        m.edit_site(&site.id, window, cx)
    });
    app.step();
    let answer = app.ask(delete(&["/home/demo/readme.txt"]));
    let id = job_of(&answer).id;
    assert!(app.dialog(|d| matches!(d, Dialog::Site(_))));
    app.main.update_in(&mut app.cx, |m, window, cx| {
        let Some(Dialog::Site(form)) = &m.files.dialog else {
            panic!("沒有編輯視窗");
        };
        let host = form.inputs[fm_app::main_view::net_forms::HOST].clone();
        host.update(cx, |input, cx| input.set_value("other.example", window, cx));
        m.save_site(window, cx);
    });
    app.step();
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    assert!(message(&result(done)).contains("連線設定變了"));
    assert_eq!(card(&mut app), None);
    assert_eq!(starts(&servers), before);
    app.close();
}

#[gpui_kit::test]
fn a_new_file_changed_while_asking_is_not_uploaded(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-newfile", true);
    allowed(&mut app, add_agent("站", "open.example"));
    app.sandbox.file("work/dir/a.txt", "old");
    let before = starts(&servers);
    let sources = [app.sandbox.text("work/b.txt"), app.sandbox.text("work/dir")];
    let (id, _) = asked(
        &mut app,
        Ask::RemoteUpload {
            connection: "站".into(),
            sources: sources.to_vec(),
            into: "/home/demo/備份".into(),
            replace: true,
        },
    );
    app.sandbox.file("work/dir/a.txt", "much newer");
    click(&mut app, "ai-confirm-ok");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    assert_eq!(starts(&servers), before);
    app.close();
}

#[gpui_kit::test]
fn what_is_left_is_listed_and_details_stay_in_the_window(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-left", true);
    allowed(&mut app, add_agent("站", "open.example"));
    servers.hold();
    let (id, _) = asked(&mut app, delete(&["/home/demo/文件"]));
    click(&mut app, "ai-confirm-ok");
    let work = servers
        .commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Net::Start { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    servers.emit(Event::Finished {
        id: work,
        items: vec![ItemReport {
            brief: None,
            source: "/home/demo/文件".into(),
            state: ItemState::Failed {
                message: r"讀不到金鑰檔「C:\k」。".into(),
                kind: FailKind::KeyFile,
            },
        }],
        cancelled: false,
        resumable: false,
        from_start: false,
        left: (0..150).map(|n| format!("/home/demo/文件/{n}")).collect(),
    });
    let done = changed(result(app.finished(id)));
    assert_eq!(
        done.failed[0].reason,
        "金鑰檔讀不到，請使用者檢查連線設定。"
    );
    assert_eq!(done.failed[1].path, "/home/demo/文件/0");
    assert_eq!((done.failed.len(), done.failed_total), (100, 151));
    app.close();
}

#[gpui_kit::test]
fn closing_cancels_queued_confirmations_and_says_what_is_unsure(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-closing", true);
    allowed(&mut app, add_agent("站", "open.example"));
    servers.hold();
    let (running, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    click(&mut app, "ai-confirm-ok");
    app.until("動手中", |m| m.transfers_running() > 0);
    let (queued, _) = asked(&mut app, delete(&["/home/demo/報告.pdf"]));
    let jobs = app.main.read_with(&app.cx, |m, _| m.ai_remote_jobs());
    let closed = app
        .main
        .update_in(&mut app.cx, |m, window, cx| m.request_close(window, cx));
    assert!(!closed);
    app.step();
    app.cx
        .update(|window, cx| window.click("close-transfers", cx));
    app.cx.run_until_parked();
    let of = |id| jobs.iter().find(|j| j.id == id).unwrap().info();
    assert_eq!(of(queued).status, JobStatus::Cancelled);
    let done = of(running);
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    let answer = *done.result.unwrap();
    assert!(message(&answer).contains("不確定做到哪裡"), "{answer:?}");
    app.drop_closed();
}

#[gpui_kit::test]
fn a_type_found_again_stays_marked_as_found(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-detected", true);
    let site = allowed(&mut app, typed("認", "open.example", None, false)).site;
    // 認出 SSH，沒開 SFTP 再退到 FTPS。
    for (protocol, port) in [(Protocol::Sftp, 22), (Protocol::FtpsExplicit, 21)] {
        servers.emit(Event::SiteChanged {
            site: site.id.clone(),
            host: "open.example".into(),
            protocol,
            port,
            trusted: None,
            tls: Default::default(),
            plain_accepted: false,
        });
        app.step();
    }
    let again = allowed(&mut app, typed("認二", "open.example", None, false));
    assert!(again.existed);
    assert_eq!(again.site.protocol, Protocol::FtpsExplicit);
    app.close();
}

#[path = "real_servers.rs"]
mod real_servers;

#[gpui_kit::test]
fn a_direct_connection_is_added_as_asked_and_said_in_the_confirm_window(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-direct", true);
    let asking = |name: &str, host: &str, wanted: bool| {
        let mut ask = add_agent(name, host);
        if let Ask::RemoteAdd { direct, .. } = &mut ask {
            *direct = wanted;
        }
        ask
    };
    let saved = |app: &mut App| -> Vec<bool> {
        app.main.read_with(&app.cx, |m, _| {
            m.settings.sites.iter().map(|s| s.direct).collect()
        })
    };
    allowed(&mut app, asking("直", "open.example", true));
    allowed(&mut app, asking("一般", "other.example", false));
    assert_eq!(saved(&mut app), [true, false]);
    // 已經有的照原樣回，這次的 `direct` 不改它。
    assert!(allowed(&mut app, asking("又直", "open.example", false)).existed);
    assert!(allowed(&mut app, asking("又一般", "other.example", true)).existed);
    assert_eq!(saved(&mut app), [true, false]);

    for (name, said) in [("直", true), ("一般", false)] {
        let upload = |app: &App, replace| Ask::RemoteUpload {
            connection: name.into(),
            sources: vec![app.sandbox.text("work/a.txt")],
            into: "/home/demo/備份".into(),
            replace,
        };
        let ask = upload(&app, true);
        let (id, text) = asked(&mut app, ask);
        assert_eq!(
            text.contains("上傳方式：直接用正式名稱上傳"),
            said,
            "{text}"
        );
        click(&mut app, "dialog-cancel");
        assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    }
    app.close();
}

/// AI 改名、搬移使用者正在看的遠端資料夾：分頁跟到新位置之後要真的重新列出。
#[gpui_kit::test]
fn a_tab_follows_what_the_ai_renamed_or_moved_and_lists_it(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "remote-follow", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let id = site.id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    // 先放一個子資料夾進去。
    confirmed(&mut app, moved("/home/demo/照片", "/home/demo/文件", false));
    let at = |path: &str| Location::Site {
        id: site.id.clone(),
        path: fm_core::net::RemotePath::parse(path),
    };
    let listed = |m: &Main, at: &Location| {
        let pane = m.ws.pane();
        &pane.location == at && !pane.is_loading() && !pane.listing.is_empty()
    };
    // 背景分頁停在那個資料夾，目前的分頁停在它的子資料夾。
    let folder = at("/home/demo/文件");
    app.main.update_in(&mut app.cx, |m, window, cx| {
        m.go(folder.clone(), window, cx)
    });
    app.until("資料夾", |m| listed(m, &folder));
    let inner = at("/home/demo/文件/照片");
    app.main.update_in(&mut app.cx, |m, window, cx| {
        m.new_tab(window, cx);
        m.go(inner.clone(), window, cx);
    });
    app.until("子資料夾", |m| listed(m, &inner));

    confirmed(&mut app, rename("/home/demo/文件", "新文件"));
    let inner = at("/home/demo/新文件/照片");
    app.until("改名後的子資料夾", |m| listed(m, &inner));
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.select_tab(0, window, cx));
    let folder = at("/home/demo/新文件");
    app.until("改名後的背景分頁", |m| listed(m, &folder));

    confirmed(
        &mut app,
        moved("/home/demo/新文件", "/home/demo/備份", false),
    );
    let folder = at("/home/demo/備份/新文件");
    app.until("搬移後的資料夾", |m| listed(m, &folder));
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.select_tab(1, window, cx));
    let inner = at("/home/demo/備份/新文件/照片");
    app.until("搬移後的背景分頁", |m| listed(m, &inner));
    app.close();
}

/// AI 等確認或正在做的工作：中斷網路位置前要算到；關窗的說明不說刪除可以接著傳。
#[gpui_kit::test]
fn waiting_and_running_ai_work_is_counted_and_described(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-busy", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    servers.add(&site.id, "/home/demo/a.txt", 1);
    let work = app.sandbox.path("work");
    let other = app.sandbox.path("outside");
    let ask = Ask::RemoteUpload {
        connection: "站".into(),
        sources: vec![app.sandbox.text("work/a.txt")],
        into: "/home/demo".into(),
        replace: true,
    };
    let (id, _) = asked(&mut app, ask);
    let using =
        |app: &App, root: &std::path::Path| app.main.read_with(&app.cx, |m, _| m.jobs_using(root));
    assert_eq!((using(&app, &work), using(&app, &other)), (1, 0));
    click(&mut app, "dialog-cancel");
    app.finished(id);
    assert_eq!(using(&app, &work), 0);

    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    servers.hold();
    click(&mut app, "ai-confirm-ok");
    app.until("刪除中", |m| {
        m.ai_remote_jobs().len() == 1 && m.closing_remote_text().contains("刪除")
    });
    let text = app.main.read_with(&app.cx, |m, _| m.closing_remote_text());
    assert!(
        text.contains("會停在一半，已經做完的不會復原") && !text.contains("接著傳"),
        "{text}"
    );
    app.main.update_in(&mut app.cx, |m, _, _| {
        for job in m.ai_remote_jobs() {
            job.cancel();
        }
    });
    app.finished(id);
    app.close();
}

/// AI 記的本機路徑是解析過的 `\\伺服器\共用`：中斷對應它的代號時一樣要算到。
/// 這裡用沙箱的資料夾當那個共用。
#[gpui_kit::test]
fn ai_work_behind_a_mapped_drive_is_counted(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-mapped", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let share = app.sandbox.path("work");
    let other = app.sandbox.path("outside");
    let using = |app: &App| {
        app.main.read_with(&app.cx, |m, _| {
            let target = |drive: &std::path::Path| match drive.to_str() {
                Some(r"Z:\") => Some(share.clone()),
                Some(r"Y:\") => Some(other.clone()),
                _ => None,
            };
            [r"Z:\", r"Y:\"].map(|d| m.jobs_using_mapped(std::path::Path::new(d), &target))
        })
    };
    let upload = |app: &App, replace| Ask::RemoteUpload {
        connection: "站".into(),
        sources: vec![app.sandbox.text("work/a.txt")],
        into: "/home/demo/備份".into(),
        replace,
    };
    // 等確認。
    let ask = upload(&app, true);
    let (id, _) = asked(&mut app, ask);
    assert_eq!(using(&app), [1, 0]);
    click(&mut app, "dialog-cancel");
    app.finished(id);
    // 上傳中、下載中。
    servers.hold();
    let download = Ask::RemoteDownload {
        connection: "站".into(),
        paths: vec!["/home/demo/readme.txt".into()],
        into: app.sandbox.text("work"),
    };
    for ask in [upload(&app, false), download] {
        let id = job_of(&app.ask(ask)).id;
        assert_eq!(using(&app), [1, 0]);
        app.main.update_in(&mut app.cx, |m, _, _| {
            for job in m.ai_remote_jobs() {
                job.cancel();
            }
        });
        app.finished(id);
    }
    app.close();
}

/// 取消覆蓋、搬移時，本來就略過的那一項不再列進沒做的。
#[gpui_kit::test]
fn a_skipped_item_is_listed_once_when_cancelled(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-skip-cancel", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    // 目的地同名的是資料夾：取代不了，只能略過。先搬一個資料夾過去，原處再放同名檔。
    confirmed(&mut app, moved("/home/demo/照片", "/home/demo/備份", false));
    servers.add(&site.id, "/home/demo/照片", 1);
    let (id, _) = asked(
        &mut app,
        Ask::RemoteMove {
            connection: "站".into(),
            paths: vec!["/home/demo/readme.txt".into(), "/home/demo/照片".into()],
            into: "/home/demo/備份".into(),
            replace: true,
        },
    );
    servers.hold();
    click(&mut app, "ai-confirm-ok");
    let engine = servers
        .commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Net::Start { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let skipped = |source: &str| ItemReport {
        source: source.to_owned(),
        brief: None,
        state: ItemState::Skipped,
    };
    servers.emit(Event::Finished {
        id: engine,
        items: vec![skipped("/home/demo/readme.txt"), skipped("/home/demo/照片")],
        cancelled: true,
        resumable: false,
        from_start: false,
        left: Vec::new(),
    });
    let done = changed(result(app.finished(id)));
    assert_eq!(done.skipped, ["/home/demo/照片"], "{done:?}");
    let failed: Vec<&str> = done.failed.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(failed, ["/home/demo/readme.txt"], "{done:?}");
    app.close();
}

/// 搬好、傳好了但舊檔備份刪不掉：AI 不可以當成失敗，要拿得到新位置與備份的路徑。
#[gpui_kit::test]
fn a_backup_that_stays_is_still_done_for_the_ai(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-backup", true);
    allowed(&mut app, add_agent("站", "open.example"));
    // 取消整批時已經就位的那一項一樣算做好了。
    for (upload, cancelled) in [(false, false), (true, false), (true, true), (false, true)] {
        let ask = if upload {
            Ask::RemoteUpload {
                connection: "站".into(),
                sources: vec![app.sandbox.text("work/a.txt")],
                into: "/home/demo/備份".into(),
                replace: false,
            }
        } else {
            moved("/home/demo/readme.txt", "/home/demo/備份", false)
        };
        servers.hold();
        let id = if upload {
            // 目的地沒有同名的，不用確認。
            job_of(&app.ask(ask)).id
        } else {
            let (id, _) = asked(&mut app, ask);
            click(&mut app, "ai-confirm-ok");
            id
        };
        let engine = servers
            .commands()
            .into_iter()
            .rev()
            .find_map(|c| match c {
                Net::Start { id, .. } => Some(id),
                _ => None,
            })
            .unwrap();
        let (but, source, new) = if upload {
            (
                fm_core::net::uploaded_but(),
                app.sandbox.text("work/a.txt"),
                "/home/demo/備份/a.txt",
            )
        } else {
            (
                fm_core::net::moved_but(),
                "/home/demo/readme.txt".to_owned(),
                "/home/demo/備份/readme.txt",
            )
        };
        let message = format!("{but}但舊檔的備份刪不掉，伺服器上還留著：{new}.fmold1");
        servers.emit(Event::Finished {
            id: engine,
            items: vec![ItemReport {
                source,
                brief: Some(message.clone()),
                state: ItemState::Failed {
                    message,
                    kind: FailKind::Other,
                },
            }],
            cancelled,
            resumable: false,
            from_start: false,
            left: Vec::new(),
        });
        let done = result(app.finished(id));
        let done = if upload {
            transferred(done)
        } else {
            changed(done)
        };
        assert!(
            done.complete != cancelled && done.failed.is_empty(),
            "{done:?}"
        );
        assert_eq!(done.outputs, [new]);
        let note = done.notes.join(" ");
        assert!(
            note.contains(but) && note.contains(&format!("{new}.fmold1")),
            "{note}"
        );
    }
    app.close();
}

// ── 1.4.2：AI 權限拆細 ──

/// 1.4.1 實際寫出來的 `settings.json`（`__FOLDER__` 換成測試資料夾）。
const SETTINGS_141: &str = r#"{
  "pins": [],
  "columns": {
    "modified": 132.0,
    "kind": 112.0,
    "size": 84.0
  },
  "sidebar_width": null,
  "preview_width": null,
  "window": null,
  "tabs": [],
  "active_tab": 0,
  "show_hidden": false,
  "remote": {
    "enabled": true,
    "folders": [
      "__FOLDER__"
    ]
  },
  "folders": [],
  "default_view": null,
  "recent_off": false
}"#;

/// 1.4.1 實際寫出來的 `sites.json`。
const SITES_141: &str = r#"[
  {
    "id": "a1",
    "name": "站",
    "protocol": "sftp",
    "host": "open.example",
    "port": 22,
    "user": "demo",
    "login": "agent",
    "start": "/home/demo",
    "remember": false,
    "encoding": "utf8",
    "tls": "auto",
    "trusted": null,
    "plain_accepted": false,
    "direct": false,
    "detected": false
  }
]"#;

fn switched_off(answer: &Answer) -> bool {
    matches!(
        answer,
        Answer::Error {
            code: Refusal::NotAllowed,
            ..
        }
    ) && message(answer).contains("沒有開放")
        && !message(answer).contains("加入目前資料夾")
}

/// 每個工具各一個要求，路徑都在允許範圍裡。
fn every_tool(sandbox: &Sandbox) -> Vec<Ask> {
    let text = |p: &str| sandbox.text(p);
    let site = || "站".to_owned();
    vec![
        Ask::State,
        Ask::List {
            folder: text("work"),
        },
        Ask::Search {
            text: "a".into(),
            under: None,
        },
        Ask::Open { path: text("work") },
        Ask::ArchiveList {
            archive: text("work/z.zip"),
            offset: 0,
        },
        Ask::Hash {
            path: text("work/a.txt"),
        },
        Ask::Compare {
            first: text("work/a.txt"),
            second: text("work/b.txt"),
            by_content: false,
            offset: 0,
        },
        Ask::Duplicates {
            folder: text("work"),
            offset: 0,
        },
        Ask::GitStatus {
            folder: text("work"),
            offset: 0,
        },
        Ask::WhoLocks {
            file: text("work/a.txt"),
        },
        Ask::Extract {
            archive: text("work/z.zip"),
            into: None,
            replace: false,
        },
        Ask::Compress {
            output: text("work/out.zip"),
            sources: vec![text("work/a.txt")],
            replace: false,
        },
        Ask::Image {
            sources: vec![text("work/a.txt")],
            to: Some("png".into()),
            percent: None,
            width: None,
            height: None,
            rotate: None,
            flip: None,
            quality: None,
        },
        Ask::Encode {
            file: text("work/a.txt"),
            to: "utf-8-bom".into(),
            from: None,
            newline: None,
        },
        Ask::Split {
            file: text("work/a.txt"),
            mb: 1,
        },
        Ask::Join {
            file: text("work/part.001"),
        },
        Ask::Mount {
            iso: text("work/不是.iso"),
        },
        Ask::Unmount {
            iso: text("work/不是.iso"),
        },
        Ask::RemoteSites,
        Ask::RemoteList {
            connection: site(),
            folder: None,
            offset: 0,
        },
        Ask::RemoteDownload {
            connection: site(),
            paths: vec!["/home/demo/readme.txt".into()],
            into: text("work"),
        },
        Ask::RemoteUpload {
            connection: site(),
            sources: vec![text("work/b.txt")],
            into: "/home/demo/備份".into(),
            replace: false,
        },
        add_agent("新的", "other.example"),
    ]
}

fn changes() -> [Ask; 3] {
    [
        rename("/home/demo/readme.txt", "x.txt"),
        delete(&["/home/demo/報告.pdf"]),
        moved("/home/demo/readme.txt", "/home/demo/備份", false),
    ]
}

fn set_switch(app: &mut App, which: AiSwitch) {
    app.main
        .update(&mut app.cx, |m, cx| m.toggle_ai_switch(which, cx));
    app.step();
}

fn prepare_files(app: &App) {
    app.sandbox.file("work/a.txt", "a");
    app.sandbox.file("work/b.txt", "b");
    app.sandbox.file("work/part.001", "1");
    app.sandbox.file("work/不是.iso", "x");
    app.sandbox.zip("work/z.zip", None, &[("裡面.txt", "內容")]);
}

#[gpui_kit::test]
fn files_saved_by_1_4_1_keep_every_tool_working(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("ai-upgrade");
    let folder = sandbox.text("work").replace('\\', "\\\\");
    let settings = SETTINGS_141.replace("__FOLDER__", &folder);
    sandbox.file(".config/settings.json", &settings);
    sandbox.file(".config/sites.json", SITES_141);
    let servers = Arc::new(DemoServers::new(true));
    let mut app = App::open_with(cx, sandbox, Some(servers.clone()));
    prepare_files(&app);
    let start = Instant::now();
    while !matches!(app.ask(Ask::State), Answer::State(_)) {
        assert!(start.elapsed() < Duration::from_secs(10), "沒有自己開起來");
        app.step();
    }
    app.main.read_with(&app.cx, |m, _| {
        assert!(m.settings.remote.allow.is_default());
        assert!(m.settings.sites.iter().all(|s| s.ai.is_default()));
        assert!(m.files.dialog.is_none(), "升級後不跳詢問");
    });

    for ask in every_tool(&app.sandbox) {
        let tool = ask.tool();
        let answer = app.ask(ask);
        assert!(
            !matches!(
                answer,
                Answer::Error {
                    code: Refusal::NotAllowed,
                    ..
                }
            ),
            "{tool}: {answer:?}"
        );
    }
    // 改名、刪除、搬移照舊跳視窗問。
    for ask in changes() {
        let (id, _) = asked(&mut app, ask);
        click(&mut app, "dialog-cancel");
        assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    }
    match app.ask(Ask::RemoteSites) {
        Answer::Sites(list) => assert_eq!(list.note, None),
        other => panic!("{other:?}"),
    }
    // 沒有改過任何限制：寫回去的欄位跟 1.4.1 的一樣。
    let kept = Store::new(app.sandbox.root.join(".config"))
        .read_sites()
        .unwrap()
        .unwrap();
    let written = serde_json::to_string(&kept[0]).unwrap();
    assert!(!written.contains("\"ai\""), "{written}");
    // 開關整組寫出（缺了代表舊版寫的），值還是預設。
    let settings = Store::new(app.sandbox.root.join(".config"))
        .load()
        .unwrap()
        .0;
    assert!(settings.remote.allow.is_default());
    app.close();
}

#[gpui_kit::test]
fn each_switch_stops_its_own_tools_and_nothing_else(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-switches", true);
    prepare_files(&app);
    allowed(&mut app, add_agent("站", "open.example"));
    for which in AiSwitch::ALL {
        set_switch(&mut app, which);
        let sent = servers.commands().len();
        for ask in every_tool(&app.sandbox).into_iter().chain(changes()) {
            let tool = ask.tool();
            if AiSwitch::of(tool) != [which] {
                continue;
            }
            let answer = app.ask(ask);
            assert!(switched_off(&answer), "{which:?} {tool}: {answer:?}");
            assert!(message(&answer).contains(which.label()), "{answer:?}");
        }
        assert_eq!(servers.commands().len(), sent, "{which:?}：沒有送出任何事");
        assert_eq!(card(&mut app), None);
        // 別類照常。
        let other = match which {
            AiSwitch::Look => Ask::RemoteSites,
            _ => Ask::List {
                folder: app.sandbox.text("work"),
            },
        };
        let answer = app.ask(other);
        assert!(!switched_off(&answer), "{which:?}: {answer:?}");
        set_switch(&mut app, which);
    }
    // 兩個遠端開關都關，連清單也不給。
    set_switch(&mut app, AiSwitch::Download);
    set_switch(&mut app, AiSwitch::Upload);
    assert!(switched_off(&app.ask(Ask::RemoteSites)));
    app.close();
}

#[gpui_kit::test]
fn switching_off_while_the_user_is_asked_does_nothing(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-switch-waiting", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let before = starts(&servers);
    let (id, _) = asked(&mut app, delete(&["/home/demo/報告.pdf"]));
    set_switch(&mut app, AiSwitch::Upload);
    app.until("視窗收掉", |m| {
        m.files.dialog.is_none() && m.ai_remote_jobs().is_empty()
    });
    assert!(switched_off(&app.ask(Ask::Job {
        id,
        cancel: false,
        wait_seconds: None,
        again: false,
    })));
    assert_eq!(starts(&servers), before);
    assert!(servers.has(&site.id, "/home/demo/報告.pdf"));
    set_switch(&mut app, AiSwitch::Upload);

    // 另一個視窗關掉的也算數。
    asked(&mut app, delete(&["/home/demo/報告.pdf"]));
    let store = Store::new(app.sandbox.root.join(".config"));
    let mut settings = store.read().unwrap().unwrap();
    settings.remote.allow.upload = false;
    store.save(&settings).unwrap();
    app.until("視窗收掉", |m| {
        m.files.dialog.is_none() && m.ai_remote_jobs().is_empty()
    });
    assert_eq!(starts(&servers), before);
    assert!(switched_off(&app.ask(delete(&["/home/demo/報告.pdf"]))));
    app.close();
}

fn restrict(app: &App, allowed: bool, root: &str) {
    other_window(app, |sites| {
        sites[0].ai.allowed = allowed;
        sites[0].ai.root = root.into();
    });
}

fn list_at(folder: &str) -> Ask {
    Ask::RemoteList {
        connection: "站".into(),
        folder: Some(folder.into()),
        offset: 0,
    }
}

#[gpui_kit::test]
fn a_connection_limited_to_a_folder_keeps_ai_inside(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-root", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let work = app.sandbox.text("work");
    let download = |path: &str| Ask::RemoteDownload {
        connection: "站".into(),
        paths: vec![path.into()],
        into: work.clone(),
    };
    let upload = |into: &str| Ask::RemoteUpload {
        connection: "站".into(),
        sources: vec![format!("{work}\\a.txt")],
        into: into.into(),
        replace: false,
    };
    // 結尾斜線會整理掉。
    restrict(&app, true, "/home/demo/文件/");
    // 沒指定資料夾就是限定的那一個。
    assert_eq!(page(app.ask(list("站"))).folder, "/home/demo/文件");
    page(app.ask(list_at("/home/demo/文件/")));
    let done = transferred(app.ask(download("/home/demo/文件/清單.csv")));
    assert!(done.complete, "{done:?}");
    let sent = servers.commands().len();
    for bad in [
        list_at("/home/demo"),
        list_at("/home/demo/文件x"),
        list_at("/Home/demo/文件"),
        list_at("/"),
        download("/home/demo/readme.txt"),
        upload("/home/demo/備份"),
        delete(&["/home/demo/文件"]),
        delete(&["/home/demo/文件/清單.csv", "/home/demo/readme.txt"]),
        rename("/home/demo/readme.txt", "x"),
        // 限定的資料夾本身不能改名、搬走。
        rename("/home/demo/文件", "改名"),
        moved("/home/demo/文件", "/home/demo/文件/子", false),
        moved("/home/demo/文件/清單.csv", "/home/demo/備份", false),
        moved("/home/demo/readme.txt", "/home/demo/文件", false),
    ] {
        let shown = format!("{bad:?}");
        let answer = app.ask(bad);
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{shown} {answer:?}");
        assert!(message(&answer).contains("/home/demo/文件"), "{answer:?}");
    }
    assert_eq!(
        refused(&app.ask(list_at("/home/demo/文件/.."))),
        Refusal::BadRequest
    );
    assert_eq!(servers.commands().len(), sent, "範圍外的沒有送到伺服器");

    // 路上是捷徑連結的不做。
    restrict(&app, true, "/home/demo");
    for bad in [
        list_at("/home/demo/最新"),
        list_at("/home/demo/最新/裡面"),
        download("/home/demo/最新/檔.txt"),
        upload("/home/demo/最新"),
        delete(&["/home/demo/最新/檔.txt"]),
        moved("/home/demo/readme.txt", "/home/demo/最新", false),
    ] {
        let shown = format!("{bad:?}");
        let mut answer = app.ask(bad);
        if let Answer::Job(info) = &answer {
            let id = info.id;
            answer = result(app.finished(id));
        }
        assert!(message(&answer).contains("捷徑"), "{shown} {answer:?}");
    }
    assert!(prepared(&servers).iter().all(|w| !matches!(
        w,
        Work::Upload { into, .. } if into.as_str() == "/home/demo/最新"
    )));
    // 一般的子資料夾照做，確認視窗之後也一樣。
    page(app.ask(list_at("/home/demo/文件")));
    let (_, done) = confirmed(&mut app, delete(&["/home/demo/文件/清單.csv"]));
    assert!(done.complete, "{done:?}");
    assert!(!servers.has(&site.id, "/home/demo/文件/清單.csv"));

    // 等確認的時候限制收緊：不做。
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    let before = starts(&servers);
    restrict(&app, true, "/home/demo/文件");
    click(&mut app, "ai-confirm-ok");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    assert!(message(&result(done)).contains("只開放"));
    assert_eq!(starts(&servers), before);
    assert!(servers.has(&site.id, "/home/demo/readme.txt"));
    app.close();
}

#[gpui_kit::test]
fn a_connection_closed_to_ai_is_not_listed_or_used(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-closed", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let id = sites(&mut app)[0].id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    restrict(&app, false, "");
    // 遠端分頁連是哪一筆、在哪裡都不給。
    match app.ask(Ask::State) {
        Answer::State(state) => {
            let pane = &state.tabs[state.active_tab].panes[0];
            assert_eq!(pane.remote, None);
            assert!(pane.selected.is_empty());
        }
        other => panic!("{other:?}"),
    }
    match app.ask(Ask::RemoteSites) {
        Answer::Sites(found) => {
            assert!(found.sites.is_empty());
            assert!(found.note.unwrap().contains("1 個"));
        }
        other => panic!("{other:?}"),
    }
    let sent = servers.commands().len();
    for ask in [
        list("站"),
        delete(&["/home/demo/readme.txt"]),
        add_agent("站", "open.example"),
    ] {
        let answer = app.ask(ask);
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{answer:?}");
        assert!(message(&answer).contains("AI 可以用"), "{answer:?}");
    }
    assert_eq!(servers.commands().len(), sent);
    // 換埠再加一次同一台、同一個帳號：新的一筆照樣不開放。
    let mut again = add_agent("繞路", "OPEN.example");
    if let Ask::RemoteAdd { port, .. } = &mut again {
        *port = Some(2222);
    }
    let answer = app.ask(again);
    assert!(matches!(answer, Answer::Added(_)), "{answer:?}");
    let refused_again = app.ask(list("繞路"));
    assert!(message(&refused_again).contains("AI 可以用"));
    app.close();
}

/// 另一個視窗改了開關：直接寫設定檔。
fn other_window_switches(app: &App, change: impl FnOnce(&mut fm_core::remote::AiSwitches)) {
    let store = Store::new(app.sandbox.root.join(".config"));
    let mut settings = store.read().unwrap().unwrap();
    change(&mut settings.remote.allow);
    store.save(&settings).unwrap();
}

#[gpui_kit::test]
fn confirming_after_another_window_closed_it_does_nothing(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-stale-confirm", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let before = starts(&servers);
    type Change = fn(&App);
    let changes: [(Change, &str, bool); 2] = [
        (
            |app| other_window_switches(app, |allow| allow.upload = false),
            "沒有開放",
            true,
        ),
        (
            |app| restrict(app, true, "/home/demo/文件"),
            "只開放",
            false,
        ),
    ];
    for (change, why, switch) in changes {
        let (id, _) = asked(&mut app, delete(&["/home/demo/報告.pdf"]));
        app.arm();
        change(&app);
        // 這個視窗還沒自己重讀就按了確認。
        click(&mut app, "ai-confirm-ok");
        assert_eq!(card(&mut app), None);
        if switch {
            // 關著的時候連查進度都不給；開回來才看得到這件工作的下場。
            assert!(switched_off(&app.ask(Ask::Job {
                id,
                cancel: false,
                wait_seconds: None,
                again: false,
            })));
            set_switch(&mut app, AiSwitch::Upload);
        }
        let done = app.finished(id);
        // 管道那一端也會看到設定變了而取消，誰先到都算沒做。
        if done.status != JobStatus::Cancelled {
            assert_eq!(done.status, JobStatus::Failed, "{done:?}");
            assert!(message(&result(done)).contains(why), "{why}");
        }
        assert_eq!(starts(&servers), before);
        assert!(servers.has(&site.id, "/home/demo/報告.pdf"));
    }
    app.close();
}

#[gpui_kit::test]
fn switching_off_stops_work_already_running(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-stop-running", true);
    allowed(&mut app, add_agent("站", "open.example"));
    servers.hold();
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    click(&mut app, "ai-confirm-ok");
    app.until("動手中", |m| m.transfers_running() > 0);
    set_switch(&mut app, AiSwitch::Upload);
    app.until("停下來", |m| m.ai_remote_jobs().is_empty());
    assert!(
        servers
            .commands()
            .iter()
            .any(|c| matches!(c, Net::Cancel { .. }))
    );
    set_switch(&mut app, AiSwitch::Upload);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.close();
}

#[gpui_kit::test]
fn a_broken_folder_limit_refuses_everything(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-broken-root", true);
    allowed(&mut app, add_agent("站", "open.example"));
    restrict(&app, true, "home/demo");
    for ask in [
        list("站"),
        list_at("/home/demo"),
        delete(&["/home/demo/readme.txt"]),
    ] {
        let answer = app.ask(ask);
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{answer:?}");
        assert!(message(&answer).contains("編輯視窗"), "{answer:?}");
    }
    let listed = |c: &Net| matches!(c, Net::List { .. } | Net::Prepare { .. });
    assert!(!servers.commands().iter().any(listed));
    app.close();
}

#[gpui_kit::test]
fn a_limit_set_while_waiting_for_the_password_applies(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-limit-password", true);
    allowed(&mut app, add("密碼", "pass.example"));
    let waiting = app.ask(list("密碼"));
    let id = job_of(&waiting).id;
    restrict(&app, true, "/home/demo/文件");
    app.main.update_in(&mut app.cx, |m, window, cx| {
        let Some(Dialog::Ask(form)) = &m.files.dialog else {
            panic!("沒有詢問視窗");
        };
        let input = form.inputs[0].clone();
        input.update(cx, |input, cx| input.set_value(PASSWORD, window, cx));
        m.answer_secrets(window, cx);
    });
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Done, "{done:?}");
    assert_eq!(page(result(done)).folder, "/home/demo/文件");
    app.close();
}

#[gpui_kit::test]
fn an_add_still_queued_when_upload_is_switched_off_saves_nothing(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-add-queued", true);
    let pipe = app.pipe.clone();
    let asked = thread::spawn(move || {
        let mut client = Client::new(Some(pipe)).unwrap();
        client.assume_running(|| false);
        client.ask(&add_agent("站", "open.example"))
    });
    // 畫面不動，要求停在排隊中；這時別的視窗關掉開關。
    thread::sleep(Duration::from_millis(500));
    assert!(!asked.is_finished());
    other_window_switches(&app, |allow| allow.upload = false);
    let answer = join(&mut app, asked);
    assert!(switched_off(&answer), "{answer:?}");
    assert!(sites(&mut app).is_empty());
    app.close();
}

#[gpui_kit::test]
fn with_download_off_state_gives_no_remote_location(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-state-download", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let id = sites(&mut app)[0].id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    app.main.update(&mut app.cx, |m, cx| m.select_all(cx));
    set_switch(&mut app, AiSwitch::Download);
    let Answer::State(state) = app.ask(Ask::State) else {
        panic!("應該還查得到狀態");
    };
    let pane = &state.tabs[state.active_tab].panes[0];
    let remote = pane.remote.as_ref().unwrap();
    assert_eq!(remote.id, id);
    assert_eq!(remote.path, None);
    assert!(pane.selected.is_empty());
    app.close();
}

#[gpui_kit::test]
fn state_says_nothing_about_a_deleted_connection(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-state-deleted", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let id = sites(&mut app)[0].id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    app.main.update(&mut app.cx, |m, cx| m.select_all(cx));
    // 只從清單拿掉，分頁還停在遠端位置。
    app.main
        .update(&mut app.cx, |m, _| m.settings.sites.clear());
    other_window(&app, |sites| sites.clear());
    let Answer::State(state) = app.ask(Ask::State) else {
        panic!("應該查得到狀態");
    };
    assert!(matches!(location(&mut app), Location::Site { .. }));
    let pane = &state.tabs[state.active_tab].panes[0];
    assert_eq!(pane.remote, None);
    assert!(pane.selected.is_empty());
    app.close();
}

/// 送到伺服器的要求（會連線的）有幾個。
fn connects(servers: &DemoServers) -> usize {
    let reaches = |c: &Net| {
        matches!(
            c,
            Net::List { .. } | Net::Prepare { .. } | Net::Start { .. }
        )
    };
    servers.commands().iter().filter(|c| reaches(c)).count()
}

/// 開著與排隊的確認視窗有幾個。
fn confirms(app: &mut App) -> usize {
    app.main.read_with(&app.cx, |m, _| m.ai_confirms())
}

fn stored_ai_added(app: &App) -> Vec<bool> {
    let store = Store::new(app.sandbox.root.join(".config"));
    let sites = store.read_sites().unwrap().unwrap();
    sites.iter().map(|s| s.ai_added).collect()
}

fn upload(app: &App, connection: &str) -> Ask {
    Ask::RemoteUpload {
        connection: connection.into(),
        sources: vec![app.sandbox.text("work/a.txt")],
        into: "/home/demo/備份".into(),
        replace: false,
    }
}

fn waiting_job(app: &mut App, ask: Ask) -> u64 {
    let answer = app.ask(ask);
    let job = job_of(&answer);
    assert_eq!(job.status, JobStatus::WaitingUser, "{job:?}");
    job.id
}

#[gpui_kit::test]
fn a_connection_added_by_ai_is_asked_about_once_before_connecting(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-first-use", true);
    assert!(
        added(app.ask(add_agent("站", "open.example")))
            .site
            .first_use_asks
    );
    assert!(sites(&mut app)[0].first_use_asks);

    // 取消：沒有連線、旗標留著，下次照樣問。
    let id = waiting_job(&mut app, list("站"));
    let text = card(&mut app).expect("沒有確認視窗");
    assert!(text.starts_with("AI 新增的連線，第一次使用\n"), "{text}");
    assert!(
        text.contains("連線：站（SFTP　demo@open.example:22）"),
        "{text}"
    );
    assert!(text.ends_with("[允許]"), "{text}");
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    assert_eq!(connects(&servers), 0);
    assert_eq!(stored_ai_added(&app), [true]);

    // 上傳也先問；允許後接著做，之後不再問。
    let ask = upload(&app, "站");
    let id = waiting_job(&mut app, ask);
    assert_eq!(connects(&servers), 0);
    click(&mut app, "ai-confirm-ok");
    let done = app.finished(id);
    assert_eq!(done.status, JobStatus::Done, "{done:?}");
    assert!(connects(&servers) > 0);
    assert_eq!(stored_ai_added(&app), [false]);
    page(app.ask(list("站")));
    assert_eq!(confirms(&mut app), 0);
    assert!(!sites(&mut app)[0].first_use_asks);
    app.close();
}

#[gpui_kit::test]
fn requests_waiting_for_the_same_new_connection_share_one_window(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-first-use-two", true);
    added(app.ask(add_agent("站", "open.example")));
    let first = waiting_job(&mut app, list("站"));
    let ask = upload(&app, "站");
    let second = waiting_job(&mut app, ask);
    assert_eq!(confirms(&mut app), 1);
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(first).status, JobStatus::Cancelled);
    assert_eq!(app.finished(second).status, JobStatus::Cancelled);
    assert_eq!((confirms(&mut app), connects(&servers)), (0, 0));

    // 開著視窗的那一件被 AI 取消：另一件自己問。
    let first = waiting_job(&mut app, list("站"));
    let ask = upload(&app, "站");
    let second = waiting_job(&mut app, ask);
    assert_eq!(app.job(first, true).status, JobStatus::Cancelled);
    app.until(
        "換另一件問",
        |m| matches!(&m.files.dialog, Some(Dialog::AiConfirm(c)) if c.job == second),
    );
    let third = waiting_job(&mut app, list("站"));
    assert_eq!((confirms(&mut app), connects(&servers)), (1, 0));
    click(&mut app, "ai-confirm-ok");
    for id in [second, third] {
        let done = app.finished(id);
        assert_eq!(done.status, JobStatus::Done, "{done:?}");
    }
    assert_eq!(confirms(&mut app), 0);
    app.close();
}

#[gpui_kit::test]
fn a_connection_the_user_opened_is_not_asked_about(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-first-use-opened", true);
    let site = added(app.ask(add_agent("站", "open.example"))).site;
    let id = site.id.clone();
    app.main
        .update_in(&mut app.cx, |m, window, cx| m.open_site(&id, window, cx));
    app.until("清單", |m| m.ws.pane().listing.len() > 5);
    assert_eq!(stored_ai_added(&app), [false]);
    page(app.ask(list("站")));
    assert_eq!(confirms(&mut app), 0);
    app.close();
}

/// 不用密碼、憑證受信任的匿名 FTPS 本來整路不問：AI 加的照樣先問。
#[gpui_kit::test]
fn an_anonymous_ftps_connection_added_by_ai_is_asked_about(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-first-use-anonymous", true);
    let mut ask = add("公開", "open.example");
    if let Ask::RemoteAdd { user, protocol, .. } = &mut ask {
        *user = "anonymous".into();
        *protocol = Some("ftps_explicit".into());
    }
    added(app.ask(ask));
    let ask = upload(&app, "公開");
    waiting_job(&mut app, ask);
    let text = card(&mut app).expect("沒有確認視窗");
    assert!(text.contains("FTPS　anonymous@open.example:21"), "{text}");
    assert_eq!(connects(&servers), 0);
    click(&mut app, "dialog-cancel");
    app.close();
}

/// 不等時間、直接按下去。
fn click_now(app: &mut App, id: &'static str) {
    app.cx.update(|window, cx| window.click(id, cx));
    app.cx.run_until_parked();
}

fn unarmed(app: &mut App) -> bool {
    app.main.read_with(&app.cx, |m, cx| m.ai_unarmed(cx))
}

#[gpui_kit::test]
fn an_ai_window_ignores_clicks_and_keys_when_it_has_just_appeared(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-arm", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let (id, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    let before = starts(&servers);
    app.arm();
    // 切到別的視窗再回來：重新起算。
    app.cx.deactivate_window();
    app.cx.run_until_parked();
    app.cx.executor().advance_clock(Duration::from_secs(5));
    assert!(unarmed(&mut app), "不在前景不計時");
    app.cx.update(|window, _| window.activate_window());
    app.cx.run_until_parked();
    app.cx.executor().advance_clock(Duration::from_millis(700));
    assert!(unarmed(&mut app));
    click_now(&mut app, "ai-confirm-ok");
    click_now(&mut app, "dialog-cancel");
    for key in ["enter", "escape", "tab", "space"] {
        app.cx.simulate_keystrokes(key);
    }
    assert!(card(&mut app).is_some());
    assert_eq!(starts(&servers), before);

    app.cx.executor().advance_clock(Duration::from_millis(100));
    assert!(!unarmed(&mut app));
    click_now(&mut app, "ai-confirm-ok");
    assert_eq!(app.finished(id).status, JobStatus::Done);
    app.close();
}

#[gpui_kit::test]
fn a_double_click_does_not_approve_the_next_ai_window(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "ai-arm-twice", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    let (first, _) = asked(&mut app, delete(&["/home/demo/readme.txt"]));
    let second = job_of(&app.ask(delete(&["/home/demo/報告.pdf"]))).id;
    app.until("兩個都在等", |m| m.ai_confirms() == 2);
    app.arm();
    click_now(&mut app, "ai-confirm-ok");
    // 第二下：下一個視窗還沒跳出來。
    assert_eq!(on_screen(&mut app), None);
    app.cx.executor().advance_clock(Duration::from_millis(900));
    app.cx.run_until_parked();
    assert_eq!(on_screen(&mut app), None);
    app.cx.executor().advance_clock(Duration::from_millis(100));
    app.cx.run_until_parked();
    assert!(on_screen(&mut app).is_some(), "一秒後要跳下一個");
    click_now(&mut app, "ai-confirm-ok");
    assert!(on_screen(&mut app).is_some());
    assert_eq!(app.finished(first).status, JobStatus::Done);
    assert!(servers.has(&site.id, "/home/demo/報告.pdf"));
    click(&mut app, "dialog-cancel");
    assert_eq!(app.finished(second).status, JobStatus::Cancelled);
    app.close();
}

#[gpui_kit::test]
fn the_users_own_windows_are_not_delayed(cx: &mut TestAppContext) {
    let (mut app, _servers) = open(cx, "ai-arm-user", true);
    allowed(&mut app, add_agent("站", "open.example"));
    asked(&mut app, delete(&["/home/demo/readme.txt"]));
    click(&mut app, "dialog-cancel");
    // 剛關掉 AI 的視窗，使用者自己開的照樣馬上出現、馬上能按。
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.show_ai_settings(w, cx));
    app.cx.run_until_parked();
    let open = |app: &mut App| {
        app.main
            .read_with(&app.cx, |m, _| matches!(m.files.dialog, Some(Dialog::Ai)))
    };
    assert!(open(&mut app));
    assert!(!unarmed(&mut app));
    app.cx.simulate_keystrokes("escape");
    app.cx.run_until_parked();
    assert!(!open(&mut app));
    app.close();
}

#[gpui_kit::test]
fn a_remote_download_into_startup_asks_first(cx: &mut TestAppContext) {
    let (mut app, servers) = open(cx, "remote-startup", true);
    allowed(&mut app, add_agent("站", "open.example"));
    let start = app.sandbox.path("start");
    std::fs::create_dir_all(&start).unwrap();
    fm_win::keep_out::protect_startup(&start, false);
    let ask = Ask::RemoteDownload {
        connection: "站".into(),
        paths: vec!["/home/demo/報告.pdf".into()],
        into: app.sandbox.text("start"),
    };
    for (button, expected) in [("dialog-cancel", 0), ("ai-ask-ok", 1)] {
        let id = job_of(&app.ask(ask.clone())).id;
        app.until("啟動資料夾的視窗", |m| {
            matches!(m.files.dialog, Some(Dialog::AiAsk(_))) && !m.ai_window_held()
        });
        assert!(has(&mut app, "ai-ask-startup"));
        assert_eq!(prepared(&servers).len(), 0, "按之前什麼都沒送出");
        click(&mut app, button);
        app.finished(id);
        assert_eq!(prepared(&servers).len(), expected);
    }
    app.close();
}

/// 等計畫的表跳出來，按確定。
fn confirm_plan(app: &mut App) {
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    app.arm();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.answer_plan(true, window, cx)));
    app.step();
}

#[gpui_kit::test]
fn a_plan_asks_before_uploading_a_name_the_remote_already_has(cx: &mut TestAppContext) {
    use fm_core::ai_plan::{AskStep, StepState};
    let (mut app, _servers) = open(cx, "remote-plan", true);
    allowed(&mut app, add_agent("站", "open.example"));
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    let text = |app: &App, p: &str| app.sandbox.text(p);
    let upload = |source: String| AskStep::Upload {
        connection: "站".into(),
        sources: vec![source],
        into: "/home/demo/備份".into(),
    };
    let zip = |app: &App| text(app, "work/all.zip");
    let run = |app: &mut App, ask: Ask, go_on: Option<bool>| {
        let answer = app.ask(ask);
        let id = job_of(&answer).id;
        let main = app.main.clone();
        confirm_plan(app);
        let mut question = String::new();
        if let Some(go_on) = go_on {
            app.until("停下來問", |m| {
                m.ai.plans.iter().any(|p| p.question.is_some())
            });
            let (run, said) = app.main.read_with(&app.cx, |m, _| {
                let plan = m.ai.plans.iter().find(|p| p.question.is_some()).unwrap();
                (plan.id, plan.question.as_ref().unwrap().0.clone())
            });
            question = said;
            app.cx.update(|window, cx| {
                main.update(cx, |m, cx| m.answer_plan_question(run, go_on, window, cx))
            });
        }
        let info = app.finished(id);
        let Answer::Plan(report) = result(info) else {
            panic!("應該是計畫的結果");
        };
        (report, question)
    };
    let first = Ask::ProposePlan {
        steps: vec![
            AskStep::Compress {
                output: zip(&app),
                sources: vec![text(&app, "work/dir")],
                replace: false,
            },
            upload(zip(&app)),
        ],
    };
    assert!(run(&mut app, first, None).0.complete);

    // 同一個名字再傳：停下來問。回「停在這裡」：這步沒傳，後面不做。
    let again = Ask::ProposePlan {
        steps: vec![
            upload(zip(&app)),
            AskStep::Trash {
                paths: vec![text(&app, "work/b.txt")],
            },
        ],
    };
    let (report, question) = run(&mut app, again, Some(false));
    assert!(
        question.contains("all.zip") && question.contains("另外取名上傳"),
        "{question}"
    );
    let states: Vec<_> = report.steps.iter().map(|s| s.state).collect();
    assert_eq!(states, [StepState::Failed, StepState::NotRun], "{report:?}");
    assert!(app.sandbox.path("work/b.txt").is_file());

    // 回「照做」：另外取名傳上去。
    let again = Ask::ProposePlan {
        steps: vec![upload(zip(&app))],
    };
    let (report, _) = run(&mut app, again, Some(true));
    assert!(report.complete, "{report:?}");
    let to = report.steps[0].done[0].to.clone().unwrap();
    assert_ne!(to, "/home/demo/備份/all.zip", "{report:?}");
    assert_eq!(to, "/home/demo/備份/all (2).zip");

    // 兩個名稱都有人用：問的時候就寫出最後用的那一個。
    let again = Ask::ProposePlan {
        steps: vec![upload(zip(&app))],
    };
    let (report, question) = run(&mut app, again, Some(true));
    assert!(question.contains("all (3).zip"), "{question}");
    let to = report.steps[0].done[0].to.clone().unwrap();
    assert_eq!(to, "/home/demo/備份/all (3).zip");
    app.close();
}

/// 按確定之後本機才出現同名的：下載先問，照做另外取名。
#[gpui_kit::test]
fn a_download_asks_when_its_name_was_taken_after_ok(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let (mut app, _servers) = open(cx, "remote-plan-late", true);
    let site = allowed(&mut app, add_agent("站", "open.example")).site;
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    let there = site.id.clone();
    let ask = Ask::ProposePlan {
        steps: vec![AskStep::Download {
            connection: site.id,
            paths: vec!["/home/demo/報告.pdf".into()],
            into: app.sandbox.text("work"),
        }],
    };
    let id = job_of(&app.ask(ask)).id;
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    // 計畫裡記的是連線的 `id`，表上寫名稱。
    app.main.read_with(&app.cx, |m, _| {
        let Some(Dialog::AiPlan(ask)) = &m.files.dialog else {
            panic!("沒有表");
        };
        let step = &ask.sheet.plan().steps[0];
        assert_eq!(step.connection.as_ref(), Some(&there));
        assert_eq!(m.plan_site(step).as_deref(), Some("站"));
    });
    app.sandbox.file("work/報告.pdf", "mine");
    confirm_plan(&mut app);
    app.until("停下來問", |m| {
        m.ai.plans.iter().any(|p| p.question.is_some())
    });
    let main = app.main.clone();
    let (run, said) = main.read_with(&app.cx, |m, _| {
        let plan = &m.ai.plans[0];
        (plan.id, plan.question.as_ref().unwrap().0.clone())
    });
    assert!(said.contains("報告 (2).pdf"), "{said}");
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.answer_plan_question(run, true, window, cx))
    });
    let Answer::Plan(report) = result(app.finished(id)) else {
        panic!("應該是計畫的結果");
    };
    let to = report.steps[0].done[0].to.clone().unwrap();
    assert!(to.ends_with("報告 (2).pdf"), "{report:?}");
    app.close();
}

/// 下載的檔實際落在別的名稱（表上寫 x，放成 x (3)）的示範伺服器。
struct Strays {
    demo: DemoServers,
    into: std::sync::Mutex<Option<std::path::PathBuf>>,
}

fn stray(name: &str) -> String {
    name.replace(".pdf", " (3).pdf")
}

impl fm_core::net::Servers for Strays {
    fn send(&self, command: Net) {
        let mut into = self.into.lock().unwrap();
        match &command {
            Net::Prepare {
                work: fm_core::net::Work::Download { into: folder, .. },
                exact,
                ..
            } => *into = Some(folder.join(stray(&exact[0].1))),
            Net::Start { .. } => std::fs::write(into.as_ref().unwrap(), "new").unwrap(),
            _ => {}
        }
        drop(into);
        self.demo.send(command);
    }
    fn events(&self) -> async_channel::Receiver<fm_core::net::Event> {
        use fm_core::net::{Event, ItemState};
        let (from, (send, out)) = (self.demo.events(), async_channel::unbounded());
        std::thread::spawn(move || {
            while let Ok(mut event) = from.recv_blocking() {
                if let Event::Finished { items, .. } = &mut event {
                    for item in items {
                        if let ItemState::Done { now: Some(now) } = &mut item.state {
                            *now = stray(now);
                        }
                    }
                }
                if send.send_blocking(event).is_err() {
                    break;
                }
            }
        });
        out
    }
    fn active(&self) -> usize {
        self.demo.active()
    }
    fn shut_down(&self) -> async_channel::Receiver<()> {
        self.demo.shut_down()
    }
}

/// 實際位置跟表上不一樣：停下來問。照做就用實際的位置接著做，不要就停；後面沒有步驟了
/// 也不算照表做完。
#[gpui_kit::test]
fn a_file_saved_somewhere_else_stops_the_plan_to_ask(cx: &mut TestAppContext) {
    use fm_core::ai_plan::{AskStep, StepState};
    let sandbox = Sandbox::new("remote-plan-stray");
    sandbox.file("work/a.txt", "a");
    let servers = Arc::new(Strays {
        demo: DemoServers::new(true),
        into: std::sync::Mutex::default(),
    });
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();
    allowed(&mut app, add_agent("站", "open.example"));
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    let download = AskStep::Download {
        connection: "站".into(),
        paths: vec!["/home/demo/報告.pdf".into()],
        into: app.sandbox.text("work"),
    };
    let rename = AskStep::Rename {
        items: vec![fm_core::remote::RenameItem {
            path: app.sandbox.text("work/報告.pdf"),
            name: "got.pdf".into(),
        }],
    };
    for answer in [Some(true), Some(false), None] {
        let mut steps = vec![download.clone()];
        steps.extend(answer.map(|_| rename.clone()));
        let id = job_of(&app.ask(Ask::ProposePlan { steps })).id;
        confirm_plan(&mut app);
        if let Some(yes) = answer {
            app.until("停下來問", |m| {
                m.ai.plans
                    .iter()
                    .any(|p| p.id == id && p.question.is_some())
            });
            let main = app.main.clone();
            let said = main.read_with(&app.cx, |m, _| {
                let plan = m.ai.plans.iter().find(|p| p.id == id).unwrap();
                plan.question.as_ref().unwrap().0.clone()
            });
            assert!(
                said.contains("「報告.pdf」實際放到「報告 (3).pdf」"),
                "{said}"
            );
            assert!(!app.sandbox.path("work/got.pdf").exists());
            app.cx.update(|window, cx| {
                main.update(cx, |m, cx| m.answer_plan_question(id, yes, window, cx))
            });
        }
        let Answer::Plan(report) = result(app.finished(id)) else {
            panic!("應該是計畫的結果");
        };
        assert_eq!(report.complete, answer == Some(true), "{report:?}");
        let to = report.steps[0].done[0].to.as_deref().unwrap();
        assert!(to.ends_with("報告 (3).pdf"), "{report:?}");
        let got = app.sandbox.path("work/got.pdf");
        assert_eq!(got.exists(), answer == Some(true));
        let _ = std::fs::remove_file(got);
        let _ = std::fs::remove_file(app.sandbox.path("work/報告 (3).pdf"));
        if answer.is_none() {
            assert_eq!(report.steps[0].state, StepState::Failed);
        }
    }
    app.close();
}

/// 按了確定之後，別的站改成同一個名稱、原本的換了名稱：還是傳到表上那一台。
#[gpui_kit::test]
fn renaming_connections_after_ok_does_not_change_where_it_goes(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let (mut app, servers) = open(cx, "remote-plan-renamed", true);
    let mine = allowed(&mut app, add_agent("站", "open.example")).site.id;
    let other = allowed(&mut app, add_agent("別站", "other.example"))
        .site
        .id;
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    let zip = app.sandbox.text("work/a.zip");
    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::Compress {
                output: zip.clone(),
                sources: vec![app.sandbox.text("work/dir")],
                replace: false,
            },
            AskStep::Upload {
                connection: "站".into(),
                sources: vec![zip],
                into: "/home/demo/備份".into(),
            },
        ],
    };
    let id = job_of(&app.ask(ask)).id;
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    other_window(&app, |sites| {
        for site in sites.iter_mut() {
            site.name = match site.id == mine {
                true => "舊站".into(),
                false => "站".into(),
            };
        }
    });
    confirm_plan(&mut app);
    let Answer::Plan(report) = result(app.finished(id)) else {
        panic!("應該是計畫的結果");
    };
    assert!(report.complete, "{report:?}");
    assert!(servers.has(&mine, "/home/demo/備份/a.zip"));
    assert!(!servers.has(&other, "/home/demo/備份/a.zip"));
    app.close();
}

/// 取消「丟掉舊的 zip」：壓成另一個名稱，上傳的是剛壓的那個，舊的沒人碰。
#[gpui_kit::test]
fn leaving_out_the_old_zips_removal_uploads_the_new_one(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let (mut app, _servers) = open(cx, "remote-plan-freed", true);
    allowed(&mut app, add_agent("站", "open.example"));
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    app.sandbox.file("work/a.zip", "old");
    let zip = app.sandbox.text("work/a.zip");
    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::Trash {
                paths: vec![zip.clone()],
            },
            AskStep::Compress {
                output: zip.clone(),
                sources: vec![app.sandbox.text("work/dir")],
                replace: false,
            },
            AskStep::Upload {
                connection: "站".into(),
                sources: vec![zip],
                into: "/home/demo/備份".into(),
            },
        ],
    };
    let id = job_of(&app.ask(ask)).id;
    app.until("計畫的表", |m| {
        matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
    });
    let main = app.main.clone();
    main.update(&mut app.cx, |m, cx| m.toggle_plan_item(0, 0, cx));
    let shown = main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::AiPlan(form)) => form.sheet.row(2, 0).unwrap().from.clone(),
        _ => None,
    });
    assert!(shown.unwrap().ends_with(r"a (2).zip"));
    confirm_plan(&mut app);
    let Answer::Plan(report) = result(app.finished(id)) else {
        panic!("應該是計畫的結果");
    };
    let sent = &report.steps[2].done[0];
    assert!(sent.from.ends_with(r"a (2).zip"), "{report:?}");
    assert_eq!(sent.to.as_deref(), Some("/home/demo/備份/a (2).zip"));
    assert_eq!(app.sandbox.read("work/a.zip"), "old");
    app.close();
}

/// 跨資料夾下載：引擎分資料夾做、順序跟表上不同，結果仍照「來源 → 實際位置」對。
#[gpui_kit::test]
fn a_download_from_several_folders_keeps_each_source_with_its_own_file(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let (mut app, _servers) = open(cx, "remote-plan-pair", true);
    allowed(&mut app, add_agent("站", "open.example"));
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    let ask = Ask::ProposePlan {
        steps: vec![AskStep::Download {
            connection: "站".into(),
            paths: vec![
                "/home/demo/文件/清單.csv".into(),
                "/home/demo/照片/海邊.jpg".into(),
                "/home/demo/文件/合約.docx".into(),
            ],
            into: app.sandbox.text("work"),
        }],
    };
    let id = job_of(&app.ask(ask)).id;
    confirm_plan(&mut app);
    let Answer::Plan(report) = result(app.finished(id)) else {
        panic!("應該是計畫的結果");
    };
    assert_eq!(report.steps[0].done.len(), 3, "{report:?}");
    for change in &report.steps[0].done {
        let name = change.from.rsplit(['/', '\\']).next().unwrap();
        assert!(change.to.as_ref().unwrap().ends_with(name), "{report:?}");
    }
    app.close();
}

/// 下載遇同名另外取了名字：後面的步驟寫原本的名稱，指原本就在的那一個（表上寫明）。
#[gpui_kit::test]
fn after_a_download_saved_under_another_name_the_old_name_means_the_old_file(
    cx: &mut TestAppContext,
) {
    use fm_core::ai_plan::AskStep;
    let (mut app, _servers) = open(cx, "remote-plan-down", true);
    allowed(&mut app, add_agent("站", "open.example"));
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();
    app.sandbox.file("work/報告.pdf", "mine");
    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::Download {
                connection: "站".into(),
                paths: vec!["/home/demo/報告.pdf".into()],
                into: app.sandbox.text("work"),
            },
            AskStep::Rename {
                items: vec![fm_core::remote::RenameItem {
                    path: app.sandbox.text("work/報告.pdf"),
                    name: "got.pdf".into(),
                }],
            },
        ],
    };
    let id = job_of(&app.ask(ask)).id;
    confirm_plan(&mut app);
    let Answer::Plan(report) = result(app.finished(id)) else {
        panic!("應該是計畫的結果");
    };
    assert_eq!(app.sandbox.read("work/got.pdf"), "mine", "{report:?}");
    let to = report.steps[0].done[0].to.clone().unwrap();
    assert!(to.ends_with("報告 (2).pdf"), "{report:?}");
    app.close();
}
