//! 真的啟動 `fm-dl.exe`：強制結束、標準輸入關閉、重開續傳。
#![cfg(windows)]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use fm_core::download::{Command, Connections, Event, Item, ItemState};
use sha2::{Digest, Sha256};

struct Exe {
    child: Child,
    input: Option<ChildStdin>,
    events: Receiver<Event>,
}

impl Exe {
    fn start(state: &Path) -> Exe {
        let mut child = Process::new(env!("CARGO_BIN_EXE_fm-dl"))
            .arg("--state-dir")
            .arg(state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).unwrap());
            }
        });
        let input = child.stdin.take();
        Exe {
            child,
            input,
            events,
        }
    }

    fn send(&mut self, command: &Command) {
        let line = serde_json::to_string(command).unwrap();
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    fn until(&self, test: impl Fn(&Item) -> bool) -> Item {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(60)).unwrap();
            if let Event::Item(item) = event
                && test(&item)
            {
                return item;
            }
        }
    }

    /// 只結束自己啟動的這一個行程。
    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    /// 關掉標準輸入，回傳它花多久自己結束。
    fn close(mut self) -> Duration {
        let started = Instant::now();
        drop(self.input.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status}");
        started.elapsed()
    }
}

impl Drop for Exe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const SIZE: usize = 12 << 20;

fn sha(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

fn started(server: &Server, folder: &Folder) -> Exe {
    let mut exe = Exe::start(&folder.state());
    let new = new_download("a", server.url("big.bin"), folder, Connections::Fixed(4));
    exe.send(&Command::Start(new));
    // 至少過了一次每秒存檔（4 條各 1 MB/s，6 MB 約 1.5 秒）。
    exe.until(|i| i.done > 6 << 20);
    exe
}

fn finish_after_restart(server: &Server, folder: &Folder, data: &[u8]) {
    server.edit(|s| s.rate = None);
    let before = server.count();
    let mut exe = Exe::start(&folder.state());
    exe.send(&Command::List);
    let listed = exe.until(|_| true);
    assert_eq!(listed.state, ItemState::Paused);
    assert_eq!(server.count(), before, "不可以自動繼續");
    exe.send(&Command::Resume { id: "a".into() });
    let item = exe.until(|i| i.state == ItemState::Done);
    assert_eq!(sha(&fs::read(item.file.unwrap()).unwrap()), sha(data));
    assert_eq!(folder.names(), ["big.bin"]);
    let first = server.requests.lock().unwrap()[before].to_lowercase();
    assert!(!first.contains("bytes=0-"), "沒有接著上次：{first}");
    exe.close();
}

fn slow_server() -> (Server, Vec<u8>) {
    let data = payload(SIZE);
    let server = Server::start(Site::new(data.clone()));
    server.edit(|s| s.rate = Some(1 << 20));
    (server, data)
}

#[test]
fn killed_then_resumed() {
    let (server, data) = slow_server();
    let folder = Folder::new();
    started(&server, &folder).kill();
    assert_eq!(folder.names(), ["big.bin.fmdl", "big.bin.fmdl.json"]);
    finish_after_restart(&server, &folder, &data);
}

#[test]
fn input_closed_then_resumed() {
    let (server, data) = slow_server();
    let folder = Folder::new();
    let took = started(&server, &folder).close();
    assert!(took < Duration::from_secs(3), "{took:?}");
    println!("標準輸入關閉到結束：{took:?}");
    assert_eq!(folder.names(), ["big.bin.fmdl", "big.bin.fmdl.json"]);
    finish_after_restart(&server, &folder, &data);
}

#[test]
fn input_closed_while_the_server_is_silent() {
    let mut site = Site::new(payload(10));
    site.silent = true;
    let server = Server::start(site);
    let folder = Folder::new();
    let mut exe = Exe::start(&folder.state());
    let new = new_download("a", server.url("x"), &folder, Connections::Auto);
    exe.send(&Command::Start(new));
    while server.count() == 0 {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(exe.close() < Duration::from_secs(3));
}

#[test]
fn a_second_engine_cannot_share_the_records() {
    let folder = Folder::new();
    let mut first = Exe::start(&folder.state());
    first.send(&Command::List);
    thread::sleep(Duration::from_millis(500));
    let second = Exe::start(&folder.state());
    let event = second.events.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(event, Event::Trouble { .. }), "{event:?}");
    first.close();
}
