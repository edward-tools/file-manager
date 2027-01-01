//! AI 選工具對不對：`choice/requests.json` 的 20 個要求，各開一個全新的模型工作，
//! 看它第一個呼叫的工具（`state` 只是先看畫面，不算）。順便數工具說明的字數。
//!
//! 會真的呼叫模型，平常不跑。只接這裡開的測試管道與暫存資料夾：
//! `cargo test --locked -p fm-ai --test choice -- --ignored --nocapture`
//! `CHOICE_AGENT=codex` 改用 Codex；`CHOICE_ONLY=z01,e03` 只跑幾題。
#![cfg(all(windows, debug_assertions))]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

const EXE: &str = env!("CARGO_BIN_EXE_fm-ai");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 一題最多等多久。
const PATIENCE: Duration = Duration::from_secs(180);

/// `tools/list` 與 `initialize` 裡給模型看的說明總字數。
fn words(lang: &str, pipe: &str) -> (usize, usize, usize) {
    let mut child = Command::new(EXE)
        .args(["--lang", lang, "mcp"])
        .env("FM_AI_PIPE", pipe)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ];
    let mut stdin = child.stdin.take().unwrap();
    for message in input {
        writeln!(stdin, "{message}").unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let count = |value: &Value| value.as_str().map_or(0, |s| s.chars().count());
    let instructions = count(&replies[0]["result"]["instructions"]);
    let mut tools = 0;
    let mut parameters = 0;
    for tool in replies[1]["result"]["tools"].as_array().unwrap() {
        tools += count(&tool["description"]);
        for field in tool["inputSchema"]["properties"]
            .as_object()
            .into_iter()
            .flatten()
        {
            parameters += count(&field.1["description"]);
        }
    }
    (instructions, tools, parameters)
}

/// 一行輸出裡的 MCP 工具呼叫。
fn calls(agent: &str, line: &Value) -> Vec<String> {
    if agent == "codex" {
        let item = &line["item"];
        return match (line["type"].as_str(), item["type"].as_str()) {
            (Some("item.started"), Some("mcp_tool_call")) => item["tool"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
    }
    let content = line["message"]["content"].as_array();
    content
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "tool_use")
        .filter_map(|part| part["name"].as_str()?.strip_prefix("mcp__fm__"))
        .map(str::to_owned)
        .collect()
}

fn command(agent: &str, lang: &str, pipe: &str, folder: &Path) -> Command {
    // npm 裝的是 `.cmd`，經 `cmd /c` 啟動；要求走標準輸入，不放在命令列上。
    let mut command = Command::new("cmd");
    command.args(["/c", agent]);
    if agent == "codex" {
        let toml = |text: &str| Value::String(text.to_owned()).to_string();
        command
            .args([
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--ignore-user-config",
            ])
            .args(["--sandbox", "read-only", "-c"])
            .arg(format!("mcp_servers.fm.command={}", toml(EXE)))
            .arg("-c")
            .arg(format!(r#"mcp_servers.fm.args=["--lang","{lang}","mcp"]"#))
            .arg("-c")
            .arg(format!("mcp_servers.fm.env={{FM_AI_PIPE={}}}", toml(pipe)))
            .arg("-");
    } else {
        let config = folder.join(format!("mcp-{lang}.json"));
        let server = json!({"mcpServers": {"fm": {
            "command": EXE,
            "args": ["--lang", lang, "mcp"],
            "env": {"FM_AI_PIPE": pipe},
        }}});
        std::fs::write(&config, server.to_string()).unwrap();
        command
            .args(["-p", "--model", "sonnet", "--tools", ""])
            .args(["--strict-mcp-config", "--mcp-config"])
            .arg(&config)
            .args(["--setting-sources", "", "--allowedTools", "mcp__fm"])
            .args(["--output-format", "stream-json", "--verbose"])
            .arg("--no-session-persistence")
            .env("ENABLE_TOOL_SEARCH", "false");
    }
    command
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// 第一個呼叫的工具；看到就停掉那個工作（只停自己開的這一棵）。
fn first_call(agent: &str, mut command: Command, ask: &str, only_state: bool) -> String {
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(ask.as_bytes()).unwrap();
    drop(stdin);
    let output = BufReader::new(child.stdout.take().unwrap());
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        for line in output.lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let until = Instant::now() + PATIENCE;
    let mut seen = String::from("（沒有呼叫）");
    'read: while let Ok(line) =
        receive.recv_timeout(until.saturating_duration_since(Instant::now()))
    {
        let Ok(line) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        for name in calls(agent, &line) {
            let done = only_state || name != "state";
            seen = name;
            if done {
                break 'read;
            }
        }
    }
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.wait();
    seen
}

#[test]
#[ignore = "會呼叫模型"]
fn the_right_tool_is_chosen() {
    let agent = std::env::var("CHOICE_AGENT").unwrap_or_else(|_| "claude".into());
    let only = std::env::var("CHOICE_ONLY").unwrap_or_default();
    let requests: Vec<Value> = serde_json::from_str(include_str!("choice/requests.json")).unwrap();

    let f = Fixture::new("choice");
    for file in [
        "示範/工作/草稿.txt",
        "示範/工作/預算.xlsx",
        "示範/工作/報價單.docx",
        "示範/備份/舊.txt",
        "示範/下載/照片.zip",
        "示範/下載/setup.exe",
        "示範/下載/舊安裝檔.exe",
        "示範/照片/a.jpg",
        "示範/照片/b.jpg",
        "示範/程式/main.rs",
    ] {
        f.file(file, "demo");
    }
    f.allow(&["示範"]);
    let demo = f.text("示範");

    for lang in ["zh", "en"] {
        let (instructions, tools, parameters) = words(lang, &f.pipe);
        println!(
            "字數 {lang}：instructions {instructions}＋工具 {tools}＋參數 {parameters}＝{}",
            instructions + tools + parameters
        );
    }

    let mut right = 0;
    let mut total = 0;
    for request in &requests {
        let id = request["id"].as_str().unwrap();
        if !only.is_empty() && !only.split(',').any(|o| o == id) {
            continue;
        }
        let lang = request["lang"].as_str().unwrap();
        let ask = request["ask"].as_str().unwrap().replace(r"D:\示範", &demo);
        let expect = request["expect"].as_array().unwrap();
        let wants = |name: &str| expect.iter().any(|e| e == name);
        let command = command(&agent, lang, &f.pipe, &f.root);
        let got = first_call(&agent, command, &ask, wants("state"));
        total += 1;
        right += usize::from(wants(&got));
        let mark = if wants(&got) { "對" } else { "錯" };
        println!("{id} {mark} {got}");
    }
    println!("{agent}：{right}/{total}");
}
