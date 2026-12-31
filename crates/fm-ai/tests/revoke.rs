//! 使用者收回權限（移除資料夾、關掉「AI 連線」）之後，做到一半的工作要跟著停。

mod common;

use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};

use common::*;
use fm_core::remote::{Answer, Ask};
use fm_core::settings::{Settings, Store};

/// 在另一條執行緒要求壓縮；假的畫面收下工作但不做。
fn compress(f: &Fixture, folder: &str) -> JoinHandle<Answer> {
    let mut client = f.client();
    let ask = Ask::Compress {
        output: f.text(&format!("{folder}/out.zip")),
        sources: vec![f.text(&format!("{folder}/a.txt"))],
        replace: false,
    };
    thread::spawn(move || client.ask(&ask))
}

fn two_jobs(f: &Fixture) -> Vec<JoinHandle<Answer>> {
    f.file("A/a.txt", "1");
    f.file("B/a.txt", "1");
    f.app.hold.store(true, Ordering::SeqCst);
    f.allow(&["A", "B"]);
    let held = |n: usize| move || f.app.held.lock().unwrap().len() == n;
    let first = compress(f, "A");
    wait_until("第一個工作", held(1));
    let second = compress(f, "B");
    wait_until("第二個工作", held(2));
    vec![first, second]
}

fn cancelled(f: &Fixture) -> Vec<bool> {
    let held = f.app.held.lock().unwrap();
    held.iter().map(|t| t.cancelled()).collect()
}

fn finish(f: &Fixture, asked: Vec<JoinHandle<Answer>>) {
    f.app.held.lock().unwrap().clear();
    for thread in asked {
        thread.join().unwrap();
    }
}

#[test]
fn removing_a_folder_cancels_only_the_jobs_that_touch_it() {
    let f = Fixture::new("revoke-folder");
    let asked = two_jobs(&f);
    f.apply(true, &["B"]).unwrap();
    wait_until("移除的那個取消", || cancelled(&f)[0]);
    assert_eq!(cancelled(&f), [true, false]);
    finish(&f, asked);
}

/// 兩個工作都還在二十秒內（還沒回工作編號）。
#[test]
fn turning_the_link_off_cancels_every_job() {
    let f = Fixture::new("revoke-off");
    let asked = two_jobs(&f);
    f.apply(false, &["A", "B"]).unwrap();
    wait_until("全部取消", || cancelled(&f) == [true, true]);
    finish(&f, asked);
}

/// 撤銷掉的工作，動作紀錄不可以寫成做完了。
#[test]
fn a_revoked_job_is_not_logged_as_done() {
    let f = Fixture::new("revoke-log");
    f.remote.follow(f.path("cfg"));
    let asked = two_jobs(&f);
    f.apply(false, &["A", "B"]).unwrap();
    wait_until("全部取消", || cancelled(&f) == [true, true]);
    finish(&f, asked);
    let read = || std::fs::read_to_string(f.path("cfg/ai-log.jsonl")).unwrap_or_default();
    wait_until("兩筆紀錄", || read().lines().count() == 2);
    for line in read().lines() {
        let entry: fm_core::ai_log::Entry = serde_json::from_str(line).unwrap();
        assert_eq!(entry.tool, "compress");
        assert_ne!(entry.result, "done", "{line}");
    }
}

/// 別的視窗改了設定檔，這邊沒有任何新的要求進來。
#[test]
fn another_window_taking_a_folder_away_cancels_the_job_too() {
    let f = Fixture::new("revoke-follow");
    let store = Store::new(f.path("config"));
    let write = |folders: &[&str]| {
        let mut settings = Settings::default();
        settings.remote.enabled = true;
        settings.remote.folders = folders.iter().map(|n| f.path(n)).collect();
        store.save(&settings).unwrap();
    };
    write(&["A", "B"]);
    f.remote.follow(f.path("config"));
    let asked = two_jobs(&f);
    write(&["B"]);
    wait_until("移除的那個取消", || cancelled(&f)[0]);
    assert_eq!(cancelled(&f), [true, false]);
    finish(&f, asked);
}
