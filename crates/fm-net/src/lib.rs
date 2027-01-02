//! 遠端連線引擎。`fm-net.exe` 是跟 `fm-dl.exe` 一樣、另外啟動的行程。
#![cfg(windows)]

pub mod connect;
pub mod cred;
pub mod detect;
pub mod engine;
mod ftp;
pub mod local;
pub mod login;
mod plan;
mod pool;
mod resume;
mod run;
pub mod session;
mod sftp;
mod stall;
mod transfer;
mod walk;

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

use fm_core::net::{Command, Event};
use tokio::sync::mpsc;
use zeroize::Zeroize;

use crate::engine::{Engine, Parts};

/// 一行指令最長這麼多位元組（一次選幾萬個項目也夠）。
const LONGEST_LINE: usize = 64 * 1024 * 1024;

fn write_event(event: &Event) {
    let Ok(mut line) = serde_json::to_string(event) else {
        return;
    };
    line.push('\n');
    // 對方不在了就寫不出去；標準輸入很快也會關閉。
    let mut out = io::stdout().lock();
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
}

fn read_commands(sender: &mpsc::UnboundedSender<Command>) {
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let parsed = (line.len() <= LONGEST_LINE).then(|| serde_json::from_slice(&line));
        let blank = line.trim_ascii().is_empty();
        // 回答裡可能有密碼，讀過就抹掉。
        line.zeroize();
        match parsed {
            Some(Ok(command)) => {
                if sender.send(command).is_err() {
                    break;
                }
            }
            Some(Err(_)) if blank => {}
            _ => write_event(&Event::Trouble {
                message: fm_core::t!(net::unknown_command).into(),
            }),
        }
    }
}

/// 用標準輸入輸出跑引擎。回傳結束代碼。
pub fn serve(state_dir: PathBuf) -> i32 {
    // 設定資料夾不給 AI 的下載寫。
    fm_win::keep_out::protect(&state_dir);
    // 預設的 panic 訊息可能帶出資料內容，只說在哪一行。
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        write_event(&Event::Trouble {
            message: fm_core::t!(net::internal_error_at(&at)),
        });
    }));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            write_event(&Event::Trouble {
                message: fm_core::t!(net::remote_start_failed(&error)),
            });
            return 1;
        }
    };
    let engine = Engine::new(Parts {
        connect: Arc::new(connect::Network),
        vault: Arc::new(cred::CredentialManager),
        bin: Arc::new(local::WindowsBin::new(&state_dir)),
        state_dir: Some(state_dir),
        output: Box::new(|event| write_event(&event)),
        idle_after: engine::IDLE_AFTER,
    });
    let (sender, commands) = mpsc::unbounded_channel();
    std::thread::spawn(move || read_commands(&sender));
    runtime.block_on(engine.run(commands));
    0
}
