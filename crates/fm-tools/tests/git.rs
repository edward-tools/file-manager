//! E5：Git 狀態。樣本儲存庫用 `gix` 自己建，不需要 `git.exe`。

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use common::*;
use fm_core::tools::{GitMark, GitStatus, ToolError};
use gix::bstr::ByteSlice;

/// 把 `files` 放進一次提交，工作目錄與索引都跟它一致。
fn commit(t: &Temp, files: &[(&str, &str)]) -> gix::Repository {
    gix::init(&t.0).unwrap();
    // 預設分支名看機器的 git 設定，這裡固定下來。
    std::fs::write(t.0.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let repo = gix::open_opts(&t.0, gix::open::Options::isolated()).unwrap();
    let mut editor = repo.empty_tree().edit().unwrap();
    for (name, content) in files {
        t.file(&name.replace('/', "\\"), content.as_bytes());
        let blob = repo.write_blob(content.as_bytes()).unwrap();
        editor
            .upsert(*name, gix::object::tree::EntryKind::Blob, blob)
            .unwrap();
    }
    let tree = editor.write().unwrap().detach();
    let who = gix::actor::SignatureRef {
        name: "測試".into(),
        email: "test@example.invalid".into(),
        time: "1600000000 +0800",
    };
    repo.commit_as(who, who, "HEAD", "start", tree, None::<gix::hash::ObjectId>)
        .unwrap();
    repo.index_from_tree(&tree)
        .unwrap()
        .write(Default::default(), Default::default())
        .unwrap();
    drop(repo);
    gix::open_opts(&t.0, gix::open::Options::isolated()).unwrap()
}

/// 把工作目錄裡的一個檔案加進索引（等於 `git add`）。
fn stage(repo: &gix::Repository, name: &str) {
    let bytes = std::fs::read(repo.workdir().unwrap().join(name)).unwrap();
    let blob = repo.write_blob(&bytes).unwrap().detach();
    let mut index = repo.open_index().unwrap();
    let path = name.as_bytes().as_bstr();
    match index.entry_index_by_path(path) {
        Ok(at) => index.entries_mut()[at].id = blob,
        Err(_) => {
            index.dangerously_push_entry(
                Default::default(),
                blob,
                gix::index::entry::Flags::empty(),
                gix::index::entry::Mode::FILE,
                path,
            );
            index.sort_entries();
        }
    }
    index.write(Default::default(), Default::default()).unwrap();
}

fn status(folder: &Path) -> Option<GitStatus> {
    fm_tools::git::status(folder, Arc::new(AtomicBool::new(false))).unwrap()
}

fn marks(status: &GitStatus) -> Vec<(&str, GitMark)> {
    status.marks.iter().map(|(n, m)| (n.as_str(), *m)).collect()
}

#[test]
fn branch_and_each_kind_of_change() {
    let t = Temp::new("git");
    let repo = commit(
        &t,
        &[
            ("不動.txt", "same"),
            ("改過.txt", "before"),
            ("暫存改.txt", "before"),
            ("刪掉.txt", "bye"),
            ("子/裡面.txt", "x"),
            ("子/不動.txt", "y"),
            ("乾淨/a.txt", "z"),
        ],
    );
    let clean = status(&t.0).unwrap();
    assert_eq!(
        (clean.changed, clean.added, clean.untracked, clean.deleted),
        (0, 0, 0, 0)
    );
    assert!(clean.marks.is_empty(), "{:?}", clean.marks);
    assert_eq!(clean.branch, "main");

    t.file("改過.txt", b"after change");
    t.file("暫存改.txt", b"after change");
    stage(&repo, "暫存改.txt");
    t.file("新加 & 'a';.txt", b"new");
    stage(&repo, "新加 & 'a';.txt");
    t.file("未追蹤.txt", b"?");
    t.file("整個沒追蹤\\一.txt", b"1");
    t.file("整個沒追蹤\\二.txt", b"2");
    std::fs::remove_file(t.path("刪掉.txt")).unwrap();
    t.file("子\\裡面.txt", b"changed inside");

    let found = status(&t.0).unwrap();
    assert_eq!(
        (found.changed, found.added, found.untracked, found.deleted),
        (3, 1, 2, 1),
        "{found:?}"
    );
    use GitMark::*;
    assert_eq!(
        marks(&found),
        [
            ("刪掉.txt", Changed),
            ("子", Inside),
            ("整個沒追蹤", Untracked),
            ("改過.txt", Changed),
            ("新加 & 'a';.txt", Added),
            ("暫存改.txt", Changed),
            ("未追蹤.txt", Untracked),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    // 子資料夾只列自己裡面的，數量仍是整個專案。
    let inside = status(&t.path("子")).unwrap();
    assert_eq!(marks(&inside), [("裡面.txt", Changed)]);
    assert_eq!(inside.changed, 3);
    let untracked = status(&t.path("整個沒追蹤")).unwrap();
    assert!(untracked.untracked_folder);
    assert!(status(&t.path(".git")).is_none());
}

#[test]
fn folders_outside_a_repository_have_no_status() {
    let t = Temp::new("nogit");
    t.file("a.txt", b"a");
    assert_eq!(status(&t.0), None);
}

#[test]
fn cancelled_status_stops() {
    let t = Temp::new("gitcancel");
    commit(&t, &[("a", "a")]);
    let cancel = Arc::new(AtomicBool::new(true));
    assert_eq!(
        fm_tools::git::status(&t.0, cancel),
        Err(ToolError::Cancelled)
    );
}

#[test]
fn nothing_configured_in_the_repository_is_ever_run() {
    let t = Temp::new("gitrun");
    // 路徑裡不能有空白與引號，不然過濾器指令解析不了、測不出東西。
    let tools = std::env::temp_dir().join(format!("fm-git-trap-{}", fm_archive::staging::token()));
    std::fs::create_dir_all(&tools).unwrap();
    let marker = tools.join("ran.txt");
    let trap = tools.join("trap.cmd");
    std::fs::write(
        &trap,
        format!("@echo ran>>\"{}\"\r\n@more\r\n", marker.display()),
    )
    .unwrap();
    let trap_path = trap.display().to_string().replace('\\', "/");

    commit(&t, &[("watched.txt", "same\n")]);
    let config = t.path(".git\\config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "[filter \"trap\"]\n\tclean = {trap_path}\n\tsmudge = {trap_path}\n\trequired = true\n\
         [core]\n\tfsmonitor = {trap_path}\n\thooksPath = {}\n[diff \"trap\"]\n\tcommand = {trap_path}\n\ttextconv = {trap_path}\n",
        tools.display().to_string().replace('\\', "/")
    ));
    std::fs::write(&config, text).unwrap();
    for hook in ["post-index-change", "pre-commit", "fsmonitor-watchman"] {
        std::fs::write(
            tools.join(hook),
            format!("#!/bin/sh\necho ran >> '{}'\n", marker.display()),
        )
        .unwrap();
    }
    t.file(".gitattributes", b"*.txt filter=trap diff=trap\n");
    // 內容沒變、時間變了：一定要重讀內容才知道。
    set_time(&t.path("watched.txt"), 1_500_000_000);

    // 對照組：照設定做的話，過濾器真的會被執行。
    let plain = gix::open_opts(&t.0, gix::open::Options::isolated()).unwrap();
    let ran = plain
        .status(gix::progress::Discard)
        .unwrap()
        .into_iter(Vec::new())
        .unwrap()
        .count();
    assert!(
        marker.exists(),
        "樣本沒有觸發過濾器（{ran}），這個測試沒有意義"
    );
    std::fs::remove_file(&marker).unwrap();

    let found = status(&t.0).unwrap();
    assert!(!marker.exists(), "執行了儲存庫設定的程式");
    assert!(!found.marks.contains_key("watched.txt"), "{found:?}");
    let _ = std::fs::remove_dir_all(tools);
}
