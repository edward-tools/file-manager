//! AI 介面的管道伺服器（`fm_core::remote::Remote`）。白名單檢查全部在這個資料夾裡。
//!
//! - `guard`：文字路徑 → 真正位置 → 在不在允許的資料夾。
//! - `answer`、`tools`：每個指令。
//! - `jobs`：AI 開的工作與掛載的光碟。
//! - `server`：具名管道、連線與期限。
//!
//! 這裡只讀。要改東西的指令（解壓、壓縮、掛載）交給畫面，走檔案總管自己的引擎與工作列。

mod answer;
mod extra;
pub(crate) mod guard;
mod jobs;
mod plan;
mod propose;
mod record;
mod server;
mod sites;
mod tools;

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use async_channel::Receiver;
use fm_core::api::{Backend, ErrorKind, FmError, Reply};
use fm_core::archive::Archives;
use fm_core::remote::{AppCall, Remote, RemoteEvent, RemoteSettings};
use fm_core::search::Search;

use self::server::{Server, Shared};
use crate::{error, reply};

/// 畫面還沒處理的要求最多幾個。
const CALLS_KEPT: usize = 16;
/// 畫面還沒收的事件最多幾個，滿了丟最舊的。
const EVENTS_KEPT: usize = 256;

type Command = (RemoteSettings, reply::Once<()>);

/// 管道被另一個視窗占著時多久試一次接手；在服務時多久看一次設定檔有沒有被收緊。
const TAKE_OVER: Duration = Duration::from_millis(500);

pub struct WindowsRemote {
    shared: Arc<Shared>,
    /// 一條執行緒照順序開關管道。
    commands: Option<mpsc::Sender<Command>>,
    manager: Option<JoinHandle<()>>,
    calls: Mutex<Option<Receiver<AppCall>>>,
    events: Receiver<RemoteEvent>,
}

impl WindowsRemote {
    /// `pipe_name` 是完整的管道名稱（`\\.\pipe\…`），`None` 用正式名稱。
    /// 建好時是關的，要 `apply` 才有管道。
    pub fn new(
        backend: Arc<dyn Backend>,
        search: Arc<dyn Search>,
        pipe_name: Option<String>,
    ) -> Self {
        let (calls, incoming_calls) = async_channel::bounded(CALLS_KEPT);
        let (events, incoming_events) = async_channel::bounded(EVENTS_KEPT);
        let shared = Arc::new(Shared::new(backend, search, calls, events));
        let (commands, incoming) = mpsc::channel::<Command>();
        let managed = shared.clone();
        let manager = thread::Builder::new()
            .name("fm-remote".into())
            .spawn(move || manage(&managed, pipe_name, &incoming))
            .ok();
        Self {
            shared,
            commands: Some(commands),
            manager,
            calls: Mutex::new(Some(incoming_calls)),
            events: incoming_events,
        }
    }

    /// 回每個要求之前都看一次這個資料夾裡的設定檔：好幾個視窗共用它，
    /// 別的視窗關掉「AI 連線」或移除資料夾要立刻算數。只會收緊，不會放寬。
    pub fn follow(&self, config_dir: PathBuf) {
        // 設定資料夾也不給 AI 寫。
        crate::keep_out::protect(&config_dir);
        let _ = self.shared.follow.set(config_dir);
    }

    /// 看壓縮檔內容用的；不設就用系統的。要在 `apply` 之前。
    pub fn set_archives(&self, archives: Arc<dyn Archives>) {
        let _ = self.shared.archives.set(archives);
    }
}

fn manage(shared: &Arc<Shared>, name: Option<String>, commands: &mpsc::Receiver<Command>) {
    let mut server = None;
    // 開著功能，但管道在另一個視窗手上。
    let mut waiting = false;
    loop {
        let command = if waiting || server.is_some() {
            match commands.recv_timeout(TAKE_OVER) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(command) = commands.recv() else {
                break;
            };
            Some(command)
        };
        let Some((settings, done)) = command else {
            if server.is_some() {
                shared.sweep();
                continue;
            }
            // 接手前重讀設定：別的視窗關掉了就不接。失敗就繼續等，下一次再試。
            if server::still_allowed(shared, &mut Vec::new(), &mut Default::default())
                && let Ok(Some(started)) = Server::start(shared, name.as_deref())
            {
                server = Some(started);
                waiting = false;
            }
            continue;
        };
        shared.configure(settings.folders, settings.allow);
        let result = if !settings.enabled {
            server = None;
            shared.jobs.revoke_all();
            waiting = false;
            Ok(())
        } else if server.is_none() {
            Server::start(shared, name.as_deref()).map(|started| {
                waiting = started.is_none();
                server = started;
            })
        } else {
            Ok(())
        };
        done.send(result);
    }
}

impl Remote for WindowsRemote {
    fn apply(&self, settings: RemoteSettings) -> Reply<()> {
        let (once, receiver) = reply::channel();
        let command = (settings, once.clone());
        let sent = self.manager.is_some()
            && self
                .commands
                .as_ref()
                .is_some_and(|c| c.send(command).is_ok());
        if !sent {
            once.send(Err(unavailable()));
        }
        receiver
    }

    fn calls(&self) -> Receiver<AppCall> {
        let taken = self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // 只能取一次；第二次拿到已經關掉的通道。
        taken.unwrap_or_else(|| async_channel::bounded(1).1)
    }

    fn events(&self) -> Receiver<RemoteEvent> {
        self.events.clone()
    }
}

impl Drop for WindowsRemote {
    /// 返回時管道已經不在。
    fn drop(&mut self) {
        self.commands = None;
        if let Some(manager) = self.manager.take() {
            let _ = manager.join();
        }
    }
}

fn unavailable() -> FmError {
    error::new(ErrorKind::Other, fm_core::t!(win_ai::cannot_start))
}

/// 設定裡的資料夾。
pub(crate) type Folders = Vec<PathBuf>;
