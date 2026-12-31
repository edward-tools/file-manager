//! `undo_list`、`undo`：只列範圍內的、要開「提出改名、搬移、刪除」、交給畫面做。

mod common;

use std::sync::atomic::Ordering;

use common::Fixture;
use fm_core::remote::{
    AiSwitches, Answer, Ask, Refusal, Remote, RemoteSettings, UndoEntry, UndoItem,
};

fn entry(f: &Fixture, id: u64, path: &str) -> UndoEntry {
    UndoEntry {
        item: UndoItem {
            id,
            what: "搬移 1 個項目".into(),
            tool: "propose_move".into(),
            task: Some("tidy-1".into()),
            at_ms: Some(5),
            ..UndoItem::default()
        },
        paths: vec![f.path(path)],
    }
}

fn propose(f: &Fixture, on: bool) {
    let settings = RemoteSettings {
        enabled: true,
        folders: vec![f.path("A")],
        allow: AiSwitches {
            propose: on,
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
fn only_what_is_still_in_the_allowed_folders_is_listed_and_undo_needs_the_propose_switch() {
    let f = Fixture::new("undo");
    f.folder("A");
    f.folder("B");
    propose(&f, false);
    *f.app.undos.lock().unwrap() = vec![entry(&f, 2, "A/x.txt"), entry(&f, 1, "B/secret.txt")];

    let Answer::Undos(list) = f.ask(Ask::UndoList) else {
        panic!("應該是清單");
    };
    assert_eq!(list.items.len(), 1);
    assert_eq!((list.items[0].id, list.items[0].paths_total), (2, 1));
    assert!(!serde_json::to_string(&list).unwrap().contains("secret"));
    assert!(!list.note.is_empty());

    refused(&f.ask(Ask::Undo { id: 2 }), Refusal::NotAllowed);
    propose(&f, true);
    // 範圍外的那一件跟不存在一樣。
    refused(&f.ask(Ask::Undo { id: 1 }), Refusal::BadRequest);
    refused(&f.ask(Ask::Undo { id: 9 }), Refusal::BadRequest);

    f.app.hold.store(true, Ordering::SeqCst);
    f.app.ask_user.store(true, Ordering::SeqCst);
    let Answer::Job(job) = f.ask(Ask::Undo { id: 2 }) else {
        panic!("應該在問使用者");
    };
    assert_eq!(job.tool, "undo");
    assert_eq!(f.app.held.lock().unwrap().len(), 1);
}
