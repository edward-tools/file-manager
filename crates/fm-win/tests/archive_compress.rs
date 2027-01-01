//! 壓縮。

mod archive_support;
mod ops_support;

use std::fs;
use std::io::Write;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use archive_support::*;
use fm_core::archive::{Compress, Extract, Level, PackFormat, Secret};
use fm_core::ops::{ItemResult, Outcome, Request};
use ops_support::*;

/// 用 Python `zipfile` 解開到 `out`。
const PY_UNZIP: &str = "import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1])\nassert z.testzip() is None\nz.extractall(sys.argv[2])\n";

fn files_only(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    snapshot(folder)
        .into_iter()
        .filter_map(|(path, content)| content.map(|c| (path, c)))
        .collect()
}

fn names(folder: &Path) -> Vec<String> {
    snapshot(folder)
        .keys()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn request(items: &[&Path], into: &Path, name: &str, format: PackFormat, level: Level) -> Request {
    Request::Compress(Compress {
        items: targets(items),
        into: into.to_path_buf(),
        name: name.into(),
        format,
        level,
        password: None,
        replace: false,
    })
}

// ---- 別的程式讀得出我們壓的檔，來源不變 ----

#[test]
fn other_programs_read_what_we_make_and_sources_are_untouched() {
    let sandbox = sandbox("b1");
    let source = sandbox.folder("src/來源");
    tree(&source);
    let attributes = |path: &str| fs::metadata(source.join(path)).unwrap().file_attributes();
    let mut permissions = fs::metadata(source.join("a.txt")).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(source.join("a.txt"), permissions.clone()).unwrap();
    let before = (
        snapshot(&source),
        attributes("a.txt"),
        modified(&source.join("a.txt")),
    );
    let made = sandbox.folder("made");
    // 拿來跟系統 tar.exe 對照的來源：它不收中文檔名的機器上用英文名的另一棵。
    let top = tar_name("來源", "source");
    let theirs = if tar_takes_chinese() {
        source.clone()
    } else {
        let folder = sandbox.folder("ascii/source");
        tar_tree(&folder);
        folder
    };
    let their_files = snapshot(&theirs);
    let deep = &tar_files()[2];

    for level in [Level::Fast, Level::Normal, Level::Best] {
        for (format, name) in [
            (PackFormat::Zip, "x.zip"),
            (PackFormat::SevenZ, "x.7z"),
            (PackFormat::TarGz, "x.tar.gz"),
        ] {
            let name = format!("{level:?}-{name}");
            all_done(&sandbox.run(request(&[&theirs], &made, &name, format, level), Vec::new()));
            let out = sandbox.folder(&format!("tar-{name}"));
            system_tar(&out, &["-xf", &made.join(&name).to_string_lossy()]);
            assert!(
                snapshot(&out.join(top)) == their_files,
                "tar.exe {name}: {:?}",
                names(&out)
            );
            near(&out.join(top).join(deep));
            println!("B1 tar.exe {name}: ok");
        }
    }
    // Python 與 Expand-Archive 兩邊一律驗中文檔名那一棵。
    all_done(&sandbox.run(
        request(
            &[&source],
            &made,
            "unicode.zip",
            PackFormat::Zip,
            Level::Normal,
        ),
        Vec::new(),
    ));
    let zip = made.join("unicode.zip");
    let out = sandbox.folder("py");
    assert!(python(PY_UNZIP, &[&zip, &out]), "沒有 python");
    assert!(snapshot(&out.join("來源")) == before.0, "{:?}", names(&out));

    let out = sandbox.folder("expand");
    let script = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}'",
        zip.display(),
        out.display()
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(
        files_only(&out.join("來源")) == files_only(&source),
        "{:?}",
        names(&out)
    );

    assert!(snapshot(&source) == before.0);
    assert_eq!(attributes("a.txt"), before.1);
    assert_eq!(modified(&source.join("a.txt")), before.2);
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(source.join("a.txt"), permissions).unwrap();
}

#[test]
fn several_items_keep_their_names_and_duplicates_are_numbered() {
    let sandbox = sandbox("b1-many");
    let report = tar_name("報告", "report");
    put(&sandbox.dir.join(format!("one/{report}.txt")), b"1");
    put(&sandbox.dir.join(format!("two/{report}.txt")), b"2");
    put(&sandbox.dir.join("two/pics/a.jpg"), b"3");
    let made = sandbox.folder("made");
    let items = [
        sandbox.dir.join(format!("one\\{report}.txt")),
        sandbox.dir.join(format!("two\\{report}.txt")),
        sandbox.dir.join("two\\pics"),
    ];
    let items: Vec<&Path> = items.iter().map(PathBuf::as_path).collect();
    all_done(&compress(
        &sandbox,
        &items,
        &made,
        "m.zip",
        PackFormat::Zip,
        None,
    ));
    let out = sandbox.folder("out");
    system_tar(&out, &["-xf", &made.join("m.zip").to_string_lossy()]);
    assert_eq!(
        names(&out),
        [
            "pics".to_string(),
            "pics\\a.jpg".to_string(),
            format!("{report} (2).txt"),
            format!("{report}.txt"),
        ]
    );
    // 已經有同名的壓縮檔：另外取名，原本的不動。
    let first = fs::read(made.join("m.zip")).unwrap();
    all_done(&compress(
        &sandbox,
        &items,
        &made,
        "m.zip",
        PackFormat::Zip,
        None,
    ));
    assert!(fs::read(made.join("m.zip")).unwrap() == first);
    assert!(made.join("m (2).zip").is_file());
}

// ---- 密碼 ----

#[test]
fn passwords_work_here_and_elsewhere() {
    let sandbox = sandbox("b2");
    let source = sandbox.folder("src/密");
    tree(&source);
    let made = sandbox.folder("made");
    for (format, name) in [(PackFormat::Zip, "p.zip"), (PackFormat::SevenZ, "p.7z")] {
        all_done(&compress(
            &sandbox,
            &[&source],
            &made,
            name,
            format,
            Some("pass 密碼 1"),
        ));
        let out = sandbox.folder(&format!("out-{name}"));
        let mut extract = Extract::new(made.join(name), &out);
        extract.passwords = vec![Secret::new("pass 密碼 1")];
        all_done(&sandbox.run(Request::Extract(extract), Vec::new()));
        assert!(snapshot(&out.join("密")) == snapshot(&source), "{name}");
        // 沒有密碼讀不出內容。
        let locked = sandbox.folder(&format!("locked-{name}"));
        let status = Command::new(SYSTEM_TAR)
            .arg("-xf")
            .arg(made.join(name))
            .args(["--passphrase", "wrong"])
            .current_dir(&locked)
            .output()
            .unwrap();
        assert!(!status.status.success(), "{name}");
    }
    // 別的程式：Windows 內建的 tar.exe（libarchive）解 AES ZIP。
    let out = sandbox.folder("tar");
    let status = Command::new(SYSTEM_TAR)
        .arg("-xf")
        .arg(made.join("p.zip"))
        .args(["--passphrase", "pass 密碼 1"])
        .current_dir(&out)
        .output()
        .unwrap();
    println!(
        "B2 tar.exe 解 AES ZIP（中文密碼）: {} {}",
        status.status,
        String::from_utf8_lossy(&status.stderr)
    );
    // 中文密碼在命令列上會轉碼；另外用英數字密碼確認別的程式解得開。
    let top = tar_name("密", "secret");
    let theirs = if tar_takes_chinese() {
        source.clone()
    } else {
        let folder = sandbox.folder("ascii/secret");
        tar_tree(&folder);
        folder
    };
    for (format, name) in [(PackFormat::Zip, "q.zip"), (PackFormat::SevenZ, "q.7z")] {
        all_done(&compress(
            &sandbox,
            &[&theirs],
            &made,
            name,
            format,
            Some("Abc12345"),
        ));
        let out = sandbox.folder(&format!("tar-{name}"));
        let status = Command::new(SYSTEM_TAR)
            .arg("-xf")
            .arg(made.join(name))
            .args(["--passphrase", "Abc12345"])
            .current_dir(&out)
            .output()
            .unwrap();
        let same = exists(&out.join(top)) && snapshot(&out.join(top)) == snapshot(&theirs);
        println!("B2 tar.exe 解 {name}: {} 內容一致={same}", status.status);
        if format == PackFormat::Zip {
            assert!(status.status.success() && same);
        }
    }
}

// ---- 取消與磁碟滿 ----

#[test]
fn cancel_and_full_disk_leave_nothing() {
    let sandbox = sandbox("b3");
    let source = sandbox.folder("src");
    for i in 0..40 {
        put(&source.join(format!("f{i}")), &noise(4 << 20));
    }
    let made = sandbox.folder("made");
    put(&made.join("x.zip"), b"keep me");
    put(&made.join("x.7z"), b"keep me");
    put(&made.join("x.tar.gz"), b"keep me");
    let before = snapshot(&made);
    for (format, name) in [
        (PackFormat::Zip, "x.zip"),
        (PackFormat::SevenZ, "x.7z"),
        (PackFormat::TarGz, "x.tar.gz"),
    ] {
        sandbox
            .ops
            .set_archive_tools(Some(worker()), None, Some(10 << 20));
        let outcome = compress(&sandbox, &[&source], &made, name, format, None);
        assert!(failed(&outcome).contains("空間不足"), "{outcome:?}");
        assert!(snapshot(&made) == before, "{name}: {:?}", names(&made));

        sandbox.ops.set_archive_tools(Some(worker()), None, None);
        let pids = sandbox.ops.watch_archive_workers();
        let plan = sandbox.prepare(request(&[&source], &made, name, format, Level::Best));
        let job = start(&sandbox, plan);
        pids.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(150));
        job.cancel();
        let outcome = finish(job);
        assert!(outcome.cancelled, "{name}: {outcome:?}");
        assert!(snapshot(&made) == before, "{name}: {:?}", names(&made));
    }
}

fn start(sandbox: &Sandbox, plan: fm_core::ops::Plan) -> fm_core::ops::Job {
    use fm_core::ops::FileOps;
    sandbox.ops.start(plan, Vec::new())
}

fn failed(outcome: &Outcome) -> String {
    outcome
        .items
        .iter()
        .filter_map(|i| match &i.result {
            ItemResult::Failed(e) => Some(format!("{}: {}", i.source.display(), e.message)),
            _ => None,
        })
        .chain(outcome.notes.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- 被鎖住的檔 ----

#[test]
fn a_locked_file_is_reported_and_the_rest_is_packed() {
    let sandbox = sandbox("b4");
    let source = sandbox.folder("src");
    put(&source.join("open.txt"), b"ok");
    put(&source.join("locked.txt"), b"secret");
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(source.join("locked.txt"))
        .unwrap();
    let made = sandbox.folder("made");
    for (format, name) in [
        (PackFormat::Zip, "x.zip"),
        (PackFormat::SevenZ, "x.7z"),
        (PackFormat::TarGz, "x.tar.gz"),
    ] {
        let outcome = compress(&sandbox, &[&source], &made, name, format, None);
        assert!(
            failed(&outcome).contains("locked.txt"),
            "{name}: {outcome:?}"
        );
        let out = sandbox.folder(&format!("out-{name}"));
        system_tar(&out, &["-xf", &made.join(name).to_string_lossy()]);
        assert_eq!(names(&out), ["src", "src\\open.txt"], "{name}");
    }
}

// ---- 超過 65535 個項目 ----

#[test]
fn more_than_65535_entries() {
    let sandbox = sandbox("b5-count");
    let source = sandbox.folder("src");
    for folder in 0..66 {
        let folder = source.join(format!("{folder:02}"));
        fs::create_dir(&folder).unwrap();
        for i in 0..1000 {
            fs::File::create(folder.join(i.to_string())).unwrap();
        }
    }
    let made = sandbox.folder("made");
    let started = std::time::Instant::now();
    all_done(&compress(
        &sandbox,
        &[&source],
        &made,
        "many.zip",
        PackFormat::Zip,
        None,
    ));
    println!("66,000 項壓縮：{:?}", started.elapsed());
    let listed = Command::new(SYSTEM_TAR)
        .arg("-tf")
        .arg(made.join("many.zip"))
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout).lines().count(),
        1 + 66 + 66_000
    );
    // Windows 檔案總管用的 ZIP 讀法。
    let script = format!(
        "Add-Type -A System.IO.Compression.FileSystem; [IO.Compression.ZipFile]::OpenRead('{}').Entries.Count",
        made.join("many.zip").display()
    );
    let counted = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&counted.stdout).trim(), "66067");
    fs::remove_dir_all(&source).unwrap();
}

// 超過 4 GB 的壓縮在 `archive_extract.rs` 的 `a_file_over_4_gb_round_trips`。

// ---- 輸出放在來源裡面 ----

#[test]
fn an_output_inside_the_source_does_not_contain_itself() {
    let sandbox = sandbox("b6");
    let source = sandbox.folder("src");
    put(&source.join("a"), &noise(1 << 20));
    for (format, name) in [
        (PackFormat::Zip, "x.zip"),
        (PackFormat::SevenZ, "x.7z"),
        (PackFormat::TarGz, "x.tar.gz"),
    ] {
        all_done(&compress(&sandbox, &[&source], &source, name, format, None));
        let listed = Command::new(SYSTEM_TAR)
            .arg("-tf")
            .arg(source.join(name))
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert!(
            !listed.contains(name) && !listed.contains(".fm-"),
            "{name}: {listed}"
        );
    }
}

// ---- RAR（這台沒裝 WinRAR：用假的 Rar.exe 測參數）----

#[test]
fn rar_is_made_by_calling_rar_exe() {
    let sandbox = sandbox("rar");
    let source = sandbox.folder("src");
    let fixture = fixture("rar/multifile.rar");
    let listing = fm_win::WindowsArchives::with_worker(worker());
    let listing =
        fm_core::archive::Archives::list(&listing, &fixture, Vec::new(), Default::default(), false)
            .recv_blocking()
            .unwrap()
            .unwrap();
    let items: Vec<_> = listing
        .entries
        .iter()
        .filter(|entry| !entry.folder)
        .map(|entry| {
            let path = source.join(&entry.path);
            put(&path, &vec![0; entry.size.unwrap() as usize]);
            path
        })
        .collect();
    let items: Vec<_> = items.iter().map(PathBuf::as_path).collect();
    assert!(!items.is_empty());
    let made = sandbox.folder("made");
    let fake = worker().with_file_name("fake-rar.exe");
    assert!(fake.is_file());
    let tool = sandbox.dir.join("tool");
    fs::create_dir(&tool).unwrap();
    fs::copy(&fake, tool.join("Rar.exe")).unwrap();
    fs::copy(&fixture, tool.join("result.rar")).unwrap();
    sandbox
        .ops
        .set_archive_tools(Some(worker()), Some(tool.join("Rar.exe")), None);
    for (level, switch) in [
        (Level::Fast, "-m1"),
        (Level::Normal, "-m3"),
        (Level::Best, "-m5"),
    ] {
        let name = format!("{level:?}.rar");
        let outcome = sandbox.run(
            request(&items, &made, &name, PackFormat::Rar, level),
            Vec::new(),
        );
        all_done(&outcome);
        assert!(made.join(&name).is_file());
        let log = fs::read_to_string(tool.join("args.txt")).unwrap();
        let args: Vec<&str> = log.lines().collect();
        assert_eq!(
            &args[..7],
            ["a", "-ep1", switch, "-idq", "-y", "-ol", "--"],
            "{args:?}"
        );
        assert!(args[7].contains(".fm-compress-"), "{args:?}");
        assert!(
            args[8..]
                .iter()
                .copied()
                .eq(items.iter().map(|item| item.to_str().unwrap()))
        );
    }
    let missing = source.join("-missing 中文.txt");
    put(&missing, b"missing");
    let mut expected = items;
    expected.push(&missing);
    let partial = sandbox.run(
        request(
            &expected,
            &made,
            "partial.rar",
            PackFormat::Rar,
            Level::Normal,
        ),
        Vec::new(),
    );
    assert!(made.join("partial.rar").is_file());
    assert!(failed(&partial).contains("-missing 中文.txt"));
    // Rar.exe 失敗：什麼都不留。
    fs::write(tool.join("result.rar"), b"").unwrap();
    fs::remove_file(tool.join("result.rar")).unwrap();
    let before = snapshot(&made);
    let outcome = sandbox.run(
        request(&[&source], &made, "bad.rar", PackFormat::Rar, Level::Normal),
        Vec::new(),
    );
    assert!(!failed(&outcome).is_empty(), "{outcome:?}");
    assert!(snapshot(&made) == before, "{:?}", names(&made));
    let mut out = std::io::stdout();
    let _ = out.flush();
}
