//! 搜尋檔案內容的真實路徑：真的檔案、`WindowsBackend` 啟動正式的 `fm.exe --search-worker`。

mod preview_samples;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fm_core::api::Backend;
use fm_core::search::{
    CONTENT_TEXT_LIMIT, ContentHit, ContentSkips, Place, UnderEvent, UnderQuery,
};
use fm_win::WindowsBackend;
use preview_samples as samples;

/// 暫存資料夾建在 `target/`，每個測試自己一個、每次從空的開始。
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("content-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn write(folder: &Path, name: &str, data: &[u8]) {
    let file = folder.join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, data).unwrap();
}

struct Ran {
    hits: BTreeMap<String, ContentHit>,
    skips: ContentSkips,
}

fn search(folder: &Path, text: &str) -> Ran {
    let backend = WindowsBackend::new().preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")));
    let events = backend.search_under(UnderQuery {
        folder: folder.to_path_buf(),
        text: text.into(),
        content: true,
        ..UnderQuery::default()
    });
    let mut ran = Ran {
        hits: BTreeMap::new(),
        skips: ContentSkips::default(),
    };
    loop {
        match events.recv_blocking().expect("要有 Done") {
            UnderEvent::Hits(batch) => {
                for (entry, hit) in batch {
                    let name = entry.name.to_string_lossy().into_owned();
                    assert!(ran.hits.insert(name, hit).is_none());
                }
            }
            UnderEvent::Skipped(skips) => ran.skips = skips,
            UnderEvent::Progress(_) => {}
            UnderEvent::Done { .. } => return ran,
            UnderEvent::Found(_) => panic!("找內容不送只有名稱的結果"),
            UnderEvent::Failed(error) => panic!("{error:?}"),
        }
    }
}

fn names(ran: &Ran) -> Vec<&str> {
    ran.hits.keys().map(String::as_str).collect()
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

#[test]
fn chinese_is_found_in_utf8_utf16_and_big5() {
    let root = folder("encodings");
    let text = "第一行\r\n  本週的預算表 ABC\r\n結尾\r\n";
    write(&root, "utf8.txt", text.as_bytes());
    write(&root, r"子\utf16.txt", &utf16le(text));
    write(
        &root,
        r"子\更深\big5.csv",
        &encoding_rs::BIG5.encode(text).0,
    );
    write(&root, "other.txt", "預算\n別的 abc".as_bytes());
    // 二進位檔不搜，也不算略過。
    write(&root, "blob.dat", b"\0\0\0\0\0\0\0\0\0\0 budget");
    write(&root, "picture.png", "預算表 ABC".as_bytes());

    let ran = search(&root, "預算表 abc");
    assert_eq!(names(&ran), ["big5.csv", "utf16.txt", "utf8.txt"]);
    for hit in ran.hits.values() {
        assert_eq!(hit.place, Place::Line(2));
        assert_eq!(hit.text, "本週的預算表 ABC");
    }
    assert_eq!(ran.skips, ContentSkips::default());
    assert!(search(&root, "budget").hits.is_empty());
}

#[test]
fn office_files_are_read_and_broken_ones_only_cost_themselves() {
    let root = folder("office");
    write(&root, "記錄.docx", &samples::docx());
    write(&root, "簡報.pptx", &samples::pptx());
    write(&root, "報表.xlsx", &samples::xlsx());
    write(&root, "舊報表.xls", &samples::xls());
    write(&root, "二進位.xlsb", &samples::xlsb());
    write(&root, "壞的.docx", b"PK\x03\x04 not really a zip");
    write(&root, "壞的.xlsx", b"garbage");
    write(&root, "鎖住.pptx", &samples::locked_office());
    // 副檔名舊、內容是網頁：照文字找。
    write(&root, "匯出.xls", "<html><td>王小明</td></html>".as_bytes());

    let ran = search(&root, "王小明");
    assert_eq!(names(&ran), ["匯出.xls", "記錄.docx"]);
    // 表格的一列算一行。
    assert!(matches!(ran.hits["記錄.docx"].place, Place::Paragraph(_)));
    assert_eq!(ran.hits["記錄.docx"].text, "場地 王小明");
    assert_eq!(ran.skips.unreadable, 3);

    let ran = search(&root, "時程");
    assert_eq!(names(&ran), ["簡報.pptx", "記錄.docx"]);
    assert_eq!(ran.hits["簡報.pptx"].place, Place::Slide(2));

    // 第二張工作表也找得到；刪掉的修訂不算。
    let ran = search(&root, "倉庫甲");
    assert!(names(&ran).contains(&"報表.xlsx"), "{:?}", names(&ran));
    assert_eq!(
        ran.hits["報表.xlsx"].place,
        Place::Row {
            sheet: 1,
            name: "庫存".into(),
            row: 1
        }
    );
    assert!(search(&root, "刪掉的字").hits.is_empty());

    // 一列裡的格子接在一起，日期照顯示的樣子。
    let ran = search(&root, "蘋果 25.6%");
    assert_eq!(names(&ran), ["二進位.xlsb", "報表.xlsx", "舊報表.xls"]);
    for hit in ran.hits.values() {
        assert!(matches!(&hit.place, Place::Row { sheet: 0, row: 2, name } if name == "銷售"));
    }
}

#[test]
fn large_text_and_online_only_files_are_counted_not_read() {
    let root = folder("skips");
    write(&root, "small.txt", b"needle");
    // 超過上限的文字檔。
    let mut big = std::fs::File::create(root.join("big.txt")).unwrap();
    std::io::Write::write_all(&mut big, &vec![b'a'; 1 << 16]).unwrap();
    big.set_len(CONTENT_TEXT_LIMIT + 1).unwrap();
    // 超過上限但是二進位的不算。
    let zeros = std::fs::File::create(root.join("big.bin")).unwrap();
    zeros.set_len(CONTENT_TEXT_LIMIT + 1).unwrap();
    // 壓縮過的內容幾乎沒有 NUL：看副檔名，或開頭那一段。
    let mut seed = 1u32;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as u8
    })
    .take(1 << 16)
    .collect();
    for name in ["big.webm", "big.pak"] {
        write(&root, name, &noise);
        let file = std::fs::File::options()
            .write(true)
            .open(root.join(name))
            .unwrap();
        file.set_len(CONTENT_TEXT_LIMIT + 1).unwrap();
    }
    // 「離線」屬性跟雲端未下載的檔案走同一條路。
    write(&root, "cloud.txt", b"needle");
    let done = std::process::Command::new("attrib")
        .arg("+O")
        .arg(root.join("cloud.txt"))
        .status()
        .unwrap();
    assert!(done.success());

    let ran = search(&root, "needle");
    assert_eq!(names(&ran), ["small.txt"]);
    assert_eq!(
        ran.skips,
        ContentSkips {
            too_large: 1,
            cloud: 1,
            unreadable: 0
        }
    );
}

#[test]
fn dropping_the_receiver_stops_the_search() {
    let root = folder("cancel");
    for n in 0..300 {
        write(&root, &format!("{n}.docx"), &samples::docx());
    }
    let backend = WindowsBackend::new().preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")));
    let events = backend.search_under(UnderQuery {
        folder: root.clone(),
        text: "王小明".into(),
        content: true,
        ..UnderQuery::default()
    });
    assert!(matches!(events.recv_blocking(), Ok(UnderEvent::Hits(_))));
    drop(events);
    // 停手了就沒有人開著這些檔案，資料夾刪得掉。
    let started = Instant::now();
    while std::fs::remove_dir_all(&root).is_err() {
        assert!(started.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// 實際速度（手動跑）：`cargo test --release -p fm-app --test content_search -- --ignored --nocapture`
#[test]
#[ignore = "量速度用"]
fn speed() {
    let root = folder("speed");
    let line = "這是一行示範文字 lorem ipsum dolor sit amet 0123456789\r\n".repeat(40);
    for n in 0..10_000 {
        let text = match n % 100 {
            0 => format!("{line}要找的針\r\n"),
            _ => line.clone(),
        };
        write(
            &root,
            &format!(r"text\{}\{n}.txt", n / 500),
            text.as_bytes(),
        );
    }
    for n in 0..200 {
        write(&root, &format!(r"office\{n}.docx"), &samples::docx());
        write(&root, &format!(r"office\{n}.xlsx"), &samples::xlsx());
        write(&root, &format!(r"office\{n}.pptx"), &samples::pptx());
    }
    for (label, sub, word, expected) in [
        ("10000 個文字檔", "text", "要找的針", 100),
        ("600 個 Office 檔", "office", "示範", 400),
    ] {
        for round in 1..=2 {
            let started = Instant::now();
            let ran = search(&root.join(sub), word);
            println!(
                "{label} 第 {round} 次：{:?}，符合 {}",
                started.elapsed(),
                ran.hits.len()
            );
            assert_eq!(ran.hits.len(), expected);
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}
