//! 列目錄的內容正確性、錯誤說明、排序鍵。

mod common;

use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::process::Command;

use common::{TestDir, folder, list};
use fm_core::api::{EntryKind, ErrorKind, Location};
use fm_win::WindowsBackend;
use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::PCWSTR;

#[test]
fn odd_names_long_paths_empty_and_junction() {
    let dir = TestDir::new("names");
    let root = dir.verbatim();
    let names = [
        "中文檔名.txt",
        "表情😀.md",
        "結尾空白 ",
        "結尾點.",
        "normal.txt",
    ];
    for name in names {
        fs::write(root.join(name), b"abc").unwrap();
    }
    fs::create_dir(root.join("空的")).unwrap();
    fs::create_dir(root.join("尾巴點.")).unwrap();
    fs::write(root.join("尾巴點.").join("inside"), b"1").unwrap();
    let mut deep = root.clone();
    for _ in 0..8 {
        deep.push("很長的資料夾名稱".repeat(5));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("deep.txt"), b"x").unwrap();
    assert!(deep.as_os_str().len() > 300);

    let target = dir.path().join("空的");
    let junction = dir.path().join("連結");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");

    let backend = WindowsBackend::new();
    let listing = folder(&backend, dir.path());
    listing.result.clone().unwrap();
    for name in names {
        let entry = listing
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("少了 {name:?}"));
        assert_eq!(entry.size, Some(3));
        assert_eq!(entry.kind, EntryKind::File);
        assert!(entry.modified.is_some());
        assert_eq!(entry.location, dir.path().join(name));
        assert!(!entry.type_name.is_empty());
    }
    let link = listing.entries.iter().find(|e| e.name == "連結").unwrap();
    assert!(link.flags.link && link.kind == EntryKind::Folder && link.size.is_none());

    // 兩個 txt 共用同一份類型字串。
    let types: Vec<_> = listing
        .entries
        .iter()
        .filter(|e| e.name.to_string_lossy().ends_with(".txt"))
        .map(|e| e.type_name.clone())
        .collect();
    assert!(std::sync::Arc::ptr_eq(&types[0], &types[1]));

    let empty = folder(&backend, &dir.path().join("空的"));
    assert!(empty.result.is_ok() && empty.entries.is_empty());
    let through = folder(&backend, &junction);
    assert!(through.result.is_ok() && through.entries.is_empty());
    let dotted = folder(&backend, &dir.path().join("尾巴點."));
    assert_eq!(dotted.names(), ["inside"]);
    let plain_deep = dir.path().join(deep.strip_prefix(&root).unwrap());
    assert_eq!(folder(&backend, &plain_deep).names(), ["deep.txt"]);

    fs::remove_dir(&junction).unwrap();
}

#[test]
fn hidden_and_read_only_flags() {
    let dir = TestDir::new("flags");
    let file = dir.path().join("h.txt");
    fs::write(&file, b"").unwrap();
    let ok = Command::new("attrib")
        .args(["+h", "+r"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(ok.success());
    assert_ne!(fs::metadata(&file).unwrap().file_attributes() & 2, 0);
    let listing = folder(&WindowsBackend::new(), dir.path());
    let flags = listing.entries[0].flags;
    assert!(flags.hidden && flags.read_only && !flags.system && !flags.link);
    let undo = Command::new("attrib")
        .args(["-h", "-r"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(undo.success());
}

/// 還原權限，即使斷言失敗。
struct Denied(std::path::PathBuf);

impl Drop for Denied {
    fn drop(&mut self) {
        let _ = Command::new("icacls")
            .arg(&self.0)
            .args(["/remove:d", "*S-1-1-0"])
            .output();
    }
}

#[test]
fn errors_are_explained() {
    let dir = TestDir::new("errors");
    let backend = WindowsBackend::new();

    let locked = dir.path().join("沒權限");
    fs::create_dir(&locked).unwrap();
    let guard = Denied(locked.clone());
    let denied = Command::new("icacls")
        .arg(&locked)
        .args(["/deny", "*S-1-1-0:(RD)"])
        .output()
        .unwrap();
    assert!(denied.status.success(), "{denied:?}");
    let failure = folder(&backend, &locked).result.unwrap_err();
    assert_eq!(failure.kind, ErrorKind::AccessDenied);
    assert_eq!(failure.code, Some(5));
    assert!(failure.message.contains("沒有權限"));
    drop(guard);

    let failure = folder(&backend, &dir.path().join("不存在"))
        .result
        .unwrap_err();
    assert_eq!(failure.kind, ErrorKind::NotFound);

    let file = dir.path().join("f.txt");
    fs::write(&file, b"").unwrap();
    let failure = folder(&backend, &file).result.unwrap_err();
    assert_eq!(failure.kind, ErrorKind::NotFound, "{failure:?}");
}

#[test]
fn this_pc_lists_drives() {
    let listing = list(&WindowsBackend::new(), Location::ThisPc);
    listing.result.clone().unwrap();
    let c = listing.entries.iter().find(|e| e.name == "C:").unwrap();
    assert_eq!(c.kind, EntryKind::Drive);
    assert!(c.display.ends_with("(C:)"), "{}", c.display);
    assert_eq!(c.location.as_os_str(), r"C:\");
}

#[test]
fn sort_keys_match_explorer_order() {
    let dir = TestDir::new("sort");
    let names = [
        "a10.txt",
        "a2.txt",
        "A1.txt",
        "b.txt",
        "_x",
        "-y",
        "10",
        "9",
        "中",
        "一",
        "王",
        "李",
        "檔案 2",
        "檔案 10",
        "Z",
        "apple",
        "Apple2",
        "(1)",
        "~t",
    ];
    for name in names {
        fs::write(dir.path().join(name), b"").unwrap();
    }
    let listing = folder(&WindowsBackend::new(), dir.path());
    let mut entries = listing.entries;
    entries.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
    let ours: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
    let mut explorer = ours.clone();
    explorer.sort_by(|a, b| {
        let wide = |s: &std::ffi::OsString| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let (a, b) = (wide(a), wide(b));
        // SAFETY: 兩個字串都以 0 結尾。
        unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.cmp(&0)
    });
    assert_eq!(ours, explorer);
}
