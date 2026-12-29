//! 轉檔、編碼、分割合併走一般的檔案動作：進度、取消、復原、失敗回報。

mod ops_support;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;

use fm_core::ops::{FileOps, ItemResult, Request};
use fm_core::tools::{ImageEdit, ImageKind, Make, Newline, TextEncoding};
use ops_support::*;

/// 1×1 的 BMP。
const BMP: [u8; 58] = [
    b'B', b'M', 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0,
    24, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 20, 30, 0,
];

#[test]
fn split_then_join_gives_the_same_bytes_and_both_can_be_undone() {
    let sandbox = Sandbox::new("make-split");
    let content = "分割測試 & '引號'; ".repeat(300);
    let item = sandbox.file("深 & 層;/大檔.txt", &content);
    let folder = item.parent().unwrap().to_path_buf();
    let before = snapshot(&folder);

    let split = sandbox.run(
        Request::Make(Make::Split {
            item: item.clone(),
            part_size: 1000,
        }),
        Vec::new(),
    );
    all_done(&split);
    let first = folder.join("大檔.txt.001");
    assert!(exists(&first) && exists(&folder.join("大檔.txt.sha256")));

    let joined = sandbox.run(
        Request::Make(Make::Join {
            first: first.clone(),
        }),
        Vec::new(),
    );
    all_done(&joined);
    let ItemResult::Done { now: Some(now) } = &joined.items[0].result else {
        panic!("{:?}", joined.items);
    };
    assert_ne!(now, &item, "不蓋掉原檔");
    assert_eq!(read(now), content);
    assert!(
        joined.notes.iter().any(|n| n.contains("SHA-256")),
        "{:?}",
        joined.notes
    );

    sandbox.undo(&joined);
    sandbox.undo(&split);
    assert_eq!(snapshot(&folder), before, "復原後只剩原檔");
}

#[test]
fn a_missing_part_is_refused_before_anything_is_written() {
    let sandbox = Sandbox::new("make-missing");
    let first = sandbox.file("a.bin.001", "1111");
    sandbox.file("a.bin.003", "3333");
    let before = snapshot(&sandbox.dir);
    let reply = sandbox
        .ops
        .prepare(Request::Make(Make::Join { first }))
        .recv_blocking()
        .unwrap();
    let why = reply.expect_err("要拒絕").message;
    assert!(why.contains("a.bin.002"), "{why}");
    assert_eq!(snapshot(&sandbox.dir), before);
}

#[test]
fn pictures_report_each_file_and_keep_the_originals() {
    let sandbox = Sandbox::new("make-images");
    let good = sandbox.dir.join("好 的.bmp");
    fs::write(&good, BMP).unwrap();
    let bad = sandbox.file("壞的.bmp", "這不是圖片");
    let locked = sandbox.dir.join("鎖住.bmp");
    fs::write(&locked, BMP).unwrap();
    let hold = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let edit = ImageEdit {
        format: Some(ImageKind::Png),
        ..ImageEdit::default()
    };
    let done = sandbox.run(
        Request::Make(Make::Images {
            items: vec![good.clone(), bad.clone(), locked.clone()],
            edit,
        }),
        Vec::new(),
    );
    drop(hold);
    let result = |path: &std::path::Path| {
        done.items
            .iter()
            .find(|i| i.source == path)
            .map(|i| &i.result)
    };
    assert!(
        matches!(result(&good), Some(ItemResult::Done { .. })),
        "{:?}",
        done.items
    );
    failure(result(&bad).expect("壞檔要列出來"));
    assert!(
        !matches!(result(&locked), Some(ItemResult::Done { .. })),
        "鎖住的不可以當成成功：{:?}",
        done.items
    );
    assert!(exists(&sandbox.dir.join("好 的.png")));
    assert!(!exists(&sandbox.dir.join("壞的.png")));
    assert_eq!(fs::read(&good).unwrap(), BMP);

    sandbox.undo(&done);
    assert!(!exists(&sandbox.dir.join("好 的.png")));
    assert!(exists(&good));
}

#[test]
fn text_conversion_saves_a_new_file() {
    let sandbox = Sandbox::new("make-text");
    let item = sandbox.file("說明.txt", "中文\n第二行\n");
    let done = sandbox.run(
        Request::Make(Make::Text {
            item: item.clone(),
            from: TextEncoding::Utf8,
            to: TextEncoding::Big5,
            newline: Newline::CrLf,
        }),
        Vec::new(),
    );
    all_done(&done);
    let ItemResult::Done { now: Some(now) } = &done.items[0].result else {
        panic!();
    };
    assert_eq!(
        fs::read(now).unwrap(),
        b"\xa4\xa4\xa4\xe5\r\n\xb2\xc4\xa4G\xa6\xe6\r\n"
    );
    assert_eq!(read(&item), "中文\n第二行\n");
}

#[test]
fn cancelling_a_split_leaves_nothing_behind() {
    let sandbox = Sandbox::new("make-cancel");
    let item = sandbox.dir.join("很大.bin");
    sparse(&item, 1 << 30);
    let plan = sandbox.prepare(Request::Make(Make::Split {
        item: item.clone(),
        part_size: 100 << 20,
    }));
    let job = sandbox.ops.start(plan, Vec::new());
    job.cancel();
    let done = finish(job);
    assert!(done.cancelled);
    assert!(done.undo.is_none());
    let left: Vec<_> = fs::read_dir(&sandbox.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != ".config")
        .collect();
    assert_eq!(left, ["很大.bin"]);
}
