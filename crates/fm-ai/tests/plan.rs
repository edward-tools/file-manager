//! `propose_plan` 在管道伺服器這一側的檢查：有一步不行就整個不收。

mod common;

use std::sync::atomic::Ordering;

use common::Fixture;
use fm_core::ai_plan::AskStep;
use fm_core::remote::{AiSwitches, Answer, Ask, Refusal, Remote, RemoteSettings, RenameItem};

fn switches(f: &Fixture, propose: bool, create: bool) {
    let settings = RemoteSettings {
        enabled: true,
        folders: vec![f.path("A")],
        allow: AiSwitches {
            propose,
            create,
            ..AiSwitches::default()
        },
    };
    f.remote.apply(settings).recv_blocking().unwrap().unwrap();
}

fn refused(answer: &Answer, code: Refusal) {
    assert!(
        matches!(answer, Answer::Error { code: c, .. } if *c == code),
        "{answer:?}"
    );
}

#[test]
fn every_step_is_checked_before_the_user_is_asked() {
    let f = Fixture::new("plan");
    f.file("A/a.txt", "a");
    f.file("A/b.txt", "b");
    f.file("outside/secret.txt", "secret");
    let path = |p: &str| f.path(p).to_string_lossy().into_owned();
    let trash = |p: &str| AskStep::Trash {
        paths: vec![path(p)],
    };
    let plan = |steps| Ask::ProposePlan { steps };

    switches(&f, false, true);
    refused(&f.ask(plan(vec![trash("A/a.txt")])), Refusal::NotAllowed);
    switches(&f, true, false);
    let zip = AskStep::Compress {
        output: path("A/x.zip"),
        sources: vec![path("A/a.txt")],
        replace: false,
    };
    refused(&f.ask(plan(vec![zip])), Refusal::NotAllowed);

    switches(&f, true, true);
    refused(&f.ask(plan(Vec::new())), Refusal::BadRequest);
    refused(
        &f.ask(plan((0..21).map(|_| trash("A/a.txt")).collect())),
        Refusal::BadRequest,
    );
    // 第二步出了範圍：整個不收。
    let out = plan(vec![trash("A/a.txt"), trash("outside/secret.txt")]);
    refused(&f.ask(out), Refusal::NotAllowed);
    let escape = AskStep::NewFolder {
        path: path("outside/new"),
    };
    refused(&f.ask(plan(vec![escape])), Refusal::NotAllowed);
    // 前面丟掉了後面還要用、哪裡都沒有的來源、撞名的改名。
    let gone = plan(vec![trash("A/a.txt"), trash("A/a.txt")]);
    refused(&f.ask(gone), Refusal::BadRequest);
    refused(&f.ask(plan(vec![trash("A/none")])), Refusal::BadRequest);
    let taken = AskStep::Rename {
        items: vec![RenameItem {
            path: path("A/a.txt"),
            name: "b.txt".into(),
        }],
    };
    refused(&f.ask(plan(vec![taken])), Refusal::BadRequest);
    assert!(f.app.held.lock().unwrap().is_empty());

    // 後面的步驟用前面做出來的資料夾：收，交給畫面問。
    f.app.hold.store(true, Ordering::SeqCst);
    f.app.ask_user.store(true, Ordering::SeqCst);
    let ask = plan(vec![
        AskStep::NewFolder {
            path: path("A/new"),
        },
        AskStep::Move {
            paths: vec![path("A/a.txt")],
            into: path("A/new"),
            replace: false,
        },
        trash("A/new/a.txt"),
    ]);
    let Answer::Job(job) = f.ask(ask) else {
        panic!("應該在問使用者");
    };
    assert_eq!(job.tool, "propose_plan");
    assert_eq!(f.app.held.lock().unwrap().len(), 1);
}
