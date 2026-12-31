//! 資源回收筒：清單、還原、永久刪除。
//!
//! 只動測試自己丟進去的項目（原位置在自己的沙盒裡）。回收筒裡別人的東西不動，
//! 失敗訊息也只印自己的項目。

mod ops_support;

use std::path::Path;
use std::process::Command;

use fm_core::api::{Backend, Entry, EntryKind, ListEvent, Location};
use fm_core::ops::{Choice, FileOps, ItemResult, Request, Target};
use fm_win::WindowsBackend;
use ops_support::*;

/// 回收筒清單裡，原位置在這個沙盒裡的項目。
fn mine(sandbox: &Sandbox) -> Vec<Entry> {
    let events = WindowsBackend::new().list(&Location::RecycleBin);
    let under = |place: &str| {
        [&sandbox.dir, &sandbox.other]
            .iter()
            .any(|root| Path::new(place).starts_with(root))
    };
    let mut found = Vec::new();
    loop {
        match events.recv_blocking().expect("清單沒有回應") {
            ListEvent::Batch(batch) => {
                found.extend(batch.into_iter().filter(|e| under(&e.type_name)));
            }
            ListEvent::Slow => {}
            ListEvent::Done => return found,
            ListEvent::Failed(failure) => panic!("清單失敗：{}", failure.message),
        }
    }
}

fn targets_of(entries: &[Entry]) -> Vec<Target> {
    entries
        .iter()
        .map(|e| Target {
            path: e.location.clone(),
            id: e.id,
        })
        .collect()
}

fn named<'a>(entries: &'a [Entry], name: &str) -> &'a Entry {
    entries
        .iter()
        .find(|e| e.display.as_ref() == name)
        .unwrap_or_else(|| panic!("回收筒裡沒有自己的「{name}」"))
}

#[test]
fn restoring_puts_items_back_and_undo_returns_them_to_the_bin() {
    let sandbox = Sandbox::new("bin-back");
    let file = sandbox.file("報告 😀.txt", "文字內容");
    let tree = sandbox.folder("夾");
    write(&tree.join("in.txt"), "裡面");
    let before = snapshot(&tree);
    all_done(&sandbox.recycle(&[&file, &tree]));

    let listed = mine(&sandbox);
    assert_eq!(listed.len(), 2);
    let entry = named(&listed, "報告 😀.txt");
    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(entry.size, Some("文字內容".len() as u64));
    assert_eq!(Path::new(entry.type_name.as_ref()), sandbox.dir);
    let age = entry.modified.expect("沒有刪除時間").elapsed();
    assert!(age.map_or(true, |age| age.as_secs() < 600));
    assert_eq!(named(&listed, "夾").kind, EntryKind::Folder);

    let plan = sandbox.prepare(Request::Restore {
        items: targets_of(&listed),
    });
    assert!(plan.blocked.is_empty() && plan.conflicts.is_empty());
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    all_done(&outcome);
    assert_eq!(read(&file), "文字內容");
    assert_eq!(snapshot(&tree), before);
    assert!(mine(&sandbox).is_empty());

    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert!(!exists(&file) && !exists(&tree));
    assert_eq!(mine(&sandbox).len(), 2, "復原之後又在回收筒裡");
}

#[test]
fn a_missing_original_folder_is_made_again() {
    let sandbox = Sandbox::new("bin-parent");
    let file = sandbox.file("a/b/c.txt", "c");
    all_done(&sandbox.recycle(&[&file]));
    std::fs::remove_dir(sandbox.dir.join(r"a\b")).unwrap();
    std::fs::remove_dir(sandbox.dir.join("a")).unwrap();
    let outcome = sandbox.run(
        Request::Restore {
            items: targets_of(&mine(&sandbox)),
        },
        Vec::new(),
    );
    all_done(&outcome);
    assert_eq!(read(&file), "c");
}

#[test]
fn a_name_already_taken_is_asked_about() {
    for choice in [Choice::Skip, Choice::KeepBoth, Choice::Replace] {
        let sandbox = Sandbox::new("bin-same");
        let file = sandbox.file("a.txt", "舊");
        all_done(&sandbox.recycle(&[&file]));
        write(&file, "現在的");
        let plan = sandbox.prepare(Request::Restore {
            items: targets_of(&mine(&sandbox)),
        });
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].incoming.path, file);
        assert_eq!(plan.conflicts[0].existing.path, file);
        assert!(plan.conflicts[0].cannot_replace.is_none());
        let outcome = finish(sandbox.ops.start(plan, vec![choice]));
        let left = mine(&sandbox);
        match choice {
            Choice::Skip => {
                assert!(matches!(outcome.items[0].result, ItemResult::Skipped));
                assert_eq!((read(&file).as_str(), left.len()), ("現在的", 1));
            }
            Choice::KeepBoth => {
                all_done(&outcome);
                assert_eq!(read(&file), "現在的");
                assert_eq!(read(&sandbox.dir.join("a (2).txt")), "舊");
                assert!(left.is_empty());
            }
            Choice::Replace => {
                all_done(&outcome);
                assert_eq!(read(&file), "舊");
                // 被取代的那一個進回收筒。
                assert_eq!(left.len(), 1);
                assert_eq!(read(&left[0].location), "現在的");
            }
        }
    }
}

#[test]
fn two_items_from_the_same_place_do_not_overwrite_each_other() {
    let sandbox = Sandbox::new("bin-twice");
    let file = sandbox.file("a.txt", "第一次");
    all_done(&sandbox.recycle(&[&file]));
    write(&file, "第二次");
    all_done(&sandbox.recycle(&[&file]));
    let plan = sandbox.prepare(Request::Restore {
        items: targets_of(&mine(&sandbox)),
    });
    assert_eq!(plan.conflicts.len(), 1);
    assert!(plan.conflicts[0].cannot_replace.is_some());
    all_done(&finish(sandbox.ops.start(plan, vec![Choice::KeepBoth])));
    let mut both = [read(&file), read(&sandbox.dir.join("a (2).txt"))];
    both.sort();
    assert_eq!(both, ["第一次", "第二次"]);
}

#[test]
fn purging_removes_only_the_chosen_items_and_never_follows_links() {
    let sandbox = Sandbox::new("bin-purge");
    let keep = sandbox.file("precious/keep.txt", "keep");
    let stays = sandbox.file("stays.txt", "stays");
    let gone = sandbox.file("gone.txt", "gone");
    let tree = sandbox.folder("tree");
    write(&tree.join("deep").join("x.txt"), "x");
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(tree.join("link"))
        .arg(sandbox.dir.join("precious"))
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    all_done(&sandbox.recycle(&[&stays, &gone, &tree]));

    let listed = mine(&sandbox);
    let chosen: Vec<Entry> = listed
        .iter()
        .filter(|e| e.display.as_ref() != "stays.txt")
        .cloned()
        .collect();
    assert_eq!(chosen.len(), 2);
    let outcome = sandbox.run(
        Request::Purge {
            items: targets_of(&chosen),
        },
        Vec::new(),
    );
    all_done(&outcome);
    assert!(outcome.undo.is_none(), "永久刪除不能復原");
    for entry in &chosen {
        assert!(!exists(&entry.location));
    }
    assert_eq!(read(&keep), "keep", "連結指到的內容不可以動到");
    let left = mine(&sandbox);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].display.as_ref(), "stays.txt");
    // 紀錄檔也一起清掉了：回收筒裡只剩留下的那一個。
    assert_eq!(in_bin(&[&sandbox.dir]).len(), 1);
}

#[test]
fn nothing_outside_the_bin_can_be_purged_or_restored() {
    let sandbox = Sandbox::new("bin-outside");
    // 名字長得像回收筒裡的檔案，但在別的地方。
    let fake = sandbox.file("$RAB12CD.txt", "x");
    sandbox.file("$IAB12CD.txt", "x");
    let plain = sandbox.file("plain.txt", "y");
    for request in [
        Request::Purge {
            items: targets(&[&fake, &plain]),
        },
        Request::Restore {
            items: targets(&[&fake, &plain]),
        },
    ] {
        let plan = sandbox.prepare(request);
        assert_eq!((plan.ready, plan.blocked.len()), (0, 2));
    }
    assert_eq!((read(&fake).as_str(), read(&plain).as_str()), ("x", "y"));
}

/// 一次丟很多個是整批交給 Windows 的：中間有丟不掉的，其他照丟、各自回報，也各自救得回來。
#[test]
fn many_at_once_report_and_restore_each_item() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let sandbox = Sandbox::new("bin-many");
    let files: Vec<_> = (0..120)
        .map(|i| sandbox.file(&format!("{i:03}.txt"), &format!("內容 {i}")))
        .collect();
    let paths: Vec<&Path> = files.iter().map(|f| f.as_path()).collect();
    // 不分享給別人：這一個刪不掉。
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&files[60])
        .unwrap();
    let outcome = sandbox.recycle(&paths);
    drop(held);
    assert_eq!(outcome.items.len(), files.len());
    for (index, item) in outcome.items.iter().enumerate() {
        assert_eq!(item.source, files[index]);
        let done = matches!(item.result, ItemResult::Done { .. });
        assert_eq!(done, index != 60, "{index}: {:?}", item.result);
        assert_eq!(exists(&files[index]), index == 60, "{index}");
    }
    assert_eq!(mine(&sandbox).len(), 119);

    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    for (index, file) in files.iter().enumerate() {
        assert_eq!(read(file), format!("內容 {index}"));
    }
    assert!(mine(&sandbox).is_empty());
}
