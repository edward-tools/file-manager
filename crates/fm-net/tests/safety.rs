//! 傳輸的安全：半檔是誰的、FTP 怎麼接著傳、大概的時間、關閉時的取代。

mod common;

use std::time::Duration;

use common::*;
use fm_core::net::{Command, Decision, Event, ItemState, Protocol, Work};

const MB: usize = 1 << 20;

fn upload(file: &std::path::Path, into: &str) -> Work {
    Work::Upload {
        items: vec![file.to_owned()],
        into: path(into),
    }
}

fn ftp() -> Rig {
    let rig = Rig::with(Setup {
        protocol: Protocol::Ftp,
        ..Default::default()
    });
    rig.server.state().faults.append_only = true;
    rig
}

/// 傳到一半切斷（自動重連）、切兩次（按「繼續」）：內容都要對。
#[tokio::test]
async fn ftp_continues_from_the_size_on_the_server() {
    let mut rig = ftp();
    let data = bytes(5 * MB, 3);
    let file = rig.temp.file("big", &data);
    rig.server.state().faults.cut_after = vec![3 * MB];
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert_eq!(rig.server.state().offsets, [0, 3 * MB as u64]);

    rig.server.state().items.remove("/home/big");
    rig.server.state().faults.cut_after = vec![2 * MB, MB];
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(!done.all_done() && done.resumable, "{done:?}");
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert!(rig.server.leftovers().is_empty());
}

#[tokio::test]
async fn a_server_that_refuses_to_append_gets_the_whole_file_again() {
    let mut rig = ftp();
    let data = bytes(5 * MB, 4);
    let file = rig.temp.file("big", &data);
    rig.server.state().faults.refuse_append = true;
    rig.server.state().faults.cut_after = vec![3 * MB];
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert!(rig.server.leftovers().is_empty());
}

#[tokio::test]
async fn only_its_own_part_file_is_ever_removed() {
    let mut rig = Rig::new();
    rig.server.file("/home/big.fmpart", b"mine");
    rig.server
        .file("/home/big.0123456789abcdef.fmpart", b"other");
    let file = rig.temp.file("big", &bytes(5 * MB, 3));
    rig.server.state().faults.cut_after = vec![3 * MB, 0];
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(done.resumable, "{done:?}");
    assert_eq!(rig.server.parts().len(), 3);
    // 來源換了版本：舊的那一個清掉，別人的不碰。
    let data = bytes(4 * MB, 9);
    std::fs::write(&file, &data).unwrap();
    let done = rig.work(upload(&file, "/home"), Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/big").unwrap(), data);
    assert_eq!(
        rig.server.parts(),
        ["/home/big.0123456789abcdef.fmpart", "/home/big.fmpart"]
    );
}

#[tokio::test]
async fn two_jobs_never_write_the_same_destination() {
    let mut rig = Rig::new();
    let file = rig.temp.file("big", &bytes(MB, 3));
    rig.server.state().faults.slow = Some(Duration::from_millis(50));
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (id, event) = rig.prepare(upload(&file, "/home")).await;
        assert!(matches!(event, Event::Prepared { .. }), "{event:?}");
        ids.push(id);
    }
    for &id in &ids {
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
    }
    let mut states = Vec::new();
    while states.len() < 2 {
        if let Event::Finished { items, .. } = rig.event().await {
            states.push(items[0].state.clone());
        }
    }
    let done = states
        .iter()
        .filter(|s| matches!(s, ItemState::Done { .. }))
        .count();
    assert_eq!(done, 1, "{states:?}");
    assert!(
        states
            .iter()
            .any(|s| matches!(s, ItemState::Failed { message, .. } if message.contains("另一個"))),
        "{states:?}"
    );
}

#[tokio::test]
async fn rough_listing_times_do_not_turn_finished_files_into_clashes() {
    let mut rig = Rig::new();
    rig.server.state().faults.rough_times = true;
    for i in 0..3 {
        rig.temp.file(&format!("dir/{i}"), &bytes(2 * MB, i));
    }
    let dir = rig.temp.0.join("dir");
    rig.server.state().faults.cut_after = vec![5 * MB, 0];
    let done = rig.work(upload(&dir, "/home"), Decision::Skip).await;
    assert!(done.resumable, "{done:?}");
    rig.server.state().faults.cut_after.clear();
    // 傳好的兩個不問。
    let (_, event) = rig.prepare(upload(&dir, "/home")).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert!(clashes.is_empty(), "{clashes:?}");
    // 傳好的其中一個改了內容：只問它，取代要成功。
    std::fs::write(dir.join("1"), b"changed").unwrap();
    let (_, event) = rig.prepare(upload(&dir, "/home")).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!(clashes.len(), 1, "{clashes:?}");
    let done = rig.work(upload(&dir, "/home"), Decision::Replace).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/dir/1").unwrap(), b"changed");
    assert_eq!(rig.server.data("/home/dir/2").unwrap(), bytes(2 * MB, 2));
}

/// 沒有原地取代的伺服器：舊檔改名之後、新檔改名之前關視窗，也要做完。
#[tokio::test]
async fn closing_waits_for_a_replacement_to_finish() {
    let mut rig = Rig::new();
    rig.server.file("/home/a", b"old");
    let file = rig.temp.file("a", b"new content");
    {
        let mut state = rig.server.state();
        state.faults.no_replace = true;
        state.faults.slow_rename = Some(Duration::from_secs(4));
    }
    let (id, _) = rig.prepare(upload(&file, "/home")).await;
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    // 等舊檔被改名，再關掉。
    while rig.server.exists("/home/a") {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rig.commands = tokio::sync::mpsc::unbounded_channel().0;
    tokio::time::timeout(Duration::from_secs(30), &mut rig.engine)
        .await
        .expect("引擎沒結束")
        .unwrap();
    // 引擎結束前結果就要送出去了（行程結束後就沒機會了）。
    let mut finished = false;
    while let Ok(event) = rig.events.try_recv() {
        finished |= matches!(event, Event::Finished { .. });
    }
    assert!(finished, "沒有送出結果");
    assert_eq!(rig.server.data("/home/a").unwrap(), b"new content");
    assert!(
        rig.server.leftovers().is_empty(),
        "{:?}",
        rig.server.leftovers()
    );
}

/// 開始取代之後、第一個改名之前的每一步都能立刻取消。
#[tokio::test]
async fn cancel_works_until_the_first_rename() {
    for (hang, no_replace) in [
        ("mtime", false),
        ("stat /home/a", false),
        ("stat /home/a.fmold1", true),
    ] {
        let mut rig = Rig::new();
        rig.server.file("/home/a", b"old");
        let file = rig.temp.file("a", b"new content");
        let (id, _) = rig.prepare(upload(&file, "/home")).await;
        {
            let mut state = rig.server.state();
            state.faults.no_replace = no_replace;
            state.faults.hang.insert(hang.to_owned());
        }
        rig.send(Command::Start {
            id,
            decisions: vec![Decision::Replace],
        });
        while rig.server.state().hung == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        rig.send(Command::Cancel { id });
        let done = tokio::time::timeout(Duration::from_secs(5), rig.finish(id))
            .await
            .unwrap_or_else(|_| panic!("{hang}：取消不掉"));
        assert!(done.cancelled, "{hang}: {done:?}");
        assert_eq!(rig.server.data("/home/a").unwrap(), b"old", "{hang}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_replacement_that_never_answers_is_reported_uncertain() {
    let mut rig = Rig::new();
    rig.server.file("/home/a", b"old");
    let file = rig.temp.file("a", b"new content");
    rig.server.state().faults.hang.insert("replace".to_owned());
    let done = rig.work(upload(&file, "/home"), Decision::Replace).await;
    assert!(
        matches!(&done.items[0].state, ItemState::Uncertain { message } if message.contains("60 秒")),
        "{done:?}"
    );
}

#[tokio::test]
async fn a_source_that_changes_during_upload_leaves_no_part_behind() {
    for size in [MB / 2, 2 * MB] {
        let mut rig = Rig::new();
        let file = rig.temp.file("a", &bytes(size, 3));
        rig.server.state().faults.slow = Some(Duration::from_millis(100));
        let (id, _) = rig.prepare(upload(&file, "/home")).await;
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
        while rig.server.parts().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        let done = rig.finish(id).await;
        assert!(
            matches!(&done.items[0].state, ItemState::Failed { message, .. } if message.contains("改變了")),
            "{done:?}"
        );
        assert!(rig.server.parts().is_empty(), "{:?}", rig.server.parts());
    }
}

/// 兩台主機下載到同一個本機檔也要互斥。
#[tokio::test]
async fn two_hosts_never_write_the_same_local_file() {
    let mut rig = Rig::new();
    let mut other = site();
    other.id = "s2".into();
    other.host = "localhost".into();
    rig.send(Command::Site {
        site: Box::new(other),
    });
    rig.server.file("/home/big", &bytes(2 * MB, 3));
    rig.server.state().faults.slow = Some(Duration::from_millis(50));
    let into = rig.temp.0.join("out");
    std::fs::create_dir(&into).unwrap();
    let item = rig.target("/home/big");
    let mut ids = Vec::new();
    for name in ["s1", "s2"] {
        let id = rig.id();
        rig.send(Command::Prepare {
            id,
            site: name.into(),
            work: Work::Download {
                items: vec![item.clone()],
                into: into.clone(),
            },
            by_ai: false,
            grant: Vec::new(),
            exact: Vec::new(),
        });
        rig.until(|e| matches!(e, Event::Prepared { id: i, .. } if i == id).then_some(()))
            .await;
        ids.push(id);
    }
    for &id in &ids {
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
    }
    let mut states = Vec::new();
    while states.len() < 2 {
        if let Event::Finished { items, .. } = rig.event().await {
            states.push(items[0].state.clone());
        }
    }
    assert!(
        states
            .iter()
            .any(|s| matches!(s, ItemState::Failed { message, .. } if message.contains("另一個"))),
        "{states:?}"
    );
}
