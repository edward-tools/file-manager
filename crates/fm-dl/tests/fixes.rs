//! 1.4.0「下載：先修問題」D3～D8 的情境。伺服器只綁 127.0.0.1。
#![cfg(windows)]

mod common;

use std::fs;

use common::*;
use fm_core::download::{Command, Connections, Item, ItemState};

fn fetch(server: &Server, folder: &Folder, path: &str) -> (Harness, Item) {
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url(path), folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    let item = engine.settled();
    (engine, item)
}

/// D3：伺服器把 UTF-8 位元組直接放在 `Location`。
#[test]
fn a_redirect_with_chinese_characters_is_encoded_once() {
    let data = payload(1000);
    let mut site = Site::new(data);
    site.redirect = Some("/目錄/檔 案.bin?名=值".into());
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "start");
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    assert_eq!(item.name, "檔 案.bin");
    let line = server.requests.lock().unwrap()[1]
        .lines()
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        line,
        "GET /%E7%9B%AE%E9%8C%84/%E6%AA%94%20%E6%A1%88.bin?%E5%90%8D=%E5%80%BC HTTP/1.1"
    );
}

/// 這個檔的測試都當作繁體中文 Windows，結果不跟著執行的電腦變；西歐的在 `western.rs`。
const CHINESE: u32 = 950;

/// 下載一個帶這個 `Content-Disposition`（原始位元組）的檔，回傳檔名。
fn saved_as(disposition: &[u8]) -> String {
    fm_dl::name::set_code_page(CHINESE);
    let mut site = Site::new(payload(10));
    site.raw = vec![[b"Content-Disposition: ".as_slice(), disposition].concat()];
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "x.bin");
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    item.name
}

/// D4：「中文功」的 Big5；「功」的第二個位元組就是反斜線。
const BIG5: &[u8] = b"\xa4\xa4\xa4\xe5\xa5\x5c";

#[test]
fn utf8_percent_and_big5_file_names_come_out_readable() {
    let quoted = |name: &[u8]| [b"attachment; filename=\"".as_slice(), name, b"\""].concat();
    assert_eq!(saved_as(&quoted("中文功.zip".as_bytes())), "中文功.zip");
    assert_eq!(saved_as(&quoted(&[BIG5, b".zip"].concat())), "中文功.zip");
    assert_eq!(saved_as(&quoted(BIG5)), "中文功");
    assert_eq!(saved_as(&quoted(b"%E4%B8%AD%E6%96%87.zip")), "中文.zip");
    assert_eq!(saved_as(&quoted(b"%A4%A4%A4%E5.zip")), "中文.zip");
    assert_eq!(
        saved_as(b"attachment; filename*=Big5''%A4%A4%A4%E5.zip"),
        "中文.zip"
    );
    // 解碼之後才清洗：跳出資料夾的寫法一樣擋掉。
    assert_eq!(saved_as(&quoted(b"..%2F..%5Cup.bin")), "up.bin");
    assert_eq!(saved_as(&quoted(b"%E2%80%AEfdp.exe")), "fdp.exe");
    // 不是編碼的百分號照舊。
    assert_eq!(saved_as(&quoted(b"50%off.zip")), "50%off.zip");
}

#[test]
fn a_big5_address_gives_a_readable_name() {
    fm_dl::name::set_code_page(CHINESE);
    let server = Server::start(Site::new(payload(10)));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "%A4%A4%A4%E5.zip");
    assert_eq!(item.name, "中文.zip", "{item:?}");
}

/// D5：網址與標頭都沒有檔名。
#[test]
fn a_nameless_download_gets_an_extension_from_its_type() {
    for (kind, expected) in [
        ("application/pdf", "download.pdf"),
        ("Application/ZIP; charset=binary", "download.zip"),
        ("image/jpeg", "download.jpg"),
        ("application/x-msdownload", "download"),
        (
            "application/vnd.microsoft.portable-executable",
            "download.exe",
        ),
        ("application/x-msi", "download.msi"),
        ("application/octet-stream", "download"),
    ] {
        let mut site = Site::new(payload(10));
        site.extra = vec![format!("Content-Type: {kind}")];
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, "");
        assert_eq!(item.name, expected, "{kind}");
        assert_eq!(fs::read(item.file.unwrap()).unwrap().len(), 10);
    }
}

/// 網址那一段沒有副檔名就補上；有副檔名、伺服器給了檔名、類型不明的都照舊。
#[test]
fn a_name_without_an_extension_gets_one_from_its_type() {
    for (path, header, kind, expected) in [
        ("report", None, "application/pdf", "report.pdf"),
        ("tool-1.2.3", None, "application/zip", "tool-1.2.3.zip"),
        ("page.php", None, "application/pdf", "page.php"),
        ("report", None, "application/octet-stream", "report"),
        ("x", Some("filename=readme"), "application/pdf", "readme"),
    ] {
        let mut site = Site::new(payload(10));
        site.extra = vec![format!("Content-Type: {kind}")];
        site.disposition = header.map(|h| format!("attachment; {h}"));
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, path);
        assert_eq!(item.name, expected, "{path} {kind}");
    }
}

/// 「你」的最後一個位元組是 `A0`，不可以被當成空白修掉。
#[test]
fn a_redirect_ending_in_a_byte_that_looks_like_a_space() {
    let mut site = Site::new(payload(10));
    site.redirect = Some("/目錄/你".into());
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "start");
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    assert_eq!(item.name, "你");
    let line = server.requests.lock().unwrap()[1].clone();
    assert!(
        line.starts_with("GET /%E7%9B%AE%E9%8C%84/%E4%BD%A0 HTTP/1.1"),
        "{line}"
    );
}

/// 轉址放的是原始 Big5 位元組：送回去的位元組不變，檔名讀得懂（含「龍」）。
#[test]
fn a_redirect_with_raw_big5_bytes_keeps_them() {
    fm_dl::name::set_code_page(CHINESE);
    for (bytes, sent, name) in [
        (
            b"\xa4\xa4\xa4\xe5.zip".as_slice(),
            "%A4%A4%A4%E5.zip",
            "中文.zip",
        ),
        (b"\xc0\x73.zip".as_slice(), "%C0s.zip", "龍.zip"),
    ] {
        let mut site = Site::new(payload(10));
        site.location = Some([b"/".as_slice(), bytes].concat());
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, "start");
        assert_eq!(item.name, name, "{item:?}");
        let line = server.requests.lock().unwrap()[1].clone();
        assert!(line.starts_with(&format!("GET /{sent} HTTP/1.1")), "{line}");
    }
}

/// 沒講編碼的「龍」（`C0 73`）在標頭與網址裡都認得。
#[test]
fn an_unlabelled_name_uses_the_system_code_page() {
    let quoted = b"attachment; filename=\"\xc0\x73.zip\"";
    assert_eq!(saved_as(quoted), "龍.zip");
    let server = Server::start(Site::new(payload(10)));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "%C0s.zip");
    assert_eq!(item.name, "龍.zip", "{item:?}");
}

#[test]
fn stated_big5_is_obeyed() {
    fm_dl::name::set_code_page(CHINESE);
    // `C2 A9`：UTF-8 是「©」，Big5 是另一個字。
    let big5 = saved_as(b"attachment; filename*=Big5''%C2%A9.zip");
    assert_ne!(big5, "©.zip");
    assert_eq!(big5.chars().count(), 5, "{big5}");
    let quoted = |name: &[u8]| [b"attachment; filename=\"".as_slice(), name, b"\""].concat();
    // 常見的中文名照舊認得（含後面接英文字母的）。
    assert_eq!(saved_as(&quoted(b"\xb3\xf8\xa7iA.pdf")), "報告A.pdf");
}

#[test]
fn an_xhtml_page_saved_on_purpose_is_named_html() {
    let mut site = Site::new(payload(10));
    site.extra = vec!["Content-Type: application/xhtml+xml".into()];
    let server = Server::start(site);
    let folder = Folder::new();
    let (mut engine, item) = fetch(&server, &folder, "");
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
    engine.send(Command::Resume { id: "a".into() });
    let done = engine.until("完成", |i| i.state == ItemState::Done);
    assert_eq!(done.name, "download.html");
}
