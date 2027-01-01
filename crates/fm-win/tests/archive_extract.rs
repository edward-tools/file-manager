//! 解壓。

mod archive_support;
mod ops_support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use archive_support::*;
use fm_core::archive::{Archives, Extract, ExtractMode, NameEncoding, Need, PackFormat, Secret};
use fm_core::ops::{Choice, FileOps, ItemResult, OpEvent, Outcome, Request};
use fm_win::WindowsArchives;
use ops_support::*;

fn into(sandbox: &Sandbox, name: &str) -> PathBuf {
    sandbox.folder(name)
}

fn extract(archive: &Path, into: &Path) -> Extract {
    Extract::new(archive, into)
}

/// 目的地裡沒有留下暫存資料夾或寫到一半的檔。
fn no_leftovers(folder: &Path) {
    for (path, _) in snapshot(folder) {
        let text = path.to_string_lossy();
        assert!(!text.contains(".fm-"), "留下了 {text}");
    }
}

// ---- 每種格式解得回來 ----

#[test]
fn every_format_round_trips_with_names_times_and_empty_folders() {
    let sandbox = sandbox("a1");
    let source = sandbox.folder("src/樹");
    tree(&source);
    let expected = snapshot(&source);
    let made = sandbox.folder("made");
    let parent = source.parent().unwrap();
    let out = |name: &str| made.join(name).to_string_lossy().into_owned();
    for (format, name) in [
        (PackFormat::Zip, "ours.zip"),
        (PackFormat::SevenZ, "ours.7z"),
        (PackFormat::TarGz, "ours.tar.gz"),
    ] {
        all_done(&compress(&sandbox, &[&source], &made, name, format, None));
    }
    // 系統 tar.exe 做的那幾種：它不收中文檔名的機器上，改打包英文名的另一棵。
    let top = tar_name("樹", "tree");
    let theirs = if tar_takes_chinese() {
        source.clone()
    } else {
        let folder = sandbox.folder("ascii/tree");
        tar_tree(&folder);
        folder
    };
    let their_expected = snapshot(&theirs);
    let their_parent = theirs.parent().unwrap();
    system_tar(their_parent, &["-cf", &out("sys.tar"), top]);
    system_tar(their_parent, &["-czf", &out("sys.tar.gz"), top]);
    system_tar(their_parent, &["-cjf", &out("sys.tar.bz2"), top]);
    system_tar(their_parent, &["-cJf", &out("sys.tar.xz"), top]);
    system_tar(their_parent, &["--zstd", "-cf", &out("sys.tar.zst"), top]);
    system_tar(their_parent, &["-a", "-cf", &out("sys.zip"), top]);
    system_tar(
        their_parent,
        &["--format", "7zip", "-cf", &out("sys.7z"), top],
    );
    iso(parent, &made.join("udf.iso"), 4, 0x102);
    iso(parent, &made.join("joliet.iso"), 3, 0x102);

    for name in [
        "ours.zip",
        "ours.7z",
        "ours.tar.gz",
        "sys.tar",
        "sys.tar.gz",
        "sys.tar.bz2",
        "sys.tar.xz",
        "sys.tar.zst",
        "sys.zip",
        "sys.7z",
        "udf.iso",
        "joliet.iso",
    ] {
        let target = into(&sandbox, &format!("out-{name}"));
        let outcome = run(&sandbox, extract(&made.join(name), &target));
        all_done(&outcome);
        let (folder, wanted, files) = if name.starts_with("sys.") {
            (top, &their_expected, tar_files())
        } else {
            (
                "樹",
                &expected,
                [
                    "a.txt".to_string(),
                    "資料夾\\報告 2026.txt".to_string(),
                    "資料夾\\深一層\\random.bin".to_string(),
                ],
            )
        };
        let got = snapshot(&target.join(folder));
        assert!(
            got == *wanted,
            "{name}: {:?}",
            got.keys().collect::<Vec<_>>()
        );
        for file in files {
            near(&target.join(folder).join(file));
        }
        no_leftovers(&target);
        println!("A1 {name}: ok");
    }
}

#[test]
fn single_compressed_files() {
    let sandbox = sandbox("a1-single");
    let content = noise(100_000);
    let target = into(&sandbox, "out");
    let gz = sandbox.dir.join("notes.txt.gz");
    let mut writer =
        flate2::write::GzEncoder::new(fs::File::create(&gz).unwrap(), Default::default());
    writer.write_all(&content).unwrap();
    writer.finish().unwrap();
    all_done(&run(&sandbox, extract(&gz, &target)));
    assert!(fs::read(target.join("notes.txt")).unwrap() == content);
}

#[test]
fn rar_fixtures_extract_and_header_encryption_asks() {
    let sandbox = sandbox("a1-rar");
    let target = into(&sandbox, "out");
    let outcome = run(&sandbox, extract(&fixture("rar/multifile.rar"), &target));
    all_done(&outcome);
    assert!(!snapshot(&target).is_empty());
    println!(
        "multifile.rar: {:?}",
        snapshot(&target).keys().collect::<Vec<_>>()
    );

    let volumes = into(&sandbox, "volumes");
    all_done(&run(
        &sandbox,
        extract(&fixture("rar/multivol.part1.rar"), &volumes),
    ));
    assert!(!snapshot(&volumes).is_empty());

    let locked = fixture("rar/header_encrypted.rar");
    let target = into(&sandbox, "locked");
    let mut request = extract(&locked, &target);
    let plan = sandbox.prepare(Request::Extract(request.clone()));
    assert_eq!(plan.need, Some(Need::Password { wrong: false }));
    request.passwords = vec![Secret::new("nope")];
    let plan = sandbox.prepare(Request::Extract(request.clone()));
    assert_eq!(plan.need, Some(Need::Password { wrong: true }));
    assert!(snapshot(&target).is_empty());
    request.passwords = vec![Secret::new("nope"), Secret::new("password")];
    all_done(&run(&sandbox, request));
    assert_eq!(
        read(&target.join("hello.txt")),
        "Hello, RAR 5.0 fixture world.\n"
    );
}

#[test]
fn udf_250_says_to_mount_it() {
    let sandbox = sandbox("a1-udf250");
    let source = sandbox.folder("src");
    put(&source.join("a.txt"), b"x");
    let image = sandbox.dir.join("new.iso");
    iso(&source, &image, 4, 0x250);
    let failure = sandbox
        .ops
        .prepare(Request::Extract(extract(&image, &sandbox.folder("out"))))
        .recv_blocking()
        .unwrap()
        .unwrap_err();
    assert!(failure.message.contains("掛載"), "{}", failure.message);
}

// ---- 智慧解壓要不要多建資料夾 ----

#[test]
fn smart_extraction_adds_a_folder_only_for_many_items() {
    let sandbox = sandbox("a2");
    for (name, entries, expected) in [
        (
            "one-folder",
            vec![("f/a", &b"1"[..]), ("f/b", &b"2"[..])],
            vec!["f", "f\\a", "f\\b"],
        ),
        ("one-file", vec![("a.txt", &b"1"[..])], vec!["a.txt"]),
        (
            "many",
            vec![("a", &b"1"[..]), ("b", &b"2"[..])],
            vec!["many", "many\\a", "many\\b"],
        ),
    ] {
        let archive = sandbox.dir.join(format!("{name}.zip"));
        zip_with(&archive, &entries);
        let target = into(&sandbox, &format!("out-{name}"));
        all_done(&run(&sandbox, extract(&archive, &target)));
        let got: Vec<String> = snapshot(&target)
            .keys()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(got, expected, "{name}");
    }
}

#[test]
fn selected_entries_drop_the_folder_being_looked_at() {
    let sandbox = sandbox("a2-pick");
    let archive = sandbox.dir.join("x.zip");
    zip_with(
        &archive,
        &[("a/", b""), ("a/b/", b""), ("a/b/c", b"1"), ("a/d", b"2")],
    );
    let listing = WindowsArchives::with_worker(worker())
        .list(&archive, Vec::new(), NameEncoding::Auto, false)
        .recv_blocking()
        .unwrap()
        .unwrap();
    let folder = listing.entries.iter().find(|e| e.path == "a/b").unwrap();
    let target = into(&sandbox, "out");
    let mut request = extract(&archive, &target);
    request.entries = Some(vec![folder.index]);
    request.base = "a".into();
    all_done(&run(&sandbox, request));
    let got: Vec<PathBuf> = snapshot(&target).into_keys().collect();
    assert_eq!(got, [PathBuf::from("b"), PathBuf::from("b\\c")]);
}

// ---- 密碼 ----

#[test]
fn passwords_right_wrong_and_cancelled() {
    let sandbox = sandbox("a3");
    let source = sandbox.folder("src/秘密");
    tree(&source);
    let made = sandbox.folder("made");
    for (format, name) in [(PackFormat::Zip, "p.zip"), (PackFormat::SevenZ, "p.7z")] {
        all_done(&compress(
            &sandbox,
            &[&source],
            &made,
            name,
            format,
            Some("對的 pw1"),
        ));
        let target = into(&sandbox, &format!("out-{name}"));
        let mut request = extract(&made.join(name), &target);
        let plan = sandbox.prepare(Request::Extract(request.clone()));
        assert_eq!(plan.need, Some(Need::Password { wrong: false }), "{name}");
        request.passwords = vec![Secret::new("錯的")];
        let plan = sandbox.prepare(Request::Extract(request.clone()));
        assert_eq!(plan.need, Some(Need::Password { wrong: true }), "{name}");
        // 取消＝丟掉 plan；就算硬按開始也不會動手。
        let outcome = finish(sandbox.ops.start(plan, Vec::new()));
        assert!(outcome.items.is_empty());
        assert!(snapshot(&target).is_empty(), "{name}");
        request.passwords.push(Secret::new("對的 pw1"));
        all_done(&run(&sandbox, request));
        assert!(
            snapshot(&target.join("秘密")) == snapshot(&source),
            "{name}"
        );
    }
}

// ---- 同名處理與復原 ----

#[test]
fn same_names_skip_replace_keep_both_and_undo() {
    let sandbox = sandbox("a4");
    let archive = sandbox.dir.join("x.zip");
    zip_with(&archive, &[("a.txt", b"new a"), ("f/inner", b"new inner")]);
    let prepare = |name: &str| {
        let target = into(&sandbox, name);
        // 多個最上層項目時智慧解壓會包一層：這裡要直接解在目前資料夾。
        let mut request = extract(&archive, &target);
        request.mode = ExtractMode::Here;
        put(&target.join("a.txt"), b"old a");
        put(&target.join("f/keep"), b"old keep");
        (target, request)
    };

    let (target, request) = prepare("skip");
    let before = snapshot(&target);
    let (plan, outcome) = run_with(&sandbox, request, Choice::Skip);
    assert_eq!(plan.conflicts.len(), 2);
    assert!(snapshot(&target) == before);
    assert!(outcome.undo.is_none());

    let (target, request) = prepare("both");
    let (_, outcome) = run_with(&sandbox, request, Choice::KeepBoth);
    assert_eq!(read(&target.join("a.txt")), "old a");
    assert_eq!(read(&target.join("a (2).txt")), "new a");
    assert_eq!(read(&target.join("f (2)/inner")), "new inner");
    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert!(!exists(&target.join("a (2).txt")) && !exists(&target.join("f (2)")));
    assert!(
        in_bin(&[&sandbox.dir])
            .iter()
            .any(|(_, _, p)| p.ends_with("a (2).txt"))
    );

    let (target, request) = prepare("replace");
    let (_, outcome) = run_with(&sandbox, request, Choice::Replace);
    all_done(&outcome);
    assert_eq!(read(&target.join("a.txt")), "new a");
    assert_eq!(read(&target.join("f/inner")), "new inner");
    // 資料夾是合併：壓縮檔裡沒有的留著。
    assert_eq!(read(&target.join("f/keep")), "old keep");
    let binned = in_bin(&[&sandbox.dir]);
    let old = |ending: &str| binned.iter().find(|(_, _, p)| p.ends_with(ending)).unwrap();
    assert_eq!(fs::read(&old("replace\\a.txt").1).unwrap(), b"old a");
    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert_eq!(read(&target.join("a.txt")), "old a");
    assert_eq!(read(&target.join("f/keep")), "old keep");
    no_leftovers(&target);
}

#[test]
fn undo_sends_what_was_new_to_the_bin() {
    let sandbox = sandbox("a12");
    let archive = sandbox.dir.join("x.zip");
    zip_with(&archive, &[("f/a", b"1"), ("f/b", b"2")]);
    let target = into(&sandbox, "out");
    let outcome = run(&sandbox, extract(&archive, &target));
    all_done(&outcome);
    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert!(snapshot(&target).is_empty());
    assert!(
        in_bin(&[&sandbox.dir])
            .iter()
            .any(|(_, _, p)| p.ends_with("out\\f"))
    );
}

// ---- 停下來的情況 ----

fn stopped(outcome: &Outcome) -> String {
    let notes = outcome.notes.join("／");
    assert!(notes.contains("解開了"), "{notes}");
    notes
}

fn three_files(archive: &Path) {
    let big = noise(2 << 20);
    zip_with(archive, &[("d/1", &big), ("d/2", &big), ("d/3", &big)]);
}

#[test]
fn a_full_disk_keeps_only_finished_files() {
    let sandbox = sandbox("a5-full");
    let archive = sandbox.dir.join("x.zip");
    three_files(&archive);
    sandbox
        .ops
        .set_archive_tools(Some(worker()), None, Some(5 << 20));
    let target = into(&sandbox, "out");
    let outcome = run(&sandbox, extract(&archive, &target));
    let notes = stopped(&outcome);
    assert!(
        notes.contains("解開了 2 個") && notes.contains("空間不足"),
        "{notes}"
    );
    let got: Vec<PathBuf> = snapshot(&target).into_keys().collect();
    assert_eq!(got, ["d", "d\\1", "d\\2"].map(PathBuf::from));
}

#[test]
fn truncated_and_corrupt_archives_keep_only_whole_files() {
    let sandbox = sandbox("a5-bad");
    let archive = sandbox.dir.join("x.zip");
    three_files(&archive);
    let good = fs::read(&archive).unwrap();

    // 檢查碼錯：改掉第二個檔資料中間的一個位元組。
    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 0xFF;
    fs::write(&archive, &bad).unwrap();
    let target = into(&sandbox, "crc");
    let outcome = run(&sandbox, extract(&archive, &target));
    let notes = stopped(&outcome);
    assert!(notes.contains("解開了 1 個"), "{notes}");
    let got: Vec<PathBuf> = snapshot(&target).into_keys().collect();
    assert_eq!(got, ["d", "d\\1"].map(PathBuf::from));
    assert!(fs::read(target.join("d\\1")).unwrap() == noise(2 << 20));

    // 截斷的 ZIP 沒有目錄：打不開。
    fs::write(&archive, &good[..good.len() * 2 / 3]).unwrap();
    let target = into(&sandbox, "cut-zip");
    let reply = sandbox
        .ops
        .prepare(Request::Extract(extract(&archive, &target)))
        .recv_blocking()
        .unwrap();
    assert!(reply.is_err());
    assert!(snapshot(&target).is_empty());

    // 截斷的 TAR、TAR.GZ：列清單就發現。
    let source = sandbox.folder("src");
    tar_tree(&source);
    for (name, flag) in [("c.tar", "-cf"), ("c.tar.gz", "-czf")] {
        let out = sandbox.dir.join(name);
        system_tar(&sandbox.dir, &[flag, &out.to_string_lossy(), "src"]);
        let bytes = fs::read(&out).unwrap();
        fs::write(&out, &bytes[..bytes.len() / 2]).unwrap();
        let target = into(&sandbox, &format!("cut-{name}"));
        let reply = sandbox
            .ops
            .prepare(Request::Extract(extract(&out, &target)))
            .recv_blocking()
            .unwrap();
        assert!(reply.is_err(), "{name}: {reply:?}");
        assert!(snapshot(&target).is_empty());
    }
}

/// 一個解開超過 1 GB、大小沒有宣告的檔：解到一半會停下來問。
fn bomb(path: &Path) {
    let mut writer =
        flate2::write::GzEncoder::new(fs::File::create(path).unwrap(), Default::default());
    let zeros = vec![0u8; 1 << 20];
    for _ in 0..1100 {
        writer.write_all(&zeros).unwrap();
    }
    writer.finish().unwrap();
}

fn wait_for_question(job: &fm_core::ops::Job) -> Need {
    loop {
        match job.events.recv_blocking().unwrap() {
            OpEvent::Ask(need) => return need,
            OpEvent::Finished(outcome) => panic!("沒有問就結束了：{outcome:?}"),
            _ => {}
        }
    }
}

// ---- 取消、中途發現高壓縮率、工作行程被結束 ----

#[test]
fn an_unannounced_bomb_asks_and_can_be_cancelled_or_killed() {
    let sandbox = sandbox("a7-run");
    let archive = sandbox.dir.join("zeros.bin.gz");
    bomb(&archive);
    let pids = sandbox.ops.watch_archive_workers();
    let target = into(&sandbox, "out");
    let start = || {
        let plan = sandbox.prepare(Request::Extract(extract(&archive, &target)));
        assert_eq!(plan.need, None);
        pids.recv().unwrap();
        let job = sandbox.ops.start(plan, Vec::new());
        let need = wait_for_question(&job);
        assert!(matches!(need, Need::HighRatio { .. }), "{need:?}");
        (job, pids.recv().unwrap())
    };

    // 不同意：停下來，什麼都不留。
    let (job, _) = start();
    job.answer(false);
    let outcome = finish(job);
    assert!(outcome.cancelled, "{outcome:?}");
    assert!(snapshot(&target).is_empty());

    // 按取消。
    let (job, _) = start();
    job.cancel();
    let outcome = finish(job);
    assert!(outcome.cancelled, "{outcome:?}");
    assert!(snapshot(&target).is_empty());

    // 工作行程被結束。
    let (job, pid) = start();
    let status = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let outcome = finish(job);
    assert!(
        outcome
            .items
            .iter()
            .any(|i| matches!(&i.result, ItemResult::Failed(e) if e.message.contains("意外結束"))),
        "{outcome:?}"
    );
    assert!(
        snapshot(&target).is_empty(),
        "{:?}",
        snapshot(&target).keys()
    );
    assert!(!running(pid));

    // 同意：解完。
    let (job, pid) = start();
    job.answer(true);
    all_done(&finish(job));
    assert_eq!(
        fs::metadata(target.join("zeros.bin")).unwrap().len(),
        1100 << 20
    );
    fs::remove_file(target.join("zeros.bin")).unwrap();
    for _ in 0..100 {
        if !running(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("工作行程還在");
}

fn running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

// ---- 不可以寫到目的地外面 ----

/// 整個沙盒（含目的地外面）只能在目的地裡多東西。
fn only_adds_inside(sandbox: &Sandbox, target: &Path, work: impl FnOnce() -> Outcome) -> Outcome {
    let before = snapshot(&sandbox.dir);
    let other = snapshot(&sandbox.other);
    let outcome = work();
    let inside = target.strip_prefix(&sandbox.dir).unwrap().to_path_buf();
    let after = snapshot(&sandbox.dir);
    for (path, content) in &after {
        if !path.starts_with(&inside) {
            assert!(
                before.get(path) == Some(content),
                "外面變了：{}",
                path.display()
            );
        }
    }
    for path in before.keys() {
        assert!(after.contains_key(path), "不見了：{}", path.display());
    }
    assert!(other == snapshot(&sandbox.other));
    outcome
}

fn rejected(outcome: &Outcome) -> usize {
    outcome
        .items
        .iter()
        .filter(|i| matches!(i.result, ItemResult::Failed(_)))
        .count()
}

#[test]
fn hostile_names_never_leave_the_destination() {
    let sandbox = sandbox("a6");
    let outside = sandbox.other.join("evil.txt");
    let absolute = outside.to_string_lossy().replace('\\', "/");
    let names = [
        "../evil.txt",
        "../../evil.txt",
        "ok/../../evil.txt",
        "..\\evil.txt",
        absolute.as_str(),
        "/evil.txt",
        "\\evil.txt",
        "//localhost/c$/evil.txt",
        "C:evil.txt",
        "a.txt:x",
        "ok/fine.txt:Zone.Identifier",
        "CON.txt",
        "nul",
        "dot.",
        "space ",
        "star*",
    ];
    let mut entries: Vec<(&str, &[u8])> = vec![("ok/fine.txt", b"fine"), ("ok/Case.txt", b"1")];
    entries.extend(names.iter().map(|n| (*n, &b"evil"[..])));
    entries.push(("ok/case.TXT", b"2"));
    let zip = sandbox.dir.join("bad.zip");
    zip_with(&zip, &entries);

    let tar = sandbox.dir.join("bad.tar");
    let elsewhere = sandbox.other.to_string_lossy().replace('\\', "/");
    use tar::EntryType as T;
    let mut tar_entries: Vec<(&str, T, &str, &[u8])> = vec![
        ("ok/fine.txt", T::Regular, "", b"fine"),
        ("../evil.txt", T::Regular, "", b"evil"),
        ("link", T::Symlink, &elsewhere, b""),
        ("link/through.txt", T::Regular, "", b"evil"),
        ("up", T::Symlink, "..", b""),
        ("hard", T::Link, "../x.zip", b""),
        ("dev", T::Char, "", b""),
    ];
    tar_entries.push(("up/through.txt", T::Regular, "", b"evil"));
    tar_with(&tar, &tar_entries);

    let seven = sandbox.dir.join("bad.7z");
    {
        let mut writer = sevenz_rust2::ArchiveWriter::create(&seven).unwrap();
        for name in [
            "ok/fine.txt",
            "../evil.txt",
            "C:/evil.txt",
            "a.txt:x",
            "CON.txt",
        ] {
            writer
                .push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file(name),
                    Some(&b"data"[..]),
                )
                .unwrap();
        }
        writer.finish().unwrap();
    }

    for (archive, expected_rejected, kept) in [
        (&zip, names.len(), "fine"),
        (&tar, 5, "fine"),
        (&seven, 4, "data"),
    ] {
        let target = into(
            &sandbox,
            &format!("out-{}", archive.extension().unwrap().display()),
        );
        let mut request = extract(archive, &target);
        request.mode = ExtractMode::Here;
        let outcome = only_adds_inside(&sandbox, &target, || run(&sandbox, request));
        assert_eq!(
            read(&target.join("ok/fine.txt")),
            kept,
            "{}",
            archive.display()
        );
        assert!(
            rejected(&outcome) >= expected_rejected,
            "{}: {outcome:#?}",
            archive.display()
        );
        for (path, content) in snapshot(&target) {
            assert!(content.as_deref() != Some(b"evil") || !path.starts_with(".."));
            let meta = fs::symlink_metadata(target.join(&path)).unwrap();
            assert!(
                !meta.file_type().is_symlink(),
                "建了連結 {}",
                path.display()
            );
        }
        no_leftovers(&target);
    }
    assert!(!outside.exists());
    // 只差大小寫：預設略過第二個；選保留兩份就改名。
    let target = into(&sandbox, "case");
    let mut request = extract(&zip, &target);
    request.mode = ExtractMode::Here;
    let (plan, _) = run_with(&sandbox, request, Choice::KeepBoth);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(read(&target.join("ok/Case.txt")), "1");
    assert_eq!(read(&target.join("ok/case (2).TXT")), "2");
}

/// ZIP 與 7z 裡的符號連結：不建立，後面想穿過它寫的檔案也只落在目的資料夾裡。
#[test]
fn links_inside_zip_and_7z_are_not_created() {
    let sandbox = sandbox("a6-links");
    let elsewhere = sandbox.other.to_string_lossy().replace('\\', "/");
    let zip = sandbox.dir.join("links.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer
            .add_symlink("link", elsewhere.as_str(), options)
            .unwrap();
        writer.start_file("link/through.txt", options).unwrap();
        writer.write_all(b"data").unwrap();
        writer.finish().unwrap();
    }
    let seven = sandbox.dir.join("links.7z");
    {
        let mut writer = sevenz_rust2::ArchiveWriter::create(&seven).unwrap();
        // Unix 模式的符號連結，以及 Windows 的重新分析點。
        for (name, attributes) in [("link", 0xA1FF_8000_u32), ("point", 0x400)] {
            let mut entry = sevenz_rust2::ArchiveEntry::new_file(name);
            entry.has_windows_attributes = true;
            entry.windows_attributes = attributes;
            writer
                .push_archive_entry(entry, Some(elsewhere.as_bytes()))
                .unwrap();
        }
        writer
            .push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file("link/through.txt"),
                Some(&b"data"[..]),
            )
            .unwrap();
        writer.finish().unwrap();
    }
    for (archive, links) in [(&zip, 1), (&seven, 2)] {
        let target = into(
            &sandbox,
            &format!("out-{}", archive.extension().unwrap().display()),
        );
        let mut request = extract(archive, &target);
        request.mode = ExtractMode::Here;
        let outcome = only_adds_inside(&sandbox, &target, || run(&sandbox, request));
        assert!(rejected(&outcome) >= links, "{outcome:#?}");
        assert!(target.join("link").is_dir(), "{outcome:#?}");
        assert_eq!(read(&target.join("link/through.txt")), "data");
        for (path, _) in snapshot(&target) {
            let meta = fs::symlink_metadata(target.join(&path)).unwrap();
            assert!(
                !meta.file_type().is_symlink(),
                "建了連結 {}",
                path.display()
            );
        }
        no_leftovers(&target);
    }
    assert!(!sandbox.other.join("through.txt").exists());
}

/// 目的地裡本來就有指到外面的連結（junction）：不會寫穿過去。
#[test]
fn an_existing_junction_in_the_destination_is_not_followed() {
    let sandbox = sandbox("a6-junction");
    let target = into(&sandbox, "out");
    let victim = sandbox.folder("victim");
    put(&victim.join("keep"), b"keep");
    let link = target.join("d");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&victim)
        .output()
        .unwrap();
    assert!(made.status.success());
    let archive = sandbox.dir.join("x.zip");
    zip_with(&archive, &[("d/new", b"1")]);
    for choice in [Choice::Skip, Choice::KeepBoth] {
        run_with(&sandbox, extract(&archive, &target), choice);
        assert!(!victim.join("new").exists());
    }
    fs::remove_dir(&link).unwrap();
}

// ---- 宣告的高壓縮率與宣告造假 ----

#[test]
fn a_declared_bomb_asks_first_and_a_lying_one_stops() {
    let sandbox = sandbox("a7");
    let honest = sandbox.dir.join("honest.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&honest).unwrap());
        writer
            .start_file("zeros", zip::write::SimpleFileOptions::default())
            .unwrap();
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..1100 {
            writer.write_all(&zeros).unwrap();
        }
        writer.finish().unwrap();
    }
    let target = into(&sandbox, "out");
    let plan = sandbox.prepare(Request::Extract(extract(&honest, &target)));
    assert!(
        matches!(plan.need, Some(Need::HighRatio { .. })),
        "{:?}",
        plan.need
    );
    assert!(snapshot(&target).is_empty());

    // 同一份，把宣告的解開大小改成 1000。
    let mut bytes = fs::read(&honest).unwrap();
    let patch = |bytes: &mut Vec<u8>, signature: &[u8], offset: usize| {
        let at = bytes.windows(4).rposition(|w| w == signature).unwrap();
        bytes[at + offset..at + offset + 4].copy_from_slice(&1000u32.to_le_bytes());
    };
    patch(&mut bytes, b"PK\x01\x02", 24);
    patch(&mut bytes, b"PK\x03\x04", 22);
    let lying = sandbox.dir.join("lying.zip");
    fs::write(&lying, bytes).unwrap();
    let outcome = run(&sandbox, extract(&lying, &target));
    assert!(rejected(&outcome) > 0, "{outcome:?}");
    assert!(snapshot(&target).is_empty());
}

// ---- 「來自網際網路」標記 ----

#[test]
fn the_internet_mark_follows_the_archive() {
    let sandbox = sandbox("a8");
    let archive = sandbox.dir.join("x.zip");
    zip_with(
        &archive,
        &[
            ("f/a.exe", b"1"),
            ("f/b/c.txt", b"2"),
            ("f/a.exe:Zone.Identifier", b"[ZoneTransfer]\r\nZoneId=0\r\n"),
        ],
    );
    let mark = |path: &Path| fs::read_to_string(format!("{}:Zone.Identifier", path.display()));

    let plain = into(&sandbox, "plain");
    run(&sandbox, extract(&archive, &plain));
    assert!(mark(&plain.join("f\\a.exe")).is_err());

    let content = "[ZoneTransfer]\r\nZoneId=3\r\n";
    fs::write(format!("{}:Zone.Identifier", archive.display()), content).unwrap();
    let marked = into(&sandbox, "marked");
    run(&sandbox, extract(&archive, &marked));
    for file in ["f\\a.exe", "f\\b\\c.txt"] {
        assert_eq!(mark(&marked.join(file)).unwrap(), content, "{file}");
    }
}

// ---- 舊編碼的檔名 ----

/// 名稱是指定位元組、沒有 UTF-8 旗標的 ZIP。
fn legacy_zip(path: &Path, names: &[&[u8]]) {
    // 先用同樣長度的 ASCII 名稱寫，再把位元組換掉。
    let placeholders: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, n)| format!("{i}{}", "_".repeat(n.len() - 1)))
        .collect();
    let entries: Vec<(&str, &[u8])> = placeholders
        .iter()
        .map(|p| (p.as_str(), &b"x"[..]))
        .collect();
    zip_with(path, &entries);
    let mut bytes = fs::read(path).unwrap();
    for (placeholder, name) in placeholders.iter().zip(names) {
        for at in 0..=bytes.len() - name.len() {
            if &bytes[at..at + name.len()] == placeholder.as_bytes() {
                bytes[at..at + name.len()].copy_from_slice(name);
            }
        }
    }
    fs::write(path, bytes).unwrap();
}

#[test]
fn big5_names_are_guessed_and_can_be_changed() {
    let sandbox = sandbox("a9");
    let names = [
        "會議記錄.txt",
        "公司年度報告/預算表.xlsx",
        "照片/全家福.jpg",
    ];
    let encoded: Vec<Vec<u8>> = names
        .iter()
        .map(|n| encoding_rs::BIG5.encode(n).0.into_owned())
        .collect();
    let archive = sandbox.dir.join("big5.zip");
    legacy_zip(
        &archive,
        &encoded.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    );
    let lister = WindowsArchives::with_worker(worker());
    let list = |encoding| {
        lister
            .list(&archive, Vec::new(), encoding, false)
            .recv_blocking()
            .unwrap()
            .unwrap()
    };
    let auto = list(NameEncoding::Auto);
    assert!(auto.legacy_names);
    assert_eq!(auto.encoding, NameEncoding::Big5);
    assert_eq!(
        auto.entries
            .iter()
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>(),
        names
    );
    let other = list(NameEncoding::Gbk);
    assert_ne!(other.entries[0].path, names[0]);

    let target = into(&sandbox, "out");
    let mut request = extract(&archive, &target);
    request.mode = ExtractMode::Here;
    all_done(&run(&sandbox, request));
    for name in names {
        assert!(exists(&target.join(name.replace('/', "\\"))), "{name}");
    }
}

// ---- 超過 260 字的路徑 ----

#[test]
fn paths_longer_than_260_characters() {
    let sandbox = sandbox("a11-long");
    let part = "很長的資料夾名稱abcdefghij".repeat(4);
    let name = format!("{part}/{part}/{part}/{part}/檔案.txt");
    let archive = sandbox.dir.join("x.zip");
    zip_with(&archive, &[(name.as_str(), b"deep")]);
    let target = into(&sandbox, "out");
    all_done(&run(&sandbox, extract(&archive, &target)));
    let file = target.join(name.replace('/', "\\"));
    assert!(file.as_os_str().len() > 260);
    assert_eq!(read(&file), "deep");
}

/// 4 GB 以上的單檔。要手動跑：`cargo test -p fm-win --release -- --ignored over_4_gb`。
#[test]
#[ignore]
fn a_file_over_4_gb_round_trips() {
    let sandbox = sandbox("a11-huge");
    let source = sandbox.folder("src");
    let big = source.join("big.bin");
    let size = (4u64 << 30) + 12345;
    sparse(&big, size);
    {
        use std::io::{Seek, SeekFrom};
        let mut file = fs::OpenOptions::new().write(true).open(&big).unwrap();
        file.seek(SeekFrom::Start(size - 9)).unwrap();
        file.write_all(b"the end!!").unwrap();
    }
    let made = sandbox.folder("made");
    for (format, name) in [
        (PackFormat::Zip, "big.zip"),
        (PackFormat::SevenZ, "big.7z"),
        (PackFormat::TarGz, "big.tar.gz"),
    ] {
        let started = std::time::Instant::now();
        all_done(&compress(&sandbox, &[&big], &made, name, format, None));
        println!("壓 {name}: {:?}", started.elapsed());
        let target = into(&sandbox, &format!("out-{name}"));
        let mut request = extract(&made.join(name), &target);
        request.allow_large = true;
        let started = std::time::Instant::now();
        all_done(&run(&sandbox, request));
        println!("解 {name}: {:?}", started.elapsed());
        let out = target.join("big.bin");
        assert_eq!(fs::metadata(&out).unwrap().len(), size, "{name}");
        assert_eq!(digest(&out), digest(&big), "{name}");
        fs::remove_file(&out).unwrap();
        // Windows 內建的打得開。
        let listed = Command::new(SYSTEM_TAR)
            .arg("-tvf")
            .arg(made.join(name))
            .output()
            .unwrap();
        assert!(listed.status.success(), "{name}");
        assert!(String::from_utf8_lossy(&listed.stdout).contains(&size.to_string()));
        fs::remove_file(made.join(name)).unwrap();
    }
}

fn digest(path: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = fs::File::open(path).unwrap();
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut buffer).unwrap() {
            0 => break,
            n => hasher.update(&buffer[..n]),
        }
    }
    hasher.finalize().to_vec()
}

/// 1 萬個小檔，跟 Windows 內建的比。要手動跑（release）：
/// `cargo test -p fm-win --release -- --ignored ten_thousand --nocapture --test-threads 1`。
#[test]
#[ignore]
fn ten_thousand_small_files_against_the_system_tar() {
    let sandbox = sandbox("a11-many");
    let source = sandbox.folder("src/many");
    for i in 0..10_000 {
        put(
            &source.join(format!("d{:02}/f{i:05}.txt", i % 50)),
            format!("file {i}\n").repeat(1 + i % 400).as_bytes(),
        );
    }
    let made = sandbox.folder("made");
    let parent = source.parent().unwrap();
    let zip = made.join("many.zip");
    let targz = made.join("many.tar.gz");
    system_tar(parent, &["-a", "-cf", &zip.to_string_lossy(), "many"]);
    system_tar(parent, &["-czf", &targz.to_string_lossy(), "many"]);
    for archive in [&zip, &targz] {
        let name = archive.file_name().unwrap().to_string_lossy().into_owned();
        for round in 1..=3 {
            let ours = into(&sandbox, &format!("ours-{name}-{round}"));
            let started = std::time::Instant::now();
            all_done(&run(&sandbox, extract(archive, &ours)));
            let mine = started.elapsed();
            let theirs = into(&sandbox, &format!("tar-{name}-{round}"));
            let started = std::time::Instant::now();
            system_tar(&theirs, &["-xf", &archive.to_string_lossy()]);
            let system = started.elapsed();
            println!("{name} 第 {round} 次：我們 {mine:?}，tar.exe {system:?}");
            assert!(snapshot(&ours.join("many")) == snapshot(&source));
        }
    }
    for (format, name) in [
        (PackFormat::Zip, "ours.zip"),
        (PackFormat::SevenZ, "ours.7z"),
        (PackFormat::TarGz, "ours.tar.gz"),
    ] {
        let started = std::time::Instant::now();
        all_done(&compress(&sandbox, &[&source], &made, name, format, None));
        let size = fs::metadata(made.join(name)).unwrap().len();
        println!("壓 {name}: {:?}（{size} 位元組）", started.elapsed());
    }
}

/// 解壓已經在取代舊檔時按取消：正在取代的做完，還沒輪到的舊檔不動，沒用到的清掉。
#[test]
fn cancelling_while_replacing_keeps_the_remaining_old_files() {
    let sandbox = sandbox("a-cancel-replace");
    let archive = sandbox.dir.join("x.zip");
    zip_with(
        &archive,
        &[
            ("a.txt", b"new a"),
            ("b.txt", b"new b"),
            ("f/c", b"new c"),
            ("f/d", b"new d"),
            ("f/added", b"added"),
            ("z.txt", b"added"),
        ],
    );
    let target = into(&sandbox, "out");
    for name in ["a.txt", "b.txt", "f/c", "f/d"] {
        put(&target.join(name), format!("old {name}").as_bytes());
    }
    let mut request = extract(&archive, &target);
    request.mode = ExtractMode::Here;
    let plan = sandbox.prepare(Request::Extract(request));
    let choices = vec![Choice::Replace; plan.conflicts.len()];
    let pauses = sandbox.ops.pause_before_replacing();
    let job = sandbox.ops.start(plan, choices);
    let first = pauses
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("沒有要取代任何東西");
    job.cancel();
    drop(first);
    drop(pauses);
    let outcome = finish(job);

    assert!(outcome.cancelled, "{outcome:?}");
    // 正在取代的那一個做完了，其他的舊檔原封不動。
    assert_eq!(read(&target.join("a.txt")), "new a");
    assert_eq!(read(&target.join("b.txt")), "old b.txt");
    assert_eq!(read(&target.join("f/c")), "old f/c");
    assert_eq!(read(&target.join("f/d")), "old f/d");
    // 沒有衝突的照舊搬到定位。
    assert_eq!(read(&target.join("z.txt")), "added");
    assert_eq!(read(&target.join("f/added")), "added");
    let notes = outcome.notes.join("／");
    assert!(
        notes.contains("取代了 1 個") && notes.contains("3 個沒有取代"),
        "{notes}"
    );
    let skipped = outcome
        .items
        .iter()
        .filter(|item| matches!(item.result, ItemResult::Skipped))
        .count();
    assert_eq!(skipped, 3, "{outcome:?}");
    no_leftovers(&target);
    // 已經做的可以復原。
    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert_eq!(read(&target.join("a.txt")), "old a.txt");
    assert!(!exists(&target.join("z.txt")) && !exists(&target.join("f/added")));
}
