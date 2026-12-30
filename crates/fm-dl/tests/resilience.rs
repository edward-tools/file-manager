//! 1.4.0「下載：先修問題」D2、D7、D8 的情境。伺服器只綁 127.0.0.1。
#![cfg(windows)]

mod common;

use std::fs;
use std::io;
use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use fm_core::download::{Command, Connections, Item, ItemState};
use fm_dl::disk::{Disk, RealDisk};
use fm_dl::net::{NetError, Response, Transport};
use fm_dl::url::Url;
use fm_dl::winhttp::{Shared, WinHttp};

fn fetch(server: &Server, folder: &Folder, path: &str) -> (Harness, Item) {
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url(path), folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    let item = engine.settled();
    (engine, item)
}

fn finished(item: &Item) -> bool {
    matches!(item.state, ItemState::Done | ItemState::Failed { .. })
}

/// 長得像網頁的內容。
fn html(len: usize) -> Vec<u8> {
    let mut data = b"<!DOCTYPE html>".to_vec();
    data.extend(payload(len));
    data.truncate(len);
    data
}

/// 回網頁的網站。
fn page(body: usize) -> Site {
    let mut site = Site::new(html(body));
    site.extra = vec!["Content-Type: text/html; charset=utf-8".into()];
    site
}

/// D2：登入頁不可以默默存成檔案。
#[test]
fn a_web_page_instead_of_a_file_is_asked_about() {
    let server = Server::start(page(1000));
    let folder = Folder::new();
    let (mut engine, item) = fetch(&server, &folder, "file.zip");
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
    assert_eq!(item.name, "file.zip");
    assert!(folder.names().is_empty(), "還沒答應就不建檔");
    engine.send(Command::Resume { id: "a".into() });
    let done = engine.until("done", |i| i.state == ItemState::Done);
    // 照樣存的是網頁，名稱看得出來。
    assert_eq!(done.name, "file.html");
    assert_eq!(fs::read(done.file.unwrap()).unwrap(), html(1000));
}

/// 伺服器把真的 zip 標成網頁：照樣存之後名稱不動。
#[test]
fn a_real_file_wrongly_labelled_as_a_page_keeps_its_name() {
    let mut data = b"PK\x03\x04".to_vec();
    data.extend(payload(5000));
    let mut site = page(0);
    site.data = std::sync::Arc::new(data.clone());
    let server = Server::start(site);
    let folder = Folder::new();
    let (mut engine, item) = fetch(&server, &folder, "file.zip");
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
    engine.send(Command::Resume { id: "a".into() });
    let done = engine.until("done", |i| i.state == ItemState::Done);
    assert_eq!(done.name, "file.zip");
    assert_eq!(fs::read(done.file.unwrap()).unwrap(), data);
}

/// 被轉到登入頁：問的時候顯示原本要的名稱，照樣存的是登入頁的名稱。
#[test]
fn a_login_page_keeps_the_wanted_name_until_saved_as_a_page() {
    let mut site = page(100);
    site.redirect = Some("/signin?back=report".into());
    let server = Server::start(site);
    let folder = Folder::new();
    // 共用的假網站只轉 `/start`。
    let (mut engine, item) = fetch(&server, &folder, "start.zip");
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
    assert_eq!(item.name, "start.zip");
    engine.send(Command::Resume { id: "a".into() });
    let done = engine.until("done", |i| i.state == ItemState::Done);
    assert_eq!(done.name, "signin.html");
}

/// 問的時候關掉程式，下次打開還是在問；也可以取消。
#[test]
fn the_question_survives_a_restart_and_can_be_cancelled() {
    let server = Server::start(page(100));
    let folder = Folder::new();
    let (mut engine, _) = fetch(&server, &folder, "file.zip");
    engine.close();
    let mut engine = Harness::start(folder.state());
    engine.send(Command::List);
    engine.until("還在問", |i| i.state == ItemState::WebPage);
    engine.send(Command::Cancel { id: "a".into() });
    engine.send(Command::List);
    engine.close();
    assert!(folder.names().is_empty());
}

#[test]
fn wanted_web_pages_are_saved_without_asking() {
    for (path, disposition) in [
        ("page.html", None),
        ("page.HTM?x=1", None),
        (
            "export",
            Some("Content-Disposition: attachment; filename=r.html"),
        ),
    ] {
        let mut site = page(100);
        site.extra.extend(disposition.map(String::from));
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, path);
        assert_eq!(item.state, ItemState::Done, "{path}");
    }
}

/// 暫停的下載續傳時拿到登入頁：不接上去、已下載的留著，網站正常了再接著下載。
#[test]
fn resuming_into_a_web_page_keeps_what_was_downloaded() {
    for keeps_ranges in [false, true] {
        let data = payload(2 << 20);
        let mut site = Site::new(data.clone());
        site.rate = Some(1 << 20);
        let server = Server::start(site.clone());
        let folder = Folder::new();
        let mut engine = Harness::start(folder.state());
        let new = new_download("a", server.url("file.bin"), &folder, Connections::Fixed(1));
        engine.send(Command::Start(new));
        engine.until("有進度", |i| i.done > 200_000);
        engine.send(Command::Pause { id: "a".into() });
        let paused = engine.settled();
        let login = if keeps_ranges {
            let mut same = site.clone();
            same.extra = vec!["Content-Type: text/html".into()];
            same
        } else {
            page(500)
        };
        server.edit(|s| *s = login);
        engine.send(Command::Resume { id: "a".into() });
        let item = engine.until("停下來", asked_or_finished);
        assert_eq!(item.state, ItemState::WebPage, "{item:?}");
        assert!(item.note.as_deref().unwrap().contains("還留著"));
        assert!(item.done >= paused.done && item.done < data.len() as u64);
        site.rate = None;
        server.edit(|s| *s = site);
        engine.send(Command::Resume { id: "a".into() });
        let done = engine.until("done", |i| i.state == ItemState::Done);
        assert!(fs::read(done.file.unwrap()).unwrap() == data);
    }
}

/// 斷網：開關打開時，新的要求連不上、讀到一半的也斷掉。
struct Flaky {
    real: Shared,
    down: Arc<AtomicBool>,
    refused: Arc<AtomicU32>,
    /// 連不上這麼多次之後網路回來（0 是一直斷）。
    back_after: u32,
}

fn lost(message: &str) -> NetError {
    NetError {
        fatal: false,
        offline: true,
        dropped: false,
        message: message.into(),
    }
}

struct Cut(Box<dyn Read + Send>, Arc<AtomicBool>);

impl Read for Cut {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.1.load(Ordering::SeqCst) {
            // 跟真的傳輸一樣，讀到一半的錯誤帶著分類。
            return Err(std::io::Error::other(lost("連線逾時。")));
        }
        self.0.read(buffer)
    }
}

impl Transport for Flaky {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<Response, NetError> {
        if self.down.load(Ordering::SeqCst) {
            let count = self.refused.fetch_add(1, Ordering::SeqCst) + 1;
            if count == self.back_after {
                self.down.store(false, Ordering::SeqCst);
            }
            return Err(lost("連不上伺服器。"));
        }
        let mut response = self.real.get(url, headers)?;
        response.body = Box::new(Cut(response.body, self.down.clone()));
        Ok(response)
    }
}

struct Network {
    down: Arc<AtomicBool>,
    refused: Arc<AtomicU32>,
}

fn flaky(folder: &Folder, back_after: u32) -> (Harness, Network) {
    let network = Network {
        down: Arc::default(),
        refused: Arc::default(),
    };
    let transport = Arc::new(Flaky {
        real: Shared(Arc::new(WinHttp::new().unwrap())),
        down: network.down.clone(),
        refused: network.refused.clone(),
        back_after,
    });
    let engine = Harness::over(folder.state(), transport, Arc::new(RealDisk), tuning());
    (engine, network)
}

fn slow_site(data: &[u8]) -> Server {
    let mut site = Site::new(data.to_vec());
    site.rate = Some(1 << 20);
    Server::start(site)
}

fn waiting_for_network(item: &Item) -> bool {
    matches!(item.state, ItemState::Waiting { offline: true, .. })
}

/// D7：睡醒後網路過一陣子才回來，下載自己接著做完。
#[test]
fn a_download_waits_for_the_network_to_come_back() {
    for connections in [1, 4] {
        let data = payload(2 << 20);
        let server = slow_site(&data);
        let folder = Folder::new();
        let (mut engine, network) = flaky(&folder, 12);
        let new = new_download(
            "a",
            server.url("f.bin"),
            &folder,
            Connections::Fixed(connections),
        );
        engine.send(Command::Start(new));
        engine.until("有進度", |i| i.done > 100_000);
        network.down.store(true, Ordering::SeqCst);
        engine.until("等網路", waiting_for_network);
        let item = engine.until("停下來", finished);
        assert_eq!(item.state, ItemState::Done, "{connections}：{item:?}");
        assert!(fs::read(item.file.unwrap()).unwrap() == data);
    }
}

/// 暫停中的下載在網路還沒好時按「繼續」。
#[test]
fn resuming_before_the_network_is_back_also_waits() {
    let data = payload(2 << 20);
    let server = slow_site(&data);
    let folder = Folder::new();
    let (mut engine, network) = flaky(&folder, 12);
    let new = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    engine.until("有進度", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    engine.settled();
    network.down.store(true, Ordering::SeqCst);
    engine.send(Command::Resume { id: "a".into() });
    let item = engine.until("完成或失敗", finished);
    assert_eq!(item.state, ItemState::Done, "{item:?}");
}

/// 網路一直不回來最後會放棄；等的時候暫停立刻有效。
#[test]
fn waiting_for_the_network_can_be_stopped_and_ends() {
    let data = payload(2 << 20);
    let server = slow_site(&data);
    let folder = Folder::new();
    let (mut engine, network) = flaky(&folder, 0);
    let new = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    engine.until("有進度", |i| i.done > 100_000);
    network.down.store(true, Ordering::SeqCst);
    engine.until("等網路", waiting_for_network);
    let asked = Instant::now();
    engine.send(Command::Pause { id: "a".into() });
    engine.until("暫停", |i| i.state == ItemState::Paused);
    assert!(asked.elapsed() < Duration::from_secs(1));
    engine.send(Command::Resume { id: "a".into() });
    let item = engine.until("放棄", finished);
    assert!(matches!(item.state, ItemState::Failed { .. }), "{item:?}");
    assert!(item.done > 0);
    assert!(network.refused.load(Ordering::SeqCst) > 15);
}

/// 從沒連上過的網址（多半打錯了）照舊重試 5 次就停。
#[test]
fn an_address_that_never_answered_fails_as_before() {
    let folder = Folder::new();
    let (mut engine, network) = flaky(&folder, 0);
    network.down.store(true, Ordering::SeqCst);
    let url = "http://127.0.0.1:1/x".to_string();
    engine.send(Command::Start(new_download(
        "a",
        url,
        &folder,
        Connections::Auto,
    )));
    assert!(matches!(engine.settled().state, ItemState::Failed { .. }));
    assert_eq!(network.refused.load(Ordering::SeqCst), 6);
}

/// 真的 WinHTTP 連不上時要標成「斷網」。
#[test]
fn a_closed_port_counts_as_offline() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let http = Shared(Arc::new(WinHttp::new().unwrap()));
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let error = http.get(&url, &[]).err().unwrap();
    assert!(error.offline && !error.fatal, "{}", error.message);
}

/// D8：非稀疏的暫存檔已經占到很後面，續傳只需要還沒配置的空間。
#[test]
fn resuming_on_a_full_disk_counts_space_already_taken() {
    let data = payload(2 << 20);
    let server = slow_site(&data);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    engine.until("有進度", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    engine.settled();
    engine.close();
    // 像舊版留下來的：不是稀疏檔、長度已經到最後。
    let temp = fs::OpenOptions::new()
        .write(true)
        .open(folder.out().join("f.bin.fmdl"))
        .unwrap();
    fm_dl::disk::set_sparse(&temp, false).unwrap();
    temp.set_len(data.len() as u64).unwrap();
    drop(temp);
    server.edit(|s| s.rate = None);
    let disk = Arc::new(SmallDisk {
        room: AtomicU64::new(u64::MAX),
        free: 1 << 20,
    });
    let mut engine = Harness::with(folder.state(), disk, tuning());
    engine.send(Command::Resume { id: "a".into() });
    let item = engine.until("完成或失敗", finished);
    assert_eq!(item.state, ItemState::Done, "{item:?}");
}

/// D8：兩個下載各自放得下、加起來放不下：暫停並保留進度，有空間後都能做完。
#[test]
fn two_downloads_filling_the_disk_pause_and_finish_later() {
    let data = payload(1 << 20);
    let mut site = Site::new(data.clone());
    site.rate = Some(2 << 20);
    let server = Server::start(site);
    let folder = Folder::new();
    let disk = Arc::new(SmallDisk {
        room: AtomicU64::new(1 << 20),
        free: 4 << 20,
    });
    let mut engine = Harness::with(folder.state(), disk.clone(), tuning());
    for id in ["a", "b"] {
        let new = new_download(id, server.url(id), &folder, Connections::Fixed(1));
        engine.send(Command::Start(new));
    }
    let mut paused = Vec::new();
    while paused.len() < 2 {
        let item = engine.until("暫停", |i| i.state == ItemState::Paused);
        if !paused.contains(&item.id) {
            assert!(item.note.unwrap().contains("磁碟已滿"));
            paused.push(item.id);
        }
    }
    disk.room.store(u64::MAX, Ordering::SeqCst);
    for id in ["a", "b"] {
        engine.send(Command::Resume { id: id.into() });
    }
    let mut done = Vec::new();
    while done.len() < 2 {
        let item = engine.until("完成", |i| i.state == ItemState::Done);
        if !done.contains(&item.id) {
            assert!(fs::read(item.file.unwrap()).unwrap() == data);
            done.push(item.id);
        }
    }
}

/// D8：下載中是稀疏檔（跳著寫不用先補零），完成的檔不是。
#[test]
fn segmented_downloads_are_sparse_only_while_running() {
    const SPARSE: u32 = 0x200;
    let data = payload(2 << 20);
    let server = slow_site(&data);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(4));
    engine.send(Command::Start(new));
    engine.until("有進度", |i| i.done > 100_000);
    let attributes = |name: &str| {
        fs::metadata(folder.out().join(name))
            .unwrap()
            .file_attributes()
    };
    assert_ne!(attributes("f.bin.fmdl") & SPARSE, 0);
    let item = engine.until("完成", finished);
    assert_eq!(item.state, ItemState::Done);
    assert_eq!(attributes("f.bin") & SPARSE, 0);
}

fn asked_or_finished(item: &Item) -> bool {
    item.state == ItemState::WebPage || finished(item)
}

/// 傳到一半斷線，重抓時網站改給登入頁：問，不接進檔案、不刪已下載的。
#[test]
fn a_page_in_the_middle_of_a_download_is_asked_about() {
    // (能分段, 分塊傳輸且沒有驗證資訊)
    for (ranges, chunked) in [(true, false), (false, true), (false, false)] {
        let data = payload(2 << 20);
        let mut site = Site::new(data.clone());
        site.ranges = ranges;
        if chunked {
            site.chunked = true;
            site.etag = None;
            site.modified = None;
        }
        let mut login = page(500);
        login.ranges = ranges;
        login.chunked = chunked;
        login.etag = None;
        login.modified = None;
        site.next = Some(Box::new(login.clone()));
        let good = {
            let mut good = site.clone();
            good.next = None;
            good
        };
        let server = Server::start(site);
        server.fault([Fault::Cut(1 << 20)]);
        let folder = Folder::new();
        let (mut engine, item) = fetch(&server, &folder, "file.bin");
        let what = format!("{ranges} {chunked} {item:?}");
        assert_eq!(item.state, ItemState::WebPage, "{what}");
        assert!(item.done > 0, "{what}");
        let temp = folder.out().join("file.bin.fmdl");
        let kept = fs::read(&temp).unwrap();
        let done = item.done as usize;
        assert!(kept[..done] == data[..done], "{what}");
        // 按了「繼續」網站還是給登入頁：再停下來，不接上、不蓋掉、不說「換過了」。
        for _ in 0..2 {
            engine.send(Command::Resume { id: "a".into() });
            engine.until("開始", |i| i.state == ItemState::Running);
            let again = engine.until("停下來", asked_or_finished);
            assert_eq!(again.state, ItemState::WebPage, "{what} {again:?}");
            assert_eq!(fs::read(&temp).unwrap(), kept, "{what}");
            assert!(!folder.names().contains(&"file.bin".to_string()), "{what}");
        }
        server.edit(|s| *s = good);
        engine.send(Command::Resume { id: "a".into() });
        let item = engine.until("完成", finished);
        assert_eq!(item.state, ItemState::Done, "{item:?}");
        assert!(fs::read(item.file.unwrap()).unwrap() == data);
    }
}

/// 壓縮過的登入頁也是網頁，不說成壓縮錯誤。
#[test]
fn a_compressed_login_page_is_still_a_web_page() {
    let mut site = page(100);
    site.extra.push("Content-Encoding: gzip".into());
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, "file.zip");
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
}

/// 還沒下載任何東西時答應存網頁：伺服器硬要壓縮也存得下來，而且只問一次。
#[test]
fn a_compressed_page_can_be_saved_on_purpose() {
    let text = b"<html>hello</html>".repeat(5000);
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(&text).unwrap();
    let packed = packed.finish().unwrap();
    // (能分段, 中途斷一次)
    for (ranges, cut) in [(true, false), (false, false), (false, true)] {
        let mut site = page(0);
        site.data = Arc::new(packed.clone());
        site.ranges = ranges;
        site.extra.push("Content-Encoding: gzip".into());
        let server = Server::start(site);
        let folder = Folder::new();
        let (mut engine, item) = fetch(&server, &folder, "file.zip");
        assert_eq!(item.state, ItemState::WebPage, "{item:?}");
        if cut {
            server.fault([Fault::Cut(packed.len() / 2)]);
        }
        engine.send(Command::Resume { id: "a".into() });
        engine.until("開始", |i| i.state == ItemState::Running);
        let done = engine.until("停下來", asked_or_finished);
        assert_eq!(done.state, ItemState::Done, "{ranges} {cut} {done:?}");
        assert!(fs::read(done.file.unwrap()).unwrap() == text);
    }
}

/// 同意過的網頁下載失敗後「重新下載」不再問。
#[test]
fn a_page_agreed_to_is_not_asked_again_on_restart() {
    let server = Server::start(page(100));
    let folder = Folder::new();
    let (mut engine, _) = fetch(&server, &folder, "file.zip");
    server.fault([Fault::Status(404, None)]);
    engine.send(Command::Resume { id: "a".into() });
    engine.until("失敗", |i| matches!(i.state, ItemState::Failed { .. }));
    engine.send(Command::Restart { id: "a".into() });
    engine.until("開始", |i| i.state == ItemState::Running);
    let done = engine.until("停下來", asked_or_finished);
    assert_eq!(done.state, ItemState::Done, "{done:?}");
}

/// 轉到自己名稱的網頁不問；轉到登入頁要問。
#[test]
fn a_redirect_to_its_own_page_is_not_asked_about() {
    for (to, asked) in [("/pages/start.html", false), ("/pages/login.html", true)] {
        let mut site = page(100);
        site.redirect = Some(to.into());
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, "start");
        assert_eq!(item.state == ItemState::WebPage, asked, "{to}：{item:?}");
    }
}

/// 等網路的時候暫停、取消、關掉程式都立刻有效。
#[test]
fn waiting_for_the_network_can_be_paused_cancelled_and_closed() {
    for what in ["pause", "cancel", "close"] {
        let data = payload(2 << 20);
        let server = slow_site(&data);
        let folder = Folder::new();
        let (mut engine, network) = flaky(&folder, 0);
        let new = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(1));
        engine.send(Command::Start(new));
        engine.until("有進度", |i| i.done > 100_000);
        network.down.store(true, Ordering::SeqCst);
        engine.until("等網路", waiting_for_network);
        let asked = Instant::now();
        match what {
            "pause" => {
                engine.send(Command::Pause { id: "a".into() });
                engine.until("暫停", |i| i.state == ItemState::Paused);
                assert!(folder.names().contains(&"f.bin.fmdl".to_string()));
            }
            "cancel" => {
                engine.send(Command::Cancel { id: "a".into() });
                let removed = fm_core::download::Event::Removed { id: "a".into() };
                while engine.events.recv_timeout(Duration::from_secs(5)).unwrap() != removed {}
                assert!(folder.names().is_empty(), "{:?}", folder.names());
            }
            _ => {
                engine.close();
                let mut next = Harness::start(folder.state());
                next.send(Command::List);
                let item = next.until("清單", |_| true);
                assert_eq!(item.state, ItemState::Paused);
                assert!(item.done > 0);
            }
        }
        assert!(asked.elapsed() < Duration::from_secs(2), "{what}");
    }
}

fn gzip(text: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(text).unwrap();
    packed.finish().unwrap()
}

/// 不分段、壓縮過的網頁，已經停在「照樣存」那一問。
fn asked_about_a_compressed_page(text: &[u8], disk: Arc<dyn Disk>) -> (Server, Folder, Harness) {
    let mut site = page(0);
    site.data = Arc::new(gzip(text));
    site.ranges = false;
    site.extra.push("Content-Encoding: gzip".into());
    let server = Server::start(site);
    let folder = Folder::new();
    let mut engine = Harness::with(folder.state(), disk, tuning());
    let new = new_download("a", server.url("file.zip"), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    let item = engine.settled();
    assert_eq!(item.state, ItemState::WebPage, "{item:?}");
    (server, folder, engine)
}

fn save_anyway(engine: &mut Harness) -> Item {
    engine.send(Command::Resume { id: "a".into() });
    engine.until("開始", |i| i.state == ItemState::Running);
    engine.until("停下來", asked_or_finished)
}

/// 重試拿到壓縮過的錯誤頁：先看狀態碼，不當成 200 存，也不說「換過了」。
#[test]
fn a_compressed_error_page_on_retry_is_an_error() {
    let text = b"<html>hello</html>".repeat(5000);
    for code in [404, 500, 503] {
        let (server, folder, mut engine) = asked_about_a_compressed_page(&text, Arc::new(RealDisk));
        let half = gzip(&text).len() / 2;
        server.fault([Fault::Cut(half), Fault::Code(code)]);
        let item = save_anyway(&mut engine);
        if code == 404 {
            assert!(
                matches!(&item.state, ItemState::Failed { message } if message.contains("404")),
                "{item:?}"
            );
            assert!(!folder.names().contains(&"file.zip".to_string()));
        } else {
            assert_eq!(item.state, ItemState::Done, "{code} {item:?}");
            assert!(fs::read(item.file.unwrap()).unwrap() == text);
            assert_eq!(server.count(), 4, "{code}：錯誤頁之後要再要一次");
        }
    }
}

/// 寫多少、剩餘空間就少多少。
struct Shrinking(AtomicU64);

impl Disk for Shrinking {
    fn free_space(&self, _: &Path) -> io::Result<u64> {
        Ok(self.0.load(Ordering::SeqCst))
    }

    fn write_at(&self, file: &fs::File, offset: u64, data: &[u8]) -> io::Result<()> {
        let _ = self
            .0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |free| {
                Some(free.saturating_sub(data.len() as u64))
            });
        RealDisk.write_at(file, offset, data)
    }
}

fn failed_with(item: &Item, words: &str) -> bool {
    matches!(&item.state, ItemState::Failed { message } if message.contains(words))
}

/// 解壓到一半空間不夠（或寫入回磁碟已滿）：停下來、暫存檔清掉；空出來再按「繼續」。
#[test]
fn running_out_of_room_while_unpacking_leaves_nothing() {
    let text = vec![b'a'; 4 << 20];
    let shrinking = Arc::new(Shrinking(AtomicU64::new(3 << 20)));
    let small = Arc::new(SmallDisk {
        room: AtomicU64::new(1 << 20),
        free: u64::MAX,
    });
    let disks: [(Arc<dyn Disk>, &AtomicU64); 2] = [
        (shrinking.clone(), &shrinking.0),
        (small.clone(), &small.room),
    ];
    for (disk, room) in disks {
        let (_server, folder, mut engine) = asked_about_a_compressed_page(&text, disk);
        let item = save_anyway(&mut engine);
        assert!(failed_with(&item, "空間不夠"), "{item:?}");
        assert_eq!(item.done, 0);
        assert!(folder.names().is_empty(), "{:?}", folder.names());
        room.store(u64::MAX, Ordering::SeqCst);
        let item = save_anyway(&mut engine);
        assert_eq!(item.state, ItemState::Done, "{item:?}");
        assert!(fs::read(item.file.unwrap()).unwrap() == text);
    }
}

#[test]
fn a_page_that_unpacks_past_200_mb_is_stopped() {
    let text = vec![0u8; (200 << 20) + 1];
    let (_server, folder, mut engine) = asked_about_a_compressed_page(&text, Arc::new(RealDisk));
    let item = save_anyway(&mut engine);
    assert!(failed_with(&item, "200 MB"), "{item:?}");
    assert!(folder.names().is_empty(), "{:?}", folder.names());
}

/// gzip 標頭遲遲不來：暫停、取消、關窗照樣立刻有效。
#[test]
fn a_late_gzip_header_does_not_hold_up_stopping() {
    for what in ["pause", "cancel", "close"] {
        let (server, folder, mut engine) =
            asked_about_a_compressed_page(b"<html></html>", Arc::new(RealDisk));
        server.fault([Fault::Stall]);
        engine.send(Command::Resume { id: "a".into() });
        engine.until("開始", |i| i.state == ItemState::Running);
        let until = Instant::now() + Duration::from_secs(10);
        while server.count() < 2 && Instant::now() < until {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(300));
        let asked = Instant::now();
        match what {
            "pause" => {
                engine.send(Command::Pause { id: "a".into() });
                engine.until("暫停", |i| i.state == ItemState::Paused);
            }
            "cancel" => {
                engine.send(Command::Cancel { id: "a".into() });
                let removed = fm_core::download::Event::Removed { id: "a".into() };
                while engine.events.recv_timeout(Duration::from_secs(5)).unwrap() != removed {}
                assert!(folder.names().is_empty(), "{:?}", folder.names());
            }
            _ => engine.close(),
        }
        assert!(asked.elapsed() < Duration::from_secs(2), "{what}");
    }
}

/// 一個位元組都沒收到、或收到一半就關掉（沒有大小可對）：不算完整，重新要。
#[test]
fn a_cut_off_compressed_page_is_never_complete() {
    let text = b"<html>hello</html>".repeat(5000);
    for cut in [0, gzip(&text).len() / 2, gzip(&text).len() - 1] {
        let (server, _folder, mut engine) =
            asked_about_a_compressed_page(&text, Arc::new(RealDisk));
        server.edit(|s| s.send_length = false);
        server.fault([Fault::Cut(cut)]);
        let item = save_anyway(&mut engine);
        assert_eq!(item.state, ItemState::Done, "{cut} {item:?}");
        assert!(fs::read(item.file.unwrap()).unwrap() == text, "{cut}");
        assert_eq!(server.count(), 3, "{cut}");
    }
}
