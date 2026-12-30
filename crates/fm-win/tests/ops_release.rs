//! 發佈前修正 A1～A3：回收筒提醒、路徑大小寫、搬到一半取消的復原。

mod ops_support;

use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fm_core::ops::{Choice, FileOps, ItemResult, OpEvent, Outcome, Plan, Request};
use ops_support::*;
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::PCWSTR;

const MB: u64 = 1 << 20;

/// 這幾個測試看的是回收筒的實際用量：一次跑一個。
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 這顆磁碟的回收筒現在用了多少。只查詢。
fn bin_used(on: &Path) -> u64 {
    let root: Vec<u16> = format!("{}\\", &on.display().to_string()[..2])
        .encode_utf16()
        .chain([0])
        .collect();
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: root 以 0 結尾；info 大小正確。
    unsafe { SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info) }.unwrap();
    info.i64Size as u64
}

/// 讓 `folder` 的回收筒只剩 `room` 的空位（用注入的上限，不改設定）。
fn leave_room(folder: &Path, room: u64) {
    fm_win::pretend_recycle_bin(folder, bin_used(folder) + room, 0);
}

fn big(path: PathBuf, size: u64) -> PathBuf {
    sparse(&path, size);
    path
}

fn recycle_plan(sandbox: &Sandbox, items: &[&Path]) -> Plan {
    sandbox.prepare(Request::Recycle {
        items: targets(items),
    })
}

fn run(sandbox: &Sandbox, plan: Plan) -> Outcome {
    finish(sandbox.ops.start(plan, Vec::new()))
}

/// A1：排在前面的工作先把回收筒填滿，後一件停在丟進去之前；再做一次會先問。
#[test]
fn a_bin_filled_by_the_job_before_stops_the_next_one() {
    let _alone = one_at_a_time();
    let sandbox = Sandbox::new("a1-late");
    let first = big(sandbox.dir.join("first.bin"), 100 * MB);
    let second = big(sandbox.dir.join("second.bin"), 100 * MB);
    leave_room(&sandbox.dir, 150 * MB);
    let plans = [&first, &second].map(|file| recycle_plan(&sandbox, &[file]));
    for plan in &plans {
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    }
    let [a, b] = plans;
    all_done(&run(&sandbox, a));
    let stopped = run(&sandbox, b);
    let message = &failure(&stopped.items[0].result).message;
    assert!(message.contains("再做一次會先問你"), "{message}");
    assert_eq!(fs::metadata(&second).unwrap().len(), 100 * MB);
    assert_eq!(in_bin(&[&sandbox.dir]).len(), 1);

    let again = recycle_plan(&sandbox, &[&second]);
    assert_eq!(again.warnings.len(), 1, "{:?}", again.warnings);
    all_done(&run(&sandbox, again));
    assert!(!exists(&second));
}

/// A1：同一件裡剛丟進去的不可以再算一次。
#[test]
fn what_this_job_already_binned_is_not_counted_twice() {
    let _alone = one_at_a_time();
    let sandbox = Sandbox::new("a1-once");
    let first = big(sandbox.dir.join("first.bin"), 100 * MB);
    let second = big(sandbox.dir.join("second.bin"), 100 * MB);
    leave_room(&sandbox.dir, 250 * MB);
    let plan = recycle_plan(&sandbox, &[&first, &second]);
    assert_eq!(plan.ready, 2, "{:?}", plan.blocked);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    all_done(&run(&sandbox, plan));
}

/// A1：兩顆磁碟各算各的。
#[test]
fn each_volume_is_counted_on_its_own() {
    let _alone = one_at_a_time();
    let sandbox = Sandbox::new("a1-volumes");
    let here = big(sandbox.dir.join("here.bin"), 100 * MB);
    let there = big(sandbox.other.join("there.bin"), 100 * MB);
    leave_room(&sandbox.dir, 150 * MB);
    leave_room(&sandbox.other, 150 * MB);
    let plan = recycle_plan(&sandbox, &[&here, &there]);
    assert_eq!(plan.ready, 2, "{:?}", plan.blocked);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    all_done(&run(&sandbox, plan));
}

/// A1：「取代」與「復原」也一樣：沒提醒過就停在丟進去之前。
#[test]
fn replace_and_undo_stop_too_when_nobody_was_told() {
    let _alone = one_at_a_time();
    let sandbox = Sandbox::new("a1-replace");
    let filler = big(sandbox.dir.join("filler.bin"), 100 * MB);
    let incoming = sandbox.file("a.txt", "incoming");
    let to = sandbox.folder("to");
    let old = big(to.join("a.txt"), 100 * MB);
    let copied = sandbox.copy(&[&big(sandbox.dir.join("c.bin"), 100 * MB)], &to);
    all_done(&copied);
    leave_room(&sandbox.dir, 150 * MB);
    let replace = sandbox.prepare(Request::Copy {
        items: targets(&[&incoming]),
        into: to.clone(),
    });
    let undo = sandbox.prepare(Request::Undo(copied.undo.clone().unwrap()));
    let fill = recycle_plan(&sandbox, &[&filler]);
    assert!(replace.warnings.is_empty() && undo.warnings.is_empty() && fill.warnings.is_empty());
    all_done(&run(&sandbox, fill));

    let outcome = finish(sandbox.ops.start(replace, vec![Choice::Replace]));
    let message = &failure(&outcome.items[0].result).message;
    assert!(message.contains("再做一次會先問你"), "{message}");
    assert_eq!(fs::metadata(&old).unwrap().len(), 100 * MB);
    let outcome = run(&sandbox, undo);
    let message = &failure(&outcome.items[0].result).message;
    assert!(message.contains("再做一次會先問你"), "{message}");
    assert!(exists(&to.join("c.bin")));
    assert_eq!(outcome.undo, copied.undo, "還能再試");

    // 再做一次：先提醒，按了確定就照做。
    let (plan, done) = sandbox.undo(&copied);
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
    all_done(&done);
}

/// 同一個資料夾的另一種寫法。
fn upper(path: &Path) -> PathBuf {
    PathBuf::from(path.display().to_string().to_uppercase())
}

/// A2：網址列打的大小寫跟磁碟上不一樣，取代之後復原得回來。
#[test]
fn replacing_through_another_spelling_can_be_undone() {
    for moving in [false, true] {
        for across in [false, true] {
            let sandbox = Sandbox::new("a2-replace");
            let file = sandbox.file("From/A.txt", "incoming");
            let to = if across {
                sandbox.other.join("To")
            } else {
                sandbox.dir.join("To")
            };
            write(&to.join("a.txt"), "old");
            let typed = upper(&to);
            let items = targets(&[&upper(file.parent().unwrap()).join("A.txt")]);
            let request = if moving {
                Request::Move { items, into: typed }
            } else {
                Request::Copy { items, into: typed }
            };
            let done = sandbox.run(request, vec![Choice::Replace]);
            all_done(&done);
            let (plan, undone) = sandbox.undo(&done);
            assert_eq!(plan.ready, 1, "{moving} {across} {:?}", plan.blocked);
            all_done(&undone);
            assert_eq!(read(&to.join("a.txt")), "old");
            assert_eq!(read(&file), "incoming");
        }
    }
}

/// A2：跨磁碟搬移用另一種寫法，復原不誤報失敗。
#[test]
fn moving_across_through_another_spelling_can_be_undone() {
    let sandbox = Sandbox::new("a2-move");
    let file = sandbox.file("From/a.txt", "a");
    sandbox.file("From/Dir/in.txt", "in");
    let folder = sandbox.dir.join("From").join("Dir");
    let from = upper(&sandbox.dir.join("From"));
    let done = sandbox.move_to(&[&from.join("a.txt"), &from.join("Dir")], &sandbox.other);
    all_done(&done);
    all_done(&sandbox.undo(&done).1);
    assert_eq!(read(&file), "a");
    assert_eq!(read(&folder.join("in.txt")), "in");

    // 原位置有別人：照樣拒絕。
    let done = sandbox.move_to(&[&from.join("a.txt")], &sandbox.other);
    write(&file, "someone else");
    let (plan, _) = sandbox.undo(&done);
    assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
    assert_eq!(read(&file), "someone else");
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

const HUGE: u64 = 2 << 30;

/// 多層資料夾搬到一半（大檔在最後面）取消。回傳沙盒、來源、原本的清單、結果。
struct HalfMoved {
    sandbox: Sandbox,
    tree: PathBuf,
    before: Snapshot,
    outcome: Outcome,
}

/// 大檔的內容不讀進來比：稀疏檔沒搬走，看大小。
fn small_files(root: &Path) -> Snapshot {
    let mut found = Snapshot::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for item in fs::read_dir(verbatim(&root.join(&relative))).unwrap() {
            let item = item.unwrap();
            let child = relative.join(item.file_name());
            if item.metadata().unwrap().is_dir() {
                pending.push(child.clone());
                found.insert(child, None);
            } else if child.extension().is_none_or(|e| e != "bin") {
                found.insert(child.clone(), Some(fs::read(root.join(&child)).unwrap()));
            }
        }
    }
    found
}

fn half_moved(name: &str) -> HalfMoved {
    let sandbox = Sandbox::new(name);
    let tree = sandbox.folder("tree");
    sandbox.file("tree/0.txt", "zero");
    sandbox.file("tree/a/1.txt", "one");
    sandbox.file("tree/a/deep/2.txt", "two");
    sandbox.folder("tree/a/empty");
    sandbox.folder("tree/b-empty");
    sandbox.file("tree/y/3.txt", "three");
    sparse(&sandbox.folder("tree/z").join("big.bin"), HUGE);
    let before = small_files(&tree);
    let request = Request::Move {
        items: targets(&[&tree]),
        into: sandbox.other.clone(),
    };
    let outcome = cancel_on_progress(&sandbox, request, MB);
    assert!(outcome.cancelled);
    assert!(!exists(&tree.join("a")), "子資料夾應該已經搬空刪掉");
    assert!(exists(&tree.join("z").join("big.bin")));
    HalfMoved {
        sandbox,
        tree,
        before,
        outcome,
    }
}

fn assert_restored(half: &HalfMoved) {
    assert_eq!(small_files(&half.tree), half.before);
    assert_eq!(
        fs::metadata(half.tree.join("z").join("big.bin"))
            .unwrap()
            .len(),
        HUGE
    );
    assert!(!exists(&half.sandbox.other.join("tree")));
}

/// A3：子資料夾已經被搬空刪掉，復原時補建，清單與內容跟原來一樣（含空資料夾）。
#[test]
fn a_half_moved_folder_comes_back_whole() {
    let half = half_moved("a3-whole");
    let (plan, undone) = half.sandbox.undo(&half.outcome);
    assert_eq!(plan.ready, 1, "{:?}", plan.blocked);
    all_done(&undone);
    assert_restored(&half);
}

/// A3：使用者後來把來源資料夾改名或搬走：不可以重建一個，把檔案拆到兩處。
#[test]
fn a_source_folder_renamed_afterwards_moves_nothing() {
    let half = half_moved("a3-renamed");
    let made = half.sandbox.other.join("tree");
    let moved = snapshot(&made);
    let aside = half.sandbox.dir.join("renamed by user");
    fs::rename(&half.tree, &aside).unwrap();

    let (plan, outcome) = half.sandbox.undo(&half.outcome);
    assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
    let message = &failure(&outcome.items[0].result).message;
    assert!(message.contains("不見了"), "{message}");
    assert!(!exists(&half.tree));
    assert_eq!(snapshot(&made), moved);

    fs::rename(&aside, &half.tree).unwrap();
    all_done(&half.sandbox.undo(&half.outcome).1);
    assert_restored(&half);
}

/// A3：目的地後來多了別的檔案，這次搬走的空資料夾照樣回來，別人的檔案不動。
#[test]
fn empty_folders_come_back_even_if_the_destination_gained_files() {
    let half = half_moved("a3-added");
    let made = half.sandbox.other.join("tree");
    write(&made.join("a").join("mine.txt"), "added later");
    fs::create_dir(made.join("added-empty")).unwrap();
    all_done(&half.sandbox.undo(&half.outcome).1);
    assert_eq!(small_files(&half.tree), half.before);
    assert_eq!(read(&made.join("a").join("mine.txt")), "added later");
    assert!(made.join("added-empty").is_dir());
    assert!(!exists(&half.tree.join("added-empty")));
}

/// A3：最上層換成別的、中間是檔案或連結、要放回的位置有東西：整筆拒絕，零搬移。
#[test]
fn a_replaced_or_blocked_source_moves_nothing() {
    let half = half_moved("a3-refuse");
    let dir = &half.sandbox.dir;
    let made = half.sandbox.other.join("tree");
    let moved = snapshot(&made);
    let refused = |why: &str| {
        let (plan, outcome) = half.sandbox.undo(&half.outcome);
        assert_eq!(plan.ready, 0, "{why} {:?}", plan.blocked);
        failure(&outcome.items[0].result);
        assert_eq!(snapshot(&made), moved, "{why}");
    };

    // 中間那一層是檔案。
    write(&half.tree.join("a"), "a file");
    refused("中間是檔案");
    fs::remove_file(half.tree.join("a")).unwrap();

    // 中間那一層是連結。
    let elsewhere = half.sandbox.folder("elsewhere");
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(half.tree.join("a"))
        .arg(&elsewhere)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    refused("中間是連結");
    assert!(snapshot(&elsewhere).is_empty());
    fs::remove_dir(half.tree.join("a")).unwrap();

    // 要放回的位置有東西。
    write(&half.tree.join("0.txt"), "someone else");
    refused("位置有東西");
    fs::remove_file(half.tree.join("0.txt")).unwrap();

    // 最上層換成別的資料夾。
    let kept = dir.join("kept");
    fs::rename(&half.tree, &kept).unwrap();
    fs::create_dir(&half.tree).unwrap();
    refused("最上層換了");
    assert!(snapshot(&half.tree).is_empty());
    fs::remove_dir(&half.tree).unwrap();
    fs::rename(&kept, &half.tree).unwrap();

    all_done(&half.sandbox.undo(&half.outcome).1);
    assert_restored(&half);
}

/// A3：做到一半失敗，剩下的還能再復原。
#[test]
fn a_partly_failed_undo_can_be_tried_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let half = half_moved("a3-again");
    let locked = half.sandbox.other.join("tree\\a\\deep\\2.txt");
    let hold = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let (_, partly) = half.sandbox.undo(&half.outcome);
    assert!(
        matches!(partly.items[0].result, ItemResult::Failed(_)),
        "{:?}",
        partly.items
    );
    assert_eq!(partly.undo, half.outcome.undo, "標記要留著");
    drop(hold);
    let (plan, rest) = half.sandbox.undo(&half.outcome);
    assert_eq!(plan.ready, 1, "{:?}", plan.blocked);
    all_done(&rest);
    assert_eq!(read(&half.tree.join("a\\deep\\2.txt")), "two");
    assert_eq!(read(&half.tree.join("0.txt")), "zero");
}

/// 短檔名寫法（`RUNNER~1` 那種）。這個磁碟沒開短檔名時回 `None`。
fn short(path: &Path) -> Option<PathBuf> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buffer = [0u16; 1024];
    // SAFETY: 字串以 0 結尾；buffer 長度由切片帶入。
    let length = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) } as usize;
    assert!(length > 0 && length < buffer.len(), "{}", path.display());
    let short = PathBuf::from(OsString::from_wide(&buffer[..length]));
    if short == path {
        let _ = std::io::Write::write_all(
            &mut std::io::stdout(),
            "\n::notice title=略過短檔名的檢查::這個磁碟沒有開短檔名\n".as_bytes(),
        );
        return None;
    }
    Some(short)
}

/// 目的資料夾用短檔名寫法，Windows 回報的是長檔名：取代之後照樣復原得回來。
#[test]
fn replacing_through_a_short_name_can_be_undone() {
    for moving in [false, true] {
        let sandbox = Sandbox::new("short-replace");
        let file = sandbox.file("From/a.txt", "incoming");
        let to = sandbox.other.join("destination folder");
        write(&to.join("a.txt"), "old");
        let Some(typed) = short(&to) else { return };
        let items = targets(&[&file]);
        let request = if moving {
            Request::Move { items, into: typed }
        } else {
            Request::Copy { items, into: typed }
        };
        let done = sandbox.run(request, vec![Choice::Replace]);
        all_done(&done);
        let (plan, undone) = sandbox.undo(&done);
        assert_eq!(plan.ready, 1, "{moving} {:?}", plan.blocked);
        all_done(&undone);
        assert_eq!(read(&to.join("a.txt")), "old");
        assert_eq!(read(&file), "incoming");
    }
}

/// 跨磁碟搬走時來源是短檔名寫法：復原搬回去之後不可以回報失敗。
#[test]
fn moving_back_across_to_a_short_name_is_not_a_failure() {
    let sandbox = Sandbox::new("short-move");
    let from = sandbox.other.join("source folder");
    write(&from.join("a.txt"), "a");
    let Some(typed) = short(&from) else { return };
    let done = sandbox.move_to(&[&typed.join("a.txt")], &sandbox.dir);
    all_done(&done);
    all_done(&sandbox.undo(&done).1);
    assert_eq!(read(&from.join("a.txt")), "a");
    assert!(!exists(&sandbox.dir.join("a.txt")));
}

/// 原位置後來換成別的檔案：照樣擋，兩邊都不動。
#[test]
fn another_file_at_the_original_place_still_blocks_undo() {
    let sandbox = Sandbox::new("short-other");
    let file = sandbox.file("From/a.txt", "incoming");
    let to = sandbox.other.join("destination folder");
    write(&to.join("a.txt"), "old");
    let typed = short(&to).unwrap_or_else(|| to.clone());
    let done = sandbox.run(
        Request::Copy {
            items: targets(&[&file]),
            into: typed,
        },
        vec![Choice::Replace],
    );
    all_done(&done);
    // 剛放進去的那一個改名留著（所以新檔案一定拿到不同的檔案 ID），原位置放別的。
    fs::rename(to.join("a.txt"), to.join("moved away.txt")).unwrap();
    write(&to.join("a.txt"), "someone else");
    let (plan, _) = sandbox.undo(&done);
    assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(read(&to.join("a.txt")), "someone else");
    assert_eq!(read(&to.join("moved away.txt")), "incoming");
}
