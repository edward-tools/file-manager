//! 同一台主機內複製：用記憶體假伺服器跑衝突、取消、斷線、不能改名。
//! 假伺服器沒有 `copy-data`，走的是「經過這台電腦」那一條。

mod common;

use std::time::Duration;

use common::*;
use fm_core::net::{Answer, Command, Decision, Event, ItemState, Protocol, RemoteKind, Work};

const MB: usize = 1 << 20;

fn copy(rig: &Rig, items: &[&str], into: &str) -> Work {
    Work::Copy {
        items: items.iter().map(|p| rig.target(p)).collect(),
        into: path(into),
    }
}

fn rig(protocol: Protocol) -> Rig {
    let rig = Rig::with(Setup {
        protocol,
        ..Setup::default()
    });
    rig.server.folder("/home/src");
    rig.server.folder("/home/dst");
    rig
}

/// 傳到一半就停在那裡的大檔，回目前的暫時檔。
async fn half_way(rig: &mut Rig) {
    loop {
        let parts = rig.server.parts();
        if parts
            .iter()
            .any(|p| rig.server.data(p).is_some_and(|d| d.len() > MB / 4))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn copies_a_tree_and_leaves_the_source_alone() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = rig(protocol);
        let big = bytes(3 * MB, 7);
        rig.server.folder("/home/src/中文 資料夾");
        rig.server.folder("/home/src/中文 資料夾/空的");
        rig.server.file("/home/src/中文 資料夾/大 檔.bin", &big);
        rig.server.file("/home/src/中文 資料夾/0", b"");
        for i in 0..1000 {
            rig.server
                .file(&format!("/home/src/中文 資料夾/s{i}"), &bytes(10 + i, 1));
        }
        // Windows 放不下的名稱照原樣。
        rig.server.file("/home/src/中文 資料夾/a:b?.txt", b"odd");
        rig.server
            .put("/home/src/中文 資料夾/捷徑", RemoteKind::Link, b"x");

        let work = copy(&rig, &["/home/src/中文 資料夾"], "/home/dst");
        let (id, event) = rig.prepare(work).await;
        let Event::Prepared { clashes, .. } = event else {
            panic!("{event:?}");
        };
        assert!(clashes.is_empty());
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
        let mut progress = None;
        let done = loop {
            match rig.event().await {
                Event::Progress { progress: p, .. } => progress = Some(p),
                Event::Finished {
                    items,
                    cancelled,
                    resumable,
                    ..
                } => break (items, cancelled, resumable),
                _ => {}
            }
        };
        assert!(
            matches!(done.0[0].state, ItemState::Done { .. }),
            "{protocol:?} {done:?}"
        );
        assert!(!done.1 && !done.2);
        let progress = progress.unwrap();
        assert!(progress.relayed);
        assert_eq!(progress.skipped_links, 1);
        let at = "/home/dst/中文 資料夾";
        assert_eq!(rig.server.data(&format!("{at}/大 檔.bin")).unwrap(), big);
        assert_eq!(
            rig.server.data(&format!("{at}/s999")).unwrap(),
            bytes(1009, 1)
        );
        assert_eq!(rig.server.data(&format!("{at}/a:b?.txt")).unwrap(), b"odd");
        assert!(rig.server.exists(&format!("{at}/空的")));
        assert!(!rig.server.exists(&format!("{at}/捷徑")));
        assert_eq!(
            rig.server.data("/home/src/中文 資料夾/大 檔.bin").unwrap(),
            big
        );
        assert!(rig.server.leftovers().is_empty());
    }
}

#[tokio::test]
async fn copying_into_the_same_folder_picks_new_names() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.file("/home/src/a.txt", b"a");
    rig.server.folder("/home/src/d");
    rig.server.file("/home/src/d/x", b"x");
    for _ in 0..2 {
        let work = copy(&rig, &["/home/src/a.txt", "/home/src/d"], "/home/src");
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
    }
    for name in ["a (2).txt", "a (3).txt", "d (2)/x", "d (3)/x"] {
        assert!(rig.server.exists(&format!("/home/src/{name}")), "{name}");
    }
    assert_eq!(rig.server.data("/home/src/a.txt").unwrap(), b"a");
}

#[tokio::test]
async fn a_folder_is_not_copied_into_itself_and_a_lone_link_is_reported() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.folder("/home/src/d");
    rig.server.folder("/home/src/d/inner");
    rig.server.put("/home/src/l", RemoteKind::Link, b"x");
    let work = copy(&rig, &["/home/src/d"], "/home/src/d/inner");
    let (_, event) = rig.prepare(work).await;
    let Event::Prepared { ready, refused, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!(ready, 0);
    assert_eq!(refused.len(), 1);

    let work = copy(&rig, &["/home/src/l"], "/home/dst");
    let (_, event) = rig.prepare(work).await;
    let Event::Prepared { ready, refused, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!((ready, refused.len()), (0, 1));
    assert!(!rig.server.exists("/home/dst/l"));
}

#[tokio::test]
async fn replace_keep_both_skip_and_merge() {
    for (no_replace, protocol) in [(false, Protocol::Sftp), (true, Protocol::Ftp)] {
        let mut rig = rig(protocol);
        rig.server.state().faults.no_replace = no_replace;
        rig.server.folder("/home/src/d");
        rig.server.file("/home/src/d/same", b"new");
        rig.server.file("/home/src/d/only", b"only");
        rig.server.folder("/home/dst/d");
        rig.server.file("/home/dst/d/same", b"old");
        rig.server.file("/home/dst/d/theirs", b"theirs");

        let work = copy(&rig, &["/home/src/d"], "/home/dst");
        let done = rig.work(work, Decision::Skip).await;
        assert_eq!(rig.server.data("/home/dst/d/same").unwrap(), b"old");
        assert_eq!(rig.server.data("/home/dst/d/only").unwrap(), b"only");
        assert!(!done.resumable);

        let work = copy(&rig, &["/home/src/d"], "/home/dst");
        rig.work(work, Decision::KeepBoth).await;
        assert_eq!(rig.server.data("/home/dst/d/same").unwrap(), b"old");
        assert_eq!(rig.server.data("/home/dst/d/same (2)").unwrap(), b"new");

        let work = copy(&rig, &["/home/src/d"], "/home/dst");
        let done = rig.work(work, Decision::Replace).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(rig.server.data("/home/dst/d/same").unwrap(), b"new");
        assert_eq!(rig.server.data("/home/dst/d/theirs").unwrap(), b"theirs");
        assert_eq!(rig.server.data("/home/src/d/same").unwrap(), b"new");
        assert!(rig.server.leftovers().is_empty());
    }
}

#[tokio::test]
async fn a_host_that_refuses_renaming_keeps_the_old_file() {
    for no_replace in [false, true] {
        let mut rig = rig(Protocol::Sftp);
        {
            let mut state = rig.server.state();
            state.faults.no_replace = no_replace;
            state.faults.no_rename.insert("/home/dst".into());
            state.faults.deny_replace.insert("/home/dst".into());
        }
        rig.server.file("/home/src/a", b"new");
        rig.server.file("/home/src/b", b"fresh");
        rig.server.file("/home/dst/a", b"old");
        let work = copy(&rig, &["/home/src/a", "/home/src/b"], "/home/dst");
        let done = rig.work(work, Decision::Replace).await;
        for item in &done.items {
            assert!(
                matches!(item.state, ItemState::Failed { .. }),
                "{no_replace} {done:?}"
            );
        }
        assert_eq!(rig.server.data("/home/dst/a").unwrap(), b"old");
        assert!(!rig.server.exists("/home/dst/b"));
        assert!(rig.server.leftovers().is_empty());
        assert_eq!(rig.server.data("/home/src/a").unwrap(), b"new");
    }
}

#[tokio::test]
async fn cancel_keeps_finished_files_and_removes_the_unfinished_one() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = rig(protocol);
        rig.server.file("/home/src/big", &bytes(4 * MB, 3));
        rig.server.file("/home/dst/big", b"old");
        rig.server.state().faults.slow = Some(Duration::from_millis(5));
        let work = copy(&rig, &["/home/src/big"], "/home/dst");
        let (id, _) = rig.prepare(work).await;
        rig.send(Command::Start {
            id,
            decisions: vec![Decision::Replace],
        });
        half_way(&mut rig).await;
        rig.send(Command::Cancel { id });
        let done = rig.finish(id).await;
        assert!(done.cancelled && !done.resumable, "{done:?}");
        assert_eq!(rig.server.data("/home/dst/big").unwrap(), b"old");
        assert!(rig.server.leftovers().is_empty(), "{protocol:?}");
        assert_eq!(rig.server.data("/home/src/big").unwrap(), bytes(4 * MB, 3));
    }
}

#[tokio::test]
async fn a_dropped_connection_leaves_no_half_file_under_the_real_name() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        // 斷一次：重連後整個檔重來。
        let mut rig = rig(protocol);
        let big = bytes(3 * MB, 5);
        rig.server.file("/home/src/big", &big);
        rig.server.state().faults.cut_after = vec![MB];
        let work = copy(&rig, &["/home/src/big"], "/home/dst");
        let done = rig.work(work, Decision::Skip).await;
        assert!(done.all_done(), "{protocol:?} {done:?}");
        assert_eq!(rig.server.data("/home/dst/big").unwrap(), big);
        assert!(rig.server.leftovers().is_empty());

        // 一直斷：舊檔不動、暫時檔清掉。
        rig.server.state().faults.cut_after = vec![MB, MB];
        let work = copy(&rig, &["/home/src/big"], "/home/dst");
        rig.server.file("/home/dst/big", b"old");
        let done = rig.work(work, Decision::Replace).await;
        assert!(!done.all_done() && !done.resumable, "{done:?}");
        assert_eq!(rig.server.data("/home/dst/big").unwrap(), b"old");
        assert!(rig.server.leftovers().is_empty(), "{done:?}");
        assert_eq!(rig.server.data("/home/src/big").unwrap(), big);
    }
}

#[tokio::test]
async fn an_unreachable_server_after_the_drop_names_the_temp_file() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.file("/home/src/big", &bytes(3 * MB, 5));
    rig.server.state().faults.slow = Some(Duration::from_millis(5));
    let work = copy(&rig, &["/home/src/big"], "/home/dst");
    let (id, _) = rig.prepare(work).await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    half_way(&mut rig).await;
    {
        let mut state = rig.server.state();
        state.faults.offline = true;
    }
    rig.server.disconnect();
    let done = rig.finish(id).await;
    let parts = rig.server.parts();
    assert_eq!(parts.len(), 1);
    assert!(done.failure().contains(&parts[0]), "{done:?}");
    assert!(!rig.server.exists("/home/dst/big"));
}

#[tokio::test]
async fn a_lost_rename_reply_is_checked_not_resent() {
    for no_replace in [false, true] {
        let mut rig = rig(Protocol::Sftp);
        rig.server.state().faults.no_replace = no_replace;
        rig.server.file("/home/src/a", b"new");
        let work = copy(&rig, &["/home/src/a"], "/home/dst");
        rig.server.state().faults.lose_changes = 1;
        let done = rig.work(work, Decision::Skip).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(rig.server.data("/home/dst/a").unwrap(), b"new");
        let renames = rig
            .server
            .state()
            .log
            .iter()
            .filter(|l| l.starts_with("rename"))
            .count();
        assert_eq!(renames, 1);
        assert!(rig.server.leftovers().is_empty());
    }
}

#[tokio::test]
async fn an_ftp_host_with_one_connection_says_so_and_changes_nothing() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.state().faults.most_lines = 1;
    rig.server.folder("/home/src/d");
    rig.server.file("/home/src/d/a", b"a");
    let work = copy(&rig, &["/home/src/d"], "/home/dst");
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.failure().contains("只准一條連線"), "{done:?}");
    assert!(!rig.server.exists("/home/dst/d"));

    // 兩條就夠（瀏覽那條讓出來）。
    rig.server.state().faults.most_lines = 2;
    let work = copy(&rig, &["/home/src/d"], "/home/dst");
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    assert_eq!(rig.server.data("/home/dst/d/a").unwrap(), b"a");
}

#[tokio::test]
async fn two_ftp_copies_at_once_both_finish() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.file("/home/src/a", &bytes(MB, 1));
    rig.server.file("/home/src/b", &bytes(MB, 2));
    rig.server.state().faults.slow = Some(Duration::from_millis(2));
    let mut ids = Vec::new();
    for name in ["/home/src/a", "/home/src/b"] {
        let work = copy(&rig, &[name], "/home/dst");
        let (id, _) = rig.prepare(work).await;
        ids.push(id);
    }
    for &id in &ids {
        rig.send(Command::Start {
            id,
            decisions: Vec::new(),
        });
    }
    let mut left = ids.len();
    while left > 0 {
        if let Event::Finished { items, .. } = rig.event().await {
            assert!(
                matches!(items[0].state, ItemState::Done { .. }),
                "{items:?}"
            );
            left -= 1;
        }
    }
}

/// 不能一步取代的主機：兩次改名之間斷線，舊檔不可以消失。
#[tokio::test]
async fn a_drop_during_the_swap_puts_the_old_file_back_or_keeps_both() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        // 第一次改名（舊檔改成備份）之後斷線：改回來。
        let mut rig = rig(protocol);
        rig.server.state().faults.no_replace = true;
        rig.server.file("/home/src/a", b"new");
        rig.server.file("/home/dst/a", b"old");
        rig.server.state().faults.lose_on = vec!["/home/dst/a.fmold1".into()];
        let work = copy(&rig, &["/home/src/a"], "/home/dst");
        let done = rig.work(work, Decision::Replace).await;
        assert!(!done.all_done(), "{protocol:?} {done:?}");
        assert_eq!(rig.server.data("/home/dst/a").unwrap(), b"old");
        assert!(rig.server.leftovers().is_empty(), "{protocol:?} {done:?}");

        // 第二次改名（新檔就位）之後斷線：新檔在，備份留著並寫出來。
        rig.server.state().faults.lose_on = vec![" /home/dst/a".into()];
        let work = copy(&rig, &["/home/src/a"], "/home/dst");
        let done = rig.work(work, Decision::Replace).await;
        assert_eq!(rig.server.data("/home/dst/a").unwrap(), b"new");
        assert_eq!(rig.server.data("/home/dst/a.fmold1").unwrap(), b"old");
        assert!(done.failure().contains("已經複製好了"), "{done:?}");
        assert!(done.failure().contains("/home/dst/a.fmold1"), "{done:?}");
        assert!(rig.server.parts().is_empty());
    }
}

#[tokio::test]
async fn a_drop_during_the_swap_with_no_way_back_names_both_files() {
    let mut rig = rig(Protocol::Sftp);
    {
        let mut state = rig.server.state();
        state.faults.no_replace = true;
        state.faults.lose_on = vec!["/home/dst/a.fmold1".into()];
        state.faults.lose_on_offline = true;
    }
    rig.server.file("/home/src/a", b"new");
    rig.server.file("/home/dst/a", b"old");
    let work = copy(&rig, &["/home/src/a"], "/home/dst");
    let done = rig.work(work, Decision::Replace).await;
    assert_eq!(rig.server.data("/home/dst/a.fmold1").unwrap(), b"old");
    let parts = rig.server.parts();
    assert_eq!(parts.len(), 1);
    assert!(done.failure().contains("/home/dst/a.fmold1"), "{done:?}");
    assert!(done.failure().contains(&parts[0]), "{done:?}");
}

/// `/A/A` 複製到 `/`，裡面還有 `A`：併下去會寫到來源自己。
#[tokio::test]
async fn merging_into_the_source_itself_cannot_replace() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.folder("/home/A");
    rig.server.folder("/home/A/A");
    rig.server.folder("/home/A/A/A");
    rig.server.file("/home/A/A/report.txt", b"keep");
    rig.server.file("/home/A/A/A/report.txt", b"inner");
    let work = copy(&rig, &["/home/A/A"], "/home");
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!(clashes.len(), 1, "{clashes:?}");
    assert!(clashes[0].cannot_replace.is_some(), "{clashes:?}");
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace],
    });
    rig.finish(id).await;
    assert_eq!(rig.server.data("/home/A/A/report.txt").unwrap(), b"keep");
}

#[tokio::test]
async fn a_source_of_unknown_size_is_read_to_the_end() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = rig(protocol);
        let data = bytes(MB, 9);
        rig.server.file("/home/src/a", &data);
        rig.server
            .state()
            .faults
            .no_size
            .insert("/home/src/a".into());
        let mut target = rig.target("/home/src/a");
        target.size = None;
        let work = Work::Copy {
            items: vec![target],
            into: path("/home/dst"),
        };
        let done = rig.work(work, Decision::Skip).await;
        assert!(done.all_done(), "{protocol:?} {done:?}");
        assert_eq!(rig.server.data("/home/dst/a").unwrap(), data);
    }
}

/// 暫停中的上傳占著一條線：複製要放掉名額等，上傳按繼續才做得完。
#[tokio::test]
async fn an_ftp_copy_does_not_deadlock_with_a_paused_upload() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.state().faults.most_lines = 2;
    rig.server.state().faults.slow = Some(Duration::from_millis(5));
    rig.server.file("/home/src/a", b"a");
    let local = rig.temp.file("big", &bytes(4 * MB, 4));
    let work = Work::Upload {
        items: vec![local],
        into: path("/home/dst"),
    };
    let (up, _) = rig.prepare(work).await;
    rig.send(Command::Start {
        id: up,
        decisions: Vec::new(),
    });
    half_way(&mut rig).await;
    rig.send(Command::Pause {
        id: up,
        paused: true,
    });
    let work = copy(&rig, &["/home/src/a"], "/home/dst");
    let (id, _) = rig.prepare(work).await;
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    rig.send(Command::Pause {
        id: up,
        paused: false,
    });
    let mut left = 2;
    tokio::time::timeout(Duration::from_secs(20), async {
        while left > 0 {
            if let Event::Finished { items, .. } = rig.event().await {
                assert!(
                    matches!(items[0].state, ItemState::Done { .. }),
                    "{items:?}"
                );
                left -= 1;
            }
        }
    })
    .await
    .expect("互等了");
}

/// 傳過幾個檔時被拒過一次第二條線，之後伺服器肯給了：複製照做。
#[tokio::test]
async fn an_ftp_copy_still_tries_a_second_line_after_one_was_refused() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.state().faults.most_lines = 1;
    rig.server.state().faults.slow = Some(Duration::from_millis(5));
    let items = ["x", "y"]
        .map(|n| rig.temp.file(n, &bytes(2 * MB, 4)))
        .to_vec();
    let work = Work::Upload {
        items,
        into: path("/home/dst"),
    };
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
    rig.server.state().faults.most_lines = 2;
    rig.server.file("/home/src/a", b"a");
    let work = copy(&rig, &["/home/src/a"], "/home/dst");
    let done = rig.work(work, Decision::Skip).await;
    assert!(done.all_done(), "{done:?}");
}

#[tokio::test]
async fn an_ftp_copy_retries_when_reopening_is_refused_for_a_moment() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.file("/home/src/a", b"a");
    rig.server.file("/home/src/b", b"b");
    let work = copy(&rig, &["/home/src/a", "/home/src/b"], "/home/dst");
    let (id, _) = rig.prepare(work).await;
    {
        let mut state = rig.server.state();
        state.faults.denied.insert("/home/src/a".into());
        state.faults.busy_after_drop = 3;
    }
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let done = rig.finish(id).await;
    assert!(
        matches!(done.items[1].state, ItemState::Done { .. }),
        "{done:?}"
    );
    assert_eq!(rig.server.data("/home/dst/b").unwrap(), b"b");
}

/// 第二次改名一直不回覆（整段取代逾時）：一樣重新連上核對，把舊檔改回來。
#[tokio::test(start_paused = true)]
async fn a_swap_that_times_out_puts_the_old_file_back() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.file("/home/src/a", b"new");
    rig.server.file("/home/dst/a", b"old");
    {
        let mut state = rig.server.state();
        state.faults.no_replace = true;
        state.faults.hang_once = vec!["rename to /home/dst/a".into()];
    }
    let work = copy(&rig, &["/home/src/a"], "/home/dst");
    let done = rig.work(work, Decision::Replace).await;
    assert_eq!(rig.server.data("/home/dst/a").unwrap(), b"old", "{done:?}");
    assert!(rig.server.leftovers().is_empty(), "{done:?}");
    assert!(done.failure().contains("改名沒有做成"), "{done:?}");
}

/// 改回舊檔前，正式名最後再看一次，備份也要還是原本那個舊檔。
#[tokio::test]
async fn the_old_file_is_only_put_back_when_nothing_else_is_there() {
    for (watch, target) in [
        // 看備份的那一刻，別人放了一個同名檔。
        ("/home/dst/a.fmold1", "/home/dst/a"),
        // 備份名底下已經不是原本的舊檔。
        ("part", "/home/dst/a.fmold1"),
    ] {
        let mut rig = rig(Protocol::Ftp);
        rig.server.file("/home/src/a", b"new");
        rig.server.file("/home/dst/a", b"old");
        let work = copy(&rig, &["/home/src/a"], "/home/dst");
        let (id, event) = rig.prepare(work).await;
        let Event::Prepared { clashes, .. } = event else {
            panic!("{event:?}");
        };
        {
            let mut state = rig.server.state();
            state.faults.no_replace = true;
            state.faults.rename_overwrites = true;
            state.faults.lose_on = vec!["/home/dst/a.fmold1".into()];
        }
        rig.send(Command::Start {
            id,
            decisions: vec![Decision::Replace; clashes.len()],
        });
        // 暫時檔的名字要等它出現才知道。
        let watched = if watch == "part" {
            rig.server.state().faults.slow_rename = Some(Duration::from_millis(100));
            loop {
                if let Some(part) = rig.server.parts().pop() {
                    break part;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        } else {
            watch.to_owned()
        };
        rig.server.state().faults.appear =
            Some((watched, target.into(), b"somebody else".to_vec()));
        let done = rig.finish(id).await;
        assert_eq!(
            rig.server.data(target).unwrap(),
            b"somebody else",
            "{watch} {done:?}"
        );
        if watch == "part" {
            assert!(!rig.server.exists("/home/dst/a"), "{done:?}");
        } else {
            assert_eq!(rig.server.data("/home/dst/a.fmold1").unwrap(), b"old");
        }
        assert!(done.failure().contains("/home/dst/a.fmold1"), "{done:?}");
    }
}

/// 一起選到、會被略過的捷徑指向目的資料夾：不能因此擋掉正常的取代。
#[tokio::test]
async fn a_skipped_link_to_the_destination_does_not_block_replacing() {
    let mut rig = rig(Protocol::Sftp);
    rig.server.file("/home/src/report.txt", b"new");
    rig.server.put("/home/src/link", RemoteKind::Link, b"");
    rig.server.file("/home/dst/report.txt", b"old");
    rig.server
        .state()
        .faults
        .real
        .insert("/home/src/link".into(), "/home/dst".into());
    let work = copy(
        &rig,
        &["/home/src/report.txt", "/home/src/link"],
        "/home/dst",
    );
    let (_, event) = rig.prepare(work).await;
    let Event::Prepared { clashes, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!(clashes.len(), 1, "{clashes:?}");
    assert_eq!(clashes[0].cannot_replace, None, "{clashes:?}");
}

/// 重開連線時使用者取消密碼視窗：就停，不再問一次。
#[tokio::test]
async fn cancelling_the_password_while_reopening_asks_only_once() {
    let mut rig = Rig::with(Setup {
        protocol: Protocol::Ftp,
        password: Some("pw".into()),
        ..Setup::default()
    });
    rig.server.folder("/home/src");
    rig.server.folder("/home/dst");
    rig.server.file("/home/src/a", b"a");
    rig.server.file("/home/src/b", b"b");
    let list = rig.list(Some("/home"));
    let (ask, _) = rig.ask().await;
    rig.answer(ask, "pw", false);
    rig.until(|e| matches!(e, Event::Listed { id, .. } if id == list).then_some(()))
        .await;
    let work = copy(&rig, &["/home/src/a", "/home/src/b"], "/home/dst");
    let (id, _) = rig.prepare(work).await;
    rig.server.state().faults.drop_on_stat = Some("/home/src/a".into());
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    let mut asked = 0;
    loop {
        match rig.event().await {
            Event::Ask { ask, .. } => {
                asked += 1;
                rig.send(Command::Answer {
                    ask,
                    answer: Answer::Cancel,
                });
            }
            Event::Finished { id: i, .. } if i == id => break,
            _ => {}
        }
    }
    assert_eq!(asked, 1);
}

/// 重開的空檔被瀏覽占走一條：複製把閒著的瀏覽線收回來，其餘的檔照做。
#[tokio::test(start_paused = true)]
async fn an_ftp_copy_takes_back_an_idle_browse_line_when_reopening() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.file("/home/src/a", b"a");
    rig.server.file("/home/src/b", b"b");
    let work = copy(&rig, &["/home/src/a", "/home/src/b"], "/home/dst");
    let (id, _) = rig.prepare(work).await;
    {
        let mut state = rig.server.state();
        state.faults.most_lines = 2;
        state.faults.denied.insert("/home/src/a".into());
        state.faults.busy_after_drop = 1;
    }
    rig.send(Command::Start {
        id,
        decisions: Vec::new(),
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let list = rig.list(Some("/home"));
    let done = loop {
        match rig.event().await {
            Event::Finished { id: i, items, .. } if i == id => break items,
            Event::Failed { id: i, message, .. } if i == list => panic!("{message}"),
            _ => {}
        }
    };
    assert!(matches!(done[1].state, ItemState::Done { .. }), "{done:?}");
}

/// 上傳的檔都有人在傳了，排隊等名額的那一條不用等別的工作做完。
#[tokio::test(start_paused = true)]
async fn a_worker_with_nothing_left_does_not_hold_up_the_upload() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.file("/home/src/big", &bytes(8 * MB, 3));
    let work = copy(&rig, &["/home/src/big"], "/home/dst");
    let (second, _) = rig.prepare(work).await;
    let upload = Work::Upload {
        items: ["u", "v"]
            .map(|n| rig.temp.file(n, &bytes(2 * MB, 4)))
            .to_vec(),
        into: path("/home/dst"),
    };
    let (first, _) = rig.prepare(upload).await;
    {
        let mut state = rig.server.state();
        state.faults.slow = Some(Duration::from_millis(50));
        state.faults.most_lines = 2;
    }
    rig.send(Command::Start {
        id: first,
        decisions: Vec::new(),
    });
    half_way(&mut rig).await;
    rig.send(Command::Start {
        id: second,
        decisions: Vec::new(),
    });
    let order = loop {
        if let Event::Finished { id, .. } = rig.event().await {
            break id;
        }
    };
    assert_eq!(order, first, "上傳要先顯示完成");
}
