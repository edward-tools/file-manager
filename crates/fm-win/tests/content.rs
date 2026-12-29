//! 預覽、縮圖、圖示、常用位置、開啟，以及「用過一輪檔案不變」。

mod common;

use std::fs;

use common::{TestDir, bmp, folder, reply, snapshot};
use fm_core::api::{Backend, ErrorKind, IconKey, Location, PlaceKind, Preview};
use fm_win::WindowsBackend;

fn utf16(text: &str, big: bool) -> Vec<u8> {
    "\u{feff}"
        .encode_utf16()
        .chain(text.encode_utf16())
        .flat_map(|u| {
            if big {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        })
        .collect()
}

const TEXT: &str = "中文內容，第一行\r\nsecond line\t123\n";

#[test]
fn text_encodings() {
    let dir = TestDir::new("encodings");
    let (big5, _, failed) = encoding_rs::BIG5.encode(TEXT);
    assert!(!failed);
    let cases: [(&str, Vec<u8>, &str); 5] = [
        ("utf8.txt", TEXT.as_bytes().to_vec(), "UTF-8"),
        (
            "bom.csv",
            [b"\xef\xbb\xbf", TEXT.as_bytes()].concat(),
            "UTF-8 BOM",
        ),
        ("le.log", utf16(TEXT, false), "UTF-16 LE"),
        ("be.md", utf16(TEXT, true), "UTF-16 BE"),
        ("big5.txt", big5.into_owned(), "Big5"),
    ];
    let backend = WindowsBackend::new();
    for (name, bytes, expected) in cases {
        let file = dir.path().join(name);
        fs::write(&file, bytes).unwrap();
        match reply(backend.preview(&file, 100)).unwrap() {
            Preview::Text {
                text,
                encoding,
                truncated,
            } => {
                assert_eq!(
                    (text.as_str(), encoding, truncated),
                    (TEXT, expected, false)
                );
            }
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn large_log_is_truncated_and_binary_refused() {
    let dir = TestDir::new("limits");
    let backend = WindowsBackend::new();
    let log = dir.path().join("big.log");
    fs::write(&log, "字".repeat(1_000_000)).unwrap();
    match reply(backend.preview(&log, 100)).unwrap() {
        Preview::Text {
            text,
            encoding,
            truncated,
        } => {
            assert!(truncated && encoding == "UTF-8");
            assert_eq!(text.len(), 2 * 1024 * 1024 / 3 * 3);
            assert!(text.chars().all(|c| c == '字'));
        }
        other => panic!("{other:?}"),
    }
    let binary = dir.path().join("noext");
    fs::write(&binary, [0u8, 159, 1, 0, 0, 2].repeat(100)).unwrap();
    let pdf = dir.path().join("a.pdf");
    fs::write(&pdf, "%PDF-1.7 text").unwrap();
    let broken = dir.path().join("broken.png");
    fs::write(&broken, "not a png").unwrap();
    for file in [binary, pdf, broken, dir.path().to_path_buf()] {
        let failure = reply(backend.preview(&file, 100)).unwrap_err();
        assert_eq!(failure.kind, ErrorKind::Unsupported, "{file:?}");
    }
    let missing = reply(backend.preview(&dir.path().join("no.txt"), 100)).unwrap_err();
    assert_eq!(missing.kind, ErrorKind::NotFound);
}

#[test]
fn image_is_scaled_and_huge_one_refused() {
    let dir = TestDir::new("images");
    let backend = WindowsBackend::new();
    let file = dir.path().join("圖.bmp");
    fs::write(&file, bmp(400, 200)).unwrap();
    match reply(backend.preview(&file, 100)).unwrap() {
        Preview::Image { bitmap, original } => {
            assert_eq!(original, (400, 200));
            assert_eq!((bitmap.width, bitmap.height), (100, 50));
            assert_eq!(bitmap.bgra.len(), 100 * 50 * 4);
            // 左邊紅、右邊藍（BGRA）。
            assert_eq!(bitmap.bgra[..4], [0, 0, 255, 255]);
            assert_eq!(bitmap.bgra[99 * 4..100 * 4], [255, 0, 0, 255]);
        }
        other => panic!("{other:?}"),
    }
    // 直的圖：限制的是長邊。
    let tall = dir.path().join("tall.bmp");
    fs::write(&tall, bmp(200, 400)).unwrap();
    match reply(backend.preview(&tall, 100)).unwrap() {
        Preview::Image { bitmap, .. } => assert_eq!((bitmap.width, bitmap.height), (50, 100)),
        other => panic!("{other:?}"),
    }
    // 只有結構、宣稱 20000 × 20000 的 GIF（GIF 沒有校驗碼，WIC 讀得出尺寸）。
    let side = 20000u16.to_le_bytes();
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[side[0], side[1], side[0], side[1], 0x80, 0, 0]);
    gif.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
    gif.extend_from_slice(&[0x2c, 0, 0, 0, 0, side[0], side[1], side[0], side[1], 0]);
    gif.extend_from_slice(&[2, 2, 0x4c, 0x01, 0, 0x3b]);
    let huge = dir.path().join("huge.gif");
    fs::write(&huge, gif).unwrap();
    let failure = reply(backend.preview(&huge, 100)).unwrap_err();
    assert_eq!(failure.kind, ErrorKind::TooLarge, "{failure:?}");
}

#[test]
fn thumbnails_and_refusals() {
    let dir = TestDir::new("thumbs");
    let backend = WindowsBackend::new();
    let file = dir.path().join("t.bmp");
    fs::write(&file, bmp(320, 160)).unwrap();
    let thumb = reply(backend.thumbnail(&file, 96)).unwrap();
    assert!(thumb.width <= 96 && thumb.height <= 96);
    assert_eq!(thumb.bgra.len(), (thumb.width * thumb.height * 4) as usize);
    assert!(thumb.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    for name in ["x.lnk", "y.url"] {
        let shortcut = dir.path().join(name);
        fs::write(&shortcut, "[InternetShortcut]").unwrap();
        let failure = reply(backend.thumbnail(&shortcut, 96)).unwrap_err();
        assert_eq!(failure.kind, ErrorKind::Unsupported);
    }
}

#[test]
fn icons_for_every_kind_and_size() {
    let backend = WindowsBackend::new();
    let keys = [
        IconKey::Drive,
        IconKey::Share,
        IconKey::Folder,
        IconKey::Extension("txt".into()),
        IconKey::Extension(String::new()),
        IconKey::Extension("no-such-type".into()),
    ];
    for key in keys {
        for pixels in [16, 32, 48, 256] {
            let icon = reply(backend.icon(&key, pixels)).unwrap();
            assert_eq!((icon.width, icon.height), (pixels, pixels));
            assert!(
                icon.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "{key:?}"
            );
            assert!(
                icon.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 0),
                "{key:?} {pixels} 沒有透明底"
            );
            let again = reply(backend.icon(&key, pixels)).unwrap();
            assert!(std::sync::Arc::ptr_eq(&icon.bgra, &again.bgra));
        }
    }
}

#[test]
fn places_have_known_folders_and_drives() {
    let places = reply(WindowsBackend::new().places(u32::MAX)).unwrap();
    for name in ["桌面", "下載", "文件", "圖片"] {
        assert!(places.iter().any(|p| &*p.display == name), "{name}");
    }
    assert!(places.iter().any(|p| p.kind == PlaceKind::Drive
        && matches!(&p.location, Location::Folder(f) if f.as_os_str() == r"C:\")));
}

/// 不真的開任何程式，只驗拒絕的情形。
#[test]
fn open_refuses_missing_and_renaming_names() {
    let dir = TestDir::new("open");
    let backend = WindowsBackend::new();
    let missing = reply(backend.open(&dir.path().join("none.txt"))).unwrap_err();
    assert_eq!(missing.kind, ErrorKind::NotFound);
    let dotted = dir.verbatim().join("a.txt.");
    fs::write(&dotted, b"").unwrap();
    let refused = reply(backend.open(&dir.path().join("a.txt."))).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Unsupported);
}

#[test]
fn a_full_round_changes_nothing() {
    let dir = TestDir::new("unchanged");
    fs::create_dir(dir.path().join("sub")).unwrap();
    fs::write(dir.path().join("a.txt"), TEXT).unwrap();
    fs::write(dir.path().join("sub").join("b.bmp"), bmp(64, 64)).unwrap();
    fs::write(dir.path().join("c.bin"), [0u8; 64]).unwrap();
    let before = snapshot(dir.path());

    let backend = WindowsBackend::new();
    let watch = backend.watch(dir.path());
    for folder_path in [dir.path().to_path_buf(), dir.path().join("sub")] {
        for entry in folder(&backend, &folder_path).entries {
            let _ = reply(backend.preview(&entry.location, 256));
            let _ = reply(backend.thumbnail(&entry.location, 96));
        }
    }
    drop(watch);

    assert_eq!(snapshot(dir.path()), before);
}

/// 預覽中的檔案，別的程式仍能寫入、改名、刪除。
#[test]
fn preview_does_not_keep_files_open() {
    let dir = TestDir::new("share");
    let file = dir.path().join("a.log");
    fs::write(&file, TEXT).unwrap();
    let writer = fs::OpenOptions::new().append(true).open(&file).unwrap();
    let backend = WindowsBackend::new();
    reply(backend.preview(&file, 100)).unwrap();
    drop(writer);
    fs::rename(&file, dir.path().join("b.log")).unwrap();
    fs::remove_file(dir.path().join("b.log")).unwrap();
}
