//! 工作流程：用記憶體假伺服器跑斷線、取消、滿碟、沒權限、衝突、續傳、怪檔名、連結、大小寫。

mod common;

use std::time::{Duration, Instant};

use common::*;
use fm_core::net::{Command, Decision, Event, FailKind, ItemState, Question, RemoteKind, Work};

const MB: usize = 1 << 20;

fn upload(files: &[std::path::PathBuf], into: &str) -> Work {
    Work::Upload {
        items: files.to_vec(),
        into: path(into),
    }
}

fn read(path: std::path::PathBuf) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[tokio::test]
async fn lists_the_start_folder_in_batches() {
    let mut rig = Rig::new();
    for i in 0..50_000 {
        rig.server.file(&format!("/home/f{i:05}"), b"x");
    }
    let started = Instant::now();
    let id = rig.list(None);
    let (mut total, mut batches, mut first) = (0, 0, None);
    loop {
        match rig.event().await {
            Event::Entries {
                id: i,
                path: at,
                entries,
            } if i == id => {
                assert_eq!(at, path("/home"));
                first.get_or_insert((started.elapsed(), entries.len()));
                total += entries.len();
                batches += 1;
            }
            Event::Listed { id: i, .. } if i == id => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(total, 50_000);
    assert!(batches > 10, "{batches}");
    let (when, size) = first.unwrap();
    assert!(size <= 1000, "{size}");
    println!(
        "第一批 {when:?}，全部 {:?}，{batches} 批",
        started.elapsed()
    );
}

#[tokio::test]
async fn uploads_and_downloads_a_tree_without_touching_existing_files() {
    let mut rig = Rig::new();
    let big = bytes(3 * MB, 7);
    rig.temp.file("src/top/big.bin", &big);
    rig.temp.file("src/top/sub/empty", b"");
    for i in 0..40 {
        rig.temp
            .file(&format!("src/top/sub/{i}"), &bytes(100 + i, 1));
    }
    let single = rig.temp.file("src/one.txt", b"new");
    rig.server.file("/home/one.txt", b"old");

    let items = [rig.temp.0.join("src/top"), single.clone()];
    let done = rig.work(upload(&items, "/home"), Decision::Skip).await;
    assert!(
        matches!(done.items[0].state, ItemState::Done { .. }),
        "{done:?}"
    );
    assert_eq!(done.items[1].state, ItemState::Skipped);
    assert!(!done.resumable);
    assert_eq!(rig.server.data("/home/one.txt").unwrap(), b"old");
    assert_eq!(rig.server.data("/home/top/big.bin").unwrap(), big);
    assert_eq!(rig.server.data("/home/top/sub/39").unwrap(), bytes(139, 1));
    assert!(rig.server.leftovers().is_empty());

    // 保留兩者。
    let done = rig
        .work(
            upload(std::slice::from_ref(&single), "/home"),
            Decision::KeepBoth,
        )
        .await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/one (2).txt").unwrap(), b"new");
    assert_eq!(rig.server.data("/home/one.txt").unwrap(), b"old");

    // 取代。
    let done = rig
        .work(
            upload(std::slice::from_ref(&single), "/home"),
            Decision::Replace,
        )
        .await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/one.txt").unwrap(), b"new");

    // 同名資料夾併進去：裡面同名的檔照選的做，全部略過就什麼都沒動。
    let done = rig
        .work(
            upload(&[rig.temp.0.join("src/top")], "/home"),
            Decision::Skip,
        )
        .await;
    assert_eq!(done.items[0].state, ItemState::Skipped, "{done:?}");
    assert_eq!(rig.server.data("/home/top/big.bin").unwrap(), big);

    // 下載回來核對。
    let out = rig.temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let work = Work::Download {
        items: vec![rig.target("/home/top")],
        into: out.clone(),
    };
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(out.join("top/big.bin")), big);
    assert_eq!(read(out.join("top/sub/5")), bytes(105, 1));
    assert!(read(out.join("top/sub/empty")).is_empty());
}

#[tokio::test]
async fn replacing_without_atomic_rename_keeps_no_backup() {
    let server = Server::new();
    server.state().faults.no_replace = true;
    server.file("/home/a", b"old");
    let mut rig = Rig::with(Setup {
        server,
        ..Default::default()
    });
    let file = rig.temp.file("a", b"newer");
    let done = rig.work(upload(&[file], "/home"), Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/a").unwrap(), b"newer");
    assert!(rig.server.leftovers().is_empty());
}

#[tokio::test]
async fn a_dropped_connection_is_retried_once_then_can_be_continued() {
    let mut rig = Rig::new();
    let data = bytes(5 * MB, 3);
    let file = rig.temp.file("big", &data);
    rig.server.file("/home/big", b"old");
    // 斷一次：自動重連接著傳。
    rig.server.state().faults.cut_after = vec![2 * MB];
    let done = rig
        .work(
            upload(std::slice::from_ref(&file), "/home"),
            Decision::Replace,
        )
        .await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert_eq!(rig.server.state().connects, 2);

    // 斷兩次：失敗，原檔不變，半檔留著。
    rig.server.file("/home/big", b"old");
    rig.server.state().faults.cut_after = vec![2 * MB, 2 * MB];
    let done = rig
        .work(
            upload(std::slice::from_ref(&file), "/home"),
            Decision::Replace,
        )
        .await;
    assert!(!done.all_done() && done.resumable, "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), b"old");
    let parts = rig.server.parts();
    assert!(
        matches!(&parts[..], [p] if p.starts_with("/home/big.")),
        "{parts:?}"
    );

    // 再做一次：接著傳，不是從頭。
    rig.server.state().offsets.clear();
    let done = rig.work(upload(&[file], "/home"), Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert!(rig.server.state().offsets[0] > MB as u64);
    assert!(rig.server.leftovers().is_empty());
}

#[tokio::test]
async fn a_changed_source_starts_over() {
    let mut rig = Rig::new();
    let file = rig.temp.file("big", &bytes(5 * MB, 3));
    rig.server.state().faults.cut_after = vec![3 * MB, 0];
    let done = rig
        .work(upload(std::slice::from_ref(&file), "/home"), Decision::Skip)
        .await;
    assert!(done.resumable, "{done:?}");
    let data = bytes(4 * MB, 9);
    std::fs::write(&file, &data).unwrap();
    rig.server.state().offsets.clear();
    let done = rig.work(upload(&[file], "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.state().offsets[0], 0);
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
}

#[tokio::test]
async fn an_interrupted_folder_is_completed_without_asking_again() {
    let mut rig = Rig::new();
    for i in 0..3 {
        rig.temp.file(&format!("dir/{i}"), &bytes(2 * MB, i));
    }
    rig.server.state().faults.cut_after = vec![3 * MB, 0];
    let dir = rig.temp.0.join("dir");
    let done = rig
        .work(upload(std::slice::from_ref(&dir), "/home"), Decision::Skip)
        .await;
    assert!(done.resumable, "{done:?}");
    rig.server.state().faults.cut_after.clear();
    let (id, event) = rig.prepare(upload(&[dir], "/home")).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert!(clashes.is_empty(), "{clashes:?}");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(done.all_done(), "{done:?}");
    for i in 0..3u8 {
        assert_eq!(
            rig.server.data(&format!("/home/dir/{i}")).unwrap(),
            bytes(2 * MB, i)
        );
    }
}

#[tokio::test]
async fn cancel_and_full_disk_leave_the_old_file_alone() {
    let mut rig = Rig::new();
    let file = rig.temp.file("big", &bytes(4 * MB, 1));
    rig.server.file("/home/big", b"old");
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let (id, _) = rig
        .prepare(upload(std::slice::from_ref(&file), "/home"))
        .await;
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Cancel { id });
    let done = rig.finish(id).await;
    assert!(done.cancelled && done.resumable, "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), b"old");

    rig.server.state().faults.slow = None;
    for part in rig.server.parts() {
        rig.server.state().items.remove(&part);
    }
    rig.server.state().faults.capacity = Some(MB);
    let done = rig
        .work(
            upload(std::slice::from_ref(&file), "/home"),
            Decision::Replace,
        )
        .await;
    assert!(done.failure().contains("滿"), "{done:?}");
    assert!(done.resumable);
    assert_eq!(rig.server.data("/home/big").unwrap(), b"old");
}

#[tokio::test]
async fn cancelled_download_keeps_the_local_file_and_resumes() {
    let mut rig = Rig::new();
    let data = bytes(4 * MB, 5);
    rig.server.file("/home/big", &data);
    let out = rig
        .temp
        .file("out/big", b"mine")
        .parent()
        .unwrap()
        .to_owned();
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let work = Work::Download {
        items: vec![rig.target("/home/big")],
        into: out.clone(),
    };
    let (id, _) = rig.prepare(work.clone()).await;
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Cancel { id });
    let done = rig.finish(id).await;
    assert!(done.cancelled, "{done:?}");
    assert_eq!(read(out.join("big")), b"mine");
    let parts = local_parts(&out, "big");
    let part = std::fs::metadata(&parts[0]).unwrap().len();
    assert!(part > 0 && part < data.len() as u64, "{part}");

    rig.server.state().faults.slow = None;
    let done = rig.work(work, Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(out.join("big")), data);
    // 舊檔在回收筒。
    assert_eq!(read(rig.temp.0.join("bin/big")), b"mine");
    assert!(local_parts(&out, "big").is_empty());
}

#[tokio::test]
async fn replace_is_not_offered_when_the_old_file_cannot_be_recycled() {
    let server = Server::new();
    server.file("/home/a", b"new");
    let mut rig = Rig::with(Setup {
        server,
        bin_refuses: Some("這個磁碟沒有資源回收筒。".into()),
        ..Default::default()
    });
    let out = rig.temp.file("out/a", b"mine").parent().unwrap().to_owned();
    let work = Work::Download {
        items: vec![rig.target("/home/a")],
        into: out.clone(),
    };
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert!(clashes[0].cannot_replace.is_some());
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    let done = rig.finish(id).await;
    assert_eq!(done.items[0].state, ItemState::Skipped);
    assert_eq!(read(out.join("a")), b"mine");
}

#[tokio::test]
async fn overwrite_is_checked_again_before_it_happens() {
    let mut rig = Rig::new();
    let file = rig.temp.file("a", b"new");
    let (id, event) = rig
        .prepare(upload(std::slice::from_ref(&file), "/home"))
        .await;
    assert!(matches!(event, Event::Prepared { .. }));
    rig.server.file("/home/a", b"someone else");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(done.failure().contains("沒有覆蓋"), "{done:?}");
    assert_eq!(rig.server.data("/home/a").unwrap(), b"someone else");

    let (id, _) = rig.prepare(upload(&[file], "/home")).await;
    rig.server.file("/home/a", b"changed again!!");
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    let done = rig.finish(id).await;
    assert!(done.failure().contains("又變了"), "{done:?}");
    assert_eq!(rig.server.data("/home/a").unwrap(), b"changed again!!");
}

#[tokio::test]
async fn hostile_names_case_twins_and_links() {
    let mut rig = Rig::new();
    rig.server.folder("/home/d");
    for (name, data) in [
        ("Readme", "A"),
        ("README", "B"),
        ("CON", "con"),
        ("a:b", "colon"),
        ("a_b", "underscore"),
        ("back\\slash", "s"),
        ("..\\..\\evil", "evil"),
        ("trail. ", "t"),
    ] {
        rig.server.file(&format!("/home/d/{name}"), data.as_bytes());
    }
    rig.server.folder("/home/d/x?y");
    rig.server.file("/home/d/x?y/in:side", b"in");
    rig.server.put("/home/d/link", RemoteKind::Link, b"");
    rig.server.state().extra.insert(
        "/home/d".into(),
        [&b".."[..], b"../../evil", b"a/b", b"x\r\ny", b"\xff\xfe"]
            .iter()
            .map(|n| (n.to_vec(), RemoteKind::File))
            .collect(),
    );
    let out = rig.temp.0.join("deep/er/out");
    std::fs::create_dir_all(&out).unwrap();
    let work = Work::Download {
        items: vec![rig.target("/home/d")],
        into: out.clone(),
    };
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared {
        clashes,
        refused,
        warnings,
        ..
    } = event
    else {
        panic!("{event:?}");
    };
    assert!(clashes.is_empty(), "{clashes:?}");
    // 連結，加上四個解不出或不安全的（`..` 直接略過）。
    assert_eq!(refused.len(), 5, "{refused:#?}");
    let warning = warnings.join("\n");
    assert!(warning.starts_with("8 個檔名"), "{warning}");
    assert_eq!(warning.matches('改').count(), 4, "{warning}");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(done.all_done(), "{done:?}");
    let d = out.join("d");
    for (name, data) in [
        ("README", "B"),
        ("Readme (2)", "A"),
        ("_CON", "con"),
        ("a_b", "underscore"),
        ("a_b (2)", "colon"),
        ("back_slash", "s"),
        (".._.._evil", "evil"),
        ("trail", "t"),
        ("x_y/in_side", "in"),
    ] {
        assert_eq!(read(d.join(name)), data.as_bytes(), "{name}");
    }
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 9);
    // 目的資料夾以外沒有多出東西。
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(out.parent().unwrap()).unwrap().count(), 1);
}

#[tokio::test]
async fn a_renamed_download_never_overwrites() {
    let mut rig = Rig::new();
    rig.server.file("/home/x:y", b"remote");
    rig.server.file("/home/README", b"up");
    rig.server.file("/home/Readme", b"low");
    let out = rig
        .temp
        .file("out/x_y", b"mine")
        .parent()
        .unwrap()
        .to_owned();
    let work = Work::Download {
        items: ["/home/x:y", "/home/Readme", "/home/README"]
            .map(|p| rig.target(p))
            .to_vec(),
        into: out.clone(),
    };
    let done = rig.work(work, Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(out.join("x_y")), b"mine");
    assert_eq!(read(out.join("x_y (2)")), b"remote");
    assert_eq!(read(out.join("Readme")), b"low");
    assert_eq!(read(out.join("README (2)")), b"up");
}

#[tokio::test]
async fn delete_lists_everything_first_and_only_removes_links_themselves() {
    let mut rig = Rig::new();
    rig.server.folder("/home/keep");
    rig.server.file("/home/keep/precious", b"p");
    rig.server.folder("/home/d");
    rig.server.folder("/home/d/sub");
    rig.server.file("/home/d/sub/f", b"f");
    rig.server
        .put("/home/d/link", RemoteKind::Link, b"/home/keep");
    rig.server.folder("/home/locked");
    rig.server.folder("/home/locked/no");
    rig.server
        .state()
        .faults
        .denied
        .insert("/home/locked/no".into());
    let work = Work::Delete {
        items: vec![rig.target("/home/d"), rig.target("/home/locked")],
    };
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared {
        ready,
        refused,
        warnings,
        ..
    } = event
    else {
        panic!("{event:?}");
    };
    assert_eq!((ready, refused.len()), (1, 1), "{refused:?}");
    assert!(warnings[0].contains("不能復原"), "{warnings:?}");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(matches!(done.items[0].state, ItemState::Done { now: None }));
    assert!(!rig.server.exists("/home/d"));
    assert!(rig.server.exists("/home/keep/precious"));
    assert!(rig.server.exists("/home/locked/no"));
}

#[tokio::test]
async fn changes_are_never_resent_after_the_reply_is_lost() {
    let mut rig = Rig::new();
    rig.server.file("/home/a", b"a");
    rig.server.file("/home/b", b"b");
    for work in [
        Work::Rename {
            item: rig.target("/home/a"),
            name: "z".into(),
        },
        Work::Delete {
            items: vec![rig.target("/home/b")],
        },
        Work::CreateFolder {
            parent: path("/home"),
            name: "n".into(),
        },
    ] {
        rig.server.state().log.clear();
        let (id, _) = rig.prepare(work).await;
        rig.server.state().faults.lose_changes = 1;
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
        let done = rig.finish(id).await;
        assert!(
            matches!(done.items[0].state, ItemState::Uncertain { .. }),
            "{done:?}"
        );
        assert_eq!(rig.server.state().log.len(), 1);
    }
}

#[tokio::test]
async fn move_and_rename_ask_before_touching_anything() {
    let mut rig = Rig::new();
    rig.server.folder("/home/to");
    rig.server.file("/home/a", b"new");
    rig.server.file("/home/to/a", b"old");
    let work = Work::Move {
        items: vec![rig.target("/home/a")],
        into: path("/home/to"),
    };
    let done = rig.work(work.clone(), Decision::Skip).await;
    assert_eq!(done.items[0].state, ItemState::Skipped);
    assert_eq!(rig.server.data("/home/to/a").unwrap(), b"old");
    let done = rig.work(work.clone(), Decision::KeepBoth).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/to/a (2)").unwrap(), b"new");

    let (_, event) = rig
        .prepare(Work::Rename {
            item: rig.target("/home/to/a"),
            name: "a (2)".into(),
        })
        .await;
    let Event::Prepared { ready: 0, .. } = event else {
        panic!("{event:?}");
    };
    // 畫面上的資訊過期。
    let mut stale = rig.target("/home/to/a");
    stale.size = Some(99);
    let (_, event) = rig.prepare(Work::Delete { items: vec![stale] }).await;
    let Event::Prepared { ready: 0, .. } = event else {
        panic!("{event:?}");
    };
}

#[tokio::test]
async fn a_server_that_allows_one_line_still_works() {
    for lines in [1, 2] {
        let server = Server::new();
        server.state().faults.most_lines = lines;
        let mut rig = Rig::with(Setup {
            server,
            ..Default::default()
        });
        let files: Vec<_> = (0..4)
            .map(|i| rig.temp.file(&format!("{i}"), &bytes(2 * MB, i)))
            .collect();
        let id = rig.list(None);
        rig.until(|e| matches!(e, Event::Listed { id: i, .. } if i == id).then_some(()))
            .await;
        let done = rig.work(upload(&files, "/home"), Decision::Skip).await;
        assert!(done.all_done(), "{lines}: {done:?}");
    }
}

#[tokio::test]
async fn passwords_are_saved_only_after_success_and_only_when_asked_to() {
    let mut rig = Rig::with(Setup {
        password: Some("right".into()),
        ..Default::default()
    });
    rig.list(None);
    let (ask, question) = rig.ask().await;
    assert!(matches!(
        question,
        Question::Secrets {
            reason: None,
            can_remember: true,
            ..
        }
    ));
    rig.answer(ask, "wrong", true);
    let (ask, question) = rig.ask().await;
    assert!(matches!(
        question,
        Question::Secrets {
            reason: Some(_),
            ..
        }
    ));
    assert!(lock(&rig.vault.0).is_empty());
    rig.answer(ask, "right", true);
    rig.until(|e| matches!(e, Event::Listed { .. }).then_some(()))
        .await;
    let stored = lock(&rig.vault.0)["s1"].clone();
    let open = |site| fm_net::cred::unseal(&site, &stored).map(|s| s.to_string());
    assert_eq!(open(common::site()).as_deref(), Some("right"));
    // 換了主機、埠、協定、帳號或登入方式，存的那份就當作沒有。
    let changes: [fn(&mut fm_core::net::Site); 5] = [
        |s| s.host = "other".into(),
        |s| s.port = 2222,
        |s| s.protocol = fm_core::net::Protocol::FtpsExplicit,
        |s| s.user = "someone".into(),
        |s| s.login = fm_core::net::Login::Key(r"C:\k".into()),
    ];
    for change in changes {
        let mut moved = common::site();
        change(&mut moved);
        assert_eq!(open(moved), None);
    }

    rig.send(Command::Forget { site: "s1".into() });
    rig.send(Command::Disconnect { site: "s1".into() });
    rig.until(|e| matches!(e, Event::Disconnected { .. }).then_some(()))
        .await;
    assert!(lock(&rig.vault.0).is_empty());

    // 取消就是連線失敗，沒有存任何東西。
    let id = rig.list(None);
    let (ask, _) = rig.ask().await;
    rig.send(Command::Answer {
        ask,
        answer: fm_core::net::Answer::Cancel,
    });
    let kind = rig
        .until(|e| match e {
            Event::Failed { id: i, kind, .. } if i == id => Some(kind),
            _ => None,
        })
        .await;
    assert_eq!(kind, FailKind::Cancelled);
}

#[tokio::test]
async fn idle_is_reported_only_when_nothing_is_pending() {
    let mut rig = Rig::with(Setup {
        idle_after: Duration::from_millis(100),
        ..Default::default()
    });
    rig.server.file("/home/a", b"a");
    let (id, _) = rig
        .prepare(Work::Delete {
            items: vec![rig.target("/home/a")],
        })
        .await;
    // 有還沒開始的檢查結果：不能收掉。
    let quiet = tokio::time::timeout(Duration::from_millis(400), rig.events.recv()).await;
    assert!(quiet.is_err(), "{quiet:?}");
    rig.send(Command::Cancel { id });
    let commands = rig
        .until(|e| match e {
            Event::Idle { commands } => Some(commands),
            _ => None,
        })
        .await;
    assert_eq!(commands, 3);
}

#[tokio::test]
async fn a_delete_reports_what_is_inside_each_folder_and_notices_changes() {
    let mut rig = Rig::new();
    rig.server.folder("/home/d");
    rig.server.folder("/home/d/sub");
    rig.server.file("/home/d/a", b"a");
    rig.server.file("/home/d/sub/f", b"f");
    async fn look(rig: &mut Rig) -> fm_core::net::Inside {
        let work = Work::Delete {
            items: vec![rig.target("/home/d")],
        };
        let (_, event) = rig.prepare(work).await;
        let Event::Prepared { mut inside, .. } = event else {
            panic!("{event:?}");
        };
        inside.remove(0)
    }
    let before = look(&mut rig).await;
    assert_eq!((before.files, before.folders), (2, 1), "{before:?}");
    assert_eq!(look(&mut rig).await, before);
    // 件數沒變、深處的檔案改了大小。
    rig.server.file("/home/d/sub/f", b"changed");
    let after = look(&mut rig).await;
    assert_eq!((after.files, after.folders), (2, 1));
    assert_ne!(after.digest, before.digest);
}

#[tokio::test]
async fn a_delete_that_stops_halfway_says_how_far_it_got() {
    for lost in [false, true] {
        let mut rig = Rig::new();
        rig.server.folder("/home/d");
        for name in ["a", "b", "c"] {
            rig.server.file(&format!("/home/d/{name}"), b"x");
        }
        let work = Work::Delete {
            items: vec![rig.target("/home/d")],
        };
        let (id, _) = rig.prepare(work).await;
        {
            let mut state = rig.server.state();
            if lost {
                state.faults.lose_changes = 1;
            } else {
                state.faults.denied.insert("/home/d/b".into());
            }
        }
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
        let done = rig.finish(id).await;
        let said = done.failure();
        assert!(said.contains("資料夾"), "{said}");
        assert!(said.contains("請重新列出"), "{said}");
        let count = if lost { "0 個項目" } else { "2 個項目" };
        assert!(said.contains(count), "{said}");
        assert!(rig.server.exists("/home/d"));
    }
}

#[tokio::test]
async fn a_cancelled_question_is_taken_back_and_the_next_job_asks_again() {
    let mut rig = Rig::with(Setup {
        password: Some("right".into()),
        ..Default::default()
    });
    let first = rig.list(None);
    let (old, _) = rig.ask().await;
    let second = rig.list(None);
    rig.send(Command::Cancel { id: first });
    let gone = rig
        .until(|e| match e {
            Event::AskGone { ask } => Some(ask),
            _ => None,
        })
        .await;
    assert_eq!(gone, old);
    let (ask, _) = rig.ask().await;
    assert_ne!(ask, old);
    // 舊視窗的回答沒有人收。
    rig.answer(old, "wrong", false);
    rig.answer(ask, "right", false);
    rig.until(|e| matches!(e, Event::Listed { id, .. } if id == second).then_some(()))
        .await;
}

#[tokio::test]
async fn cancelling_while_reconnecting_asks_for_a_password_ends_the_job() {
    let mut rig = Rig::with(Setup {
        password: Some("right".into()),
        ..Default::default()
    });
    rig.server.file("/home/a", b"a");
    rig.server.file("/home/b", b"b");
    let items = vec![rig.target("/home/a"), rig.target("/home/b")];
    let id = rig.id();
    rig.send(Command::Prepare {
        id,
        site: "s1".into(),
        work: Work::Delete { items },
        by_ai: false,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    let (ask, _) = rig.ask().await;
    rig.answer(ask, "right", false);
    rig.until(|e| matches!(e, Event::Prepared { .. }).then_some(()))
        .await;
    // 刪第一個的回覆遺失；刪第二個要重新登入。
    rig.server.state().faults.lose_changes = 1;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let (asked, _) = rig.ask().await;
    // 同一條連線上還有別的工作在等。
    let other = rig.list(None);
    rig.send(Command::Cancel { id });
    let mut gone = false;
    let cancelled = rig
        .until(|e| match e {
            Event::AskGone { ask } if ask == asked => {
                gone = true;
                None
            }
            Event::Finished {
                id: i, cancelled, ..
            } if i == id => Some(cancelled),
            _ => None,
        })
        .await;
    assert!(cancelled && gone);
    // 別的工作接著自己問，不受影響。
    let (ask, _) = rig.ask().await;
    rig.answer(ask, "right", false);
    rig.until(|e| matches!(e, Event::Listed { id, .. } if id == other).then_some(()))
        .await;
    assert!(rig.server.exists("/home/b"));
}

#[tokio::test]
async fn cancelling_while_making_folders_asks_for_a_password_ends_the_upload() {
    let mut rig = Rig::with(Setup {
        password: Some("right".into()),
        ..Default::default()
    });
    rig.temp.file("one/a", b"a");
    rig.temp.file("two/b", b"b");
    let folders = [rig.temp.0.join("one"), rig.temp.0.join("two")];
    let id = rig.id();
    rig.send(Command::Prepare {
        id,
        site: "s1".into(),
        work: upload(&folders, "/home"),
        by_ai: false,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    let (ask, _) = rig.ask().await;
    rig.answer(ask, "right", false);
    rig.until(|e| matches!(e, Event::Prepared { .. }).then_some(()))
        .await;
    // 建第一個資料夾的回覆遺失；走到第二個要重新登入。
    rig.server.state().faults.lose_changes = 1;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let (asked, _) = rig.ask().await;
    rig.send(Command::Cancel { id });
    let mut gone = false;
    let cancelled = rig
        .until(|e| match e {
            Event::AskGone { ask } if ask == asked => {
                gone = true;
                None
            }
            Event::Finished { cancelled, .. } => Some(cancelled),
            _ => None,
        })
        .await;
    assert!(cancelled && gone);
    assert!(!rig.server.exists("/home/two"));
}

#[tokio::test]
async fn a_half_deleted_folder_lists_what_is_left() {
    let mut rig = Rig::new();
    rig.server.folder("/home/d");
    for name in ["a", "b", "c"] {
        rig.server.file(&format!("/home/d/{name}"), b"x");
    }
    let items = vec![rig.target("/home/d")];
    let (id, _) = rig.prepare(Work::Delete { items }).await;
    rig.server.state().faults.denied.insert("/home/d/b".into());
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let mut left = rig
        .until(|e| match e {
            Event::Finished { left, .. } => Some(left),
            _ => None,
        })
        .await;
    left.sort();
    assert_eq!(left, ["/home/d", "/home/d/b"]);
}

#[tokio::test]
async fn the_upload_check_notices_local_files_changing() {
    let mut rig = Rig::new();
    let temp = Temp::new("digest");
    temp.file("up/sub/a.txt", b"a");
    let work = upload(&[temp.0.join("up")], "/home");
    let digest = |event: Event| match event {
        Event::Prepared { inside, .. } => (inside[0].files, inside[0].folders, inside[0].digest),
        other => panic!("{other:?}"),
    };
    let first = digest(rig.prepare(work.clone()).await.1);
    assert_eq!((first.0, first.1), (1, 2));
    assert_eq!(digest(rig.prepare(work.clone()).await.1), first);
    temp.file("up/sub/a.txt", b"longer");
    assert_ne!(digest(rig.prepare(work).await.1).2, first.2);
}

#[tokio::test]
async fn a_folder_of_the_same_name_is_merged_like_windows_does() {
    let mut rig = Rig::new();
    for name in ["new.txt", "same.txt", "sub/deep.txt", "kind", "linked/x"] {
        rig.temp.file(&format!("top/{name}"), b"mine");
    }
    let server = &rig.server;
    server.folder("/home/top");
    server.folder("/home/top/sub");
    server.file("/home/top/same.txt", b"theirs");
    server.file("/home/top/extra.txt", b"extra");
    server.folder("/home/top/kind");
    server.folder("/home/elsewhere");
    server.put("/home/top/linked", RemoteKind::Link, b"/home/elsewhere");

    let items = [rig.temp.0.join("top")];
    let (id, event) = rig.prepare(upload(&items, "/home")).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    // 只有同名的檔要問；一邊檔一邊資料夾、捷徑連結的不能取代。
    let ask = |name: &str| {
        clashes
            .iter()
            .find(|c| c.existing.path.ends_with(name))
            .unwrap_or_else(|| panic!("{name}: {clashes:?}"))
    };
    assert_eq!(clashes.len(), 3, "{clashes:?}");
    assert!(ask("same.txt").cannot_replace.is_none());
    assert!(ask("kind").cannot_replace.is_some());
    assert!(ask("linked").cannot_replace.is_some());
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace; 3],
    });
    rig.finish(id).await;

    let server = &rig.server;
    assert_eq!(server.data("/home/top/new.txt").unwrap(), b"mine");
    assert_eq!(server.data("/home/top/sub/deep.txt").unwrap(), b"mine");
    assert_eq!(server.data("/home/top/same.txt").unwrap(), b"mine");
    assert_eq!(server.data("/home/top/extra.txt").unwrap(), b"extra");
    assert!(!server.exists("/home/elsewhere/x"));
    assert!(!server.exists("/home/top/linked/x"));
}

#[tokio::test]
async fn continuing_with_replace_is_not_fooled_by_a_look_alike_copy() {
    let mut rig = Rig::new();
    let data = bytes(3 * MB, 9);
    rig.temp.file("top/a.bin", &data);
    rig.server.folder("/home/top");
    rig.server.file("/home/top/a.bin", b"old");
    let items = [rig.temp.0.join("top")];
    // 以前做過一次「兩個都留」：旁邊有大小、時間都一樣的 (2)。
    let done = rig.work(upload(&items, "/home"), Decision::KeepBoth).await;
    assert!(done.all_done() && !done.resumable, "{done:?}");

    rig.server.state().faults.capacity = Some(MB);
    let done = rig.work(upload(&items, "/home"), Decision::Replace).await;
    assert!(!done.all_done() && done.resumable, "{done:?}");
    assert_eq!(rig.server.data("/home/top/a.bin").unwrap(), b"old");

    rig.server.state().faults.capacity = None;
    let done = rig.work(upload(&items, "/home"), Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/top/a.bin").unwrap(), data);
}

#[tokio::test]
async fn continuing_an_upload_with_keep_both_makes_no_third_copy() {
    let mut rig = Rig::new();
    for name in ["one.txt", "kind", "sub/x"] {
        rig.temp.file(&format!("top/{name}"), b"mine");
    }
    rig.temp.file("top/zz.bin", &bytes(3 * MB, 1));
    rig.server.folder("/home/top");
    rig.server.file("/home/top/one.txt", b"theirs");
    rig.server.folder("/home/top/kind");
    rig.server.file("/home/top/sub", b"a file");
    let items = [rig.temp.0.join("top")];

    rig.server.state().faults.capacity = Some(MB);
    let done = rig.work(upload(&items, "/home"), Decision::KeepBoth).await;
    assert!(!done.all_done() && done.resumable, "{done:?}");
    assert_eq!(rig.server.data("/home/top/one (2).txt").unwrap(), b"mine");

    rig.server.state().faults.capacity = None;
    let (id, event) = rig.prepare(upload(&items, "/home")).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert!(clashes.is_empty(), "{clashes:?}");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/top/kind (2)").unwrap(), b"mine");
    assert_eq!(rig.server.data("/home/top/sub (2)/x").unwrap(), b"mine");
    let third: Vec<String> = rig
        .server
        .state()
        .items
        .keys()
        .filter(|k| k.contains("(3)"))
        .cloned()
        .collect();
    assert!(third.is_empty(), "{third:?}");
}

#[tokio::test]
async fn continuing_a_download_with_keep_both_makes_no_third_copy() {
    let mut rig = Rig::new();
    rig.server.folder("/home/top");
    rig.server.file("/home/top/one.txt", b"server");
    rig.server.file("/home/top/kind", b"server");
    rig.server.folder("/home/top/sub");
    rig.server.file("/home/top/sub/x", b"server");
    rig.server.file("/home/top/zz", b"server");
    let out = rig.temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let work = Work::Download {
        items: vec![rig.target("/home/top")],
        into: out.clone(),
    };
    // 資料夾是這次下載建的，做到一半中斷。
    rig.server
        .state()
        .faults
        .denied
        .insert("/home/top/zz".into());
    let done = rig.work(work.clone(), Decision::Skip).await;
    assert!(!done.all_done() && done.resumable, "{done:?}");

    // 之後本機那幾項變了：接著做時會問，選「兩個都留」，又中斷一次。
    let top = out.join("top");
    std::fs::write(top.join("one.txt"), b"mine").unwrap();
    std::fs::remove_file(top.join("kind")).unwrap();
    std::fs::create_dir(top.join("kind")).unwrap();
    std::fs::remove_dir_all(top.join("sub")).unwrap();
    std::fs::write(top.join("sub"), b"mine").unwrap();
    let done = rig.work(work.clone(), Decision::KeepBoth).await;
    assert!(!done.all_done() && done.resumable, "{done:?}");
    assert_eq!(read(top.join("one (2).txt")), b"server");

    rig.server.state().faults.denied.clear();
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert!(clashes.is_empty(), "{clashes:?}");
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(out.join("top/kind (2)")), b"server");
    assert_eq!(read(out.join("top/sub (2)/x")), b"server");
    for name in ["one (3).txt", "kind (3)", "sub (3)"] {
        assert!(!out.join("top").join(name).exists(), "{name}");
    }
}

#[tokio::test]
async fn an_ai_download_leaves_nothing_in_a_protected_folder() {
    let mut rig = Rig::new();
    rig.server.folder("/home/top");
    rig.server.folder("/home/top/start");
    rig.server.file("/home/top/ok.txt", b"ok");
    rig.server.file("/home/top/start/evil.bat", b"evil");
    rig.server.file("/home/top/start.txt", b"fine");
    let out = rig.temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    // 假的「啟動」資料夾：還不存在，下載要建它。
    fm_win::keep_out::protect(&out.join("top").join("start"));

    let id = rig.id();
    rig.send(Command::Prepare {
        id,
        site: "s1".into(),
        work: Work::Download {
            items: vec![rig.target("/home/top")],
            into: out.clone(),
        },
        by_ai: true,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    rig.until(|e| matches!(e, Event::Prepared { id: i, .. } if i == id).then_some(()))
        .await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(
        matches!(done.items[0].state, ItemState::Failed { .. }),
        "{done:?}"
    );
    assert!(!out.join("top/start").exists());
    assert_eq!(read(out.join("top/ok.txt")), b"ok");
    assert_eq!(read(out.join("top/start.txt")), b"fine");

    // 使用者自己下載同一份照常。
    let mine = rig.temp.0.join("mine");
    std::fs::create_dir(&mine).unwrap();
    fm_win::keep_out::protect(&mine.join("top").join("start"));
    let work = Work::Download {
        items: vec![rig.target("/home/top")],
        into: mine.clone(),
    };
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(mine.join("top/start/evil.bat")), b"evil");
}

#[tokio::test]
async fn an_allowed_startup_download_writes_only_the_names_that_were_shown() {
    let mut rig = Rig::new();
    rig.server.file("/home/run.bat", b"run");
    rig.server.file("/home/other.bat", b"other");
    let out = rig.temp.0.join("start");
    std::fs::create_dir(&out).unwrap();
    fm_win::keep_out::protect_startup(&out, false);
    let real = std::fs::canonicalize(&out).unwrap();
    let real = std::path::PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"));

    let id = rig.id();
    rig.send(Command::Prepare {
        id,
        site: "s1".into(),
        work: Work::Download {
            items: vec![rig.target("/home/run.bat"), rig.target("/home/other.bat")],
            into: out.clone(),
        },
        by_ai: true,
        grant: vec![fm_core::ai_job::StartupPlace {
            folder: real,
            names: vec!["run.bat".into()],
            all_users: false,
        }],
        exact: Vec::new(),
    });
    rig.until(|e| matches!(e, Event::Prepared { id: i, .. } if i == id).then_some(()))
        .await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert_eq!(read(out.join("run.bat")), b"run", "{done:?}");
    assert!(!out.join("other.bat").exists(), "{done:?}");
}

/// 單一大檔傳到一半暫停：停住不動，繼續後內容正確。上傳、下載都是。
#[tokio::test]
async fn a_large_file_pauses_midway_and_finishes_after_resume() {
    let mut rig = Rig::new();
    let data = bytes(4 * MB, 7);
    let file = rig.temp.file("big", &data);
    rig.server.file("/home/down", &data);
    let out = rig.temp.file("out/keep", b"").parent().unwrap().to_owned();
    let download = Work::Download {
        items: vec![rig.target("/home/down")],
        into: out.clone(),
    };
    for work in [upload(std::slice::from_ref(&file), "/home"), download] {
        rig.server.state().faults.slow = Some(Duration::from_millis(20));
        let (id, _) = rig.prepare(work).await;
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
        rig.until(|e| match e {
            Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
            _ => None,
        })
        .await;
        rig.send(Command::Pause { id, paused: true });
        // 在路上的那一塊收完之後，數字就不再動。
        let settled = |count: usize| {
            let mut last = None;
            let mut same = 0;
            move |e: Event| match e {
                Event::Progress { progress, .. } => {
                    same = if last == Some(progress.bytes_done) {
                        same + 1
                    } else {
                        0
                    };
                    last = Some(progress.bytes_done);
                    (same >= count).then_some(progress.bytes_done)
                }
                _ => None,
            }
        };
        let stopped = rig.until(settled(4)).await;
        assert!(stopped < data.len() as u64, "{stopped}");
        rig.server.state().faults.slow = None;
        rig.send(Command::Pause { id, paused: false });
        let done = rig.finish(id).await;
        assert!(done.all_done(), "{done:?}");
    }
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert_eq!(read(out.join("down")), data);
}

/// 暫停中的傳輸把兩條線讓出來：同一台的別的傳輸做得完；按繼續時沒有空位就說排隊中。
#[tokio::test]
async fn a_paused_transfer_gives_its_lines_to_others() {
    let mut rig = Rig::new();
    let data = bytes(2 * MB, 5);
    let mine: Vec<_> = (0..2)
        .map(|i| rig.temp.file(&format!("a{i}"), &data))
        .collect();
    let others: Vec<_> = (0..2)
        .map(|i| rig.temp.file(&format!("b{i}"), &data))
        .collect();
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let (first, _) = rig.prepare(upload(&mine, "/home")).await;
    rig.send(Command::Start {
        id: first,
        decisions: Vec::new(),
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Pause {
        id: first,
        paused: true,
    });
    rig.server.state().faults.slow = None;
    let done = rig.work(upload(&others, "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");

    // 兩條線被第三件占著時按繼續：排隊中，空出來才接著傳。
    rig.server.state().faults.slow = Some(Duration::from_millis(100));
    let busy: Vec<_> = (0..2)
        .map(|i| rig.temp.file(&format!("c{i}"), &data))
        .collect();
    let (third, _) = rig.prepare(upload(&busy, "/home")).await;
    rig.send(Command::Start {
        id: third,
        decisions: Vec::new(),
    });
    rig.until(|e| match e {
        Event::Progress { id, progress } if id == third && progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Pause {
        id: first,
        paused: false,
    });
    let queued = fm_core::t!(app_archive::queued);
    rig.until(|e| match e {
        Event::Progress { id, progress } if id == first => {
            (progress.note.as_deref() == Some(queued)).then_some(())
        }
        _ => None,
    })
    .await;
    rig.server.state().faults.slow = None;
    let done = rig.finish(first).await;
    assert!(done.all_done(), "{done:?}");
    for name in ["a0", "a1", "b0", "b1"] {
        assert_eq!(rig.server.data(&format!("/home/{name}")).unwrap(), data);
    }
}

/// 只准一條線的伺服器：暫停中的傳輸還占著連線，別的等它，繼續後兩件都做完。
#[tokio::test]
async fn pausing_on_a_one_line_server_never_locks_up() {
    let server = Server::new();
    server.state().faults.most_lines = 1;
    let mut rig = Rig::with(Setup {
        server,
        ..Default::default()
    });
    let data = bytes(2 * MB, 9);
    let first_file = rig.temp.file("one", &data);
    let second_file = rig.temp.file("two", &data);
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let (first, _) = rig
        .prepare(upload(std::slice::from_ref(&first_file), "/home"))
        .await;
    let (second, _) = rig
        .prepare(upload(std::slice::from_ref(&second_file), "/home"))
        .await;
    rig.send(Command::Start {
        id: first,
        decisions: Vec::new(),
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Pause {
        id: first,
        paused: true,
    });
    rig.send(Command::Start {
        id: second,
        decisions: Vec::new(),
    });
    tokio::time::sleep(Duration::from_millis(700)).await;
    rig.server.state().faults.slow = None;
    rig.send(Command::Pause {
        id: first,
        paused: false,
    });
    let mut left = vec![first, second];
    while !left.is_empty() {
        rig.until(|e| match e {
            Event::Finished { id, items, .. } => {
                assert!(
                    items
                        .iter()
                        .all(|i| matches!(i.state, ItemState::Done { .. })),
                    "{items:?}"
                );
                left.retain(|&known| known != id);
                Some(())
            }
            _ => None,
        })
        .await;
    }
}

/// 暫停中也能取消。
#[tokio::test]
async fn a_paused_transfer_can_still_be_cancelled() {
    let mut rig = Rig::new();
    let file = rig.temp.file("big", &bytes(4 * MB, 3));
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let (id, _) = rig
        .prepare(upload(std::slice::from_ref(&file), "/home"))
        .await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    rig.send(Command::Pause { id, paused: true });
    rig.send(Command::Cancel { id });
    let done = rig.finish(id).await;
    assert!(done.cancelled, "{done:?}");
}

/// 「編輯」靠「上傳的事前檢查」比遠端那份有沒有變：沒變時兩次一樣，改過就不一樣；
/// 下載到副本資料夾、改完用「取代」傳回去。
#[tokio::test]
async fn an_edited_copy_goes_back_and_a_changed_original_is_noticed() {
    let mut rig = Rig::new();
    rig.server.file("/home/a.conf", b"one");
    let folder = rig.temp.file("edit/keep", b"").parent().unwrap().to_owned();
    let done = rig
        .work(
            Work::Download {
                items: vec![rig.target("/home/a.conf")],
                into: folder.clone(),
            },
            Decision::Skip,
        )
        .await;
    assert!(done.all_done(), "{done:?}");
    let local = folder.join("a.conf");
    let back = upload(std::slice::from_ref(&local), "/home");
    let mut seen = Vec::new();
    for change in [false, false, true] {
        if change {
            rig.server.file("/home/a.conf", b"someone else");
        }
        let (id, event) = rig.prepare(back.clone()).await;
        let Event::Prepared { clashes, .. } = event else {
            panic!("{event:?}");
        };
        seen.push((clashes[0].existing.size, clashes[0].existing.modified));
        rig.send(Command::Cancel { id });
    }
    assert_eq!(seen[0], seen[1]);
    assert_ne!(seen[1], seen[2]);
    std::fs::write(&local, b"mine, edited").unwrap();
    let done = rig.work(back, Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/a.conf").unwrap(), b"mine, edited");
}

fn zone(path: &std::path::Path) -> Option<String> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::read_to_string(stream).ok()
}

fn unix_seconds(path: &std::path::Path) -> u64 {
    let time = std::fs::metadata(path).unwrap().modified().unwrap();
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[tokio::test]
async fn downloaded_programs_archives_and_images_are_marked_and_keep_the_server_time() {
    let mut rig = Rig::new();
    rig.server.folder("/home/d");
    let marked = [
        "setup.exe",
        "run.PS1",
        "page.url",
        "a.zip",
        "a.7z",
        "a.iso",
        "a.VHDX",
        "b.7z.001",
        "b.z01",
    ];
    let plain = ["a.docx", "a.jpg", "a.mp4", "a.mp4.001", "readme"];
    for name in marked.iter().chain(&plain) {
        rig.server.file(&format!("/home/d/{name}"), b"new");
    }
    rig.server.folder("/home/d/sub");
    rig.server.file("/home/d/sub/inner.bat", b"new");
    let out = rig.temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let work = Work::Download {
        items: vec![rig.target("/home/d")],
        into: out.clone(),
    };
    let done = rig.work(work.clone(), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    for name in marked.iter().copied().chain(["sub/inner.bat"]) {
        let file = out.join("d").join(name);
        assert_eq!(
            zone(&file).as_deref(),
            Some("[ZoneTransfer]\r\nZoneId=3\r\n"),
            "{name}"
        );
        assert_eq!(unix_seconds(&file), 1_700_000_000, "{name}");
        assert_eq!(read(file), b"new", "{name}");
    }
    for name in plain {
        let file = out.join("d").join(name);
        assert_eq!(zone(&file), None, "{name}");
        assert_eq!(unix_seconds(&file), 1_700_000_000, "{name}");
    }

    // 取代：換上去的新檔有標記。兩個都留：另存的那一份也有。
    let into = out.join("d");
    let exe = into.join("setup.exe");
    let single = Work::Download {
        items: vec![rig.target("/home/d/setup.exe")],
        into: into.clone(),
    };
    for (decision, result) in [
        (Decision::Replace, "setup.exe"),
        (Decision::KeepBoth, "setup (2).exe"),
    ] {
        std::fs::write(&exe, b"mine, longer").unwrap();
        let done = rig.work(single.clone(), decision).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(read(into.join(result)), b"new");
        assert_eq!(
            zone(&into.join(result)).as_deref(),
            Some("[ZoneTransfer]\r\nZoneId=3\r\n"),
            "{result}"
        );
    }
}

#[tokio::test]
async fn a_resumed_download_is_marked_and_the_edit_copy_is_not() {
    let mut rig = Rig::new();
    let data = bytes(4 * MB, 7);
    rig.server.file("/home/big.exe", &data);
    let out = rig.temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    rig.server.state().faults.slow = Some(Duration::from_millis(20));
    let work = Work::Download {
        items: vec![rig.target("/home/big.exe")],
        into: out.clone(),
    };
    let (id, _) = rig.prepare(work.clone()).await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } if progress.bytes_done > 0 => Some(()),
        _ => None,
    })
    .await;
    rig.send(Command::Cancel { id });
    assert!(rig.finish(id).await.cancelled);
    assert!(!out.join("big.exe").exists());
    rig.server.state().faults.slow = None;
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(read(out.join("big.exe")), data);
    assert!(zone(&out.join("big.exe")).is_some());
    assert_eq!(unix_seconds(&out.join("big.exe")), 1_700_000_000);

    // 「編輯」的暫存副本在設定資料夾的 `edit` 底下。
    let copy = rig.temp.0.join("state/edit/1/f");
    std::fs::create_dir_all(&copy).unwrap();
    let work = Work::Download {
        items: vec![rig.target("/home/big.exe")],
        into: copy.clone(),
    };
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(zone(&copy.join("big.exe")), None);
}

/// 計畫：照給的名稱傳；目的地有同名的（資料夾也是）列成衝突，不併、不另外取名。
#[tokio::test]
async fn exact_names_are_used_and_same_names_are_reported() {
    let mut rig = Rig::new();
    rig.server.file("/home/a.txt", b"old");
    rig.server.folder("/home/d");
    rig.temp.file("a.txt", b"new");
    rig.temp.file("d/in.txt", b"in");
    let out = rig.temp.0.join("out");
    std::fs::create_dir_all(out.join("d")).unwrap();
    let source = |name: &str| rig.temp.0.join(name);
    let (file, folder) = (source("a.txt"), source("d"));
    let named = |path: &std::path::Path, name: &str| (path.display().to_string(), name.to_owned());
    let mut send = async |work: Work, exact: Vec<(String, String)>| {
        let id = rig.id();
        rig.send(Command::Prepare {
            id,
            site: "s1".into(),
            work,
            by_ai: true,
            grant: Vec::new(),
            exact,
        });
        let clashes = rig
            .until(|e| match e {
                Event::Prepared { id: i, clashes, .. } if i == id => Some(clashes.len()),
                _ => None,
            })
            .await;
        if clashes == 0 {
            rig.send(Command::Start {
                id,
                decisions: Vec::new(),
            });
            rig.finish(id).await;
        }
        clashes
    };
    let up = upload(&[file.clone(), folder.clone()], "/home");
    let same = vec![named(&file, "a.txt"), named(&folder, "d")];
    assert_eq!(send(up.clone(), same).await, 2);
    let other = vec![named(&file, "a (2).txt"), named(&folder, "d (2)")];
    assert_eq!(send(up, other).await, 0);
    let down = Work::Download {
        items: vec![
            fm_core::net::RemoteTarget {
                path: path("/home/a.txt"),
                kind: fm_core::net::RemoteKind::File,
                size: None,
                modified: None,
            },
            fm_core::net::RemoteTarget {
                path: path("/home/d (2)"),
                kind: fm_core::net::RemoteKind::Folder,
                size: None,
                modified: None,
            },
        ],
        into: out.clone(),
    };
    let names = |a: &str, d: &str| {
        vec![
            ("/home/a.txt".to_owned(), a.to_owned()),
            ("/home/d (2)".to_owned(), d.to_owned()),
        ]
    };
    assert_eq!(send(down.clone(), names("a.txt", "d")).await, 1);
    assert_eq!(send(down, names("a (2).txt", "d (3)")).await, 0);
    assert_eq!(
        rig.server.data("/home/a.txt").as_deref(),
        Some(b"old".as_slice())
    );
    assert_eq!(
        rig.server.data("/home/a (2).txt").as_deref(),
        Some(b"new".as_slice())
    );
    assert_eq!(
        rig.server.data("/home/d (2)/in.txt").as_deref(),
        Some(b"in".as_slice())
    );
    assert!(!rig.server.exists("/home/d/in.txt"));
    assert_eq!(read(out.join("a (2).txt")), b"old");
    assert_eq!(read(out.join("d (3)").join("in.txt")), b"in");
    assert!(!out.join("a.txt").exists() && !out.join("d").join("in.txt").exists());
}
