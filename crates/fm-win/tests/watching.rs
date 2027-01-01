//! 監看：1 秒內反映；監看中的資料夾仍可改名、刪除。

mod common;

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use common::TestDir;
use fm_core::api::{Backend, Receiver, WatchEvent};
use fm_win::WindowsBackend;

fn next(events: &Receiver<WatchEvent>, within: Duration) -> Option<WatchEvent> {
    let start = Instant::now();
    while start.elapsed() < within {
        if let Ok(event) = events.try_recv() {
            return Some(event);
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

fn settle(events: &Receiver<WatchEvent>) {
    thread::sleep(Duration::from_millis(400));
    while events.try_recv().is_ok() {}
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn add_change_rename_delete_within_a_second() {
    let dir = TestDir::new("watch");
    let events = WindowsBackend::new().watch(dir.path());
    thread::sleep(Duration::from_millis(300));
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let steps: [(&str, &dyn Fn()); 4] = [
        ("新增", &|| fs::write(&a, b"1").unwrap()),
        ("修改", &|| fs::write(&a, b"22").unwrap()),
        ("改名", &|| fs::rename(&a, &b).unwrap()),
        ("刪除", &|| fs::remove_file(&b).unwrap()),
    ];
    for (name, step) in steps {
        settle(&events);
        let start = Instant::now();
        step();
        // 通知帶著有變的名稱；改名是舊名加新名。
        let Some(WatchEvent::Names(mut names)) = next(&events, SECOND) else {
            panic!("{name}沒有通知");
        };
        names.sort();
        let want: &[&str] = match name {
            "改名" => &["a", "b"],
            "刪除" => &["b"],
            _ => &["a"],
        };
        assert_eq!(names, want, "{name}");
        println!("{name}：{:?}", start.elapsed());
    }
}

#[test]
fn many_changes_are_merged() {
    let dir = TestDir::new("merge");
    let events = WindowsBackend::new().watch(dir.path());
    thread::sleep(Duration::from_millis(300));
    for i in 0..200 {
        fs::write(dir.path().join(i.to_string()), b"").unwrap();
    }
    thread::sleep(Duration::from_millis(600));
    // 沒人收的時候只留一則，後來的名稱併在下一則，一個都不漏。
    assert_eq!(events.len(), 1);
    let mut seen = std::collections::HashSet::new();
    while let Some(WatchEvent::Names(names)) = next(&events, SECOND) {
        seen.extend(names);
        if seen.len() == 200 {
            break;
        }
    }
    assert_eq!(seen.len(), 200);
    // 超過 256 個名稱：改成整個重列。
    settle(&events);
    for i in 0..300 {
        fs::write(dir.path().join(format!("x{i}")), b"").unwrap();
    }
    thread::sleep(Duration::from_millis(600));
    let mut all = next(&events, SECOND);
    while let Some(WatchEvent::Names(_)) = all {
        all = next(&events, SECOND);
    }
    assert!(matches!(all, Some(WatchEvent::Changed)), "{all:?}");
}

#[test]
fn watched_folder_can_be_renamed_and_deleted() {
    let dir = TestDir::new("rename-watched");
    let backend = WindowsBackend::new();
    for delete in [false, true] {
        let watched = dir.path().join(format!("w{delete}"));
        fs::create_dir(&watched).unwrap();
        let events = backend.watch(&watched);
        thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        if delete {
            fs::remove_dir(&watched).expect("監看中要能刪除");
        } else {
            fs::rename(&watched, dir.path().join("renamed")).expect("監看中要能改名");
        }
        loop {
            match next(&events, Duration::from_secs(2)) {
                Some(WatchEvent::Lost) => break,
                Some(WatchEvent::Changed | WatchEvent::Names(_)) => {}
                None => panic!("沒有 Lost（delete={delete}）"),
            }
        }
        println!("Lost（delete={delete}）：{:?}", start.elapsed());
        if delete {
            assert!(!watched.exists(), "handle 要放掉，資料夾才會真的消失");
        }
    }
}

#[test]
fn missing_folder_is_lost_and_dropping_releases() {
    let dir = TestDir::new("watch-drop");
    let backend = WindowsBackend::new();
    let events = backend.watch(&dir.path().join("none"));
    assert!(matches!(next(&events, SECOND), Some(WatchEvent::Lost)));

    let parent = dir.path().join("p");
    fs::create_dir_all(parent.join("child")).unwrap();
    let events = backend.watch(&parent.join("child"));
    thread::sleep(Duration::from_millis(200));
    drop(events);
    thread::sleep(Duration::from_millis(300));
    // 丟掉之後 handle 已關，上層可以改名。
    fs::rename(&parent, dir.path().join("p2")).unwrap();
}
