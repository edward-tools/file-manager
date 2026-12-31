//! AI 看得到的全部文字，逐字對照 1.4.2 錄下的中文基準（`golden/zh.json`）。
//! 改了中文要重錄時：`FM_GOLDEN=write cargo test -p fm-ai --test golden`（要先確認是故意改的）。
//! 只在偵錯版跑：正式版不看 `FM_AI_PIPE`。
#![cfg(all(windows, debug_assertions))]

mod common;

use std::io::{Cursor, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use common::*;
use fm_ai::client::Client;
use fm_ai::mcp;
use fm_core::i18n::{self, Lang};
use fm_core::remote::{AiSwitches, Answer, Ask, Remote, RemoteEvent, RemoteSettings};
use serde_json::{Value, json};

const EXE: &str = env!("CARGO_BIN_EXE_fm-ai");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Lines = Vec<(String, String)>;

/// 暫存資料夾、時刻與版號每次不同：換成固定值。
fn normalize(value: &mut Value, root: &str) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                // 工作編號的起點每次不同。
                if (key == "modified" || key == "id" && value.as_u64() > Some(1000))
                    && value.is_number()
                {
                    *value = 0.into();
                } else if key == "text"
                    && let Some(inner) = value
                        .as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .filter(Value::is_object)
                {
                    *value = inner;
                    normalize(value, root);
                } else {
                    normalize(value, root);
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| normalize(v, root)),
        Value::String(text) => {
            *text = text
                .replace(root, "<root>")
                .replace(env!("CARGO_PKG_VERSION"), "<version>");
        }
        _ => {}
    }
}

fn add(out: &mut Lines, label: impl Into<String>, mut value: Value, root: &str) {
    normalize(&mut value, root);
    out.push((label.into(), value.to_string()));
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn protocol(out: &mut Lines) {
    let meta = |version: &str| json!({"io.modelcontextprotocol/protocolVersion": version, "io.modelcontextprotocol/clientCapabilities": {}});
    let request = |id: u32, method: &str, params: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
    };
    let input = [
        request(1, "initialize", json!({"protocolVersion": "2025-06-18"})),
        request(2, "server/discover", json!({"_meta": meta("2026-07-28")})),
        request(3, "tools/list", json!({})),
        "not json".to_owned(),
        "[1]".to_owned(),
        json!({"jsonrpc": "2.0", "id": 4}).to_string(),
        request(5, "nope", json!({})),
        request(6, "nope", json!({"_meta": meta("2026-07-28")})),
        request(7, "tools/list", json!({"_meta": meta("1999-01-01")})),
        request(
            8,
            "tools/list",
            json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}),
        ),
        request(9, "server/discover", json!({})),
        request(10, "tools/call", json!({})),
        request(11, "tools/call", json!({"name": "delete"})),
        request(12, "tools/call", json!({"name": "list", "arguments": []})),
        request(13, "tools/call", json!({"name": "list"})),
        request(
            14,
            "tools/call",
            json!({"name": "state", "arguments": {"cmd": "x"}}),
        ),
        "x".repeat(1024 * 1024 + 1),
    ]
    .join("\n");
    let output = Output::default();
    mcp::serve(
        Cursor::new(input.into_bytes()),
        output.clone(),
        |_: &Ask, _: Option<&str>| Answer::Opened { folder: "x".into() },
        |_: &Ask, _: Option<&str>| Answer::Opened { folder: "x".into() },
    )
    .unwrap();
    let bytes = output.0.lock().unwrap().clone();
    for (index, line) in String::from_utf8(bytes).unwrap().lines().enumerate() {
        add(
            out,
            format!("mcp {index}"),
            serde_json::from_str(line).unwrap(),
            "<none>",
        );
    }
}

struct Run<'a> {
    out: &'a mut Lines,
    f: &'a Fixture,
}

impl Run<'_> {
    fn call(&mut self, label: &str, request: Value) {
        let ask: Ask = serde_json::from_value(request).unwrap();
        let answer = serde_json::to_value(self.f.ask(ask)).unwrap();
        let root = self.f.root.to_str().unwrap().to_owned();
        add(self.out, label.to_owned(), answer, &root);
    }
}

fn replies(out: &mut Lines) {
    let f = Fixture::new("golden");
    f.file("A/a.txt", "one\n");
    f.file("A/b.txt", "two\n");
    f.file("A/same.txt", "one\n");
    f.file("A/big.bin", &"x".repeat(2 * 1024 * 1024 + 1));
    f.file("A/big2.bin", &"y".repeat(2 * 1024 * 1024 + 1));
    f.folder("A/sub");
    f.folder("B");
    f.file("out/o.txt", "1");
    f.allow(&["A"]);
    let a = f.text("A");
    let file = f.text("A/a.txt");
    let other = f.text("A/b.txt");
    let outside = f.text("out/o.txt");
    let mut r = Run { out, f: &f };

    r.call("list", json!({"cmd": "list", "folder": a}));
    r.call(
        "list outside",
        json!({"cmd": "list", "folder": f.text("out")}),
    );
    r.call("search empty", json!({"cmd": "search", "text": " "}));
    r.f.search.indexing.store(true, Ordering::SeqCst);
    r.f.search.hits.lock().unwrap().push(f.path("A/a.txt"));
    r.call("search indexing", json!({"cmd": "search", "text": "a"}));
    r.f.search.indexing.store(false, Ordering::SeqCst);
    r.call(
        "search in",
        json!({"cmd": "search", "text": "a", "under": a}),
    );
    r.call("state", json!({"cmd": "state"}));
    r.call("open", json!({"cmd": "open", "path": file}));
    *f.app.refuse.lock().unwrap() = Some("refused".into());
    r.call("open refused", json!({"cmd": "open", "path": a}));
    *f.app.refuse.lock().unwrap() = None;

    r.call("hash", json!({"cmd": "hash", "path": file}));
    r.call("hash folder", json!({"cmd": "hash", "path": a}));
    r.call("hash outside", json!({"cmd": "hash", "path": outside}));
    r.call(
        "compare",
        json!({"cmd": "compare", "first": file, "second": other}),
    );
    r.call(
        "compare mixed",
        json!({"cmd": "compare", "first": file, "second": a}),
    );
    r.call(
        "compare big",
        json!({"cmd": "compare", "first": f.text("A/big.bin"), "second": f.text("A/big2.bin")}),
    );
    r.call("duplicates", json!({"cmd": "duplicates", "folder": a}));
    r.call("git", json!({"cmd": "git_status", "folder": a}));
    r.call("who", json!({"cmd": "who_locks", "file": file}));

    r.call("image nothing", json!({"cmd": "image", "sources": [file]}));
    r.call(
        "image none",
        json!({"cmd": "image", "sources": [], "to": "png"}),
    );
    for (label, extra) in [
        ("image to", json!({"to": "xyz"})),
        ("image zero", json!({"percent": 0})),
        ("image both", json!({"percent": 5, "width": 5})),
        ("image rotate", json!({"rotate": 45})),
        ("image flip", json!({"flip": "x"})),
        ("image quality", json!({"quality": 0})),
        ("image run", json!({"to": "png"})),
    ] {
        let mut request = json!({"cmd": "image", "sources": [file]});
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        r.call(label, request);
    }
    r.call(
        "encode bad",
        json!({"cmd": "encode", "file": file, "to": "x"}),
    );
    r.call(
        "encode newline",
        json!({"cmd": "encode", "file": file, "to": "utf-8", "newline": "x"}),
    );
    r.call(
        "encode run",
        json!({"cmd": "encode", "file": file, "to": "utf-8"}),
    );
    r.call("split zero", json!({"cmd": "split", "file": file, "mb": 0}));
    r.call("split run", json!({"cmd": "split", "file": file, "mb": 1}));
    r.call("join not a piece", json!({"cmd": "join", "file": file}));
    r.call("extract run", json!({"cmd": "extract", "archive": file}));
    r.call(
        "compress extension",
        json!({"cmd": "compress", "output": f.text("A/o.bin"), "sources": [file]}),
    );
    r.call(
        "compress empty",
        json!({"cmd": "compress", "output": f.text("A/o.zip"), "sources": []}),
    );
    r.call(
        "compress run",
        json!({"cmd": "compress", "output": f.text("A/o.zip"), "sources": [file]}),
    );
    r.call("mount", json!({"cmd": "mount", "iso": file}));
    r.call("unmount", json!({"cmd": "unmount", "iso": file}));
    r.call("job unknown", json!({"cmd": "job", "id": 999}));

    r.call("sites no screen", json!({"cmd": "remote_sites"}));
    r.call(
        "add protocol",
        json!({"cmd": "remote_add", "name": "n", "host": "h", "user": "u", "protocol": "x", "direct": true}),
    );
    r.call(
        "add no screen",
        json!({"cmd": "remote_add", "name": "n", "host": "h", "user": "u", "direct": true}),
    );
    for (label, request) in [
        (
            "list empty",
            json!({"cmd": "remote_list", "connection": " "}),
        ),
        (
            "list path",
            json!({"cmd": "remote_list", "connection": "c", "folder": "x"}),
        ),
        ("list run", json!({"cmd": "remote_list", "connection": "c"})),
        (
            "download root",
            json!({"cmd": "remote_download", "connection": "c", "paths": ["/"], "into": a}),
        ),
        (
            "download none",
            json!({"cmd": "remote_download", "connection": "c", "paths": [], "into": a}),
        ),
        (
            "download run",
            json!({"cmd": "remote_download", "connection": "c", "paths": ["/x"], "into": a}),
        ),
        (
            "upload none",
            json!({"cmd": "remote_upload", "connection": "c", "sources": [], "into": "/d"}),
        ),
        (
            "upload run",
            json!({"cmd": "remote_upload", "connection": "c", "sources": [file], "into": "/d", "replace": true}),
        ),
        (
            "rename root",
            json!({"cmd": "remote_rename", "connection": "c", "path": "/", "name": "n"}),
        ),
        (
            "rename name",
            json!({"cmd": "remote_rename", "connection": "c", "path": "/x", "name": "a/b"}),
        ),
        (
            "rename run",
            json!({"cmd": "remote_rename", "connection": "c", "path": "/x", "name": "n"}),
        ),
        (
            "delete many",
            json!({"cmd": "remote_delete", "connection": "c", "paths": vec!["/x"; 101]}),
        ),
        (
            "delete root",
            json!({"cmd": "remote_delete", "connection": "c", "paths": ["/"]}),
        ),
        (
            "delete none",
            json!({"cmd": "remote_delete", "connection": "c", "paths": []}),
        ),
        (
            "delete run",
            json!({"cmd": "remote_delete", "connection": "c", "paths": ["/x", "/y"]}),
        ),
        (
            "move run",
            json!({"cmd": "remote_move", "connection": "c", "paths": ["/x", "/y"], "into": "/d"}),
        ),
    ] {
        r.call(label, request);
    }

    // 等使用者回答、取消中。
    f.app.hold.store(true, Ordering::SeqCst);
    f.app.ask_user.store(true, Ordering::SeqCst);
    r.call("waiting", json!({"cmd": "remote_list", "connection": "c"}));
    let id = f.app.held.lock().unwrap().last().unwrap().id;
    r.call("waiting job", json!({"cmd": "job", "id": id}));
    let waited = id.to_string();
    f.app.hold.store(false, Ordering::SeqCst);
    f.app.held.lock().unwrap().clear();

    // 開關關掉。
    let apply = |allow: AiSwitches| {
        f.remote
            .apply(RemoteSettings {
                enabled: true,
                folders: vec![f.path("A")],
                allow,
            })
            .recv_blocking()
            .unwrap()
            .unwrap();
    };
    apply(AiSwitches {
        look: false,
        create: false,
        download: false,
        upload: false,
        ..Default::default()
    });
    r.call("look off", json!({"cmd": "list", "folder": a}));
    r.call("sites off", json!({"cmd": "remote_sites"}));
    r.call("create off", json!({"cmd": "join", "file": file}));
    apply(AiSwitches::default());

    let root = f.root.to_str().unwrap().to_owned();
    let events = f.remote.events();
    let mut index = 0;
    while let Ok(event) = events.try_recv() {
        if let RemoteEvent::Log(line) = event {
            index += 1;
            add(
                out,
                format!("log {index}"),
                json!([line.what.replace(&waited, "<job>"), line.refused]),
                &root,
            );
        }
    }
    for (index, title) in f.app.titles.lock().unwrap().iter().enumerate() {
        add(out, format!("title {index}"), json!(title), &root);
    }
}

fn client(out: &mut Lines) {
    let name = format!(
        r"\\.\pipe\FileManager.AI.golden-absent-{}",
        std::process::id()
    );
    for (label, running) in [("closed", (|| false) as fn() -> bool), ("off", || true)] {
        let mut client = Client::new(Some(name.clone())).unwrap();
        client.assume_running(running);
        let answer = client.ask(&Ask::State);
        add(
            out,
            format!("client {label}"),
            serde_json::to_value(answer).unwrap(),
            "<none>",
        );
    }
    let mut client = Client::new(Some(name)).unwrap();
    client.assume_running(|| false);
    let answer = client.ask(&Ask::Search {
        text: "x".repeat(70_000),
        under: None,
    });
    add(
        out,
        "client too big",
        serde_json::to_value(answer).unwrap(),
        "<none>",
    );
}

/// 一個暫時資料夾，放掉就刪。
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 真的執行檔。設定的位置指到暫時資料夾，語言由那裡的設定決定。
fn command_line(out: &mut Lines, language: &str) {
    let local = Folder(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("golden-local-{}", std::process::id())),
    );
    let config = local.0.join("FileManagerFm");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("language.json"), json!(language).to_string()).unwrap();
    for (words, pipe) in [
        (&["--help"][..], ""),
        (&["help"], ""),
        (&["version"], ""),
        (&[], ""),
        (&["delete", "x"], ""),
        (&["state"], "bad"),
        (&["mcp"], "bad"),
    ] {
        let output = Command::new(EXE)
            .args(words)
            .env("LOCALAPPDATA", &local.0)
            .env("FM_AI_PIPE", pipe)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        add(
            out,
            format!("fm-ai {} {pipe}", words.join(" ")),
            json!({
                "stdout": text(output.stdout),
                "stderr": text(output.stderr),
                "exit": output.status.code(),
            }),
            "<none>",
        );
    }
}

fn everything(language: Lang) -> Lines {
    // 伺服器在背景執行緒回覆，要設整個程式的語言。
    i18n::set(language);
    let mut out = Vec::new();
    protocol(&mut out);
    replies(&mut out);
    client(&mut out);
    command_line(
        &mut out,
        match language {
            Lang::Zh => "Zh",
            Lang::En => "En",
        },
    );
    out
}

/// 欄位的先後看整個工作區開了哪些 serde_json 功能：JSON 照內容比，每個字串仍要逐字一樣。
fn meaning(text: &str) -> Value {
    fn open(value: &mut Value) {
        match value {
            Value::Object(map) => map.values_mut().for_each(open),
            Value::Array(list) => list.iter_mut().for_each(open),
            Value::String(text) => {
                if let Ok(mut inner @ Value::Object(_)) = serde_json::from_str(text) {
                    open(&mut inner);
                    *value = inner;
                }
            }
            _ => {}
        }
    }
    let mut value = serde_json::from_str(text).unwrap_or_else(|_| text.into());
    open(&mut value);
    value
}

/// 英文版要有一樣的欄位與筆數，而且沒有中文字。
fn same_shape(zh: &Value, en: &Value, label: &str) {
    match (zh, en) {
        (Value::Object(zh), Value::Object(en)) => {
            let keys =
                |map: &serde_json::Map<String, Value>| map.keys().cloned().collect::<Vec<_>>();
            assert_eq!(keys(zh), keys(en), "{label}");
            for (key, value) in zh {
                same_shape(value, &en[key], label);
            }
        }
        (Value::Array(zh), Value::Array(en)) => {
            assert_eq!(zh.len(), en.len(), "{label}");
            zh.iter()
                .zip(en)
                .for_each(|(zh, en)| same_shape(zh, en, label));
        }
        (Value::String(_), Value::String(en)) => assert!(
            !en.chars()
                .any(|c| matches!(c, '\u{3001}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')),
            "{label}: {en}"
        ),
        _ => assert_eq!(zh, en, "{label}"),
    }
}

/// 語言是整個程式共用的，兩種語言要在同一個測試裡輪流跑。
#[test]
fn chinese_is_word_for_word_1_4_2_and_english_matches_its_shape() {
    let got = everything(Lang::Zh);
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/zh.json");
    if std::env::var_os("FM_GOLDEN").is_some_and(|v| v == "write") {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
    }
    let want: Lines = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let labels = |l: &Lines| l.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&got), labels(&want));
    for ((label, got), (_, want)) in got.iter().zip(&want) {
        assert_eq!(meaning(got), meaning(want), "{label}");
    }
    let english = everything(Lang::En);
    assert_eq!(labels(&english), labels(&got));
    for ((label, zh), (_, en)) in got.iter().zip(&english) {
        same_shape(&meaning(zh), &meaning(en), label);
    }
}
