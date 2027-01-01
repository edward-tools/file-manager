//! `fields`：真的 `fm-ai.exe`（命令列與 MCP）只回要的欄位；寫錯會列出可用的。
//! 只在偵錯版跑：正式版不看 `FM_AI_PIPE`，會連到使用者開著的檔案總管。
#![cfg(all(windows, debug_assertions))]

mod common;

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Output, Stdio};

use common::*;
use serde_json::{Value, json};

const EXE: &str = env!("CARGO_BIN_EXE_fm-ai");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn command(pipe: &str, args: &[&str]) -> Command {
    let mut command = Command::new(EXE);
    command
        .args(["--lang", "zh"])
        .args(args)
        .env("FM_AI_PIPE", pipe)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

fn run(pipe: &str, args: &[&str]) -> (Output, Value) {
    let output = command(pipe, args).output().unwrap();
    let value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    (output, value)
}

fn fixture(name: &str) -> (Fixture, String) {
    let f = Fixture::new(name);
    f.file("A/a.txt", "abc");
    f.allow(&["A"]);
    let folder = f.text("A");
    (f, folder)
}

#[test]
fn the_command_line_takes_fields() {
    let (f, folder) = fixture("fields-exe");
    let (_, listed) = run(&f.pipe, &["list", &folder, "--fields", "size"]);
    assert_eq!(listed["items"]["items"], json!([{"size": 3}]));
    assert_eq!(listed["items"]["total"], 1);

    let (output, wrong) = run(&f.pipe, &["list", &folder, "--fields", "size,sise"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(wrong["error"]["code"], "bad_request");
    let message = wrong["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("sise") && message.contains("path, folder, link, size, modified"),
        "{message}"
    );

    // 沒有清單的指令不收。
    let (output, _) = run(&f.pipe, &["open", &folder, "--fields", "path"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn an_mcp_call_takes_fields() {
    let (f, folder) = fixture("fields-mcp");
    let call = |id: u32, name: &str, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
               "params": {"name": name, "arguments": arguments}})
        .to_string()
    };
    let input = [
        call(1, "list", json!({"folder": folder, "fields": ["path"]})),
        call(2, "list", json!({"folder": folder, "fields": ["nope"]})),
        call(3, "list", json!({"folder": folder, "fields": []})),
        call(4, "list", json!({"folder": folder})),
        call(5, "open", json!({"path": folder, "fields": ["path"]})),
    ]
    .join("\n");
    let mut child = command(&f.pipe, &["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let text = |n: usize| replies[n]["result"]["content"][0]["text"].as_str().unwrap();
    let row: Value = serde_json::from_str(text(0)).unwrap();
    assert_eq!(row["items"]["items"], json!([{"path": f.text("A/a.txt")}]));
    assert_eq!(replies[1]["result"]["isError"], true);
    assert!(text(1).contains("path, folder, link, size, modified"));
    // 空清單等於沒帶。
    assert_eq!(text(2), text(3));
    assert!(replies[4]["error"].is_object());
}
