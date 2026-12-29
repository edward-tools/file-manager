//! 用真的 `Rar.exe` 壓縮。要自己指定位置：`FM_TEST_RAR=...\Rar.exe cargo test --test real_rar -- --ignored`。

mod archive_support;
mod ops_support;

use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use archive_support::*;
use fm_core::archive::{Compress, Level, PackFormat};
use fm_core::ops::{Outcome, Request};
use ops_support::*;

fn rar() -> PathBuf {
    let path = PathBuf::from(std::env::var_os("FM_TEST_RAR").expect("要設 FM_TEST_RAR"));
    assert!(path.is_file(), "{path:?}");
    path
}

fn pack(sandbox: &Sandbox, items: &[&Path], into: &Path, name: &str, level: Level) -> Outcome {
    sandbox
        .ops
        .set_archive_tools(Some(worker()), Some(rar()), None);
    sandbox.run(
        Request::Compress(Compress {
            items: targets(items),
            into: into.to_path_buf(),
            name: name.into(),
            format: PackFormat::Rar,
            level,
            password: None,
            replace: false,
        }),
        Vec::new(),
    )
}

/// 用 WinRAR 自己的驗證與解壓當對照，不靠我們自己的程式。
fn unpack(archive: &Path, into: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    for (arguments, warning) in [(vec!["t"], 0), (vec!["x", "-y"], 1)] {
        let status = Command::new(rar())
            .args(arguments)
            .args(["-idq", "--"])
            .arg(archive)
            .arg(format!("{}\\", into.display()))
            .status()
            .unwrap();
        // 解壓時的 1 是警告：存成連結的項目，WinRAR 預設不還原。內容由呼叫的地方逐項核對。
        assert!(
            matches!(status.code(), Some(c) if c == 0 || c == warning),
            "{status:?}"
        );
    }
    snapshot(into).into_iter().collect()
}

#[test]
#[ignore = "要有 Rar.exe"]
fn a_tree_survives_every_level() {
    let sandbox = sandbox("real-rar");
    let source = sandbox.folder("src/來源 資料夾");
    tree(&source);
    fs::create_dir_all(source.join("空的")).unwrap();
    put(&source.join("-開頭是減號.txt"), b"dash");
    put(&source.join("@開頭是小老鼠.txt"), b"at");
    let deep = source
        .join("很長的資料夾名稱".repeat(12))
        .join("深".repeat(90));
    fs::create_dir_all(&deep).unwrap();
    put(&deep.join("長路徑.txt"), b"long");
    let made = sandbox.folder("made");
    for level in [Level::Fast, Level::Normal, Level::Best] {
        let name = format!("{level:?} 中文.rar");
        all_done(&pack(&sandbox, &[&source], &made, &name, level));
        let out = sandbox.folder(&format!("out-{level:?}"));
        unpack(&made.join(&name), &out);
        assert!(snapshot(&out.join("來源 資料夾")) == snapshot(&source));
    }
}

#[test]
#[ignore = "要有 Rar.exe"]
fn same_names_from_different_folders_are_all_kept() {
    let sandbox = sandbox("real-rar-same");
    let mut items = Vec::new();
    for (n, folder) in ["a", "b", "c"].into_iter().enumerate() {
        let root = sandbox.folder(folder);
        put(&root.join("@同名.txt"), format!("file {n}").as_bytes());
        put(
            &root.join("同名夾/內/x.txt"),
            format!("inner {n}").as_bytes(),
        );
        items.push(root.join("@同名.txt"));
        items.push(root.join("同名夾"));
    }
    let items: Vec<&Path> = items.iter().map(PathBuf::as_path).collect();
    let made = sandbox.folder("made");
    all_done(&pack(&sandbox, &items, &made, "same.rar", Level::Normal));
    let out = sandbox.folder("out");
    let found = unpack(&made.join("same.rar"), &out);
    let mut contents: Vec<_> = found
        .values()
        .flatten()
        .map(|c| String::from_utf8(c.clone()).unwrap())
        .collect();
    contents.sort();
    assert_eq!(
        contents,
        [
            "file 0", "file 1", "file 2", "inner 0", "inner 1", "inner 2"
        ],
        "{:?}",
        found.keys()
    );
    assert_eq!(fs::read(out.join("@同名.txt")).unwrap(), b"file 0");
}

#[test]
#[ignore = "要有 Rar.exe"]
fn the_output_folder_links_and_locked_files() {
    let sandbox = sandbox("real-rar-odd");
    let source = sandbox.folder("src");
    let elsewhere = sandbox.folder("elsewhere");
    put(&elsewhere.join("別壓進去.txt"), b"outside");
    put(&source.join("好的.txt"), b"good");
    put(&source.join("鎖住.txt"), b"locked");
    let made = source.join("sub");
    fs::create_dir_all(&made).unwrap();
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(source.join("連結"))
        .arg(&elsewhere)
        .status()
        .unwrap();
    assert!(status.success());
    let locked = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(source.join("鎖住.txt"))
        .unwrap();
    let outcome = pack(&sandbox, &[&source], &made, "x.rar", Level::Normal);
    drop(locked);
    println!("{outcome:?}");
    assert!(made.join("x.rar").is_file(), "{outcome:?}");
    let text = format!("{outcome:?}");
    assert!(text.contains("鎖住.txt") && text.contains("連結"), "{text}");
    let out = sandbox.folder("out");
    fs::remove_dir(source.join("連結")).unwrap();
    let found = unpack(&made.join("x.rar"), &out);
    let names: Vec<_> = found.keys().map(|p| p.to_string_lossy()).collect();
    assert_eq!(fs::read(out.join("src/好的.txt")).unwrap(), b"good");
    assert!(
        !names
            .iter()
            .any(|n| n.contains(".fm-") || n.contains("別壓進去") || n.ends_with("x.rar")),
        "{names:?}"
    );
    assert_eq!(
        fs::read(elsewhere.join("別壓進去.txt")).unwrap(),
        b"outside"
    );
}

/// 改好的名稱剛好是後面某個來源的原名：誰都不能蓋掉誰。
#[test]
#[ignore = "要有 Rar.exe"]
fn a_numbered_name_never_overwrites_a_later_source() {
    let sandbox = sandbox("real-rar-numbered");
    let mut items = Vec::new();
    for (folder, leaf, text) in [("a", "", "one"), ("b", "", "two"), ("c", " (2)", "three")] {
        let root = sandbox.folder(folder);
        let file = root.join(format!("-同名 [1]{leaf}.txt"));
        put(&file, text.as_bytes());
        let inner = root.join(format!("@夾{leaf}"));
        put(&inner.join("x.txt"), format!("in {text}").as_bytes());
        items.push(file);
        items.push(inner);
    }
    let items: Vec<&Path> = items.iter().map(PathBuf::as_path).collect();
    let made = sandbox.folder("made");
    all_done(&pack(&sandbox, &items, &made, "x.rar", Level::Normal));
    let out = sandbox.folder("out");
    let found = unpack(&made.join("x.rar"), &out);
    let text = |name: &str| fs::read_to_string(out.join(name)).unwrap();
    assert_eq!(text("-同名 [1].txt"), "one", "{:?}", found.keys());
    assert_eq!(text("-同名 [1] (2).txt"), "two");
    assert_eq!(text("-同名 [1] (2) (2).txt"), "three");
    assert_eq!(text("@夾\\x.txt"), "in one");
    assert_eq!(text("@夾 (2)\\x.txt"), "in two");
    assert_eq!(text("@夾 (2) (2)\\x.txt"), "in three");
}
