//! AI 的解壓、壓縮、分割不能寫進受保護的位置；同一件事使用者自己做照常。
//! 受保護的位置用沙盒裡假的「啟動」資料夾登記，不碰真的。

mod archive_support;
mod ops_support;

use std::os::windows::process::CommandExt;

use archive_support::*;
use fm_core::archive::{Compress, Extract, ExtractMode, Level, PackFormat};
use fm_core::ops::{Choice, FileOps, ItemResult, Outcome, Request};
use fm_core::tools::Make;
use ops_support::*;

fn run_as_ai(sandbox: &Sandbox, request: Request) -> Outcome {
    let mut plan = sandbox.prepare(request);
    plan.by_ai = true;
    let choices = vec![Choice::KeepBoth; plan.conflicts.len()];
    finish(sandbox.ops.start(plan, choices))
}

fn refused(outcome: &Outcome) -> usize {
    outcome
        .items
        .iter()
        .filter(|item| {
            matches!(&item.result, ItemResult::Failed(e)
                if e.message == fm_core::t!(win_ai::keep_out))
        })
        .count()
}

#[test]
fn an_ai_extraction_skips_entries_that_land_in_a_protected_folder() {
    let sandbox = sandbox("keep-extract");
    sandbox.file("src/ok.txt", "ok");
    sandbox.file("src/start/evil.bat", "evil");
    sandbox.file("src/link/evil2.bat", "evil");
    let made = sandbox.folder("made");
    let src = sandbox.dir.join("src");
    all_done(&compress(
        &sandbox,
        &[&src.join("ok.txt"), &src.join("start"), &src.join("link")],
        &made,
        "a.zip",
        PackFormat::Zip,
        None,
    ));
    let profile = sandbox.folder("profile");
    let start = sandbox.folder("profile/start");
    // 目的地裡的接合點指到受保護的位置。
    let link = profile.join("link");
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&start)
        .creation_flags(0x0800_0000)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    fm_win::keep_out::protect(&start);

    let mut request = Extract::new(made.join("a.zip"), &profile);
    request.mode = ExtractMode::Here;
    let outcome = run_as_ai(&sandbox, Request::Extract(request.clone()));
    assert!(refused(&outcome) >= 2, "{:?}", outcome.items);
    assert!(exists(&profile.join("ok.txt")));
    assert!(snapshot(&start).is_empty(), "{:?}", snapshot(&start));

    // 使用者自己解到受保護的位置照常。
    request.into = start.clone();
    all_done(&sandbox.run(Request::Extract(request.clone()), Vec::new()));
    assert!(exists(&start.join(r"start\evil.bat")));

    // 整份都落在裡面：全部回失敗，不多寫東西。
    let before = snapshot(&start);
    let outcome = run_as_ai(&sandbox, Request::Extract(request));
    assert!(refused(&outcome) >= 3, "{:?}", outcome.items);
    assert_eq!(snapshot(&start), before);
    std::fs::remove_dir(link).unwrap();
}

#[test]
fn an_ai_cannot_compress_split_or_join_into_a_protected_folder() {
    let sandbox = sandbox("keep-make");
    let item = sandbox.file("cfg/big.txt", &"x".repeat(3000));
    let cfg = item.parent().unwrap().to_path_buf();
    let outside = sandbox.file("work/a.txt", "a");
    fm_win::keep_out::protect(&cfg);
    let before = snapshot(&cfg);
    let pack = Request::Compress(Compress {
        items: targets(&[&outside]),
        into: cfg.clone(),
        name: "a.zip".into(),
        format: PackFormat::Zip,
        level: Level::Normal,
        password: None,
        replace: false,
    });
    assert_eq!(refused(&run_as_ai(&sandbox, pack)), 1);
    let split = Request::Make(Make::Split {
        item: item.clone(),
        part_size: 1000,
    });
    assert_eq!(refused(&run_as_ai(&sandbox, split.clone())), 1);
    assert_eq!(snapshot(&cfg), before);
    // 使用者自己分割照常。
    all_done(&sandbox.run(split, Vec::new()));
    let before = snapshot(&cfg);
    let join = Request::Make(Make::Join {
        first: cfg.join("big.txt.001"),
    });
    assert_eq!(refused(&run_as_ai(&sandbox, join)), 1);
    assert_eq!(snapshot(&cfg), before);
}
