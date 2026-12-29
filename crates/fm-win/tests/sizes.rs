//! 資料夾大小：跟標準庫自己走一遍的結果比。

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::TestDir;
use fm_core::api::{ErrorKind, Receiver};
use fm_core::search::{FolderSize, SizeEvent, Sizes};
use fm_win::WindowsSizes;

fn finish(events: &Receiver<SizeEvent>) -> Result<FolderSize, ErrorKind> {
    loop {
        match events.recv_blocking().expect("沒有結果就斷了") {
            SizeEvent::Progress(_) => {}
            SizeEvent::Done(size) => return Ok(size),
            SizeEvent::Failed(failure) => return Err(failure.kind),
        }
    }
}

/// 另一種算法：`std::fs`，不跟連結。
fn by_std(folder: &Path, total: &mut FolderSize) {
    for item in fs::read_dir(folder).unwrap() {
        let item = item.unwrap();
        let meta = item.metadata().unwrap();
        if meta.is_dir() || meta.file_type().is_symlink() {
            total.folders += 1;
            if meta.is_dir() {
                by_std(&item.path(), total);
            }
        } else {
            total.files += 1;
            total.bytes += meta.len();
        }
    }
}

fn junction(link: &Path, to: &Path) {
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(to)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn matches_another_way_and_does_not_follow_links() {
    let dir = TestDir::new("sizes");
    let [top, outside] = ["top", "outside"].map(|d| dir.path().join(d));
    for folder in 0..20 {
        let deep = top.join(format!("資料夾{folder}")).join("sub");
        fs::create_dir_all(&deep).unwrap();
        for file in 0..15 {
            fs::write(
                deep.join(format!("{file}.bin")),
                vec![0u8; folder * 100 + file],
            )
            .unwrap();
        }
    }
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("big"), vec![0u8; 100_000]).unwrap();
    junction(&top.join("連結"), &outside);

    let sizes = WindowsSizes::new();
    let mut expected = FolderSize::default();
    by_std(&top, &mut expected);
    assert_eq!((expected.files, expected.folders), (300, 41));
    // 超過同時上限的也都有答案。
    let running: Vec<_> = (0..10).map(|_| sizes.folder_size(&top)).collect();
    for events in &running {
        assert_eq!(finish(events), Ok(expected));
    }
    assert_eq!(
        finish(&sizes.folder_size(&top.join("連結"))),
        Ok(FolderSize::default())
    );
}

#[test]
fn unreadable_folders_are_counted_and_a_bad_top_fails() {
    let dir = TestDir::new("sizes-denied");
    let locked = dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("x"), "123").unwrap();
    fs::write(dir.path().join("y"), "12").unwrap();
    let icacls = |args: &[&str]| {
        let done = Command::new("icacls").arg(&locked).args(args).output();
        assert!(done.unwrap().status.success());
    };
    let sizes = WindowsSizes::new();
    icacls(&["/deny", "*S-1-1-0:(RD)"]);
    let all = finish(&sizes.folder_size(dir.path()));
    let top = finish(&sizes.folder_size(&locked));
    icacls(&["/remove:d", "*S-1-1-0"]);
    let expected = FolderSize {
        bytes: 2,
        files: 1,
        folders: 1,
        unreadable: 1,
    };
    assert_eq!(all, Ok(expected));
    assert_eq!(top, Err(ErrorKind::AccessDenied));
    let missing = sizes.folder_size(&dir.path().join("不存在"));
    assert_eq!(finish(&missing), Err(ErrorKind::NotFound));
}

/// 丟掉 `Receiver` 就停：名額很快空出來給下一個。
#[test]
fn dropping_the_receiver_frees_the_slot() {
    let dir = TestDir::new("sizes-cancel");
    for folder in 0..300 {
        let path = dir.path().join(format!("{folder}"));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("f"), "1").unwrap();
    }
    let sizes = WindowsSizes::new();
    for _ in 0..100 {
        drop(sizes.folder_size(dir.path()));
    }
    let events = sizes.folder_size(dir.path());
    std::thread::sleep(Duration::from_secs(5));
    let mut done = None;
    while let Ok(event) = events.try_recv() {
        if let SizeEvent::Done(size) = event {
            done = Some(size.bytes);
        }
    }
    assert_eq!(done, Some(300));
}
