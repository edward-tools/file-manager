//! 真的啟動 `fm-net.exe`（不需要伺服器）：標準輸入關掉就結束、被關掉時回報。

mod client;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command as Run, Stdio};
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{Command, Event, FailKind, RemotePath, Servers};

fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn closing_standard_input_ends_the_process() {
    let state = temp("state");
    let mut child = Run::new(ENGINE)
        .args(["--state-dir".as_ref(), state.as_os_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    // 正在等一個沒人回應的伺服器時也要能結束。
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let commands = [
        Command::Site {
            site: Box::new(site("a", port, "u")),
        },
        Command::List {
            id: 1,
            site: "a".into(),
            path: None,
        },
    ];
    for command in commands {
        writeln!(input, "{}", serde_json::to_string(&command).unwrap()).unwrap();
    }
    writeln!(input, "not json").unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("trouble"), "{line}");
    std::thread::sleep(Duration::from_millis(300));
    let closed = Instant::now();
    drop(input);
    while child.try_wait().unwrap().is_none() {
        assert!(closed.elapsed() < Duration::from_secs(8), "沒有結束");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("關掉標準輸入後 {:?} 結束", closed.elapsed());
}

#[test]
fn the_main_program_side_reports_and_restarts() {
    let mut client = Client::new(site("a", closed_port(), "u"));
    let (kind, message) = client.list(None).unwrap_err();
    assert_eq!(kind, FailKind::Unreachable, "{message}");
    let first = client.servers.engine_pid().unwrap();

    // 只關自己啟動的這一個。
    let status = Run::new("taskkill")
        .args(["/F", "/PID", &first.to_string()])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    loop {
        if let Event::Trouble { message } = client.next() {
            assert!(message.contains("意外結束"), "{message}");
            break;
        }
    }
    assert_eq!(client.servers.engine_pid(), None);

    // 下一個指令重新啟動，連線設定會再送一次。
    let (kind, message) = client.list(None).unwrap_err();
    assert_eq!(kind, FailKind::Unreachable, "{message}");
    assert_ne!(client.servers.engine_pid().unwrap(), first);

    // 等著的指令在引擎死掉時要有回覆。
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut other = client.site.clone();
    other.id = "b".into();
    other.port = silent.local_addr().unwrap().port();
    client.servers.send(Command::Site {
        site: Box::new(other),
    });
    client.servers.send(Command::List {
        id: 99,
        site: "b".into(),
        path: Some(RemotePath::parse("/").unwrap()),
    });
    std::thread::sleep(Duration::from_millis(300));
    let pid = client.servers.engine_pid().unwrap();
    Run::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    loop {
        if let Event::Failed { id: 99, .. } = client.next() {
            break;
        }
    }
    client.shut_down();
    assert_eq!(client.servers.engine_pid(), None);
}
