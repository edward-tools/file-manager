//! E3（編碼轉換）與文字差異：已知答案。

mod common;

use common::*;
use fm_core::tools::{Diff, DiffKind, Make, Newline, TextEncoding, ToolError};
use fm_tools::{Made, diff, make, text};

/// 「繁體中文測試，這是一個檔案。」
const BIG5: &[u8] = &[
    0xC1, 0x63, 0xC5, 0xE9, 0xA4, 0xA4, 0xA4, 0xE5, 0xB4, 0xFA, 0xB8, 0xD5, 0xA1, 0x41, 0xB3, 0x6F,
    0xAC, 0x4F, 0xA4, 0x40, 0xAD, 0xD3, 0xC0, 0xC9, 0xAE, 0xD7, 0xA1, 0x43,
];
const TRADITIONAL: &str = "繁體中文測試，這是一個檔案。";

fn convert(item: &std::path::Path, from: TextEncoding, to: TextEncoding, newline: Newline) -> Made {
    let mut made = Made::default();
    make(
        &Make::Text {
            item: item.to_path_buf(),
            from,
            to,
            newline,
        },
        &mut made,
        &mut go(),
    )
    .unwrap();
    made
}

#[test]
fn big5_to_utf8_and_back_matches_the_known_bytes() {
    let t = Temp::new("big5");
    let original = [BIG5, b"\r\n", BIG5].concat();
    let item = t.file("舊 & 'a';.txt", &original);
    let preview = text::preview(&item, None, TextEncoding::Utf8, Newline::Keep, &mut go()).unwrap();
    assert_eq!(preview.detected, TextEncoding::Big5);
    assert_eq!(preview.text, format!("{TRADITIONAL}\r\n{TRADITIONAL}"));
    assert_eq!(
        (preview.unmappable, preview.unreadable, preview.lines),
        (0, 0, 2)
    );
    assert_eq!(preview.newlines.label(), "CRLF");

    let made = convert(&item, TextEncoding::Big5, TextEncoding::Utf8, Newline::Keep);
    assert_eq!(made.created, [t.path("舊 & 'a'; (2).txt")]);
    assert_eq!(
        read(&made.created[0]),
        format!("{TRADITIONAL}\r\n{TRADITIONAL}").into_bytes()
    );
    assert_eq!(read(&item), original, "原檔不變");

    let back = convert(
        &made.created[0],
        TextEncoding::Utf8,
        TextEncoding::Big5,
        Newline::Lf,
    );
    assert_eq!(read(&back.created[0]), [BIG5, b"\n", BIG5].concat());
}

#[test]
fn each_encoding_is_detected_and_round_trips() {
    let simplified = "这是一个简体中文的测试文件，我们用它来检查编码。\n".repeat(3);
    let japanese = "これは日本語のテキストファイルです。よろしくお願いします。\n".repeat(3);
    let traditional = "這是一個繁體中文的測試檔案，我們用它來檢查編碼。\n".repeat(3);
    let t = Temp::new("enc");
    for (encoding, sample) in [
        (TextEncoding::Gbk, &simplified),
        (TextEncoding::ShiftJis, &japanese),
        (TextEncoding::Big5, &traditional),
        (TextEncoding::Utf8, &traditional),
        (TextEncoding::Utf8Bom, &japanese),
        (TextEncoding::Utf16Le, &simplified),
        (TextEncoding::Utf16Be, &traditional),
    ] {
        let source = t.file("來源.txt", sample.as_bytes());
        let made = convert(&source, TextEncoding::Utf8, encoding, Newline::Keep);
        let written = made.created[0].clone();
        assert!(made.notes.is_empty(), "{encoding:?} {:?}", made.notes);
        let preview =
            text::preview(&written, None, TextEncoding::Utf8, Newline::Keep, &mut go()).unwrap();
        assert_eq!(preview.detected, encoding);
        assert_eq!(&preview.text, sample, "{encoding:?}");
        let back = convert(&written, encoding, TextEncoding::Utf8, Newline::Keep);
        assert_eq!(read(&back.created[0]), sample.as_bytes(), "{encoding:?}");
        for path in [written, back.created[0].clone()] {
            std::fs::remove_file(path).unwrap();
        }
    }
    // BOM 與位元組順序照規矩寫。
    let source = t.file("短.txt", "A中".as_bytes());
    let bytes = |to| read(&convert(&source, TextEncoding::Utf8, to, Newline::Keep).created[0]);
    assert_eq!(
        bytes(TextEncoding::Utf8Bom),
        [0xEF, 0xBB, 0xBF, 0x41, 0xE4, 0xB8, 0xAD]
    );
    assert_eq!(
        bytes(TextEncoding::Utf16Le),
        [0xFF, 0xFE, 0x41, 0x00, 0x2D, 0x4E]
    );
    assert_eq!(
        bytes(TextEncoding::Utf16Be),
        [0xFE, 0xFF, 0x00, 0x41, 0x4E, 0x2D]
    );
}

#[test]
fn late_non_ascii_text_is_still_detected() {
    let t = Temp::new("late");
    let mut bytes = b"plain line\r\n".repeat(20_000);
    bytes.extend_from_slice(BIG5);
    let item = t.file("長.txt", &bytes);
    let preview = text::preview(&item, None, TextEncoding::Utf8, Newline::Keep, &mut go()).unwrap();
    assert_eq!(preview.detected, TextEncoding::Big5);
    assert!(!preview.whole);
    assert_eq!(preview.lines, 20_001);
}

#[test]
fn characters_that_do_not_fit_are_counted_and_located() {
    let t = Temp::new("unmap");
    let item = t.file("表.txt", "第一行\r\n好😀的\n簡體说明".as_bytes());
    let preview = text::preview(&item, None, TextEncoding::Big5, Newline::Keep, &mut go()).unwrap();
    assert_eq!(preview.unmappable, 2);
    let places: Vec<_> = preview
        .places
        .iter()
        .map(|p| (p.line, p.column, p.ch))
        .collect();
    assert_eq!(places, [(2, 2, '😀'), (3, 3, '说')]);
    let made = convert(&item, TextEncoding::Utf8, TextEncoding::Big5, Newline::Keep);
    assert_eq!(made.notes, ["2 個字寫不出來，換成了「?」。"]);
}

#[test]
fn unreadable_locked_and_binary_files_are_reported() {
    let t = Temp::new("bad");
    let item = t.file("壞.txt", &[b'a', 0xFF, b'b']);
    let preview = text::preview(
        &item,
        Some(TextEncoding::Utf8),
        TextEncoding::Utf8,
        Newline::Keep,
        &mut go(),
    )
    .unwrap();
    assert_eq!(preview.unreadable, 1);
    let binary = t.file("x.bin", &[0, 1, 2, 3, 0, 0, 9, 0, 1]);
    let preview =
        |p: &std::path::Path| text::preview(p, None, TextEncoding::Utf8, Newline::Keep, &mut go());
    assert!(matches!(preview(&binary), Err(ToolError::Failed(why)) if why.contains("不是文字檔")));
    let _lock = lock(&item);
    assert!(
        matches!(preview(&item), Err(ToolError::Failed(why)) if why.contains("正在被其他程式使用"))
    );
    let mut made = Made::default();
    let what = Make::Text {
        item: item.clone(),
        from: TextEncoding::Utf8,
        to: TextEncoding::Big5,
        newline: Newline::Keep,
    };
    assert!(make(&what, &mut made, &mut go()).is_err());
    assert!(made.created.is_empty());
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 2, "沒有留暫存檔");
}

#[test]
fn diff_marks_the_known_differences() {
    let t = Temp::new("diff");
    let left = t.file(
        "左 & 'a';.txt",
        "一樣\r\n改 abc 前\r\n只有左\r\n尾\r\n".as_bytes(),
    );
    let right = t.file(
        &format!("{}\\右.txt", t.deep()),
        "一樣\n改 abd 前\n尾\n新增\n".as_bytes(),
    );
    let Diff::Text {
        rows,
        blocks,
        same_bytes,
        left: l,
        right: r,
    } = diff::files(&left, &right, &mut go()).unwrap()
    else {
        panic!("應該是文字比對");
    };
    use DiffKind::*;
    let kinds: Vec<_> = rows.iter().map(|row| row.kind).collect();
    assert_eq!(kinds, [Same, Changed, Removed, Same, Added]);
    assert_eq!(blocks, [1, 4]);
    assert!(!same_bytes);
    assert_eq!((l.1, r.1), ("CRLF", "LF"));
    let changed = &rows[1];
    let a = changed.left.as_ref().unwrap();
    assert_eq!(&a.text[a.marks[0].clone()], "c");
    let b = changed.right.as_ref().unwrap();
    assert_eq!(&b.text[b.marks[0].clone()], "d");
}

#[test]
fn diff_of_binary_and_oversized_files_only_says_same_or_not() {
    let t = Temp::new("diffbin");
    let a = t.file("a.bin", &[0, 1, 2, 3, 0, 0, 9, 0, 1]);
    let b = t.file("b.bin", &[0, 1, 2, 3, 0, 0, 9, 0, 2]);
    let c = t.file("c.bin", &read(&a));
    assert_eq!(
        diff::files(&a, &b, &mut go()).unwrap(),
        Diff::Binary { same: false }
    );
    assert_eq!(
        diff::files(&a, &c, &mut go()).unwrap(),
        Diff::Binary { same: true }
    );
    let big = t.file(
        "big.txt",
        &b"line\n".repeat(diff::MAX_BYTES as usize / 5 + 1),
    );
    let same = t.file("same.txt", &read(&big));
    assert!(matches!(
        diff::files(&big, &same, &mut go()).unwrap(),
        Diff::TooLarge { same: true, limit } if limit == "超過 10 MB"
    ));
    let many = t.file("many.txt", &b"\n".repeat(diff::MAX_LINES + 1));
    assert!(matches!(
        diff::files(&many, &a, &mut go()).unwrap(),
        Diff::Binary { same: false }
    ));
    assert!(matches!(
        diff::files(&many, &many, &mut go()).unwrap(),
        Diff::TooLarge { same: true, .. }
    ));
    assert_eq!(diff::files(&a, &b, &mut stop()), Err(ToolError::Cancelled));
}
