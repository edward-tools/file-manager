//! AI 動作紀錄：經管道伺服器的每一條路都寫在設定資料夾的 `ai-log.jsonl`，而且只寫固定欄位。

mod common;

use std::fs;
use std::sync::atomic::Ordering;

use common::*;
use fm_core::ai_log::Entry;
use fm_core::remote::Ask;

fn log(f: &Fixture) -> Vec<Entry> {
    fs::read_to_string(f.path("cfg/ai-log.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn told(entry: &Entry) -> (&str, &str, bool) {
    (&entry.tool, &entry.result, entry.confirmed)
}

#[test]
fn changes_are_logged_and_reading_is_not() {
    let f = Fixture::new("ai-log");
    f.file("A/a.txt", "CONTENT-7731");
    f.file("B/b.txt", "x");
    f.remote.follow(f.path("cfg"));
    f.allow(&["A"]);

    f.list(&f.text("A"));
    assert!(log(&f).is_empty(), "只看的不記");

    f.ask(Ask::RemoteAdd {
        name: "site".into(),
        host: "example.test".into(),
        user: "demo".into(),
        port: None,
        protocol: None,
        key: Some(r"C:\keys\SECRET-KEY-9".into()),
        agent: false,
        start: None,
        direct: false,
    });
    f.ask(Ask::Compress {
        output: f.text("B/out.zip"),
        sources: vec![f.text("A/a.txt")],
        replace: false,
    });

    // 做到一半的工作：結束時才寫，確認過的要看得出來。
    f.app.hold.store(true, Ordering::SeqCst);
    f.app.ask_user.store(true, Ordering::SeqCst);
    for output in ["A/one.zip", "A/two.zip"] {
        f.ask(Ask::Compress {
            output: f.text(output),
            sources: vec![f.text("A/a.txt")],
            replace: false,
        });
    }
    assert_eq!(log(&f).len(), 2);
    let second = f.app.held.lock().unwrap().pop().unwrap();
    let first = f.app.held.lock().unwrap().pop().unwrap();
    first.confirm();
    first.fail("CONTENT-7731");
    drop(second);

    let entries = log(&f);
    assert_eq!(
        entries.iter().map(told).collect::<Vec<_>>(),
        [
            // 假的畫面不接新增連線。
            ("remote_add", "failed", false),
            ("compress", "refused", false),
            ("compress", "failed", true),
            ("compress", "cancelled", false),
        ]
    );
    assert_eq!(entries[0].target, "demo@example.test:22");
    assert_eq!(entries[2].target, f.text("A/one.zip"));
    assert_eq!(entries[0].time.len(), "2026-12-31 13:45:00".len());
    let text = fs::read_to_string(f.path("cfg/ai-log.jsonl")).unwrap();
    for secret in ["SECRET-KEY-9", "CONTENT-7731"] {
        assert!(!text.contains(secret), "{text}");
    }
}
