//! 1.5 的下載功能：同時幾個、換網址、防睡眠、定時與順序、依類型分資料夾、要登入的下載。
//! 電源與時間都用假的，不會讓電腦睡眠、也不改任何系統設定。
#![cfg(windows)]

mod common;

use std::fs;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use fm_core::download::{
    Command, Connections, Event, Item, ItemState, Note, Options, Secrets, SortFolders, When, render,
};
use fm_dl::disk::RealDisk;
use fm_dl::system::System;
use fm_dl::winhttp::{Shared, WinHttp};

const SIZE: usize = 1 << 20;
const ONE: Connections = Connections::Fixed(1);
const SECRET: &str = "sess=TOPSECRET123";
const TOKEN: &str = "Bearer HIDDENTOKEN456";

#[derive(Default)]
struct Clock {
    now: u64,
    minute: u16,
    /// 每一次「要求／放掉」不睡眠。
    awake: Vec<bool>,
}

struct Fake(Arc<Mutex<Clock>>);

impl System for Fake {
    fn now(&self) -> (u64, u16) {
        let clock = self.0.lock().unwrap();
        (clock.now, clock.minute)
    }

    fn keep_awake(&mut self, on: bool) {
        self.0.lock().unwrap().awake.push(on);
    }
}

fn engine(folder: &Folder) -> (Harness, Arc<Mutex<Clock>>) {
    engine_at_start(folder, 1_000_000)
}

/// 引擎起來時的時間就是 `now`。
fn engine_at_start(folder: &Folder, now: u64) -> (Harness, Arc<Mutex<Clock>>) {
    let clock = Arc::new(Mutex::new(Clock {
        now,
        minute: 12 * 60,
        awake: Vec::new(),
    }));
    let http = Arc::new(Shared(Arc::new(WinHttp::new().unwrap())));
    let engine = Harness::on(
        folder.state(),
        http,
        Arc::new(RealDisk),
        tuning(),
        Box::new(Fake(clock.clone())),
    );
    (engine, clock)
}

fn slow(data: &[u8], rate: u64) -> Site {
    let mut site = Site::new(data.to_vec());
    site.rate = Some(rate);
    site
}

fn until_state(engine: &mut Harness, id: &str, state: ItemState) -> Item {
    engine.until("指定的狀況", |i| i.id == id && i.state == state)
}

/// 下載一部分後暫停。
fn half(engine: &mut Harness, server: &Server, folder: &Folder) -> Item {
    let new = new_download("a", server.url("file.bin"), folder, ONE);
    engine.send(Command::Start(new));
    engine.until("下載到一半", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    let item = until_state(engine, "a", ItemState::Paused);
    server.edit(|site| site.rate = None);
    item
}

fn content(item: &Item) -> Vec<u8> {
    fs::read(item.file.as_ref().unwrap()).unwrap()
}

#[test]
fn lowering_how_many_run_at_once_takes_effect_right_away() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 300_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    for id in ["a", "b", "c"] {
        let new = new_download(id, server.url(id), &folder, ONE);
        engine.send(Command::Start(new));
    }
    engine.until("三個都在跑", |i| i.id == "c" && i.done > 0);
    engine.send(Command::Limits {
        bytes_per_second: 0,
        parallel: 1,
    });
    until_state(&mut engine, "c", ItemState::Queued);
    server.edit(|site| site.rate = None);
    let done = until_state(&mut engine, "c", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn a_new_address_with_the_same_version_continues_where_it_was() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    half(&mut engine, &old, &folder);
    let new = Server::start(Site::new(data.clone()));
    engine.send(Command::Retarget {
        id: "a".into(),
        url: new.url("moved.bin"),
    });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
    let requests = new.requests.lock().unwrap().join("\n");
    assert!(requests.contains("Range: bytes="), "{requests}");
    assert!(!requests.contains("Range: bytes=0-"), "{requests}");
    // 名稱照原本的。
    assert_eq!(folder.names(), ["file.bin"]);
}

#[test]
fn a_new_address_without_any_version_is_checked_by_a_sample_of_the_content() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    half(&mut engine, &old, &folder);
    let mut site = Site::new(data.clone());
    (site.etag, site.modified) = (None, None);
    let new = Server::start(site);
    engine.send(Command::Retarget {
        id: "a".into(),
        url: new.url("moved.bin"),
    });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn a_different_file_at_the_new_address_is_not_joined() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    let before = half(&mut engine, &old, &folder);
    // 大小不一樣。
    let shorter = Server::start(Site::new(payload(SIZE - 100)));
    engine.send(Command::Retarget {
        id: "a".into(),
        url: shorter.url("x"),
    });
    let item = until_state(&mut engine, "a", ItemState::Changed);
    // 暫停時回報的數字可能比實際存下的舊，所以只要求沒有變少。
    assert!(item.done >= before.done, "已下載的部分留著");
    // 大小一樣、內容不一樣。
    let mut site = Site::new(data.iter().map(|b| b ^ 1).collect());
    (site.etag, site.modified) = (None, None);
    let other = Server::start(site);
    engine.send(Command::Retarget {
        id: "a".into(),
        url: other.url("y"),
    });
    let item = until_state(&mut engine, "a", ItemState::Changed);
    assert!(item.note.is_some());
}

#[test]
fn an_uncertain_new_address_asks_first() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    half(&mut engine, &old, &folder);
    let mut site = Site::new(data.clone());
    site.etag = Some("\"other\"".into());
    let new = Server::start(site);
    engine.send(Command::Retarget {
        id: "a".into(),
        url: new.url("z"),
    });
    until_state(&mut engine, "a", ItemState::Unsure);
    engine.send(Command::Accept { id: "a".into() });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn the_computer_is_kept_awake_only_while_something_downloads() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, clock) = engine(&folder);
    half(&mut engine, &server, &folder);
    let calls = |clock: &Mutex<Clock>| clock.lock().unwrap().awake.clone();
    let wait = |wanted: &[bool]| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while calls(&clock) != wanted && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(calls(&clock), wanted);
    };
    wait(&[true, false]);
    engine.send(Command::Resume { id: "a".into() });
    until_state(&mut engine, "a", ItemState::Done);
    wait(&[true, false, true, false]);
}

fn timed(folder: &Folder, server: &Server, id: &str, when: When) -> Command {
    let mut new = new_download(id, server.url(id), folder, ONE);
    new.options.when = Some(when);
    Command::Start(new)
}

#[test]
fn a_timed_download_waits_for_its_time() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let (mut engine, clock) = engine(&folder);
    let when = When {
        start: Some(13 * 60),
        ..When::default()
    };
    engine.send(timed(&folder, &server, "a", when));
    until_state(&mut engine, "a", ItemState::Queued);
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(server.count(), 0, "時間還沒到就連出去了");
    {
        let mut clock = clock.lock().unwrap();
        clock.now += 3600;
        clock.minute = 13 * 60;
    }
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn a_time_window_stops_the_download_until_it_opens_again() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 300_000));
    let folder = Folder::new();
    let (mut engine, clock) = engine(&folder);
    let when = When {
        window: Some((12 * 60, 13 * 60)),
        ..When::default()
    };
    engine.send(timed(&folder, &server, "a", when));
    engine.until("下載中", |i| i.done > 100_000);
    clock.lock().unwrap().minute = 13 * 60;
    until_state(&mut engine, "a", ItemState::Queued);
    server.edit(|site| site.rate = None);
    clock.lock().unwrap().minute = 12 * 60 + 5;
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn start_now_ignores_the_timer() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    let when = When {
        start: Some(23 * 60),
        ..When::default()
    };
    engine.send(timed(&folder, &server, "a", when));
    until_state(&mut engine, "a", ItemState::Queued);
    engine.send(Command::Resume { id: "a".into() });
    until_state(&mut engine, "a", ItemState::Done);
}

#[test]
fn the_queue_order_can_be_changed() {
    let data = payload(SIZE / 4);
    let server = Server::start(slow(&data, 300_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    engine.send(Command::Limits {
        bytes_per_second: 0,
        parallel: 1,
    });
    for id in ["a", "b", "c"] {
        let new = new_download(id, server.url(id), &folder, ONE);
        engine.send(Command::Start(new));
    }
    engine.send(Command::Move {
        id: "c".into(),
        before: Some("b".into()),
    });
    engine.until("b 做完", |i| i.id == "b" && i.state == ItemState::Done);
    let finished: Vec<&str> = engine
        .seen
        .iter()
        .filter_map(|event| match event {
            Event::Item(i) if i.state == ItemState::Done => Some(i.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(finished, ["a", "c", "b"]);
}

#[test]
fn files_go_to_the_folder_for_their_type() {
    let data = payload(SIZE / 4);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    let documents = folder.0.join("docs");
    let mut sort = SortFolders::default();
    sort.folders[0].clone_from(&documents);
    for (id, name) in [("a", "manual.PDF"), ("b", "other.xyz")] {
        let mut new = new_download(id, server.url(name), &folder, ONE);
        new.options = Options {
            sort: Some(sort.clone()),
            ..Options::default()
        };
        engine.send(Command::Start(new));
        let done = until_state(&mut engine, id, ItemState::Done);
        assert!(content(&done) == data);
    }
    assert!(documents.join("manual.PDF").is_file());
    // 認不得的類型照原本的資料夾。
    assert_eq!(folder.names(), ["other.xyz"]);
}

fn signed(folder: &Folder, url: String) -> Command {
    let mut new = new_download("a", url, folder, ONE);
    new.options.secrets = Secrets::parse(SECRET, &format!("Authorization: {TOKEN}")).unwrap();
    Command::Start(new)
}

fn has_secret(text: &str) -> bool {
    text.contains("TOPSECRET") || text.contains("HIDDENTOKEN")
}

/// 狀態資料夾、目的資料夾裡的每個檔案都沒有登入資料。
fn assert_not_written(folder: &Folder) {
    for dir in [folder.state(), folder.out()] {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            assert!(!has_secret(&text), "{} 裡有登入資料", path.display());
        }
    }
}

#[test]
fn sign_in_data_goes_only_to_that_host_and_is_never_written() {
    let data = payload(SIZE);
    let elsewhere = Server::start(slow(&data, 300_000));
    let mut site = Site::new(Vec::new());
    site.redirect = Some(elsewhere.url("file.bin"));
    let first = Server::start(site);
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    let command = signed(&folder, first.url("start"));
    assert!(!has_secret(&format!("{command:?}")), "除錯輸出有登入資料");
    engine.send(command);
    let item = engine.until("下載中", |i| i.done > 100_000);
    assert!(item.extra.login && !item.extra.missing_login);
    let asked = first.requests.lock().unwrap().join("\n");
    assert!(asked.contains(SECRET) && asked.contains(TOKEN), "{asked}");
    let away = elsewhere.requests.lock().unwrap().join("\n");
    assert!(!away.is_empty() && !has_secret(&away), "{away}");
    // 下載途中的紀錄與進度檔也沒有。
    assert_not_written(&folder);
    engine.close();
    assert_not_written(&folder);
    assert!(!has_secret(&format!("{:?}", engine.seen)));
}

#[test]
fn after_reopening_the_sign_in_data_has_to_be_pasted_again() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    {
        let (mut first, _) = engine(&folder);
        first.send(signed(&folder, server.url("file.bin")));
        first.until("下載中", |i| i.done > 200_000);
    }
    server.edit(|site| site.rate = None);
    let before = server.count();
    let (mut engine, _) = engine(&folder);
    engine.send(Command::Resume { id: "a".into() });
    let item = engine.until("要重貼", |i| i.extra.missing_login);
    assert!(item.note.is_some());
    assert_eq!(server.count(), before, "沒有登入資料就連出去了");
    engine.send(Command::SignIn {
        id: "a".into(),
        secrets: Secrets::parse(SECRET, "").unwrap(),
    });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
    let asked = server.requests.lock().unwrap().last().unwrap().clone();
    assert!(asked.contains(SECRET), "{asked}");
    engine.close();
    assert_not_written(&folder);
}

#[test]
fn headers_the_downloader_owns_are_refused() {
    assert!(Secrets::parse("", "Host: example.com").is_none());
    assert!(Secrets::parse("", "Range: bytes=0-").is_none());
    assert!(Secrets::parse("", "no colon here").is_none());
    assert!(Secrets::parse("", "").unwrap().is_empty());
    let pasted = Secrets::parse("Cookie: a=1", "X-Token: b:c").unwrap();
    assert_eq!(
        pasted.headers(),
        [
            ("Cookie".to_owned(), "a=1".to_owned()),
            ("X-Token".to_owned(), "b:c".to_owned())
        ]
    );
}

/// 1.4.3 寫的下載清單沒有 1.5 的欄位：讀得到、接得下去。
#[test]
fn a_list_written_by_the_previous_version_loads_and_continues() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut first, _) = engine(&folder);
    half(&mut first, &server, &folder);
    first.close();
    drop(first);
    let list = folder.state().join("downloads.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
    assert!(strip_new_fields(&mut json) > 0);
    fs::write(&list, serde_json::to_vec(&json).unwrap()).unwrap();
    let (mut engine, _) = engine(&folder);
    engine.send(Command::Resume { id: "a".into() });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

fn strip_new_fields(value: &mut serde_json::Value) -> usize {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut gone = ["extra", "sort", "retarget", "accept"]
                .iter()
                .filter(|key| map.remove(**key).is_some())
                .count();
            for child in map.values_mut() {
                gone += strip_new_fields(child);
            }
            gone
        }
        Value::Array(list) => list.iter_mut().map(strip_new_fields).sum(),
        _ => 0,
    }
}

#[test]
fn a_busy_server_during_the_content_sample_is_not_called_a_different_file() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    half(&mut engine, &old, &folder);
    let mut site = Site::new(data.clone());
    (site.etag, site.modified) = (None, None);
    let target = Server::start(site);
    let mut front = Site::new(Vec::new());
    front.redirect = Some(target.url("file.bin"));
    let front = Server::start(front);
    // 第一個要求照常回，抽查那一個回 503。
    target.fault([Fault::None, Fault::Status(503, None)]);
    engine.send(Command::Retarget {
        id: "a".into(),
        url: front.url("start"),
    });
    let item = engine.until("停下來", |i| {
        matches!(i.state, ItemState::Failed { .. } | ItemState::Changed)
    });
    assert!(
        matches!(item.state, ItemState::Failed { .. }),
        "{:?}",
        item.state
    );
    // 抽查直接用轉址後的網址。
    assert_eq!(front.count(), 1);
    engine.send(Command::Resume { id: "a".into() });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn sign_in_data_does_not_follow_to_another_port() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    engine.send(signed(&folder, old.url("file.bin")));
    engine.until("下載到一半", |i| i.done > 200_000);
    engine.send(Command::Pause { id: "a".into() });
    until_state(&mut engine, "a", ItemState::Paused);
    let new = Server::start(Site::new(data.clone()));
    engine.send(Command::Retarget {
        id: "a".into(),
        url: new.url("file.bin"),
    });
    let item = engine.until("要重貼", |i| i.extra.missing_login);
    assert_eq!(item.state, ItemState::Paused);
    assert_eq!(new.count(), 0, "沒有重貼就連出去了");
    engine.send(Command::SignIn {
        id: "a".into(),
        secrets: Secrets::parse(SECRET, "").unwrap(),
    });
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn downloading_again_without_the_sign_in_data_keeps_what_is_there() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let done = {
        let (mut first, _) = engine(&folder);
        first.send(signed(&folder, server.url("file.bin")));
        first.until("下載中", |i| i.done > 200_000).done
    };
    let before = server.count();
    let (mut engine, _) = engine(&folder);
    engine.send(Command::Restart { id: "a".into() });
    let item = engine.until("要重貼", |i| i.note.is_some());
    assert!(item.extra.missing_login && item.done >= done);
    assert_eq!(server.count(), before);
}

fn listed(engine: &mut Harness, id: &str) -> Item {
    engine.send(Command::List);
    engine.until("清單", |i| i.id == id)
}

/// 排了定時（或時段）就關掉引擎。
fn closed_with_a_timed_download(folder: &Folder, server: &Server, when: When) {
    let (mut first, _) = engine(folder);
    first.send(timed(folder, server, "a", when));
    until_state(&mut first, "a", ItemState::Queued);
}

#[test]
fn a_timed_download_keeps_its_schedule_after_reopening() {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    let folder = Folder::new();
    let when = When {
        start: Some(13 * 60),
        ..When::default()
    };
    closed_with_a_timed_download(&folder, &server, when);
    let (mut engine, clock) = engine(&folder);
    let item = listed(&mut engine, "a");
    assert_eq!(item.state, ItemState::Queued);
    assert!(item.extra.when.and_then(|w| w.at).is_some());
    assert_eq!(server.count(), 0);
    clock.lock().unwrap().now += 3600;
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
    // 開始過了就不再留著空的排程。
    assert!(done.extra.when.is_none());
}

#[test]
fn a_start_time_missed_while_closed_is_said_so() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let when = When {
        start: Some(13 * 60),
        ..When::default()
    };
    closed_with_a_timed_download(&folder, &server, when);
    // 引擎起來時時間已經過了。
    let (mut engine, _) = engine_at_start(&folder, 1_000_000 + 7200);
    let item = listed(&mut engine, "a");
    assert_eq!(item.state, ItemState::Paused);
    assert_eq!(item.note, Some(render(&Note::MissedSchedule.code())));
    assert!(item.extra.when.is_none());
    assert_eq!(server.count(), 0);
}

#[test]
fn a_timed_download_the_user_paused_stays_paused() {
    let server = Server::start(Site::new(payload(SIZE)));
    let folder = Folder::new();
    let when = When {
        start: Some(13 * 60),
        ..When::default()
    };
    {
        let (mut first, _) = engine(&folder);
        first.send(timed(&folder, &server, "a", when));
        until_state(&mut first, "a", ItemState::Queued);
        first.send(Command::Pause { id: "a".into() });
        until_state(&mut first, "a", ItemState::Paused);
    }
    let (mut engine, _) = engine_at_start(&folder, 1_000_000 + 7200);
    let item = listed(&mut engine, "a");
    assert_eq!(item.state, ItemState::Paused);
    assert!(item.note.is_none());
}

#[test]
fn closing_while_inside_the_time_window_resumes_later_by_itself() {
    let data = payload(SIZE);
    let server = Server::start(slow(&data, 300_000));
    let folder = Folder::new();
    let when = When {
        window: Some((12 * 60, 13 * 60)),
        ..When::default()
    };
    {
        let (mut first, _) = engine(&folder);
        first.send(timed(&folder, &server, "a", when));
        first.until("下載中", |i| i.done > 100_000);
    }
    server.edit(|site| site.rate = None);
    let (mut engine, _) = engine(&folder);
    let done = until_state(&mut engine, "a", ItemState::Done);
    assert!(content(&done) == data);
}

#[test]
fn a_new_address_is_sampled_even_when_size_and_version_match() {
    let data = payload(SIZE);
    let old = Server::start(slow(&data, 600_000));
    let folder = Folder::new();
    let (mut engine, _) = engine(&folder);
    half(&mut engine, &old, &folder);
    // 大小、ETag、Last-Modified 都一樣，內容不一樣。
    let other = Server::start(Site::new(data.iter().map(|b| b ^ 1).collect()));
    engine.send(Command::Retarget {
        id: "a".into(),
        url: other.url("moved.bin"),
    });
    until_state(&mut engine, "a", ItemState::Changed);
}

#[test]
fn an_ai_download_into_startup_never_uses_another_name() {
    let server = Server::start(Site::new(payload(1000)));
    let folder = Folder::new();
    let out = folder.out();
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("shown.exe"), "someone else's").unwrap();
    let (mut engine, _) = engine(&folder);
    let mut new = new_download("a", server.url("x.bin"), &folder, ONE);
    new.ai = Some(fm_core::download::AiTarget {
        folder: fs::canonicalize(&out).unwrap(),
        startup: vec![fm_core::ai_job::StartupPlace {
            folder: out.clone(),
            names: vec!["shown.exe".into()],
            all_users: false,
        }],
    });
    engine.send(Command::Start(new));
    let failed = engine.until("失敗", |i| matches!(i.state, ItemState::Failed { .. }));
    assert!(format!("{failed:?}").contains("已經被用掉"), "{failed:?}");
    assert!(!out.join("shown (1).exe").exists());
    assert_eq!(fs::read(out.join("shown.exe")).unwrap(), b"someone else's");
}
