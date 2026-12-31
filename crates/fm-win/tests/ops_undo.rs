//! 每一列各測「能復原」與「不該動」。

mod ops_support;

use std::fs;
use std::path::Path;

use fm_core::api::ErrorKind;
use fm_core::ops::{FileOps, Outcome, Request};
use ops_support::*;

/// 復原要被擋下，且什麼都沒動。
fn refused(sandbox: &Sandbox, outcome: &Outcome, kind: ErrorKind) {
    let before = (snapshot(&sandbox.dir), snapshot(&sandbox.other));
    let (plan, result) = sandbox.undo(outcome);
    assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
    assert_eq!(plan.blocked[0].error.kind, kind, "{:?}", plan.blocked);
    failure(&result.items[0].result);
    assert_eq!((snapshot(&sandbox.dir), snapshot(&sandbox.other)), before);
}

fn create(sandbox: &Sandbox, name: &str) -> Outcome {
    sandbox.run(
        Request::CreateFolder {
            parent: sandbox.dir.clone(),
            name: name.into(),
        },
        Vec::new(),
    )
}

#[test]
fn new_folder() {
    let sandbox = Sandbox::new("undo-new");
    let made = create(&sandbox, "made");
    all_done(&sandbox.undo(&made).1);
    assert!(!exists(&sandbox.dir.join("made")));
    let again = sandbox
        .ops
        .prepare(Request::Undo(made.undo.unwrap()))
        .recv_blocking()
        .unwrap();
    assert!(again.is_err(), "不能復原第二次");

    let made = create(&sandbox, "filled");
    sandbox.file("filled/x.txt", "x");
    refused(&sandbox, &made, ErrorKind::Changed);
}

fn rename(sandbox: &Sandbox, from: &Path, to: &str) -> Outcome {
    sandbox.run(
        Request::Rename {
            item: target(from),
            name: to.into(),
        },
        Vec::new(),
    )
}

#[test]
fn renamed() {
    let sandbox = Sandbox::new("undo-rename");
    let file = sandbox.file("a.txt", "a");
    let done = rename(&sandbox, &file, "b.txt");
    all_done(&sandbox.undo(&done).1);
    assert_eq!(read(&file), "a");

    let done = rename(&sandbox, &file, "b.txt");
    write(&file, "someone else");
    refused(&sandbox, &done, ErrorKind::Exists);

    fs::remove_file(&file).unwrap();
    let other = sandbox.dir.join("b.txt");
    fs::rename(&other, sandbox.dir.join("elsewhere")).unwrap();
    write(&other, "different file");
    refused(&sandbox, &done, ErrorKind::Changed);
}

#[test]
fn moved() {
    for across in [false, true] {
        let sandbox = Sandbox::new("undo-move");
        let file = sandbox.file("from/a.txt", "a");
        sandbox.file("from/d/in.txt", "in");
        let folder = sandbox.dir.join("from").join("d");
        let to = if across {
            sandbox.other.clone()
        } else {
            sandbox.folder("to")
        };
        let done = sandbox.move_to(&[&file, &folder], &to);
        all_done(&done);
        all_done(&sandbox.undo(&done).1);
        assert_eq!(read(&file), "a");
        assert_eq!(read(&folder.join("in.txt")), "in");
        assert!(snapshot(&to).is_empty());

        // 原位置有東西。
        let done = sandbox.move_to(&[&file], &to);
        write(&file, "new one");
        refused(&sandbox, &done, ErrorKind::Exists);
        fs::remove_file(&file).unwrap();

        // 原資料夾不見了。
        let lone = sandbox.file("gone/g.txt", "g");
        let done = sandbox.move_to(&[&lone], &to);
        fs::remove_dir(sandbox.dir.join("gone")).unwrap();
        refused(&sandbox, &done, ErrorKind::NotFound);

        // 不是同一個檔。
        let third = sandbox.file("from/t.txt", "t");
        let done = sandbox.move_to(&[&third], &to);
        fs::rename(to.join("t.txt"), to.join("kept")).unwrap();
        write(&to.join("t.txt"), "impostor");
        refused(&sandbox, &done, ErrorKind::Changed);
    }
}

#[test]
fn recycled() {
    let sandbox = Sandbox::new("undo-bin");
    let file = sandbox.file("a 中文.txt", "a");
    sandbox.file("d/in.txt", "in");
    let folder = sandbox.dir.join("d");
    let done = sandbox.recycle(&[&file, &folder]);
    assert!(sandbox.ops.still_undoable(done.undo.as_ref().unwrap()));
    all_done(&sandbox.undo(&done).1);
    assert_eq!(read(&file), "a");
    assert_eq!(read(&folder.join("in.txt")), "in");

    // 原位置有東西。
    let done = sandbox.recycle(&[&file]);
    write(&file, "new one");
    refused(&sandbox, &done, ErrorKind::Exists);
    fs::remove_file(&file).unwrap();

    // 已經不在回收筒（只清掉自己剛剛丟的那一個）。
    let gone = sandbox.file("gone.txt", "gone");
    let done = sandbox.recycle(&[&gone]);
    let mine: Vec<_> = in_bin(&[&sandbox.dir])
        .into_iter()
        .filter(|(_, _, original)| original.ends_with("gone.txt"))
        .collect();
    assert_eq!(mine.len(), 1);
    fs::remove_file(&mine[0].1).unwrap();
    fs::remove_file(&mine[0].0).unwrap();
    assert!(
        !sandbox.ops.still_undoable(done.undo.as_ref().unwrap()),
        "清掉了就不可以再列成可以復原"
    );
    refused(&sandbox, &done, ErrorKind::NotFound);
}

#[test]
fn copied() {
    let sandbox = Sandbox::new("undo-copy");
    let file = sandbox.file("a.txt", "a");
    sandbox.file("d/sub/in.txt", "in");
    let folder = sandbox.dir.join("d");
    let to = sandbox.folder("to");
    let done = sandbox.copy(&[&file, &folder], &to);
    all_done(&sandbox.undo(&done).1);
    assert!(snapshot(&to).is_empty());
    assert_eq!(read(&file), "a");

    // 檔案之後被改過。
    let done = sandbox.copy(&[&file], &to);
    write(&to.join("a.txt"), "edited");
    refused(&sandbox, &done, ErrorKind::Changed);

    // 資料夾裡面深處多了、改了一個檔。
    let done = sandbox.copy(&[&folder], &to);
    write(&to.join("d").join("sub").join("more.txt"), "more");
    refused(&sandbox, &done, ErrorKind::Changed);
    fs::remove_file(to.join("d").join("sub").join("more.txt")).unwrap();
    write(&to.join("d").join("sub").join("in.txt"), "IN CHANGED");
    refused(&sandbox, &done, ErrorKind::Changed);

    // 在網路位置上。
    let share = {
        let text = to.display().to_string();
        let (drive, rest) = text.split_once(":\\").unwrap();
        std::path::PathBuf::from(format!(r"\\localhost\{drive}$\{rest}"))
    };
    let single = sandbox.file("n.txt", "n");
    let done = sandbox.copy(&[&single], &share);
    refused(&sandbox, &done, ErrorKind::NotRecyclable);

    // 不是同一個檔。
    let third = sandbox.file("t.txt", "t");
    let done = sandbox.copy(&[&third], &to);
    fs::rename(to.join("t.txt"), to.join("kept")).unwrap();
    write(&to.join("t.txt"), "t");
    refused(&sandbox, &done, ErrorKind::Changed);
}

/// 取代：任一步不符合就整項不動。（能復原的情況在 ops_safety。）
#[test]
fn replaced() {
    use fm_core::ops::Choice;
    let sandbox = Sandbox::new("undo-replace");
    let file = sandbox.file("a.txt", "incoming");
    let to = sandbox.folder("to");
    write(&to.join("a.txt"), "old");
    let done = sandbox.run(
        Request::Copy {
            items: targets(&[&file]),
            into: to.clone(),
        },
        vec![Choice::Replace],
    );
    all_done(&done);
    write(&to.join("a.txt"), "edited since");
    refused(&sandbox, &done, ErrorKind::Changed);
    assert_eq!(in_bin(&[&sandbox.dir]).len(), 1, "舊的還在回收筒");
    assert!(sandbox.ops.still_undoable(done.undo.as_ref().unwrap()));
    // 只清掉自己剛剛丟的那一個：舊檔沒了，不可以再列成可以復原。
    let mine = in_bin(&[&sandbox.dir]);
    fs::remove_file(&mine[0].1).unwrap();
    fs::remove_file(&mine[0].0).unwrap();
    assert!(!sandbox.ops.still_undoable(done.undo.as_ref().unwrap()));
}

#[test]
fn only_the_last_twenty_are_kept() {
    let sandbox = Sandbox::new("undo-limit");
    let done: Vec<_> = (0..21)
        .map(|i| create(&sandbox, &format!("f{i}")))
        .collect();
    let prepare = |outcome: &Outcome| {
        sandbox
            .ops
            .prepare(Request::Undo(outcome.undo.clone().unwrap()))
            .recv_blocking()
            .unwrap()
    };
    assert!(prepare(&done[0]).is_err());
    assert!(prepare(&done[1]).is_ok());
    assert!(exists(&sandbox.dir.join("f0")));
}

/// 被擋下的那一步留著，改好之後再按一次就做得成；做成的不會再做。
#[test]
fn what_could_not_be_undone_can_be_tried_again() {
    let sandbox = Sandbox::new("undo-again");
    let first = sandbox.file("a.txt", "a");
    let second = sandbox.file("b.txt", "b");
    let to = sandbox.folder("to");
    let done = sandbox.move_to(&[&first, &second], &to);
    write(&first, "in the way");

    let (plan, partly) = sandbox.undo(&done);
    assert_eq!((plan.ready, plan.blocked.len()), (1, 1));
    assert_eq!(read(&second), "b");
    assert_eq!(partly.undo, done.undo, "還有一步沒復原，標記要留著");

    fs::remove_file(&first).unwrap();
    let (plan, rest) = sandbox.undo(&done);
    assert_eq!((plan.ready, plan.blocked.len()), (1, 0));
    all_done(&rest);
    assert_eq!(rest.undo, None);
    assert_eq!(read(&first), "a");
    assert!(snapshot(&to).is_empty());
}

/// 原本的資料夾被換成同名的另一個：不還原進去。
#[test]
fn recycled_things_do_not_go_back_into_another_folder() {
    let sandbox = Sandbox::new("undo-home");
    let file = sandbox.file("home/a.txt", "a");
    let done = sandbox.recycle(&[&file]);
    let home = sandbox.dir.join("home");
    fs::rename(&home, sandbox.dir.join("renamed")).unwrap();
    fs::create_dir(&home).unwrap();
    refused(&sandbox, &done, ErrorKind::Changed);
    // 原本那個回來就可以還原。
    fs::remove_dir(&home).unwrap();
    fs::rename(sandbox.dir.join("renamed"), &home).unwrap();
    all_done(&sandbox.undo(&done).1);
    assert_eq!(read(&file), "a");
}

/// 檢查時回收筒還夠，動手時快滿了：有舊檔等著救回，就不再丟任何東西進去。
#[test]
fn a_bin_that_fills_up_before_the_undo_starts_keeps_the_old_file() {
    use fm_core::ops::Choice;
    let sandbox = Sandbox::new("undo-filled-late");
    let file = sandbox.file("a.txt", "incoming");
    let other = sandbox.file("b.txt", "plain");
    let to = sandbox.folder("to");
    write(&to.join("a.txt"), "old");
    let done = sandbox.run(
        Request::Copy {
            items: targets(&[&file, &other]),
            into: to.clone(),
        },
        vec![Choice::Replace],
    );
    all_done(&done);

    let plan = sandbox.prepare(Request::Undo(done.undo.clone().unwrap()));
    assert_eq!(plan.ready, 2, "{:?}", plan.blocked);
    fm_win::pretend_recycle_bin(&sandbox.dir, 1 << 20, 1 << 20);
    let before = snapshot(&sandbox.dir);
    let result = finish(sandbox.ops.start(plan, Vec::new()));

    assert_eq!(snapshot(&sandbox.dir), before, "兩個都不可以丟");
    assert_eq!(in_bin(&[&sandbox.dir]).len(), 1, "舊的還在回收筒");
    assert_eq!(result.undo, done.undo, "沒做的還能再試");
    let report = format!("{:?}", result.items);
    assert_eq!(report.matches("整項不動").count(), 2, "{report}");
}

/// 回收筒快滿（用注入的數值）：復原「取代」整項不動；一般的取代與復原先警告。
#[test]
fn a_nearly_full_bin_never_costs_the_old_file() {
    use fm_core::ops::Choice;
    let sandbox = Sandbox::new("undo-full");
    let file = sandbox.file("a.txt", "incoming");
    let other = sandbox.file("b.txt", "plain");
    let to = sandbox.folder("to");
    write(&to.join("a.txt"), "old");
    let copy = || Request::Copy {
        items: targets(&[&file, &other]),
        into: to.clone(),
    };
    let done = sandbox.run(copy(), vec![Choice::Replace]);
    all_done(&done);
    let plain = sandbox.file("c.txt", "c");
    let copied = sandbox.copy(&[&plain], &to);

    fm_win::pretend_recycle_bin(&sandbox.dir, 1 << 20, 1 << 20);
    // 這一件裡有取代：連同一起複製的那個都不動。
    let before = snapshot(&sandbox.dir);
    let (plan, result) = sandbox.undo(&done);
    assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
    assert_eq!(plan.blocked.len(), 2);
    assert!(plan.blocked[0].error.message.contains("整項不動"));
    assert_eq!(result.undo, done.undo, "沒做的還能再試");
    assert_eq!(snapshot(&sandbox.dir), before);
    assert_eq!(in_bin(&[&sandbox.dir]).len(), 1, "舊的還在回收筒");

    // 沒有取代的復原：先說。
    let token = copied.undo.clone().unwrap();
    let plan = sandbox.prepare(Request::Undo(token));
    assert!(
        plan.warnings[0].contains("最舊的項目"),
        "{:?}",
        plan.warnings
    );
    // 一般的取代：先說。
    let plan = sandbox.prepare(copy());
    assert!(
        plan.warnings.iter().any(|w| w.contains("取代")),
        "{:?}",
        plan.warnings
    );
}

/// AI 做再多件，也不會把使用者的復原紀錄擠掉；兩邊各留 20 件。
#[test]
fn the_ais_actions_do_not_push_out_the_users() {
    let sandbox = Sandbox::new("undo-by-ai");
    let file = sandbox.file("a.txt", "a");
    let mine = rename(&sandbox, &file, "b.txt");
    let mut theirs = Vec::new();
    for n in 0..21 {
        let mut plan = sandbox.prepare(Request::CreateFolder {
            parent: sandbox.dir.clone(),
            name: format!("ai-{n}").into(),
        });
        plan.by_ai = true;
        theirs.push(finish(sandbox.ops.start(plan, Vec::new())));
    }
    all_done(&sandbox.undo(&mine).1);
    assert_eq!(read(&file), "a");
    // AI 自己的也只留 20 件。
    let oldest = theirs[0].undo.clone().unwrap();
    let gone = sandbox.ops.prepare(Request::Undo(oldest)).recv_blocking();
    assert!(gone.unwrap().is_err());
    all_done(&sandbox.undo(&theirs[1]).1);
}
