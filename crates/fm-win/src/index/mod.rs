//! 整機檔名搜尋：實作 `fm_core::search::Search`。
//!
//! 建構時什麼都不做；第一次 `wake` 或 `find` 才載入快照、開始掃描與監看。

mod engine;
mod find;
mod monitor;
mod scan;
mod snapshot;
mod status;
mod volumes;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use fm_core::api::{ErrorKind, Receiver, Reply};
use fm_core::search::{Found, IndexStatus, Query, Search};

use self::engine::{Engine, Message, Shared};
use crate::meta::TypeNames;
use crate::{error, reply};

pub struct WindowsSearch {
    config_dir: PathBuf,
    /// `None`：啟動時自己找本機固定磁碟。
    roots: Option<Vec<PathBuf>>,
    shared: Arc<Shared>,
    types: Arc<TypeNames>,
    engine: Mutex<Option<Engine>>,
}

impl WindowsSearch {
    /// 快照放在 `config_dir` 底下的 `index\`。
    pub fn new(config_dir: PathBuf) -> Self {
        Self::build(config_dir, None)
    }

    /// 只收指定的根資料夾；測試用。
    #[doc(hidden)]
    pub fn with_roots(config_dir: PathBuf, roots: Vec<PathBuf>) -> Self {
        Self::build(config_dir, Some(roots))
    }

    fn build(config_dir: PathBuf, roots: Option<Vec<PathBuf>>) -> Self {
        Self {
            config_dir,
            roots,
            shared: Arc::default(),
            types: Arc::default(),
            engine: Mutex::new(None),
        }
    }

    /// 開了就回傳送訊息的入口。
    fn start(&self) -> Option<std::sync::mpsc::Sender<Message>> {
        let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if engine.is_none() {
            let snapshot = self.config_dir.join("index");
            *engine = Engine::start(snapshot, self.roots.clone(), self.shared.clone());
        }
        engine.as_ref().map(Engine::sender)
    }
}

impl Search for WindowsSearch {
    fn wake(&self) {
        self.start();
    }

    fn status(&self) -> Receiver<IndexStatus> {
        self.shared.status.subscribe()
    }

    fn find(&self, query: Query) -> Reply<Found> {
        let (once, receiver) = reply::channel();
        let started = self.start().is_some();
        let (shared, types, worker) = (self.shared.clone(), self.types.clone(), once.clone());
        let spawned = started
            && thread::Builder::new()
                .name("fm-find".into())
                .spawn(move || find::run(&shared, &types, &query, &worker))
                .is_ok();
        if !spawned {
            once.send(Err(error::new(
                ErrorKind::Other,
                fm_core::t!(win::search::cannot_start),
            )));
        }
        receiver
    }

    fn forget(&self, path: &Path) {
        let engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = engine.as_ref() {
            let _ = engine.sender().send(Message::Forget(path.to_path_buf()));
        }
    }
}
