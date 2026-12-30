//! 下載紀錄與語言。`Command::Language` 改的是整個行程，所以自己一個測試程式、只有一條測試。
#![cfg(windows)]

use std::sync::Arc;
use std::sync::mpsc;

use fm_core::download::{Command, Event, Item, ItemState, Note};
use fm_core::i18n::Lang;
use fm_dl::disk::RealDisk;
use fm_dl::engine::{Engine, Message};
use fm_dl::job::{Env, Tuning};
use fm_dl::winhttp::{Shared, WinHttp};

/// 1.4.2 寫的兩筆：說明與失敗原因是整句中文。
const OLD: &str = r#"
{"id":"old-paused","url":"https://example.invalid/a.zip","folder":"C:\\x","connections":"auto",
 "sha256":null,"files":null,"name":"a.zip","host":"example.invalid","file":null,"state":"paused",
 "done":10,"total":100,"single":false,"plain":false,"note":"已下載的部分還留著。","web_ok":false},
{"id":"old-failed","url":"https://example.invalid/b.zip","folder":"C:\\x","connections":"auto",
 "sha256":null,"files":null,"name":"b.zip","host":"example.invalid","file":null,
 "state":{"failed":{"message":"伺服器拒絕（403）。"}},
 "done":0,"total":null,"single":false,"plain":false,"note":null}
"#;

fn new_record() -> String {
    let message = serde_json::to_string(&Note::ServerRefused { status: 403 }.code()).unwrap();
    let note = serde_json::to_string(&Note::PartKept.code()).unwrap();
    format!(
        r#"{{"id":"new","url":"https://example.invalid/c.zip","folder":"C:\\x","connections":"auto",
        "sha256":null,"files":null,"name":"c.zip","host":"example.invalid","file":null,
        "state":{{"failed":{{"message":{message}}}}},
        "done":0,"total":null,"single":false,"plain":false,"note":{note}}}"#
    )
}

fn said(items: &[Item], id: &str) -> (String, Option<String>) {
    let item = items.iter().rfind(|i| i.id == id).expect("有這一項");
    let message = match &item.state {
        ItemState::Failed { message } => message.clone(),
        _ => String::new(),
    };
    (message, item.note.clone())
}

#[test]
fn old_sentences_stay_and_codes_follow_the_language() {
    let dir = std::env::temp_dir().join(format!("fm-dl-language-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let records = format!("[{OLD},{}]", new_record());
    std::fs::write(dir.join("downloads.json"), records).unwrap();

    let env = Env {
        transport: Arc::new(Shared(Arc::new(WinHttp::new().unwrap()))),
        disk: Arc::new(RealDisk),
        limiter: Arc::default(),
        tuning: Tuning::default(),
    };
    let (sender, messages) = mpsc::channel();
    let (output, events) = mpsc::channel();
    let engine = Engine::new(
        env,
        dir.clone(),
        sender.clone(),
        Box::new(move |event| output.send(event).unwrap()),
    )
    .unwrap();
    for command in [
        Command::List,
        Command::Language { lang: Lang::En },
        Command::List,
    ] {
        sender.send(Message::Command(command)).unwrap();
    }
    sender.send(Message::Closed).unwrap();
    engine.run(&messages);

    let items: Vec<Item> = events
        .try_iter()
        .filter_map(|e| match e {
            Event::Item(item) => Some(item),
            _ => None,
        })
        .collect();
    let (chinese, english) = items.split_at(items.len() / 2);
    let kept = Some("已下載的部分還留著。".to_owned());
    assert_eq!(said(chinese, "new").0, "伺服器拒絕（403）。");
    assert_eq!(said(chinese, "new").1, kept);
    assert_eq!(said(english, "new").0, "The server refused (403).");
    assert_eq!(
        said(english, "new").1.as_deref(),
        Some("The downloaded part is kept.")
    );
    // 舊紀錄的整句照原樣。
    assert_eq!(said(english, "old-paused").1, kept);
    assert_eq!(said(english, "old-failed").0, "伺服器拒絕（403）。");

    // 存回去的：原欄位是舊版看得懂的字（存檔當下的語言），代號另放；舊紀錄的整句照原樣。
    let saved = std::fs::read_to_string(dir.join("downloads.json")).unwrap();
    assert!(
        saved.contains(r#""note":"The downloaded part is kept.""#),
        "{saved}"
    );
    assert!(saved.contains("note_code") && saved.contains("PartKept"));
    assert!(saved.contains("error_code") && saved.contains("ServerRefused"));
    assert!(saved.contains("已下載的部分還留著。"));
    let _ = std::fs::remove_dir_all(dir);
}
