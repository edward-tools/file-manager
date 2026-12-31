//! 檔案總管那一側（`fm_win::WindowsDownloads`）配真的 `fm-dl.exe`。
#![cfg(windows)]

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use fm_core::api::Receiver;
use fm_core::download::{Command, Connections, Downloads, Event, Item, ItemState};
use fm_win::WindowsDownloads;
use sha2::{Digest, Sha256};

const HELPER: &str = "FM_DL_TEST_HELPER";

fn host(state: PathBuf) -> WindowsDownloads {
    WindowsDownloads::with_program(env!("CARGO_BIN_EXE_fm-dl").into(), state)
}

fn until(events: &Receiver<Event>, mut test: impl FnMut(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match events.try_recv() {
            Ok(event) if test(&event) => return event,
            Ok(_) => {}
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
        assert!(Instant::now() < deadline, "等不到事件");
    }
}

fn state_is(event: &Event, state: ItemState) -> bool {
    matches!(event, Event::Item(i) if i.state == state)
}

fn start(downloads: &WindowsDownloads, server: &Server, folder: &Folder) {
    let new = new_download("a", server.url("big.bin"), folder, Connections::Fixed(2));
    downloads.send(Command::Start(new));
}

fn running(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let out = Process::new("tasklist")
        .args(["/FI", &filter, "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

fn gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while running(pid) {
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

#[test]
fn starts_only_when_needed_and_shuts_down_cleanly() {
    let server = Server::start(Site::new(payload(1 << 20)));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let downloads = host(folder.state());
    let events = downloads.events();
    assert!(downloads.events().is_closed());
    downloads.send(Command::Limits {
        bytes_per_second: 0,
        parallel: 3,
    });
    downloads.send(Command::List);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(downloads.engine_pid(), None);
    assert_eq!(downloads.active(), 0);
    start(&downloads, &server, &folder);
    assert_eq!(downloads.active(), 1);
    until(&events, |e| matches!(e, Event::Item(i) if i.done > 0));
    let pid = downloads.engine_pid().unwrap();
    let done = downloads.shut_down();
    until_closed(&done);
    assert!(gone(pid));
    assert_eq!(folder.names(), ["big.bin.fmdl", "big.bin.fmdl.json"]);
}

fn until_closed(done: &Receiver<()>) {
    let started = Instant::now();
    while done.try_recv().is_err() {
        assert!(started.elapsed() < Duration::from_secs(6));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_dead_engine_is_reported_and_only_restarted_on_request() {
    let data = payload(1 << 20);
    let server = Server::start(Site::new(data.clone()));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let downloads = host(folder.state());
    let events = downloads.events();
    start(&downloads, &server, &folder);
    until(&events, |e| matches!(e, Event::Item(i) if i.done > 0));
    let pid = downloads.engine_pid().unwrap();
    // 只結束自己啟動的這一個行程代號。
    let killed = Process::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output()
        .unwrap();
    assert!(killed.status.success());
    until(&events, |e| matches!(e, Event::Trouble { .. }));
    assert_eq!(downloads.active(), 0);
    let requests = server.count();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(server.count(), requests, "不可以自己重新啟動");
    server.edit(|s| s.rate = None);
    downloads.send(Command::Resume { id: "a".into() });
    let event = until(&events, |e| state_is(e, ItemState::Done));
    let Event::Item(item) = event else {
        unreachable!()
    };
    assert_eq!(fs::read(item.file.unwrap()).unwrap(), data);
    // 引擎結束後才刪得掉測試資料夾。
    until_closed(&downloads.shut_down());
}

fn download(downloads: &WindowsDownloads, id: &str, server: &Server, folder: &Folder) {
    let new = new_download(id, server.url("f.bin"), folder, Connections::Fixed(2));
    downloads.send(Command::Start(new));
}

fn done(events: &Receiver<Event>, id: &str) {
    until(events, |e| {
        assert!(!matches!(e, Event::Trouble { .. }), "{e:?}");
        matches!(e, Event::Item(i) if i.id == id && i.state == ItemState::Done)
    });
}

/// 引擎自己收掉；用啟動時記下的行程代號確認。
fn idles_away(downloads: &WindowsDownloads, pid: u32) {
    assert!(gone(pid), "閒著的 fm-dl.exe 沒有收掉");
    let until = Instant::now() + Duration::from_secs(5);
    while downloads.engine_pid().is_some() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_idle_window_lets_another_one_download() {
    let server = Server::start(Site::new(payload(100_000)));
    let folder = Folder::new();
    let first = host(folder.state());
    let first_events = first.events();
    download(&first, "a", &server, &folder);
    let pid = first.engine_pid().unwrap_or_else(|| {
        done(&first_events, "a");
        first.engine_pid().unwrap()
    });
    idles_away(&first, pid);

    // 只有完成的紀錄：列得出來，不為它啟動。
    let second = host(folder.state());
    let events = second.events();
    second.send(Command::List);
    done(&events, "a");
    assert_eq!(second.engine_pid(), None);
    assert_eq!(second.blocked(), None);
    download(&second, "b", &server, &folder);
    done(&events, "b");
    if let Some(pid) = second.engine_pid() {
        idles_away(&second, pid);
    }
    // 收掉之後第一個視窗還能下載。
    download(&first, "c", &server, &folder);
    done(&first_events, "c");
    if let Some(pid) = first.engine_pid() {
        idles_away(&first, pid);
    }
}

#[test]
fn a_window_that_is_downloading_keeps_the_others_out_quietly() {
    let server = Server::start(Site::new(payload(1 << 20)));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let first = host(folder.state());
    let first_events = first.events();
    download(&first, "a", &server, &folder);
    until(&first_events, |e| matches!(e, Event::Item(i) if i.done > 0));
    let pid = first.engine_pid().unwrap();

    let second = host(folder.state());
    let events = second.events();
    second.send(Command::List);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::Listed {
            ids: Some(vec!["a".into()])
        }),
        "啟動時不提示、不列別人正在下載的"
    );
    assert!(events.try_recv().is_err());
    assert_eq!(second.engine_pid(), None);
    assert!(second.blocked().is_some_and(|why| why.contains("另一個")));
    assert_eq!(first.blocked(), None);
    // 下載中超過閒置時間也不收。
    thread::sleep(Duration::from_secs(3));
    assert_eq!(first.engine_pid(), Some(pid));
    assert!(running(pid));

    // 暫停後閒置收掉，另一個就能用；之後再繼續。
    first.send(Command::Pause { id: "a".into() });
    until(&first_events, |e| state_is(e, ItemState::Paused));
    idles_away(&first, pid);
    assert_eq!(second.blocked(), None);
    second.send(Command::List);
    until(&events, |e| state_is(e, ItemState::Paused));
    assert_eq!(second.engine_pid(), None);
    server.edit(|s| s.rate = None);
    first.send(Command::Resume { id: "a".into() });
    done(&first_events, "a");
    if let Some(pid) = first.engine_pid() {
        idles_away(&first, pid);
    }
}

/// 引擎正要收掉的那一刻送來的指令不可以漏。
#[test]
fn a_command_sent_as_the_engine_closes_is_not_lost() {
    let folder = Folder::new();
    let downloads = host(folder.state());
    let events = downloads.events();
    let ask = |id: &str| {
        downloads.send(Command::Resume { id: id.into() });
        until(&events, |e| {
            assert!(!matches!(e, Event::Trouble { .. }), "{e:?}");
            matches!(e, Event::Removed { id: gone } if gone == id)
        });
    };
    ask("first");
    let mut pids = Vec::new();
    for (n, wait) in [1980, 1995, 2000, 2005, 2015, 2040].into_iter().enumerate() {
        thread::sleep(Duration::from_millis(wait));
        ask(&format!("n{n}"));
        pids.extend(downloads.engine_pid());
    }
    until_closed(&downloads.shut_down());
    for pid in pids {
        assert!(gone(pid));
    }
}

/// 假裝是檔案總管：另一個行程，啟動引擎後等著被強制結束。
#[test]
fn helper_pretending_to_be_the_file_manager() {
    let Some(text) = std::env::var_os(HELPER) else {
        return;
    };
    let text = text.into_string().unwrap();
    let (url, root) = text.split_once('|').unwrap();
    let downloads = host(PathBuf::from(root).join("state"));
    let events = downloads.events();
    let new = fm_core::download::NewDownload {
        ai: None,
        id: "a".into(),
        url: url.into(),
        folder: PathBuf::from(root).join("out"),
        connections: Connections::Fixed(2),
        sha256: None,
        options: Default::default(),
    };
    downloads.send(Command::Start(new));
    until(&events, |e| matches!(e, Event::Item(i) if i.done > 0));
    println!("engine={}", downloads.engine_pid().unwrap());
    thread::sleep(Duration::from_secs(60));
}

#[test]
fn killing_the_file_manager_leaves_no_orphan() {
    let server = Server::start(Site::new(payload(4 << 20)));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let text = format!("{}|{}", server.url("big.bin"), folder.0.display());
    let mut helper = Process::new(std::env::current_exe().unwrap())
        .args([
            "helper_pretending_to_be_the_file_manager",
            "--exact",
            "--nocapture",
        ])
        .env(HELPER, text)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(helper.stdout.take().unwrap()).lines();
    let pid: u32 = lines
        .map_while(Result::ok)
        .find_map(|l| l.split_once("engine=").map(|(_, p)| p.trim().parse()))
        .unwrap()
        .unwrap();
    assert!(running(pid));
    helper.kill().unwrap();
    helper.wait().unwrap();
    assert!(gone(pid), "fm-dl.exe 變成孤兒行程");
    assert_eq!(folder.names(), ["big.bin.fmdl", "big.bin.fmdl.json"]);
}

/// 網址本身就不對的：按了「重新下載」「繼續」之後不可以一直算「下載中」。
#[test]
fn an_unusable_address_never_keeps_the_window_busy() {
    let folder = Folder::new();
    let downloads = host(folder.state());
    let events = downloads.events();
    let new = new_download("a", "ftp://127.0.0.1/a".into(), &folder, Connections::Auto);
    downloads.send(Command::Start(new));
    let failed = |e: &Event| matches!(e, Event::Item(i) if !i.retryable);
    until(&events, failed);
    assert_eq!(downloads.active(), 0);
    for command in [
        Command::Restart { id: "a".into() },
        Command::Resume { id: "a".into() },
    ] {
        downloads.send(command);
        until(&events, failed);
        assert_eq!(downloads.active(), 0);
    }
    until_closed(&downloads.shut_down());
    // 重新開啟後列出來的也一樣不能重試。
    let again = host(folder.state());
    let events = again.events();
    again.send(Command::List);
    until(&events, failed);
    assert_eq!(again.engine_pid(), None);
}

/// 列一次，回傳列出的項目與紀錄裡的全部代號。
fn list(
    downloads: &WindowsDownloads,
    events: &Receiver<Event>,
) -> (Vec<Item>, Option<Vec<String>>) {
    downloads.send(Command::List);
    let mut items = Vec::new();
    let end = until(events, |e| {
        assert!(!matches!(e, Event::Trouble { .. }), "{e:?}");
        if let Event::Item(item) = e {
            items.push(item.clone());
        }
        matches!(e, Event::Listed { .. })
    });
    let Event::Listed { ids } = end else {
        unreachable!()
    };
    (items, ids)
}

#[test]
fn another_window_sees_what_was_paused_later() {
    let data = payload(1 << 20);
    let server = Server::start(Site::new(data.clone()));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let a = host(folder.state());
    let a_events = a.events();
    download(&a, "x", &server, &folder);
    until(&a_events, |e| matches!(e, Event::Item(i) if i.done > 0));

    let b = host(folder.state());
    let events = b.events();
    let (items, ids) = list(&b, &events);
    assert!(items.is_empty(), "別人正在下載的不列");
    assert_eq!(ids, Some(vec!["x".to_owned()]));

    a.send(Command::Pause { id: "x".into() });
    until(&a_events, |e| state_is(e, ItemState::Paused));
    until_closed(&a.shut_down());
    drop(a);

    let (items, _) = list(&b, &events);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].state, ItemState::Paused);
    assert!(items[0].retryable);
    assert_eq!(b.engine_pid(), None, "列清單不啟動引擎");
    server.edit(|s| s.rate = None);
    b.send(Command::Resume { id: "x".into() });
    let Event::Item(item) = until(&events, |e| state_is(e, ItemState::Done)) else {
        unreachable!()
    };
    assert_eq!(fs::read(item.file.unwrap()).unwrap(), data);
    if let Some(pid) = b.engine_pid() {
        idles_away(&b, pid);
    }

    // 第三個視窗把它從清單移除：`b` 再列一次就知道它沒了。
    let c = host(folder.state());
    let c_events = c.events();
    c.send(Command::Remove { id: "x".into() });
    until(&c_events, |e| matches!(e, Event::Removed { .. }));
    until_closed(&c.shut_down());
    assert_eq!(list(&b, &events), (Vec::new(), Some(Vec::new())));
}

#[test]
fn listing_a_broken_record_does_not_start_the_engine() {
    let server = Server::start(Site::new(payload(1000)));
    let folder = Folder::new();
    fs::create_dir_all(folder.state()).unwrap();
    fs::write(folder.state().join("downloads.json"), "壞掉").unwrap();
    let downloads = host(folder.state());
    let events = downloads.events();
    assert_eq!(list(&downloads, &events), (Vec::new(), None));
    assert_eq!(downloads.engine_pid(), None);
    assert!(!folder.state().join("downloads.bad1.json").exists());
    // 真的要下載時才由引擎另存舊檔並說明。
    download(&downloads, "a", &server, &folder);
    until(
        &events,
        |e| matches!(e, Event::Trouble { message } if message.contains("壞了")),
    );
    until(&events, |e| state_is(e, ItemState::Done));
    assert_eq!(
        fs::read_to_string(folder.state().join("downloads.bad1.json")).unwrap(),
        "壞掉"
    );
    until_closed(&downloads.shut_down());
}

/// 只結束自己啟動的這一個行程代號。直接呼叫系統：雜湊很快，等 `taskkill` 啟動就核對完了。
fn kill(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: 控制代碼只在這裡用，用完就關。
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, false, pid).unwrap();
        let ended = TerminateProcess(process, 1);
        CloseHandle(process).unwrap();
        ended.unwrap();
    }
}

/// A5：下載中、核對中引擎意外結束，畫面要拿到可以「繼續」的狀態，按了做得完。
#[test]
fn a_dead_engine_leaves_its_downloads_resumable() {
    for checking in [false, true] {
        let data = payload(if checking { 192 << 20 } else { 4 << 20 });
        let sha: String = Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let server = Server::start(Site::new(data.clone()));
        if !checking {
            server.edit(|s| s.rate = Some(500_000));
        }
        let folder = Folder::new();
        let downloads = host(folder.state());
        let events = downloads.events();
        let mut new = new_download("a", server.url("big.bin"), &folder, Connections::Fixed(2));
        new.sha256 = Some(sha);
        downloads.send(Command::Start(new));
        until(&events, |e| {
            if checking {
                state_is(e, ItemState::Checking)
            } else {
                // 過了一次每秒存檔。
                matches!(e, Event::Item(i) if i.done > 1 << 20)
            }
        });
        kill(downloads.engine_pid().unwrap());
        let event = until(&events, |e| state_is(e, ItemState::Paused));
        let Event::Item(item) = event else {
            unreachable!()
        };
        assert_eq!((item.bytes_per_second, item.connections), (0, 0));
        assert!(item.retryable);
        until(&events, |e| matches!(e, Event::Trouble { .. }));
        assert_eq!(downloads.active(), 0);
        server.edit(|s| s.rate = None);
        let before = server.count();
        downloads.send(Command::Resume { id: "a".into() });
        let event = until(&events, |e| state_is(e, ItemState::Done));
        let Event::Item(item) = event else {
            unreachable!()
        };
        if !checking {
            let first = server.requests.lock().unwrap()[before].to_lowercase();
            assert!(!first.contains("bytes=0-"), "沒有接著上次：{first}");
        }
        assert!(fs::read(item.file.unwrap()).unwrap() == data);
        until_closed(&downloads.shut_down());
    }
}

/// A5：正常關閉不送「已暫停」；完成的不受引擎結束影響。
#[test]
fn a_normal_shut_down_reports_nothing_more() {
    let server = Server::start(Site::new(payload(1 << 20)));
    server.edit(|s| s.rate = Some(100_000));
    let folder = Folder::new();
    let downloads = host(folder.state());
    let events = downloads.events();
    start(&downloads, &server, &folder);
    until(&events, |e| matches!(e, Event::Item(i) if i.done > 0));
    until_closed(&downloads.shut_down());
    thread::sleep(Duration::from_millis(300));
    while let Ok(event) = events.try_recv() {
        assert!(!state_is(&event, ItemState::Paused), "{event:?}");
        assert!(!matches!(event, Event::Trouble { .. }), "{event:?}");
    }
}

#[test]
fn another_window_takes_over_timed_downloads_when_the_first_one_closes() {
    let server = Server::start(Site::new(payload(100_000)));
    let folder = Folder::new();
    let first = host(folder.state());
    let first_events = first.events();
    let mut new = new_download("a", server.url("later.bin"), &folder, Connections::Fixed(1));
    new.options.when = Some(fm_core::download::When {
        at: Some(u64::MAX / 2),
        ..Default::default()
    });
    first.send(Command::Start(new));
    until(
        &first_events,
        |e| matches!(e, Event::Item(i) if i.id == "a"),
    );
    thread::sleep(Duration::from_millis(500));

    let program: PathBuf = env!("CARGO_BIN_EXE_fm-dl").into();
    let every = Duration::from_millis(100);
    let second = WindowsDownloads::watching(program, folder.state(), every);
    let events = second.events();
    second.send(Command::List);
    until(&events, |e| matches!(e, Event::Listed { .. }));
    thread::sleep(Duration::from_millis(500));
    assert_eq!(second.engine_pid(), None, "第一個還開著就不接手");

    until_closed(&first.shut_down());
    until(&events, |e| matches!(e, Event::Item(i) if i.id == "a"));
    assert!(second.engine_pid().is_some());
    until_closed(&second.shut_down());
    thread::sleep(Duration::from_millis(500));
    assert_eq!(second.engine_pid(), None, "正在關的視窗不再接手");
}
