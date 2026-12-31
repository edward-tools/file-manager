//! 引擎的情境：分段、不支援分段、重試、換檔、磁碟滿、假檔名、暫停與取消。
#![cfg(windows)]

mod common;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use common::*;
use fm_core::download::{Command, Connections, Event, Item, ItemState};
use fm_dl::disk::{Disk, RealDisk, Volume};
use sha2::{Digest, Sha256};

const SIZE: usize = 2 << 20;
const FOUR: Connections = Connections::Fixed(4);

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 從頭下載一次到停下來。
fn fetch(server: &Server, folder: &Folder, n: Connections) -> (Harness, Item) {
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("file.bin"), folder, n);
    engine.send(Command::Start(new));
    let item = engine.settled();
    (engine, item)
}

fn message(item: &Item) -> &str {
    match &item.state {
        ItemState::Failed { message } => message,
        other => panic!("應該失敗，卻是 {other:?}（{:?}）", item.note),
    }
}

fn assert_done(item: &Item, data: &[u8]) {
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    let file = item.file.as_ref().unwrap();
    assert!(fs::read(file).unwrap() == data, "內容不同");
}

/// 沒有完成時，資料夾裡不可以出現看起來完整的檔案。
fn assert_no_final_file(folder: &Folder) {
    for name in folder.names() {
        assert!(
            name.ends_with(".fmdl") || name.ends_with(".fmdl.json"),
            "{name}"
        );
    }
}

#[test]
fn segmented_download_matches_and_is_marked() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let mut new = new_download("a", server.url("file.bin?token=secret"), &folder, FOUR);
    new.sha256 = Some(sha(&data).to_uppercase());
    engine.send(Command::Start(new));
    let item = engine.settled();
    assert_done(&item, &data);
    assert!(item.plain && !item.single);
    assert_eq!(folder.names(), ["file.bin"]);
    let zone = fs::read_to_string(folder.out().join("file.bin:Zone.Identifier")).unwrap();
    assert!(zone.contains("ZoneId=3"));
    // 只留到主機名稱：沒有埠號、路徑、查詢字串。
    assert!(zone.contains("HostUrl=http://127.0.0.1/"), "{zone}");
    assert!(!zone.contains("secret"));
    engine.close();
    // 完成後紀錄不留網址。
    let record = fs::read_to_string(folder.state().join("downloads.json")).unwrap();
    assert!(!record.contains("secret"), "{record}");
    let requests = server.requests.lock().unwrap().join("\n").to_lowercase();
    assert!(requests.contains("user-agent: fm-dl/0.1"));
    assert!(!requests.contains("cookie:") && !requests.contains("authorization:"));
    if let Ok(user) = std::env::var("COMPUTERNAME") {
        assert!(!requests.contains(&user.to_lowercase()));
    }
}

#[test]
fn same_name_is_never_overwritten() {
    let server = Server::start(Site::new(payload(1000)));
    let folder = Folder::new();
    fs::write(folder.out().join("file.bin"), "mine").unwrap();
    fs::write(folder.out().join("file.bin.fmdl"), "also mine").unwrap();
    fs::create_dir(folder.out().join("file (1).bin")).unwrap();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &payload(1000));
    assert_eq!(item.name, "file (2).bin");
    assert_eq!(fs::read(folder.out().join("file.bin")).unwrap(), b"mine");
    let other = fs::read(folder.out().join("file.bin.fmdl")).unwrap();
    assert_eq!(other, b"also mine");
}

#[test]
fn no_range_support_uses_one_connection() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    site.ranges = false;
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &data);
    assert!(item.single);
    assert_eq!(server.count(), 1);
}

#[test]
fn weak_or_missing_validators_mean_one_connection() {
    for (etag, modified) in [(Some("W/\"v1\""), None), (None, None), (None, Some(DATE))] {
        let data = payload(SIZE);
        let mut site = Site::new(data.clone());
        site.etag = etag.map(String::from);
        site.modified = modified.map(String::from);
        let server = Server::start(site);
        let folder = Folder::new();
        server.fault([Fault::Cut(300_000)]);
        let (_engine, item) = fetch(&server, &folder, FOUR);
        assert_done(&item, &data);
        assert!(item.single, "{etag:?} {modified:?}");
        assert_eq!(server.count(), 2);
        let retried = server.requests.lock().unwrap()[1].to_lowercase();
        assert!(!retried.contains("range:"), "{retried}");
    }
}

/// 只能單一連線的網站：第一次傳到一半斷線，重抓時已經是另一版。
fn swapped_on_retry(first: Site, second: Site, cut: bool) {
    let (old, new) = (first.data.clone(), second.data.clone());
    let mut site = first;
    site.next = Some(Box::new(second));
    let server = Server::start(site);
    let folder = Folder::new();
    if cut {
        server.fault([Fault::Cut(300_000)]);
    }
    let (mut engine, item) = fetch(&server, &folder, FOUR);
    let done = match item.state {
        ItemState::Done => item,
        ItemState::Changed => {
            assert_no_final_file(&folder);
            engine.send(Command::Restart {
                id: item.id.clone(),
            });
            engine.until("done", |i| i.state == ItemState::Done)
        }
        other => panic!("{other:?}"),
    };
    let got = fs::read(done.file.unwrap()).unwrap();
    assert!(
        got == *old || got == *new,
        "混合或截短：{} 位元組（舊 {}、新 {}）",
        got.len(),
        old.len(),
        new.len()
    );
}

fn unvalidated(data: Vec<u8>) -> Site {
    let mut site = Site::new(data);
    site.etag = None;
    site.modified = None;
    site.ranges = false;
    site
}

fn other_payload(len: usize) -> Vec<u8> {
    payload(len).iter().map(|b| !b).collect()
}

#[test]
fn a_single_connection_never_keeps_the_old_length() {
    for len in [SIZE + 100_000, SIZE - 100_000, SIZE] {
        swapped_on_retry(
            unvalidated(payload(SIZE)),
            unvalidated(other_payload(len)),
            true,
        );
    }
}

#[test]
fn a_length_that_appears_or_disappears_is_a_change() {
    let mut without = unvalidated(other_payload(SIZE + 100_000));
    without.send_length = false;
    swapped_on_retry(unvalidated(payload(SIZE)), without, true);
    // 第一次是分塊傳到一半斷掉（沒有長度），第二次給了長度。
    let mut chunked = unvalidated(payload(SIZE));
    chunked.chunked = true;
    chunked.truncate_chunks = true;
    swapped_on_retry(chunked.clone(), unvalidated(other_payload(SIZE)), false);
    // 分塊之後變成沒長度也沒結尾：斷了看不出來，不能收。
    let mut open = unvalidated(other_payload(SIZE));
    open.send_length = false;
    swapped_on_retry(chunked, open, false);
}

#[test]
fn old_last_modified_is_enough_to_segment() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    site.etag = None;
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &data);
    assert!(!item.single);
    assert!(server.count() >= 4);
}

#[test]
fn disconnects_and_server_errors_are_retried() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    server.fault([
        Fault::Status(503, Some("0".into())),
        Fault::Status(500, None),
        Fault::Cut(100_000),
        Fault::Cut(10),
        Fault::Status(503, None),
    ]);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &data);
}

#[test]
fn gives_up_after_five_retries() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.fault((0..20).map(|_| Fault::Status(500, None)));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert!(message(&item).contains("500"));
    assert_eq!(server.count(), 6);
    assert!(folder.names().is_empty());
}

#[test]
fn a_failed_download_can_be_resumed_or_restarted() {
    for restart in [false, true] {
        let data = payload(SIZE);
        let server = Server::start(Site::new(data.clone()));
        server.fault([Fault::Cut(300_000), Fault::Status(404, None)]);
        let folder = Folder::new();
        let (mut engine, item) = fetch(&server, &folder, Connections::Fixed(1));
        assert!(message(&item).contains("404"));
        let id = item.id;
        engine.send(if restart {
            Command::Restart { id }
        } else {
            Command::Resume { id }
        });
        let item = engine.until("done", |i| i.state == ItemState::Done);
        assert_done(&item, &data);
        assert_eq!(folder.names(), ["file.bin"]);
        let last = server.requests.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.contains("If-Range"), !restart, "{last}");
    }
}

#[test]
fn too_many_requests_waits_for_retry_after() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    server.fault([Fault::None, Fault::Status(429, Some("1".into()))]);
    let folder = Folder::new();
    let started = std::time::Instant::now();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &data);
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[test]
fn a_long_retry_after_shows_waiting_and_can_pause() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.fault([Fault::Status(429, Some("300".into()))]);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    engine.send(Command::Start(new_download(
        "a",
        server.url("f"),
        &folder,
        FOUR,
    )));
    engine.until("waiting", |i| {
        i.state
            == ItemState::Waiting {
                offline: false,
                seconds: 300,
                attempt: 0,
            }
    });
    engine.send(Command::Pause { id: "a".into() });
    assert_eq!(engine.settled().state, ItemState::Paused);
}

/// 別條正在收的時候多的連線被 403 擋或直接關掉：是限制連線數，少開幾條下完。
#[test]
fn extra_connections_refused_are_a_limit_not_a_failure() {
    for fault in [Fault::Status(403, None), Fault::Drop] {
        let data = payload(SIZE);
        let mut site = Site::new(data.clone());
        site.rate = Some(1 << 20);
        let server = Server::start(site);
        server.fault([Fault::None, fault.clone(), fault.clone(), fault.clone()]);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, FOUR);
        assert_done(&item, &data);
    }
}

/// 中途開始一律 403（網址過期）：收得到的收完就停，照原本的說法。
#[test]
fn a_link_that_expires_midway_still_fails() {
    let mut site = Site::new(payload(SIZE));
    site.rate = Some(2 << 20);
    let server = Server::start(site);
    let refusals = (0..200).map(|_| Fault::Status(403, None));
    server.fault([Fault::None].into_iter().chain(refusals));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_eq!(message(&item), "伺服器拒絕（403）。");
    assert_no_final_file(&folder);
}

#[test]
fn a_refusal_of_the_first_request_stops_at_once() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.fault([Fault::Status(403, None)]);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_eq!(message(&item), "伺服器拒絕（403）。");
    assert_eq!(server.count(), 1);
}

#[test]
fn client_errors_stop_at_once() {
    let server = Server::start(Site::new(payload(100)));
    server.fault([Fault::Status(404, None)]);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert!(message(&item).contains("404"));
    assert_eq!(server.count(), 1);
    assert!(folder.names().is_empty());
}

#[test]
fn whole_file_or_wrong_range_for_a_piece_is_never_written() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    server.fault([Fault::None, Fault::Whole, Fault::WrongRange, Fault::Whole]);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &data);
}

#[test]
fn only_wrong_answers_end_in_failure() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.fault([Fault::None]);
    server.fault((0..60).map(|_| Fault::WrongRange));
    server.edit(|s| s.rate = Some(200_000));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert!(message(&item).contains("區間"), "{item:?}");
    assert_no_final_file(&folder);
}

/// 下載到一部分就暫停。
fn paused(server: &Server, folder: &Folder) -> Harness {
    server.edit(|s| s.rate = Some(300_000));
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("file.bin"), folder, FOUR);
    engine.send(Command::Start(new));
    engine.until("一部分", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    let item = engine.settled();
    assert_eq!(item.state, ItemState::Paused);
    let names = folder.names();
    assert!(names.contains(&"file.bin.fmdl".to_string()));
    assert!(names.contains(&"file.bin.fmdl.json".to_string()));
    server.edit(|s| s.rate = None);
    engine
}

fn resume(engine: &mut Harness) -> Item {
    engine.send(Command::Resume { id: "a".into() });
    engine.until("結果", |i| {
        matches!(
            i.state,
            ItemState::Done | ItemState::Failed { .. } | ItemState::Changed
        )
    })
}

#[test]
fn pause_then_resume_only_fetches_the_rest() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let mut engine = paused(&server, &folder);
    let before = server.count();
    assert_done(&resume(&mut engine), &data);
    let first = server.requests.lock().unwrap()[before].to_lowercase();
    assert!(first.contains("if-range: \"v1\""), "{first}");
    assert!(!first.contains("bytes=0-"), "{first}");
}

#[test]
fn closing_and_reopening_keeps_it_paused_until_asked() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    paused(&server, &folder).close();
    let requests = server.count();
    let mut engine = Harness::start(folder.state());
    engine.send(Command::List);
    assert_eq!(engine.settled().state, ItemState::Paused);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.count(), requests, "不可以自動繼續");
    assert_done(&resume(&mut engine), &data);
}

fn swapped(site: &mut Site) {
    site.data = Arc::new(payload(SIZE + 100));
    site.etag = Some("\"v2\"".into());
}

#[test]
fn a_replaced_file_is_never_mixed() {
    for honor in [true, false] {
        let server = Server::start(Site::new(payload(SIZE)));
        let folder = Folder::new();
        let mut engine = paused(&server, &folder);
        server.edit(swapped);
        server.edit(|s| s.honor_if_range = honor);
        assert_eq!(resume(&mut engine).state, ItemState::Changed, "{honor}");
        assert_no_final_file(&folder);
        engine.send(Command::Restart { id: "a".into() });
        let item = engine.until("done", |i| i.state == ItemState::Done);
        assert_done(&item, &payload(SIZE + 100));
        assert_eq!(folder.names(), ["file.bin"]);
    }
}

#[test]
fn replaced_during_the_download() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.edit(|s| s.rate = Some(400_000));
    // 有一條會中途斷線，重連時伺服器上已經是新檔。
    server.fault([Fault::None, Fault::Cut(300_000)]);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("file.bin"), &folder, FOUR);
    engine.send(Command::Start(new));
    engine.until("一部分", |i| i.done > 100_000);
    server.edit(swapped);
    assert_eq!(engine.settled().state, ItemState::Changed);
    assert_no_final_file(&folder);
}

#[test]
fn cancel_removes_only_its_own_temporary_files() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    fs::write(folder.out().join("keep.txt"), "keep").unwrap();
    let mut engine = paused(&server, &folder);
    engine.send(Command::Cancel { id: "a".into() });
    engine.send(Command::List);
    std::thread::sleep(Duration::from_millis(200));
    engine.close();
    assert_eq!(folder.names(), ["keep.txt"]);
}

#[test]
fn cancel_while_running() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.edit(|s| s.rate = Some(200_000));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("f"), &folder, FOUR);
    engine.send(Command::Start(new));
    engine.until("一部分", |i| i.done > 0);
    engine.send(Command::Cancel { id: "a".into() });
    loop {
        let event = engine.events.recv_timeout(Duration::from_secs(10)).unwrap();
        if matches!(event, fm_core::download::Event::Removed { .. }) {
            break;
        }
    }
    assert!(folder.names().is_empty());
}

#[test]
fn a_truncated_temporary_file_is_downloaded_again() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let mut engine = paused(&server, &folder);
    let temp = folder.out().join("file.bin.fmdl");
    let file = fs::OpenOptions::new().write(true).open(temp).unwrap();
    file.set_len(10).unwrap();
    drop(file);
    let before = server.count();
    assert_done(&resume(&mut engine), &data);
    let first = server.requests.lock().unwrap()[before].to_lowercase();
    assert!(first.contains("bytes=0-"), "{first}");
}

#[test]
fn a_swapped_temporary_file_is_left_alone() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let mut engine = paused(&server, &folder);
    let temp = folder.out().join("file.bin.fmdl");
    fs::rename(&temp, folder.out().join("moved")).unwrap();
    fs::write(&temp, "someone else's").unwrap();
    assert!(message(&resume(&mut engine)).contains("換掉"));
    engine.send(Command::Cancel { id: "a".into() });
    engine.close();
    assert_eq!(fs::read(&temp).unwrap(), b"someone else's");
}

#[test]
fn wrong_sha256_keeps_the_temporary_name() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let mut new = new_download("a", server.url("f"), &folder, FOUR);
    new.sha256 = Some("0".repeat(64));
    engine.send(Command::Start(new));
    let item = engine.settled();
    assert!(message(&item).contains("SHA-256"));
    assert_eq!(folder.names(), ["f.fmdl", "f.fmdl.json"]);
    let before = server.count();
    message(&resume(&mut engine));
    let again = server.requests.lock().unwrap()[before].to_lowercase();
    assert!(again.contains("bytes=0-"), "要從頭下載：{again}");
}

#[test]
fn short_body_is_not_accepted() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.edit(|s| {
        s.ranges = false;
    });
    server.fault((0..10).map(|_| Fault::Cut(1000)));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert!(message(&item).contains("重試"), "{item:?}");
    assert_no_final_file(&folder);
}

#[test]
fn chunked_and_sizeless_responses() {
    let data = payload(SIZE);
    for (chunked, noted) in [(true, false), (false, true)] {
        let mut site = Site::new(data.clone());
        site.ranges = false;
        site.chunked = chunked;
        site.send_length = false;
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, FOUR);
        assert_done(&item, &data);
        let note = item.note.unwrap_or_default();
        assert_eq!(note.contains("無法確認完整"), noted, "{chunked}: {note}");
    }
}

#[test]
fn truncated_chunked_response_is_not_accepted() {
    let mut site = Site::new(payload(SIZE));
    site.ranges = false;
    site.chunked = true;
    site.truncate_chunks = true;
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    message(&item);
    assert_no_final_file(&folder);
}

#[test]
fn compressed_answers_are_refused() {
    let mut site = Site::new(payload(100));
    site.extra = vec!["Content-Encoding: gzip".into()];
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert!(message(&item).contains("壓縮"));
    assert!(folder.names().is_empty());
}

#[test]
fn empty_file() {
    let server = Server::start(Site::new(Vec::new()));
    let folder = Folder::new();
    let (_engine, item) = fetch(&server, &folder, FOUR);
    assert_done(&item, &[]);
}

#[test]
fn redirects_are_followed_and_name_the_file() {
    let data = payload(1000);
    let mut site = Site::new(data.clone());
    site.redirect = Some("/moved/%E4%B8%AD.bin".into());
    let server = Server::start(site);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("start"), &folder, FOUR);
    engine.send(Command::Start(new));
    let item = engine.settled();
    assert_done(&item, &data);
    assert_eq!(item.name, "中.bin");
}

#[test]
fn hostile_file_names_stay_in_the_folder() {
    let long = "長".repeat(400);
    let cases = [
        (r#"attachment; filename="..\..\x""#.to_string(), "x"),
        (r#"attachment; filename="C:\x""#.into(), "x"),
        ("attachment; filename=CON".into(), "_CON"),
        ("attachment; filename=a:b".into(), "a_b"),
        ("attachment; filename=\"dot. . \"".into(), "dot"),
        ("attachment; filename*=UTF-8''a%01b".into(), "a_b"),
        (
            "attachment; filename*=UTF-8''x%E2%80%AEfdp.exe".into(),
            "xfdp.exe",
        ),
        (
            "attachment; filename*=UTF-8''..%2F..%5C..%2Fup".into(),
            "up",
        ),
        ("attachment; filename=\"..\"".into(), "file.bin"),
        (format!("attachment; filename=\"{long}.txt\""), ".txt"),
    ];
    for (header, expected) in cases {
        let mut site = Site::new(payload(10));
        site.disposition = Some(header.clone());
        let server = Server::start(site);
        let folder = Folder::new();
        let (_engine, item) = fetch(&server, &folder, FOUR);
        assert_eq!(item.state, ItemState::Done, "{header}: {item:?}");
        let file = item.file.unwrap();
        assert_eq!(file.parent().unwrap(), folder.out(), "{header}");
        assert_eq!(folder.names().len(), 1, "{header}");
        assert!(item.name.ends_with(expected), "{header}: {}", item.name);
        // 資料夾外面什麼都沒有多出來。
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2, "{header}");
    }
}

#[test]
fn full_disk_pauses_and_resumes_later() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let disk = Arc::new(SmallDisk {
        room: AtomicU64::new(700_000),
        free: 1 << 40,
    });
    let mut engine = Harness::with(folder.state(), disk.clone(), tuning());
    let new = new_download("a", server.url("file.bin"), &folder, FOUR);
    engine.send(Command::Start(new));
    let item = engine.settled();
    assert_eq!(item.state, ItemState::Paused, "{item:?}");
    assert!(item.note.unwrap().contains("磁碟已滿"));
    assert_no_final_file(&folder);
    disk.room.store(u64::MAX, Ordering::SeqCst);
    assert_done(&resume(&mut engine), &data);
}

#[test]
fn not_enough_space_does_not_start() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let disk = Arc::new(SmallDisk {
        room: AtomicU64::new(u64::MAX),
        free: 1000,
    });
    let mut engine = Harness::with(folder.state(), disk, tuning());
    let new = new_download("a", server.url("f"), &folder, FOUR);
    engine.send(Command::Start(new));
    assert!(message(&engine.settled()).contains("空間不足"));
    assert!(folder.names().is_empty());
}

#[test]
fn bad_requests_are_refused_without_connecting() {
    let server = Server::start(Site::new(payload(10)));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let port = server.port;
    let urls = [
        "ftp://127.0.0.1/x".to_string(),
        format!("http://me:pw@127.0.0.1:{port}/x"),
    ];
    for (n, url) in urls.into_iter().enumerate() {
        let new = new_download(&n.to_string(), url, &folder, FOUR);
        engine.send(Command::Start(new));
        message(&engine.settled());
    }
    let mut new = new_download("s", server.url("x"), &folder, FOUR);
    new.sha256 = Some("abc".into());
    engine.send(Command::Start(new));
    message(&engine.settled());
    let mut new = new_download("u", server.url("x"), &folder, FOUR);
    new.folder = r"\\127.0.0.1\C$\Windows\Temp".into();
    engine.send(Command::Start(new));
    message(&engine.settled());
    assert_eq!(server.count(), 0);
}

#[test]
fn queue_limit_and_speed_limit() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    engine.send(Command::Limits {
        bytes_per_second: 2 << 20,
        parallel: 1,
    });
    let started = std::time::Instant::now();
    for id in ["a", "b"] {
        let new = new_download(id, server.url(id), &folder, FOUR);
        engine.send(Command::Start(new));
    }
    engine.until("b 排隊", |i| i.id == "b" && i.state == ItemState::Queued);
    engine.until("b 完成", |i| i.id == "b" && i.state == ItemState::Done);
    assert!(started.elapsed() >= Duration::from_millis(1500));
    assert_eq!(folder.names(), ["a", "b"]);
}

#[test]
fn progress_is_not_flooded() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.edit(|s| s.rate = Some(200_000));
    let folder = Folder::new();
    let started = std::time::Instant::now();
    let (engine, item) = fetch(&server, &folder, FOUR);
    assert_eq!(item.state, ItemState::Done);
    let most = started.elapsed().as_secs_f64() * 4.0 + 8.0;
    assert!((engine.seen.len() as f64) <= most, "{}", engine.seen.len());
}

/// 引擎對每個「繼續」「重新下載」都要回這一項的現況，畫面那一端才知道還要不要等它。
#[test]
fn every_resume_and_restart_is_answered() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let answer = |engine: &mut Harness, command: Command, id: &str| {
        // 先把已經到的事件清掉，接下來收到的才算回覆。
        while engine.events.try_recv().is_ok() {}
        engine.send(command);
        loop {
            match engine.events.recv_timeout(Duration::from_millis(1500)) {
                Ok(Event::Item(item)) if item.id == id => return item,
                Ok(_) => {}
                Err(_) => panic!("{id} 沒有回覆"),
            }
        }
    };
    let bad = new_download("bad", "ftp://127.0.0.1/a".into(), &folder, FOUR);
    engine.send(Command::Start(bad));
    let item = engine.settled();
    assert!(!item.retryable);
    let id = || "bad".to_owned();
    for command in [Command::Resume { id: id() }, Command::Restart { id: id() }] {
        let item = answer(&mut engine, command, "bad");
        assert!(matches!(item.state, ItemState::Failed { .. }));
        assert!(!item.retryable);
    }
    // 下載中的也要回（等到資料在流、不再有狀態變化以外的情況）。
    let good = new_download("a", server.url("f.bin"), &folder, Connections::Fixed(1));
    engine.send(Command::Start(good));
    engine.until("開始收資料", |i| i.done > 0);
    server.edit(|s| s.rate = Some(1));
    let id = || "a".to_owned();
    for command in [Command::Resume { id: id() }, Command::Restart { id: id() }] {
        let item = answer(&mut engine, command, "a");
        assert_eq!(item.state, ItemState::Running);
        assert!(item.retryable);
    }
    engine.send(Command::Cancel { id: id() });
}

/// 模擬隨身碟、記憶卡的檔案系統能力（實際寫在系統暫存資料夾裡）。
struct Card {
    volume: Volume,
    /// 寫來源標記會不會失敗。
    mark_fails: bool,
}

impl Disk for Card {
    fn free_space(&self, _: &std::path::Path) -> std::io::Result<u64> {
        Ok(1 << 40)
    }

    fn volume(&self, _: &std::path::Path) -> std::io::Result<Volume> {
        Ok(self.volume)
    }

    fn mark(&self, path: &std::path::Path, origin: &str) -> std::io::Result<()> {
        // 不支援資料流的磁碟開 `檔名:Zone.Identifier` 會回「名稱不正確」。
        if self.mark_fails {
            return Err(std::io::Error::from_raw_os_error(123));
        }
        RealDisk.mark(path, origin)
    }
}

fn card(system: &str, streams: bool, mark_fails: bool) -> Card {
    let flags = if streams { 0x0004_0000 } else { 0 };
    Card {
        volume: Volume::new(system, flags),
        mark_fails,
    }
}

fn start_on(card: Card, folder: &Folder, url: String, n: Connections) -> (Harness, Item) {
    let mut engine = Harness::with(folder.state(), Arc::new(card), tuning());
    engine.send(Command::Start(new_download("a", url, folder, n)));
    let item = engine.settled();
    (engine, item)
}

fn mark_of(item: &Item) -> std::io::Result<String> {
    let mut path = item.file.clone().unwrap().into_os_string();
    path.push(":Zone.Identifier");
    fs::read_to_string(path)
}

#[test]
fn a_volume_without_streams_still_gets_the_file_and_says_so() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let disk = card("exFAT", false, true);
    let (_engine, item) = start_on(disk, &folder, server.url("file.bin"), FOUR);
    assert_done(&item, &data);
    let note = item.note.clone().unwrap_or_default();
    assert!(note.contains("存不了「來自網際網路」"), "{note}");
    assert!(mark_of(&item).is_err());
    assert_eq!(folder.names(), ["file.bin"]);
}

#[test]
fn both_notes_are_kept_when_the_size_is_unknown() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    (site.ranges, site.send_length) = (false, false);
    let server = Server::start(site);
    let folder = Folder::new();
    let disk = card("FAT32", false, true);
    let (_engine, item) = start_on(disk, &folder, server.url("file.bin"), FOUR);
    assert_done(&item, &data);
    let note = item.note.clone().unwrap_or_default();
    assert!(note.contains("無法確認完整"), "{note}");
    assert!(note.contains("來源標記"), "{note}");
}

#[test]
fn a_paused_download_resumes_on_a_volume_without_streams() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    site.rate = Some(300_000);
    let server = Server::start(site);
    let folder = Folder::new();
    let disk = Arc::new(card("exFAT", false, true));
    let mut engine = Harness::with(folder.state(), disk, tuning());
    let new = new_download("a", server.url("file.bin"), &folder, FOUR);
    engine.send(Command::Start(new));
    engine.until("收到一些", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    assert_eq!(engine.settled().state, ItemState::Paused);
    server.edit(|s| s.rate = None);
    let item = resume(&mut engine);
    assert_done(&item, &data);
    assert!(item.note.unwrap_or_default().contains("來源標記"));
}

#[test]
fn a_marking_failure_on_a_volume_with_streams_keeps_the_temporary_name() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let disk = card("NTFS", true, true);
    let (_engine, item) = start_on(disk, &folder, server.url("file.bin"), FOUR);
    assert!(message(&item).contains("沒辦法標記"), "{item:?}");
    assert_no_final_file(&folder);
}

#[test]
fn a_volume_with_streams_is_marked_without_a_note() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let disk = card("ReFS", true, false);
    let (_engine, item) = start_on(disk, &folder, server.url("file.bin"), FOUR);
    assert_done(&item, &data);
    assert_eq!(item.note, None);
    assert!(mark_of(&item).unwrap().contains("ZoneId=3"));
}

/// 把 FAT32 的上限換小，不用真的傳 4 GB。
fn small_fat32() -> Card {
    let mut disk = card("FAT32", false, true);
    assert_eq!(disk.volume.max_file, Some(u64::from(u32::MAX)));
    disk.volume.max_file = Some(500_000);
    disk
}

#[test]
fn a_file_too_big_for_fat32_is_refused_before_anything_is_written() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let (_engine, item) = start_on(small_fat32(), &folder, server.url("file.bin"), FOUR);
    let why = message(&item);
    assert!(why.contains("FAT32") && why.contains("4 GB"), "{why}");
    assert!(folder.names().is_empty(), "{:?}", folder.names());
}

#[test]
fn an_unknown_size_stops_at_the_fat32_limit_with_the_same_words() {
    let mut site = Site::new(payload(SIZE));
    (site.ranges, site.send_length) = (false, false);
    let server = Server::start(site);
    let folder = Folder::new();
    let (_engine, item) = start_on(small_fat32(), &folder, server.url("file.bin"), FOUR);
    let why = message(&item);
    assert!(why.contains("FAT32") && why.contains("4 GB"), "{why}");
    assert_no_final_file(&folder);
    for name in folder.names() {
        let length = fs::metadata(folder.out().join(&name)).unwrap().len();
        assert!(length <= 500_000, "{name} {length}");
    }
}

#[test]
fn file_systems_are_told_apart() {
    let fat = Some(u64::from(u32::MAX));
    for (system, flags, streams, max_file, sequential) in [
        ("NTFS", 0x0004_0000, true, None, false),
        ("ReFS", 0x0004_0000, true, None, false),
        ("exFAT", 0, false, None, true),
        ("FAT32", 0, false, fat, true),
        ("FAT", 0, false, fat, true),
    ] {
        let volume = Volume::new(system, flags);
        let expected = Volume {
            streams,
            max_file,
            sequential,
        };
        assert_eq!(volume, expected, "{system}");
    }
    // 系統暫存資料夾所在的磁碟（真的去問）。
    let folder = Folder::new();
    let real = RealDisk
        .volume(&folder.out().canonicalize().unwrap())
        .unwrap();
    assert_eq!(real.max_file, None);
    assert!(real.streams);
}

/// 模擬沒有稀疏檔的隨身碟：跳著寫要先把中間補零。記下跳寫次數，也可以讓補零很慢。
struct Stick {
    system: &'static str,
    writes: AtomicU64,
    jumps: AtomicU64,
    /// 補零每秒幾個位元組；0 是不花時間。
    fill_rate: u64,
}

impl Stick {
    fn new(system: &'static str, fill_rate: u64) -> Arc<Stick> {
        Arc::new(Stick {
            system,
            writes: AtomicU64::new(0),
            jumps: AtomicU64::new(0),
            fill_rate,
        })
    }

    fn assert_front_to_back(&self) {
        assert!(self.writes.load(Ordering::SeqCst) > 0);
        assert_eq!(self.jumps.load(Ordering::SeqCst), 0, "有跳著寫");
    }
}

impl Disk for Stick {
    fn free_space(&self, _: &std::path::Path) -> std::io::Result<u64> {
        Ok(1 << 40)
    }

    fn volume(&self, _: &std::path::Path) -> std::io::Result<Volume> {
        Ok(Volume::new(self.system, 0))
    }

    fn write_at(&self, file: &fs::File, offset: u64, data: &[u8]) -> std::io::Result<()> {
        // 進度檔事先佔好固定大小，寫它永遠不會超過結尾。
        let gap = offset.saturating_sub(file.metadata()?.len());
        self.writes.fetch_add(1, Ordering::SeqCst);
        if gap > 0 {
            self.jumps.fetch_add(1, Ordering::SeqCst);
            if self.fill_rate > 0 {
                std::thread::sleep(Duration::from_secs_f64(gap as f64 / self.fill_rate as f64));
            }
        }
        RealDisk.write_at(file, offset, data)
    }
}

/// 下載到停下來，順便記下同時最多幾條連線。
fn run_on(
    disk: Arc<Stick>,
    folder: &Folder,
    new: fm_core::download::NewDownload,
) -> (Harness, Item, u8) {
    let mut engine = Harness::with(folder.state(), disk, tuning());
    engine.send(Command::Start(new));
    let item = engine.settled();
    let most = engine
        .seen
        .iter()
        .filter_map(|e| match e {
            Event::Item(i) => Some(i.connections),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    (engine, item, most)
}

#[test]
fn fat_volumes_are_written_front_to_back_on_one_connection() {
    for system in ["FAT", "FAT32", "exFAT"] {
        let data = payload(SIZE);
        let mut site = Site::new(data.clone());
        site.rate = Some(2_000_000);
        let server = Server::start(site);
        let folder = Folder::new();
        let disk = Stick::new(system, 0);
        let mut new = new_download("a", server.url("file.bin"), &folder, FOUR);
        new.sha256 = Some(sha(&data));
        let (engine, item, most) = run_on(disk.clone(), &folder, new);
        assert_done(&item, &data);
        disk.assert_front_to_back();
        assert_eq!((most, server.count()), (1, 1), "{system}");
        let said = engine
            .seen
            .iter()
            .any(|e| matches!(e, Event::Item(i) if note(i).contains("只用一條連線")));
        assert!(said && note(&item).contains("只用一條連線"), "{item:?}");
    }
}

fn note(item: &Item) -> &str {
    item.note.as_deref().unwrap_or_default()
}

#[test]
fn one_chosen_connection_needs_no_explanation() {
    for wish in [Connections::Fixed(1), Connections::Auto] {
        let data = payload(SIZE);
        let server = Server::start(Site::new(data.clone()));
        let folder = Folder::new();
        let new = new_download("a", server.url("file.bin"), &folder, wish);
        let (_engine, item, most) = run_on(Stick::new("exFAT", 0), &folder, new);
        assert_done(&item, &data);
        assert!(most <= 1);
        assert!(!note(&item).contains("一條連線"), "{item:?}");
    }
}

#[test]
fn hard_cases_stay_front_to_back_on_a_stick() {
    let data = payload(SIZE);
    let whole = |ranges: bool, length: bool| {
        let mut site = Site::new(data.clone());
        (site.ranges, site.send_length) = (ranges, length);
        site
    };
    // 分段中斷線、不支援分段時斷線重來、大小未知。
    let cases = [
        (whole(true, true), Some(Fault::Cut(300_000))),
        (whole(false, true), Some(Fault::Cut(300_000))),
        (whole(false, false), None),
    ];
    for (site, fault) in cases {
        let server = Server::start(site);
        server.fault(fault);
        let folder = Folder::new();
        let disk = Stick::new("FAT32", 0);
        let new = new_download("a", server.url("file.bin"), &folder, FOUR);
        let (_engine, item, most) = run_on(disk.clone(), &folder, new);
        assert_done(&item, &data);
        disk.assert_front_to_back();
        assert!(most <= 1);
    }
}

#[test]
fn an_old_segmented_download_is_finished_in_order_on_a_stick() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    site.rate = Some(300_000);
    let server = Server::start(site);
    let folder = Folder::new();
    // 先在 NTFS 上用四條連線下載一部分，留下分成好幾段的續傳紀錄。
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("file.bin"), &folder, FOUR);
    engine.send(Command::Start(new));
    engine.until("收到一些", |i| i.done > 400_000);
    engine.send(Command::Pause { id: "a".into() });
    assert_eq!(engine.settled().state, ItemState::Paused);
    engine.close();
    server.edit(|s| s.rate = None);
    let before = server.count();

    let disk = Stick::new("exFAT", 0);
    let mut engine = Harness::with(folder.state(), disk.clone(), tuning());
    let item = resume(&mut engine);
    assert_done(&item, &data);
    disk.assert_front_to_back();
    let asked = server.requests.lock().unwrap()[before..].to_vec();
    assert!(asked.len() >= 3, "舊紀錄應該有好幾段：{asked:?}");
    let starts: Vec<u64> = asked
        .iter()
        .map(|r| {
            let from = r.split("bytes=").nth(1).unwrap().split('-').next().unwrap();
            from.parse().unwrap()
        })
        .collect();
    assert!(starts.is_sorted(), "{starts:?}");
}

#[test]
fn pause_and_cancel_are_quick_on_a_slow_stick() {
    for command in [
        Command::Pause { id: "a".into() },
        Command::Cancel { id: "a".into() },
    ] {
        let mut site = Site::new(payload(SIZE));
        site.rate = Some(300_000);
        let server = Server::start(site);
        let folder = Folder::new();
        // 補 1 MB 要 10 秒。
        let disk = Stick::new("FAT32", 100_000);
        let mut engine = Harness::with(folder.state(), disk.clone(), tuning());
        let new = new_download("a", server.url("file.bin"), &folder, FOUR);
        engine.send(Command::Start(new));
        while disk.writes.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(500));
        let asked = std::time::Instant::now();
        let cancel = matches!(command, Command::Cancel { .. });
        engine.send(command);
        if cancel {
            while !engine
                .events
                .recv_timeout(Duration::from_secs(90))
                .is_ok_and(|e| matches!(e, Event::Removed { .. }))
            {}
        } else {
            assert_eq!(engine.settled().state, ItemState::Paused);
        }
        assert!(
            asked.elapsed() < Duration::from_secs(2),
            "{cancel} {:?}",
            asked.elapsed()
        );
    }
}

#[test]
fn an_ai_download_stops_if_the_allowed_folder_now_leads_elsewhere() {
    let server = Server::start(Site::new(payload(1000)));
    let folder = Folder::new();
    let out = folder.out();
    let other = out.with_file_name("other-startup");
    fs::create_dir(&other).unwrap();
    for start in [&out, &other] {
        fm_win::keep_out::protect_startup(start, false);
    }
    let real = fs::canonicalize(&out).unwrap();
    let real = std::path::PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"));
    let ai = fm_core::download::AiTarget {
        folder: real.clone(),
        startup: vec![fm_core::ai_job::StartupPlace {
            folder: real,
            names: vec!["shown.exe".into()],
            all_users: false,
        }],
    };
    let mut engine = Harness::start(folder.state());
    let mut download = |id: &str| {
        let mut new = new_download(id, server.url("file.bin"), &folder, FOUR);
        new.ai = Some(ai.clone());
        engine.send(Command::Start(new));
        engine.until(id, |i| {
            i.id == id && matches!(i.state, ItemState::Done | ItemState::Failed { .. })
        })
    };
    // 沒動過：照視窗上的檔名寫進去。
    let done = download("a");
    assert_eq!(done.state, ItemState::Done, "{done:?}");
    assert_eq!(folder.names(), ["shown.exe"]);

    // 允許之後資料夾換成指到另一個「啟動」資料夾：什麼都不寫。
    fs::remove_file(out.join("shown.exe")).unwrap();
    fs::remove_dir(&out).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&out)
        .arg(&other)
        .output()
        .unwrap();
    assert!(made.status.success());
    let failed = download("b");
    assert!(message(&failed).contains("不是你允許"), "{failed:?}");
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    fs::remove_dir(&out).unwrap();
}

/// AI 下載視窗上列了檔名的：內容是網頁也不改成 `.html`。
#[test]
fn a_shown_name_is_kept_even_when_the_content_is_a_web_page() {
    let mut site = Site::new(b"<!DOCTYPE html><html><body>x</body></html>".to_vec());
    site.extra = vec!["Content-Type: text/html".into()];
    let server = Server::start(site);
    let folder = Folder::new();
    let out = folder.out();
    fm_win::keep_out::protect_startup(&out, false);
    let real = fs::canonicalize(&out).unwrap();
    let real = std::path::PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"));
    let mut new = new_download("a", server.url("file.bin"), &folder, FOUR);
    new.ai = Some(fm_core::download::AiTarget {
        folder: real.clone(),
        startup: vec![fm_core::ai_job::StartupPlace {
            folder: real,
            names: vec!["shown.exe".into()],
            all_users: false,
        }],
    });
    let mut engine = Harness::start(folder.state());
    engine.send(Command::Start(new));
    engine.until("先問是不是網頁", |i| i.state == ItemState::WebPage);
    // 使用者按「照樣存」。
    engine.send(Command::Resume { id: "a".into() });
    engine.until("a", |i| i.state == ItemState::Done);
    assert_eq!(folder.names(), ["shown.exe"]);
}

/// 失敗時那一列寫網址裡的檔名，不是主機名稱。
#[test]
fn a_failed_download_keeps_the_name_from_the_url() {
    let server = Server::start(Site::new(payload(SIZE)));
    server.fault([Fault::Status(404, None)]);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let url = server.url("a/missing%20file.zip");
    engine.send(Command::Start(new_download("a", url, &folder, FOUR)));
    let item = engine.settled();
    assert_eq!(item.name, "missing file.zip");
    assert_eq!(message(&item), "伺服器說沒有這個檔案（404）。");
}
