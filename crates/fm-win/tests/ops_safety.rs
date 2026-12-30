//! 不覆蓋、進不了回收筒、取消、中途當掉、連結、網路位置。

mod ops_support;

use std::fs;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;

use fm_core::api::ErrorKind;
use fm_core::ops::{Choice, FileOps, ItemResult, OpEvent, Outcome, Request};
use fm_win::WindowsFileOps;
use ops_support::*;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
};
use windows::Win32::System::IO::OVERLAPPED;

fn copy_request(items: &[&Path], into: &Path) -> Request {
    Request::Copy {
        items: targets(items),
        into: into.to_path_buf(),
    }
}

fn move_request(items: &[&Path], into: &Path) -> Request {
    Request::Move {
        items: targets(items),
        into: into.to_path_buf(),
    }
}

/// 準備之後才冒出同名檔與同名資料夾：兩個都在、沒有合併。
#[test]
fn late_arrivals_are_never_overwritten_or_merged() {
    for moving in [false, true] {
        for choice in [Choice::Skip, Choice::Replace] {
            let sandbox = Sandbox::new("late");
            let file = sandbox.file("from/a.txt", "incoming");
            sandbox.file("from/d/new.txt", "new");
            sandbox.file("from/d/same.txt", "new-same");
            let folder = sandbox.dir.join("from").join("d");
            let into = sandbox.folder("into");
            let request = if moving {
                move_request(&[&file, &folder], &into)
            } else {
                copy_request(&[&file, &folder], &into)
            };
            let plan = sandbox.prepare(request);
            assert!(plan.conflicts.is_empty());
            sandbox.file("into/a.txt", "already");
            sandbox.file("into/d/same.txt", "already-same");
            all_done(&finish(sandbox.ops.start(plan, vec![choice; 2])));
            assert_eq!(read(&into.join("a.txt")), "already");
            assert_eq!(read(&into.join("a (2).txt")), "incoming");
            assert_eq!(snapshot(&into.join("d")).len(), 1, "不可以合併");
            assert_eq!(read(&into.join("d").join("same.txt")), "already-same");
            assert_eq!(read(&into.join("d (2)").join("new.txt")), "new");
            assert_eq!(read(&into.join("d (2)").join("same.txt")), "new-same");
            assert!(in_bin(&[&sandbox.dir]).is_empty(), "沒選到的不可以取代");
        }
    }
}

fn three_choices(choice: Choice, moving: bool, across: bool) {
    let sandbox = Sandbox::new("choice");
    let file = sandbox.file("from/a.txt", "incoming");
    sandbox.file("from/d/new.txt", "new");
    let folder = sandbox.dir.join("from").join("d");
    let into = if across {
        sandbox.other.join("into")
    } else {
        sandbox.dir.join("into")
    };
    write(&into.join("a.txt"), "old");
    write(&into.join("d").join("old.txt"), "old-folder");
    let request = if moving {
        move_request(&[&file, &folder], &into)
    } else {
        copy_request(&[&file, &folder], &into)
    };
    let plan = sandbox.prepare(request);
    assert_eq!(plan.conflicts.len(), 2);
    assert!(plan.conflicts.iter().all(|c| c.cannot_replace.is_none()));
    let outcome = finish(sandbox.ops.start(plan, vec![choice; 2]));
    let old = snapshot(&into.join("d"));
    match choice {
        Choice::Skip => {
            assert!(
                outcome
                    .items
                    .iter()
                    .all(|i| matches!(i.result, ItemResult::Skipped))
            );
            assert_eq!(read(&into.join("a.txt")), "old");
            assert!(exists(&file) && exists(&folder));
            assert_eq!(old.len(), 1);
        }
        Choice::KeepBoth => {
            all_done(&outcome);
            assert_eq!(read(&into.join("a.txt")), "old");
            assert_eq!(read(&into.join("a (2).txt")), "incoming");
            assert_eq!(read(&into.join("d (2)").join("new.txt")), "new");
            assert_eq!(old.len(), 1);
            assert_eq!(exists(&file), !moving);
        }
        Choice::Replace => {
            all_done(&outcome);
            assert_eq!(read(&into.join("a.txt")), "incoming");
            assert_eq!(old.len(), 1, "取代是整個資料夾，不合併");
            assert_eq!(read(&into.join("d").join("new.txt")), "new");
            assert_eq!(in_bin(&[&sandbox.dir, &sandbox.other]).len(), 2);
            assert_eq!(exists(&file), !moving);
            // 復原：新的撤掉、舊的回來。
            all_done(&sandbox.undo(&outcome).1);
            assert_eq!(read(&into.join("a.txt")), "old");
            assert_eq!(read(&into.join("d").join("old.txt")), "old-folder");
            assert_eq!(snapshot(&into.join("d")).len(), 1);
            assert_eq!(read(&file), "incoming");
            assert_eq!(read(&folder.join("new.txt")), "new");
        }
    }
}

#[test]
fn skip_keeps_both_sides() {
    three_choices(Choice::Skip, false, false);
    three_choices(Choice::Skip, true, false);
}

#[test]
fn keep_both_numbers_the_new_one() {
    three_choices(Choice::KeepBoth, false, false);
    three_choices(Choice::KeepBoth, true, false);
    three_choices(Choice::KeepBoth, true, true);
}

#[test]
fn replace_recycles_the_old_one_and_can_be_undone() {
    three_choices(Choice::Replace, false, false);
    three_choices(Choice::Replace, true, false);
    three_choices(Choice::Replace, false, true);
    three_choices(Choice::Replace, true, true);
}

#[test]
fn sources_with_the_same_name_conflict() {
    let sandbox = Sandbox::new("twins");
    let first = sandbox.file("x/a.txt", "first");
    let second = sandbox.file("y/A.TXT", "second");
    let into = sandbox.folder("into");
    let plan = sandbox.prepare(copy_request(&[&first, &second], &into));
    assert_eq!(plan.conflicts.len(), 1);
    assert!(plan.conflicts[0].cannot_replace.is_some());
    all_done(&finish(sandbox.ops.start(plan, vec![Choice::KeepBoth])));
    assert_eq!(read(&into.join("a.txt")), "first");
    assert_eq!(read(&into.join("A (2).TXT")), "second");
}

/// 要取代的是裝著來源的資料夾：不可以。
#[test]
fn replacing_what_holds_the_source_is_refused() {
    let sandbox = Sandbox::new("holds");
    let inner = sandbox.file("x/x", "inner");
    let plan = sandbox.prepare(copy_request(&[&inner], &sandbox.dir));
    assert!(plan.conflicts[0].cannot_replace.is_some());
    let outcome = finish(sandbox.ops.start(plan, vec![Choice::Replace]));
    failure(&outcome.items[0].result);
    assert_eq!(read(&inner), "inner");
}

/// 比回收筒上限大的稀疏檔（不占空間）：真的試，檔案還在、有說明。
#[test]
fn what_cannot_be_recycled_stays() {
    let sandbox = Sandbox::new("toobig");
    let huge = sandbox.other.join("huge.bin");
    sparse(&huge, 200 << 30);
    let plan = sandbox.prepare(Request::Recycle {
        items: targets(&[&huge]),
    });
    assert_eq!(plan.ready, 0);
    assert_eq!(plan.blocked[0].error.kind, ErrorKind::NotRecyclable);
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert_eq!(
        failure(&outcome.items[0].result).kind,
        ErrorKind::NotRecyclable
    );
    assert!(exists(&huge));

    // 準備時很小、動手前變大：第二道檢查擋住。
    let grows = sandbox.other.join("grows.bin");
    write(&grows, "small");
    let plan = sandbox.prepare(Request::Recycle {
        items: targets(&[&grows]),
    });
    assert_eq!(plan.ready, 1);
    sparse(&grows, 200 << 30);
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert_eq!(
        failure(&outcome.items[0].result).kind,
        ErrorKind::NotRecyclable
    );
    assert!(exists(&grows));

    // 目的地那一個進不了回收筒，就不能取代。
    let incoming = sandbox.file("huge.bin", "new");
    let plan = sandbox.prepare(copy_request(&[&incoming], &sandbox.other));
    assert!(plan.conflicts[0].cannot_replace.is_some());
    let outcome = finish(sandbox.ops.start(plan, vec![Choice::Replace]));
    failure(&outcome.items[0].result);
    assert_eq!(fs::metadata(&huge).unwrap().len(), 200 << 30);
    assert!(in_bin(&[&sandbox.dir, &sandbox.other]).is_empty());
    fs::remove_file(&huge).unwrap();
    fs::remove_file(&grows).unwrap();
}

/// 網路規則用 `\\localhost\` 測：指到的是本機自己的測試資料夾。
fn as_network(path: &Path) -> PathBuf {
    let text = path.display().to_string();
    let (drive, rest) = text.split_once(":\\").unwrap();
    PathBuf::from(format!(r"\\localhost\{drive}$\{rest}"))
}

#[test]
fn network_locations_only_copy_create_and_rename() {
    let sandbox = Sandbox::new("nas");
    let local = sandbox.file("local/a.txt", "local");
    sandbox.file("share/b.txt", "remote");
    let share = as_network(&sandbox.dir.join("share"));
    assert!(
        fs::metadata(&share).is_ok(),
        "這台機器連不到 {}，測不了",
        share.display()
    );
    let remote = share.join("b.txt");

    let refused = |request: Request, kind: ErrorKind| {
        let plan = sandbox.prepare(request);
        assert_eq!(plan.ready, 0, "{:?}", plan.request);
        assert_eq!(plan.blocked[0].error.kind, kind);
    };
    refused(
        Request::Recycle {
            items: targets(&[&remote]),
        },
        ErrorKind::NotRecyclable,
    );
    refused(
        move_request(&[&remote], &sandbox.dir),
        ErrorKind::Unsupported,
    );
    refused(move_request(&[&local], &share), ErrorKind::Unsupported);

    all_done(&sandbox.copy(&[&local], &share));
    let clash = sandbox.file("local/b.txt", "new b");
    let plan = sandbox.prepare(copy_request(&[&clash], &share));
    assert!(plan.conflicts[0].cannot_replace.is_some());
    let outcome = finish(sandbox.ops.start(plan, vec![Choice::Replace]));
    failure(&outcome.items[0].result);
    assert_eq!(read(&remote), "remote");

    let out = sandbox.folder("out");
    all_done(&sandbox.copy(&[&remote], &out));
    assert_eq!(read(&out.join("b.txt")), "remote");

    all_done(&sandbox.run(
        Request::CreateFolder {
            parent: share.clone(),
            name: "made".into(),
        },
        Vec::new(),
    ));
    all_done(&sandbox.run(
        Request::Rename {
            item: target(&remote),
            name: "c.txt".into(),
        },
        Vec::new(),
    ));
    assert_eq!(read(&sandbox.dir.join("share").join("c.txt")), "remote");
    assert!(sandbox.dir.join("share").join("made").is_dir());
}

fn junction(link: &Path, to: &Path) {
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(to)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
}

/// 丟掉、搬移、改名含連結的東西，連結指到的內容完全沒變。
#[test]
fn link_targets_are_never_touched() {
    let sandbox = Sandbox::new("junction");
    sandbox.file("precious/keep.txt", "keep");
    let precious = sandbox.dir.join("precious");
    let before = snapshot(&precious);
    let holder = sandbox.folder("holder");
    sandbox.file("holder/own.txt", "own");
    junction(&holder.join("link"), &precious);
    let lone = sandbox.dir.join("lone");
    junction(&lone, &precious);

    for request in [
        copy_request(&[&holder], &sandbox.other),
        move_request(&[&holder], &sandbox.other),
        copy_request(&[&lone], &sandbox.other),
        move_request(&[&lone], &sandbox.other),
    ] {
        let plan = sandbox.prepare(request);
        assert_eq!(plan.ready, 0, "{:?}", plan.request);
        assert_eq!(plan.blocked[0].error.kind, ErrorKind::Unsupported);
    }
    assert!(snapshot(&sandbox.other).is_empty());

    let to = sandbox.folder("to");
    all_done(&sandbox.move_to(&[&holder, &lone], &to));
    assert!(to.join("holder").join("link").join("keep.txt").exists());
    assert!(
        fs::symlink_metadata(to.join("lone"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(snapshot(&precious), before);

    all_done(&sandbox.run(
        Request::Rename {
            item: target(&to.join("lone")),
            name: "renamed".into(),
        },
        Vec::new(),
    ));
    let outcome = sandbox.recycle(&[&to.join("holder"), &to.join("renamed")]);
    all_done(&outcome);
    assert_eq!(snapshot(&precious), before);
    all_done(&sandbox.undo(&outcome).1);
    assert_eq!(snapshot(&precious), before);
    assert!(to.join("renamed").join("keep.txt").exists());
    // 清掉連結本身，沙盒才能安全刪除。
    fs::remove_dir(to.join("renamed")).unwrap();
    fs::remove_dir(to.join("holder").join("link")).unwrap();
}

/// 有進度就按取消。
fn cancel_on_progress(sandbox: &Sandbox, request: Request, past: u64) -> Outcome {
    let plan = sandbox.prepare(request);
    let job = sandbox.ops.start(plan, Vec::new());
    loop {
        match job.events.recv_blocking().unwrap() {
            OpEvent::Progress(progress) if progress.bytes_done > past => job.cancel(),
            OpEvent::Finished(outcome) => return outcome,
            _ => {}
        }
    }
}

const BIG: u64 = 2 << 30;

#[test]
fn cancelling_a_big_copy_leaves_no_half_file() {
    let sandbox = Sandbox::new("cancel");
    let big = sandbox.dir.join("big.bin");
    sparse(&big, BIG);
    let small = sandbox.file("small.txt", "small");
    for into in [sandbox.folder("to"), sandbox.other.clone()] {
        let outcome = cancel_on_progress(&sandbox, copy_request(&[&big, &small], &into), 0);
        assert!(outcome.cancelled);
        assert!(
            outcome
                .items
                .iter()
                .all(|i| matches!(i.result, ItemResult::Skipped)),
            "{:?}",
            outcome.items
        );
        assert!(snapshot(&into).is_empty(), "目的地不可以有半個檔");
        assert_eq!(fs::metadata(&big).unwrap().len(), BIG);
    }
    let outcome = cancel_on_progress(&sandbox, move_request(&[&big], &sandbox.other), 0);
    assert!(outcome.cancelled);
    assert!(snapshot(&sandbox.other).is_empty());
    assert_eq!(fs::metadata(&big).unwrap().len(), BIG);
}

/// 鎖住中間一段：Windows 抄到那裡就讀不下去（抄到一半失敗）。
fn locked_in_the_middle(path: &Path, at: u64) -> fs::File {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut overlapped = OVERLAPPED::default();
    overlapped.Anonymous.Anonymous.Offset = at as u32;
    // SAFETY: handle 由 file 持有；overlapped 只用來帶位移，呼叫是同步的。
    unsafe {
        LockFileEx(
            HANDLE(file.as_raw_handle()),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            None,
            1 << 20,
            0,
            &mut overlapped,
        )
    }
    .unwrap();
    file
}

#[test]
fn a_copy_that_fails_half_way_leaves_no_half_file() {
    let sandbox = Sandbox::new("midfail");
    let big = sandbox.dir.join("big.bin");
    sparse(&big, 64 << 20);
    for into in [sandbox.folder("to"), sandbox.other.clone()] {
        let held = locked_in_the_middle(&big, 32 << 20);
        let outcome = sandbox.copy(&[&big], &into);
        assert!(
            matches!(outcome.items[0].result, ItemResult::Failed(_)),
            "{:?}",
            outcome.items[0].result
        );
        assert!(snapshot(&into).is_empty(), "目的地不可以有半個檔");
        drop(held);
    }
    // 跨磁碟搬移（抄完才刪來源）失敗：兩邊都照舊。
    let held = locked_in_the_middle(&big, 32 << 20);
    let outcome = sandbox.move_to(&[&big], &sandbox.other);
    assert!(matches!(outcome.items[0].result, ItemResult::Failed(_)));
    drop(held);
    assert!(snapshot(&sandbox.other).is_empty());
    assert_eq!(fs::metadata(&big).unwrap().len(), 64 << 20);
}

#[test]
fn replacing_with_a_copy_that_fails_keeps_the_old_file() {
    let sandbox = Sandbox::new("replacefail");
    let big = sandbox.dir.join("big.bin");
    sparse(&big, 64 << 20);
    for into in [sandbox.folder("to"), sandbox.other.clone()] {
        let old = into.join("big.bin");
        write(&old, "old");
        let held = locked_in_the_middle(&big, 32 << 20);
        let plan = sandbox.prepare(copy_request(&[&big], &into));
        let outcome = finish(sandbox.ops.start(plan, vec![Choice::Replace]));
        drop(held);
        let ItemResult::Failed(failure) = &outcome.items[0].result else {
            panic!("{:?}", outcome.items[0].result);
        };
        assert!(failure.message.contains("放回原位"), "{}", failure.message);
        assert_eq!(read(&old), "old");
        assert_eq!(snapshot(&into).len(), 1);
    }
}

/// 資料夾做到一半取消：做完的保留、說明做了幾個，可以復原。
#[test]
fn cancelling_a_folder_keeps_what_finished_and_can_be_undone() {
    for moving in [false, true] {
        let sandbox = Sandbox::new("halffolder");
        let tree = sandbox.folder("tree");
        write(&tree.join("0.txt"), "zero");
        sparse(&tree.join("1.bin"), BIG);
        write(&tree.join("2.txt"), "two");
        let request = if moving {
            move_request(&[&tree], &sandbox.other)
        } else {
            copy_request(&[&tree], &sandbox.other)
        };
        let outcome = cancel_on_progress(&sandbox, request, 1 << 20);
        assert!(outcome.cancelled);
        let message = &failure(&outcome.items[0].result).message;
        assert!(message.contains("3 個檔案裡有 1 個"), "{message}");
        let made = sandbox.other.join("tree");
        assert_eq!(read(&made.join("0.txt")), "zero");
        assert!(!exists(&made.join("1.bin")), "不可以留半個檔");
        assert_eq!(fs::metadata(tree.join("1.bin")).unwrap().len(), BIG);
        assert_eq!(exists(&tree.join("0.txt")), !moving);

        let (plan, undone) = sandbox.undo(&outcome);
        assert_eq!(plan.ready, 1, "{:?}", plan.blocked);
        all_done(&undone);
        assert_eq!(read(&tree.join("0.txt")), "zero");
        assert_eq!(read(&tree.join("2.txt")), "two");
        assert!(!exists(&made));
    }
}

const CHILD: &str = "FM_OPS_CRASH_CHILD";

/// 子行程複製到一半就結束。只在被下面那個測試叫起來時做事。
#[test]
fn crash_child() {
    let Some(root) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let ops = WindowsFileOps::new(root.join(".config"));
    let plan = ops
        .prepare(copy_request(
            &[&root.join("big.bin"), &root.join("next.txt")],
            &root.join("to"),
        ))
        .recv_blocking()
        .unwrap()
        .unwrap();
    let job = ops.start(plan, Vec::new());
    while let Ok(event) = job.events.recv_blocking() {
        if matches!(&event, OpEvent::Progress(p) if p.bytes_done > 0) {
            std::process::exit(7);
        }
    }
}

#[test]
fn a_crash_is_listed_next_time_and_the_source_is_intact() {
    let sandbox = Sandbox::new("crash");
    let big = sandbox.dir.join("big.bin");
    sparse(&big, BIG);
    sandbox.file("next.txt", "next");
    sandbox.folder("to");
    let list = |ops: &WindowsFileOps| ops.unfinished().recv_blocking().unwrap().unwrap();

    let status = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--test-threads=1"])
        .env(CHILD, &sandbox.dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(7));

    let found = list(&sandbox.ops);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].label.starts_with("複製 2 個項目到"),
        "{}",
        found[0].label
    );
    assert_eq!(found[0].items.len(), 2);
    assert_eq!(found[0].items[0].0, big);
    assert_eq!(fs::metadata(&big).unwrap().len(), BIG);
    assert_eq!(list(&sandbox.ops).len(), 1, "只列出，不重做");

    sandbox
        .ops
        .dismiss(&found[0].id)
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(list(&sandbox.ops).is_empty());
}

/// 多開時，另一個還在做的不算沒做完；排隊的可以取消。
#[test]
fn a_running_job_elsewhere_is_not_unfinished_and_queued_jobs_wait() {
    let sandbox = Sandbox::new("running");
    let big = sandbox.dir.join("big.bin");
    sparse(&big, BIG);
    let small = sandbox.file("small.txt", "small");
    let into = sandbox.folder("to");
    let other = WindowsFileOps::new(sandbox.dir.join(".config"));
    let first = sandbox
        .ops
        .start(sandbox.prepare(copy_request(&[&big], &into)), Vec::new());
    // 第一個開始複製了（紀錄已經寫下）。
    loop {
        if matches!(first.events.recv_blocking().unwrap(), OpEvent::Progress(p) if p.bytes_done > 0)
        {
            break;
        }
    }
    assert!(
        other
            .unfinished()
            .recv_blocking()
            .unwrap()
            .unwrap()
            .is_empty()
    );
    let second = sandbox
        .ops
        .start(sandbox.prepare(copy_request(&[&small], &into)), Vec::new());
    assert!(matches!(
        second.events.recv_blocking().unwrap(),
        OpEvent::Queued
    ));
    // 不用搬資料的不排隊。
    all_done(&sandbox.run(
        Request::CreateFolder {
            parent: into.clone(),
            name: "meanwhile".into(),
        },
        Vec::new(),
    ));
    second.cancel();
    let second = finish(second);
    assert!(matches!(second.items[0].result, ItemResult::Skipped));
    first.cancel();
    finish(first);
    assert!(!exists(&into.join("small.txt")));
}
