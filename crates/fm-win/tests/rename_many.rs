//! 批次改名：真的檔案系統，前後逐位元組比對內容。
//! 只改名，不丟資源回收筒、不碰剪貼簿。

mod ops_support;

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use fm_core::api::ErrorKind;
use fm_core::ops::{FileOps, ItemResult, Outcome, Plan, Request};
use fm_core::rename_many::{Item, Rename, Rule, preview};
use ops_support::*;

fn request(sandbox: &Sandbox, pairs: &[(&str, &str)]) -> Request {
    let paths: Vec<_> = pairs.iter().map(|p| sandbox.dir.join(p.0)).collect();
    let paths: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
    Request::RenameMany {
        items: targets(&paths),
        names: pairs.iter().map(|p| p.1.into()).collect(),
    }
}

fn rename(sandbox: &Sandbox, pairs: &[(&str, &str)]) -> Outcome {
    sandbox.run(request(sandbox, pairs), Vec::new())
}

/// 整批被擋：沒有步驟、每一項都列出、什麼都沒動。
fn refused(sandbox: &Sandbox, plan: Plan, items: usize) -> Vec<ErrorKind> {
    assert_eq!((plan.ready, plan.blocked.len()), (0, items));
    let before = snapshot(&sandbox.dir);
    let kinds = plan.blocked.iter().map(|b| b.error.kind).collect();
    finish(sandbox.ops.start(plan, Vec::new()));
    assert_eq!(snapshot(&sandbox.dir), before);
    kinds
}

/// 資料夾裡的（名稱, 內容）。
fn contents(sandbox: &Sandbox) -> Vec<(String, String)> {
    snapshot(&sandbox.dir)
        .into_iter()
        .filter_map(|(path, content)| {
            Some((
                path.to_string_lossy().into_owned(),
                String::from_utf8(content?).unwrap(),
            ))
        })
        .collect()
}

fn listed(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn a_chain_is_renamed_from_the_far_end_and_undone_in_reverse() {
    let sandbox = Sandbox::new("many-chain");
    for n in ["1", "2", "3"] {
        sandbox.file(n, &format!("content {n}"));
    }
    let before = snapshot(&sandbox.dir);
    let done = rename(&sandbox, &[("1", "2"), ("2", "3"), ("3", "4")]);
    all_done(&done);
    assert_eq!(
        contents(&sandbox),
        listed(&[("2", "content 1"), ("3", "content 2"), ("4", "content 3")])
    );
    let (plan, result) = sandbox.undo(&done);
    assert_eq!(
        (plan.ready, plan.blocked.len()),
        (3, 0),
        "{:?}",
        plan.blocked
    );
    all_done(&result);
    assert!(result.undo.is_none());
    assert_eq!(snapshot(&sandbox.dir), before);
}

#[test]
fn case_only_folders_and_unchanged_items() {
    let sandbox = Sandbox::new("many-case");
    sandbox.file("abc.txt", "a");
    sandbox.file("Keep", "k");
    sandbox.file("dir/inside", "i");
    let done = rename(
        &sandbox,
        &[("abc.txt", "ABC.txt"), ("Keep", "Keep"), ("dir", "Dir 2")],
    );
    all_done(&done);
    assert_eq!(done.items.len(), 2, "沒變的略過");
    let names: Vec<String> = contents(&sandbox).into_iter().map(|c| c.0).collect();
    assert_eq!(names, [r"ABC.txt", r"Dir 2\inside", "Keep"]);
    all_done(&sandbox.undo(&done).1);
    let names: Vec<String> = contents(&sandbox).into_iter().map(|c| c.0).collect();
    assert_eq!(names, ["Keep", "abc.txt", r"dir\inside"]);
}

#[test]
fn taken_names_swaps_and_bad_names_block_the_whole_batch() {
    let sandbox = Sandbox::new("many-bad");
    for n in ["a", "b", "other"] {
        sandbox.file(n, n);
    }
    for (pairs, expected) in [
        ([("a", "fine"), ("b", "OTHER")], ErrorKind::Exists),
        ([("a", "same"), ("b", "Same")], ErrorKind::Exists),
        ([("a", "b"), ("b", "a")], ErrorKind::Unsupported),
        ([("a", "fine"), ("b", r"..\up")], ErrorKind::InvalidName),
        ([("a", "fine"), ("b", "x:stream")], ErrorKind::InvalidName),
    ] {
        let plan = sandbox.prepare(request(&sandbox, &pairs));
        let kinds = refused(&sandbox, plan, 2);
        assert!(kinds.contains(&expected), "{pairs:?}: {kinds:?}");
    }
}

#[test]
fn a_swapped_out_file_blocks_before_and_stops_during() {
    let sandbox = Sandbox::new("many-swapped");
    sandbox.file("a", "a");
    let b = sandbox.file("b", "b");
    let stale = request(&sandbox, &[("a", "a2"), ("b", "b2")]);
    fs::rename(&b, sandbox.dir.join("moved-away")).unwrap();
    write(&b, "impostor");
    let plan = sandbox.prepare(stale);
    assert!(refused(&sandbox, plan, 2).contains(&ErrorKind::Changed));

    // 檢查之後才被換掉：換掉的那個不動，後面的也不動。
    let plan = sandbox.prepare(request(&sandbox, &[("a", "a2"), ("b", "b2")]));
    assert_eq!(plan.ready, 2);
    fs::rename(sandbox.dir.join("a"), sandbox.dir.join("real-a")).unwrap();
    write(&sandbox.dir.join("a"), "new a");
    let result = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(result.undo.is_none());
    assert_eq!(failure(&result.items[0].result).kind, ErrorKind::Changed);
    assert!(failure(&result.items[1].result).message.contains("停在"));
    assert_eq!(read(&sandbox.dir.join("a")), "new a");
    assert_eq!(read(&b), "impostor");
}

#[test]
fn a_name_that_appears_after_checking_is_never_overwritten() {
    let sandbox = Sandbox::new("many-late");
    sandbox.file("a", "a");
    let plan = sandbox.prepare(request(&sandbox, &[("a", "new")]));
    sandbox.file("new", "someone else");
    let result = finish(sandbox.ops.start(plan, Vec::new()));
    assert_eq!(failure(&result.items[0].result).kind, ErrorKind::Exists);
    assert_eq!(
        contents(&sandbox),
        listed(&[("a", "a"), ("new", "someone else")])
    );
}

#[test]
fn a_failure_in_the_middle_stops_and_undo_restores_what_was_done() {
    let sandbox = Sandbox::new("many-middle");
    for n in ["1", "2", "3", "4"] {
        sandbox.file(n, n);
    }
    let before = snapshot(&sandbox.dir);
    // 執行順序是 4、3、2、1；不讓別人改名地開著 2。
    let plan = sandbox.prepare(request(
        &sandbox,
        &[("1", "2"), ("2", "3"), ("3", "4"), ("4", "5")],
    ));
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0x1)
        .open(sandbox.dir.join("2"))
        .unwrap();
    let done = finish(sandbox.ops.start(plan, Vec::new()));
    drop(held);
    let results: Vec<bool> = done
        .items
        .iter()
        .map(|i| matches!(i.result, ItemResult::Done { .. }))
        .collect();
    assert_eq!(results, [true, true, false, false], "{:?}", done.items);
    assert_eq!(failure(&done.items[2].result).kind, ErrorKind::InUse);
    assert!(
        failure(&done.items[3].result)
            .message
            .contains("已改好 2 個")
    );
    assert_eq!(
        contents(&sandbox),
        listed(&[("1", "1"), ("2", "2"), ("4", "3"), ("5", "4")])
    );
    let (plan, result) = sandbox.undo(&done);
    assert_eq!(plan.ready, 2, "{:?}", plan.blocked);
    all_done(&result);
    assert_eq!(snapshot(&sandbox.dir), before);
}

#[test]
fn undo_leaves_alone_what_was_changed_and_what_depends_on_it() {
    let sandbox = Sandbox::new("many-undo-changed");
    for n in ["1", "2", "x"] {
        sandbox.file(n, n);
    }
    let done = rename(&sandbox, &[("1", "2"), ("2", "3"), ("x", "y")]);
    all_done(&done);
    // 「2」（原本的 1）被換成別的檔：它不動，要等它讓出名稱的「3」也不能動。
    let two = sandbox.dir.join("2");
    fs::rename(&two, sandbox.dir.join("kept")).unwrap();
    write(&two, "impostor");
    let (plan, result) = sandbox.undo(&done);
    assert_eq!(
        (plan.ready, plan.blocked.len()),
        (1, 2),
        "{:?}",
        plan.blocked
    );
    assert!(result.undo.is_some(), "沒復原的還可以再按一次");
    assert_eq!(
        contents(&sandbox),
        listed(&[("2", "impostor"), ("3", "2"), ("kept", "1"), ("x", "x")])
    );
}

#[test]
fn what_the_preview_says_is_what_happens() {
    let sandbox = Sandbox::new("many-preview");
    let names = ["b 中文.TXT", "a 😀.txt"];
    for name in names {
        sandbox.file(name, name);
    }
    let items = names.map(|name| Item {
        name: name.into(),
        folder: false,
    });
    let existing: Vec<OsString> = names.iter().map(OsString::from).collect();
    for rule in [
        Rule::Number {
            name: "照片".into(),
            start: 1,
            digits: 2,
        },
        Rule::Add {
            before: "舊-".into(),
            after: String::new(),
        },
    ] {
        let preview = preview(
            &items,
            &existing,
            &Rename {
                rule,
                stem_only: true,
            },
        );
        assert!(preview.ready(), "{:?}", preview.rows);
        let pairs: Vec<(String, String)> = preview
            .rows
            .iter()
            .map(|r| {
                (
                    r.old.to_string_lossy().into_owned(),
                    r.new.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let pairs: Vec<(&str, &str)> = pairs.iter().map(|p| (p.0.as_str(), p.1.as_str())).collect();
        let done = rename(&sandbox, &pairs);
        all_done(&done);
        for (old, new) in &pairs {
            assert_eq!(read(&sandbox.dir.join(new)), *old);
        }
        all_done(&sandbox.undo(&done).1);
        for name in names {
            assert_eq!(read(&sandbox.dir.join(name)), name);
        }
    }
}

#[test]
fn items_from_different_folders_are_refused() {
    let sandbox = Sandbox::new("many-folders");
    let a = sandbox.file("one/a", "a");
    let b = sandbox.file("two/b", "b");
    for names in [vec!["x".into(), "y".into()], Vec::new()] {
        let answer = sandbox
            .ops
            .prepare(Request::RenameMany {
                items: targets(&[&a, &b]),
                names,
            })
            .recv_blocking()
            .unwrap();
        assert!(answer.is_err());
    }
    assert_eq!((read(&a), read(&b)), ("a".to_string(), "b".to_string()));
}
