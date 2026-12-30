//! 不能改名、不能刪除的伺服器（記憶體假伺服器）：什麼時候改用正式名稱、
//! 什麼時候絕對不可以蓋掉或刪掉東西。

mod common;

use common::*;
use fm_core::net::{
    Command, Decision, Event, ItemState, Protocol, RemoteKind, RemoteTarget, Work, check_server,
    left_partial, moved_but, original_gone, uploaded_but,
};

const MB: usize = 1 << 20;
const AGAIN: &str = "這台伺服器不能改名，要直接蓋掉原檔請再上傳一次。";
const AGAIN_ONE: &str = "伺服器不准用改名取代這個檔案，原檔沒有動；要直接蓋掉原檔請再上傳一次。";

fn upload(files: &[std::path::PathBuf], into: &str) -> Work {
    Work::Upload {
        items: files.to_vec(),
        into: path(into),
    }
}

fn rig(protocol: Protocol, set: impl FnOnce(&Server)) -> Rig {
    let server = Server::new();
    server.folder("/home/in");
    set(&server);
    Rig::with(Setup {
        server,
        protocol,
        ..Default::default()
    })
}

/// 跟使用者在連線設定勾了「直接用正式名稱上傳」一樣。
fn check_direct(rig: &Rig) {
    let mut site = site();
    site.direct = true;
    rig.send(Command::Site {
        site: Box::new(site),
    });
}

/// 「檢查」之後開始，回注意事項、有沒有收到「這台不能改名」、結果。
async fn start(rig: &mut Rig, id: u64, clashes: usize) -> (usize, Finished) {
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace; clashes],
    });
    let mut told = 0;
    let done = rig
        .until(|e| match e {
            Event::NoRename { .. } => {
                told += 1;
                None
            }
            Event::Finished {
                id: i,
                items,
                cancelled,
                resumable,
                from_start,
                ..
            } if i == id => Some(Finished {
                items,
                cancelled,
                resumable,
                from_start,
            }),
            _ => None,
        })
        .await;
    (told, done)
}

async fn prepare(rig: &mut Rig, work: Work) -> (u64, Vec<String>, usize) {
    let (id, event) = rig.prepare(work).await;
    let Event::Prepared {
        warnings, clashes, ..
    } = event
    else {
        panic!("{event:?}");
    };
    (id, warnings, clashes.len())
}

fn warned(warnings: &[String]) -> bool {
    warnings.iter().any(|w| w.contains("取代時會直接蓋掉原檔"))
}

/// 使用者按「取代」時還不知道這台不能改名：原檔不可以動。
#[tokio::test]
async fn a_replace_nobody_was_warned_about_does_not_overwrite() {
    for keep_files in [false, true] {
        let mut rig = rig(Protocol::Ftp, |s| {
            s.file("/home/a", b"old");
            s.state().faults.no_replace = true;
            s.state().faults.no_rename.insert("/home".into());
            s.state().faults.keep_files = keep_files;
        });
        let file = rig.temp.file("a", b"newer");
        let work = upload(std::slice::from_ref(&file), "/home");

        // 第一次就選取代。
        let (id, warnings, clashes) = prepare(&mut rig, work.clone()).await;
        assert!(!warned(&warnings));
        let (told, done) = start(&mut rig, id, clashes).await;
        assert_eq!(told, 1);
        assert_eq!(rig.server.data("/home/a").unwrap(), b"old");
        assert!(done.failure().starts_with(AGAIN), "{done:?}");
        let parts = rig.server.parts();
        if keep_files {
            assert_eq!(parts.len(), 1);
            assert!(done.failure().contains(&parts[0]), "{done:?}");
        } else {
            assert!(parts.is_empty(), "{parts:?}");
            assert_eq!(done.failure(), AGAIN);
        }

        // 再傳一次：事前就警告，按了才蓋。
        let (id, warnings, clashes) = prepare(&mut rig, work).await;
        assert!(warned(&warnings), "{warnings:?}");
        let (_, done) = start(&mut rig, id, clashes).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(rig.server.data("/home/a").unwrap(), b"newer");
    }
}

/// 檢查完、還沒開始之前，別的上傳先發現了不能改名。
#[tokio::test]
async fn a_replace_prepared_before_it_was_found_does_not_overwrite() {
    for protocol in [Protocol::Ftp, Protocol::Sftp] {
        let mut rig = rig(protocol, |s| {
            s.file("/home/a", b"old");
            let mut state = s.state();
            state.faults.no_replace = true;
            state.faults.probe_passes = true;
            state.faults.no_rename.insert("/home".into());
        });
        let old = rig.temp.file("a", b"newer");
        let new = rig.temp.file("b", b"fresh");
        let (replace, warnings, clashes) =
            prepare(&mut rig, upload(std::slice::from_ref(&old), "/home")).await;
        assert!(!warned(&warnings));
        let done = rig.work(upload(&[new], "/home"), Decision::Skip).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(rig.server.data("/home/b").unwrap(), b"fresh");
        let (_, done) = start(&mut rig, replace, clashes).await;
        assert_eq!(done.failure(), AGAIN, "{protocol:?}");
        assert_eq!(rig.server.data("/home/a").unwrap(), b"old");
        assert!(rig.server.parts().is_empty());
    }
}

/// SFTP 只記住那個資料夾，不寫回設定。
#[tokio::test]
async fn sftp_remembers_the_folder_only() {
    for probe_passes in [false, true] {
        let mut rig = rig(Protocol::Sftp, |s| {
            s.state().faults.probe_passes = probe_passes;
            s.state().faults.no_rename.insert("/home/in".into());
        });
        let a = rig.temp.file("a", b"one");
        let b = rig.temp.file("b", b"two");
        for (file, folder) in [(&a, "/home/in"), (&b, "/home/in"), (&a, "/home")] {
            let work = upload(std::slice::from_ref(file), folder);
            let (id, _, clashes) = prepare(&mut rig, work).await;
            let (told, done) = start(&mut rig, id, clashes).await;
            assert_eq!(told, 0);
            assert!(done.all_done(), "{done:?}");
        }
        assert!(rig.server.parts().is_empty());
        let log = rig.server.state().log.join("\n");
        // 能改名的資料夾照舊用暫存名稱；記住之後的那個不再用。
        assert!(log.contains("rename /home/a."), "{log}");
        assert!(!log.contains("/home/in/b."), "{log}");
    }
}

/// 查目的地沒有權限不是「改名被拒」。
#[tokio::test]
async fn a_denied_lookup_is_not_a_refused_rename() {
    for protocol in [Protocol::Ftp, Protocol::Sftp] {
        let mut rig = rig(protocol, |s| {
            s.state().faults.deny_stat.insert("/home/a".into());
        });
        let file = rig.temp.file("a", b"one");
        // 「檢查」也要查目的地：查完才開始擋。
        rig.server.state().faults.deny_stat.clear();
        let (id, _, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
        rig.server.state().faults.deny_stat.insert("/home/a".into());
        let (told, done) = start(&mut rig, id, clashes).await;
        assert_eq!(told, 0);
        assert!(
            matches!(done.items[0].state, ItemState::Failed { .. }),
            "{done:?}"
        );
        assert!(!rig.server.exists("/home/a"));
    }
}

/// 開檔的回覆沒收到：那個名稱可能是別人的，不可以刪。
#[tokio::test]
async fn a_file_that_may_not_be_ours_is_not_deleted() {
    let mut rig = rig(Protocol::Sftp, |s| {
        s.state().faults.lose_open.insert("/home/a".into());
    });
    check_direct(&rig);
    let file = rig.temp.file("a", b"mine");
    let done = rig.work(upload(&[file], "/home"), Decision::Skip).await;
    assert_eq!(rig.server.data("/home/a").unwrap(), b"theirs");
    let message = done.failure();
    assert!(
        message.contains(&format!("{}/home/a", check_server())) && message.contains("沒有刪"),
        "{message}"
    );
}

/// 直接取代途中斷線。
#[tokio::test]
async fn a_direct_replace_cut_halfway_says_what_is_left() {
    for keep_files in [false, true] {
        let mut rig = rig(Protocol::Sftp, |s| {
            s.file("/home/a", b"old");
            s.state().faults.keep_files = keep_files;
        });
        check_direct(&rig);
        let file = rig.temp.file("a", &bytes(3 * MB, 1));
        let (id, warnings, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
        assert!(warned(&warnings), "{warnings:?}");
        rig.server.state().faults.cut_after = vec![MB];
        let (_, done) = start(&mut rig, id, clashes).await;
        let message = done.failure();
        assert!(
            message.contains(&format!("{}/home/a", original_gone())),
            "{message}"
        );
        if keep_files {
            assert!(
                message.contains(&format!("{}/home/a", left_partial())),
                "{message}"
            );
            assert_eq!(rig.server.data("/home/a").unwrap().len(), MB);
        } else {
            assert!(!rig.server.exists("/home/a"));
        }
        assert!(!done.resumable);
    }
}

/// 直接上傳沒有半檔可接：「繼續」是重新傳。
#[tokio::test]
async fn a_failed_direct_upload_resumes_from_the_start() {
    let mut rig = rig(Protocol::Sftp, |_| {});
    check_direct(&rig);
    let file = rig.temp.file("a", &bytes(3 * MB, 1));
    let (id, _, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
    rig.server.state().faults.cut_after = vec![MB, MB];
    let (_, done) = start(&mut rig, id, clashes).await;
    assert!(done.resumable && done.from_start, "{done:?}");
    assert!(!rig.server.exists("/home/a"));
}

/// 別台電腦同樣來源與目的地的半檔（名稱一樣，但這台沒有續傳紀錄）不可以刪；
/// 這台自己建的（有紀錄）才清掉。
#[tokio::test]
async fn only_our_own_part_is_cleared_when_a_replace_is_refused() {
    let broken = |s: &Server| {
        let mut state = s.state();
        state.faults.no_replace = true;
        state.faults.no_rename.insert("/home".into());
    };
    let mut first = rig(Protocol::Ftp, |_| {});
    let file = first.temp.file("a", &bytes(3 * MB, 1));
    first.server.state().faults.cut_after = vec![MB, MB];
    let done = first
        .work(upload(std::slice::from_ref(&file), "/home"), Decision::Skip)
        .await;
    assert!(!done.all_done(), "{done:?}");
    let part = first.server.parts().remove(0);

    for ours in [false, true] {
        let mut second = rig(Protocol::Ftp, broken);
        // 沒有紀錄的用另一個引擎（自己的紀錄資料夾），有紀錄的用原本那個。
        let rig = if ours { &mut first } else { &mut second };
        if ours {
            broken(&rig.server);
        } else {
            rig.server.file(&part, b"theirs");
        }
        rig.server.file("/home/a", b"old");
        let (id, warnings, clashes) =
            prepare(rig, upload(std::slice::from_ref(&file), "/home")).await;
        assert!(!warned(&warnings));
        // 開始之前，別的上傳先發現了不能改名。
        let other = rig.temp.file("b", b"x");
        let found = rig.work(upload(&[other], "/home"), Decision::Skip).await;
        assert!(!found.failure().is_empty() || found.all_done());
        let (_, done) = start(rig, id, clashes).await;
        assert_eq!(done.failure(), AGAIN, "{ours}");
        assert_eq!(rig.server.data("/home/a").unwrap(), b"old");
        assert_eq!(rig.server.exists(&part), !ours, "{ours}");
    }
}

/// SFTP 改得了名、只有取代被拒（例如別人的檔）：清掉暫存檔、只記這個檔、請再傳一次。
#[tokio::test]
async fn a_refused_sftp_replace_only_affects_that_file() {
    for keep_files in [false, true] {
        let mut rig = rig(Protocol::Sftp, |s| {
            s.file("/home/a", b"old");
            let mut state = s.state();
            state.faults.deny_replace.insert("/home".into());
            state.faults.keep_files = keep_files;
        });
        let file = rig.temp.file("a", b"newer");
        let work = upload(std::slice::from_ref(&file), "/home");
        let (id, warnings, clashes) = prepare(&mut rig, work.clone()).await;
        assert!(!warned(&warnings));
        let (told, done) = start(&mut rig, id, clashes).await;
        assert_eq!(told, 0);
        assert_eq!(rig.server.data("/home/a").unwrap(), b"old");
        assert!(done.failure().starts_with(AGAIN_ONE), "{done:?}");
        let parts = rig.server.parts();
        if keep_files {
            assert!(done.failure().contains(&parts[0]), "{done:?}");
        } else {
            assert!(parts.is_empty(), "{parts:?}");
        }
        // 同一個資料夾的新檔照舊用暫存名稱。
        let other = rig.temp.file("b", b"fresh");
        let done = rig.work(upload(&[other], "/home"), Decision::Skip).await;
        assert!(done.all_done(), "{done:?}");
        let log = rig.server.state().log.join("\n");
        assert!(log.contains("rename /home/b."), "{log}");
        let (id, warnings, clashes) = prepare(&mut rig, work).await;
        assert!(warned(&warnings), "{warnings:?}");
        let (_, done) = start(&mut rig, id, clashes).await;
        assert!(done.all_done(), "{done:?}");
        assert_eq!(rig.server.data("/home/a").unwrap(), b"newer");
    }
}

/// 確認之後伺服器離線、第一條傳輸線開不起來：每個都是失敗，不可以算完成。
#[tokio::test]
async fn nothing_is_done_when_the_server_went_away() {
    let mut rig = rig(Protocol::Sftp, |_| {});
    let a = rig.temp.file("a", b"one");
    let b = rig.temp.file("tree/b", b"two");
    let tree = b.parent().unwrap().to_path_buf();
    let (id, _, clashes) = prepare(&mut rig, upload(&[a, tree], "/home")).await;
    {
        let mut state = rig.server.state();
        state.faults.offline = true;
    }
    rig.server.disconnect();
    let (_, done) = start(&mut rig, id, clashes).await;
    assert_eq!(done.items.len(), 2);
    for item in &done.items {
        assert!(
            matches!(item.state, ItemState::Failed { .. }),
            "{:?}",
            item.state
        );
    }
    assert!(done.resumable);
}

/// 取代成功但舊檔的備份刪不掉：上傳與搬移都要寫出名稱。
#[tokio::test]
async fn a_backup_that_stays_is_named() {
    let mut rig = rig(Protocol::Ftp, |s| {
        s.file("/home/a", b"old");
        s.file("/home/in/a", b"older");
        let mut state = s.state();
        state.faults.no_replace = true;
        state.faults.keep_files = true;
    });
    let file = rig.temp.file("a", b"newer");
    let done = rig.work(upload(&[file], "/home"), Decision::Replace).await;
    let message = done.failure();
    assert!(
        message.starts_with(uploaded_but()) && message.contains("/home/a.fmold1"),
        "{message}"
    );
    assert_eq!(rig.server.data("/home/a").unwrap(), b"newer");

    let moving = Work::Move {
        items: vec![RemoteTarget {
            path: path("/home/a"),
            kind: RemoteKind::File,
            size: Some(5),
            modified: None,
        }],
        into: path("/home/in"),
    };
    let done = rig.work(moving, Decision::Replace).await;
    let message = done.failure();
    assert!(
        message.starts_with(moved_but()) && message.contains("/home/in/a.fmold1"),
        "{message}"
    );
}

/// 按停止之後清半檔沒回應：限時放棄，寫出不確定與路徑。進度要說這是直接蓋掉原檔。
#[tokio::test]
async fn stopping_does_not_wait_forever_for_the_cleanup() {
    let mut rig = rig(Protocol::Sftp, |s| s.file("/home/a", b"old"));
    check_direct(&rig);
    let file = rig.temp.file("a", &bytes(8 * MB, 1));
    let (id, _, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
    {
        let mut state = rig.server.state();
        state.faults.slow = Some(std::time::Duration::from_millis(100));
        state.faults.hang.insert("remove /home/a".into());
    }
    rig.send(Command::Start {
        id,
        decisions: vec![Decision::Replace; clashes],
    });
    rig.until(|e| match e {
        Event::Progress { progress, .. } => (progress.direct && progress.overwriting).then_some(()),
        _ => None,
    })
    .await;
    let stopped = std::time::Instant::now();
    rig.send(Command::Cancel { id });
    let done = rig.finish(id).await;
    assert!(stopped.elapsed() < std::time::Duration::from_secs(13));
    let message = done.failure();
    assert!(
        message.contains("不確定有沒有清掉")
            && message.contains(&format!("{}/home/a", check_server()))
            && message.contains(&format!("{}/home/a", original_gone())),
        "{message}"
    );
}

/// 整個檔已經傳完、正在跟伺服器核對時按取消：新檔不可以刪（取代時原檔早就沒了）。
#[tokio::test]
async fn cancelling_while_checking_keeps_the_whole_file() {
    for replace in [false, true] {
        let mut rig = rig(Protocol::Sftp, |s| {
            if replace {
                s.file("/home/a", b"old");
            }
        });
        check_direct(&rig);
        let data = bytes(3 * MB, 1);
        let file = rig.temp.file("a", &data);
        let next = rig.temp.file("b", &bytes(3 * MB, 2));
        let (id, _, clashes) = prepare(&mut rig, upload(&[file, next], "/home")).await;
        rig.server
            .state()
            .faults
            .hang_check
            .insert("/home/a".into());
        rig.send(Command::Start {
            id,
            decisions: vec![Decision::Replace; clashes],
        });
        while rig.server.state().hung == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        rig.send(Command::Cancel { id });
        let done = rig.finish(id).await;
        assert!(done.cancelled, "{done:?}");
        assert_eq!(rig.server.data("/home/a").unwrap(), data, "{replace}");
        let ItemState::Uncertain { message } = &done.items[0].state else {
            panic!("{done:?}");
        };
        assert!(
            message.contains("檔案已經傳完，還沒核對")
                && message.contains(&format!("{}/home/a", check_server())),
            "{message}"
        );
        assert!(
            !message.contains("刪") && !message.contains(original_gone()),
            "{message}"
        );
        assert!(
            !rig.server.exists("/home/b") || rig.server.data("/home/b").unwrap().len() == 3 * MB
        );
    }
}

/// 直接上傳沒等到完成回覆：重連查大小，一樣就是成功；查不到、不一樣、取消都不刪。
/// 只有確定不完整（送到一半斷線）或伺服器明確回錯才清掉。
#[tokio::test]
async fn a_missing_finish_reply_never_deletes_a_whole_file() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        for how in ["same", "short", "offline", "cancel", "error", "half"] {
            for replace in [false, true] {
                let mut rig = rig(protocol, |s| {
                    if replace {
                        s.file("/home/a", b"old");
                    }
                });
                check_direct(&rig);
                let data = bytes(3 * MB, 1);
                let file = rig.temp.file("a", &data);
                let (id, _, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
                {
                    let mut state = rig.server.state();
                    let faults = &mut state.faults;
                    faults.finish_short = how == "short";
                    faults.finish_offline = how == "offline";
                    match how {
                        "error" => drop(faults.finish_error.insert("/home/a".into())),
                        "cancel" => drop(faults.hang.insert("finish /home/a".into())),
                        // 重試那一次也斷。
                        "half" => faults.cut_after = vec![MB, MB],
                        _ => drop(faults.finish_lost.insert("/home/a".into())),
                    }
                }
                rig.send(Command::Start {
                    id,
                    decisions: vec![Decision::Replace; clashes],
                });
                if how == "cancel" {
                    while rig.server.state().hung == 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    rig.send(Command::Cancel { id });
                }
                let done = rig.finish(id).await;
                let case = format!("{protocol:?} {how} {replace} {done:?}");
                match how {
                    "error" | "half" => {
                        assert!(!rig.server.exists("/home/a"), "{case}");
                        assert!(!done.all_done(), "{case}");
                    }
                    "same" => {
                        assert!(done.all_done(), "{case}");
                        assert_eq!(rig.server.data("/home/a"), Some(data), "{case}");
                    }
                    _ => {
                        let left = if how == "short" {
                            data.len() / 2
                        } else {
                            data.len()
                        };
                        assert_eq!(rig.server.data("/home/a").unwrap(), data[..left], "{case}");
                        let ItemState::Uncertain { message } = &done.items[0].state else {
                            panic!("{case}");
                        };
                        assert!(
                            message.contains("沒收到伺服器的完成回覆")
                                && message.contains(&format!("{}/home/a", check_server())),
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

/// 先傳暫存名的一般上傳沒等到完成回覆：查大小一樣就接著改名，不重傳。
#[tokio::test]
async fn a_missing_finish_reply_goes_on_to_rename() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        for size in [1000, 3 * MB] {
            for replace in [false, true] {
                let mut rig = rig(protocol, |s| {
                    if replace {
                        s.file("/home/a", b"old");
                    }
                });
                let data = bytes(size, 1);
                let file = rig.temp.file("a", &data);
                let (id, _, clashes) = prepare(&mut rig, upload(&[file], "/home")).await;
                rig.server
                    .state()
                    .faults
                    .finish_lost
                    .insert("/home/a".into());
                rig.send(Command::Start {
                    id,
                    decisions: vec![Decision::Replace; clashes],
                });
                let done = rig.finish(id).await;
                let case = format!("{protocol:?} {size} {replace} {done:?}");
                assert!(done.all_done(), "{case}");
                assert_eq!(rig.server.data("/home/a"), Some(data), "{case}");
                assert_eq!(rig.server.state().offsets, [0], "{case}");
                assert!(rig.server.leftovers().is_empty(), "{case}");
            }
        }
    }
}
