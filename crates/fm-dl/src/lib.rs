//! 下載引擎。`fm-dl.exe` 是檔案總管裡唯一會連網的部分。
#![cfg(windows)]

pub mod disk;
pub mod engine;
pub mod headers;
pub mod job;
pub mod limit;
pub mod login;
pub mod name;
pub mod net;
pub mod plan;
pub mod progress;
pub mod scale;
pub mod store;
pub mod system;
pub mod url;
pub mod winhttp;

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;

use fm_core::download::{Command, Event};

use crate::engine::{Engine, Message};
use crate::job::{Env, Tuning};

/// 一行指令最長這麼多位元組。
const LONGEST_LINE: usize = 64 * 1024;

fn write_event(event: &Event) {
    let Ok(mut line) = serde_json::to_string(event) else {
        return;
    };
    line.push('\n');
    // 對方不在了就寫不出去；標準輸入很快也會關閉。
    let mut out = io::stdout().lock();
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
}

fn read_commands(sender: &Sender<Message>) {
    for line in io::stdin().lock().split(b'\n') {
        let Ok(line) = line else {
            break;
        };
        if line.len() > LONGEST_LINE {
            continue;
        }
        match serde_json::from_slice::<Command>(&line) {
            Ok(command) => {
                if sender.send(Message::Command(command)).is_err() {
                    return;
                }
            }
            Err(_) if line.trim_ascii().is_empty() => {}
            Err(_) => write_event(&Event::Trouble {
                message: fm_core::t!(dl::unknown_command).into(),
            }),
        }
    }
    let _ = sender.send(Message::Closed);
}

/// 用標準輸入輸出跑引擎。回傳結束代碼。
pub fn serve(state_dir: PathBuf) -> i32 {
    let trouble = |message: String| {
        write_event(&Event::Trouble { message });
        1
    };
    let http = match winhttp::WinHttp::new() {
        Ok(http) => Arc::new(http),
        Err(error) => return trouble(fm_core::download::render(&error.message)),
    };
    let env = Env {
        transport: Arc::new(winhttp::Shared(http)),
        disk: Arc::new(disk::RealDisk),
        limiter: Arc::default(),
        tuning: Tuning::default(),
    };
    let (sender, messages) = mpsc::channel();
    let output = Box::new(|event: Event| write_event(&event));
    let engine = match Engine::new(env, state_dir, sender.clone(), output) {
        Ok(engine) => engine.with_system(Box::new(system::Real)),
        Err(message) => return trouble(message),
    };
    thread::spawn(move || read_commands(&sender));
    engine.run(&messages);
    0
}
