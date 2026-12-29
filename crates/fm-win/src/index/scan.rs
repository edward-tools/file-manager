//! 掃描執行緒：每顆磁碟最多 4 條，背景優先權。沒事時停在條件變數上。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use fm_core::api::FmError;
use fm_index::Listing;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};

use super::engine::Message;
use super::volumes::{join, skipped_at_root};
use crate::walk;

const THREADS: usize = 4;

pub(super) type Listed = Result<Listing, FmError>;

#[derive(Default)]
struct Queue {
    /// 後進先出：深度優先，待列的路徑比較少。
    folders: Vec<Vec<u8>>,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(&self) -> Option<Vec<u8>> {
        let mut queue = self.lock();
        loop {
            if queue.stop {
                return None;
            }
            if let Some(folder) = queue.folders.pop() {
                return Some(folder);
            }
            queue = self
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

pub(super) struct Scanner {
    shared: Arc<Shared>,
}

impl Scanner {
    /// `root` 是 `\\?\` 形式；列出的結果以 `Message::Listed` 送回。
    /// `stopping` 立起來時，列到一半的資料夾也停。
    pub(super) fn start(
        volume: usize,
        root: &Path,
        results: &Sender<Message>,
        stopping: &Arc<AtomicBool>,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        for _ in 0..THREADS {
            let (shared, root, results) = (shared.clone(), root.to_path_buf(), results.clone());
            let stopping = stopping.clone();
            // 開不了的話其他執行緒照做。
            let _ = thread::Builder::new()
                .name("fm-scan".into())
                .spawn(move || work(volume, &root, &shared, &results, &stopping));
        }
        Self { shared }
    }

    pub(super) fn submit(&self, folder: Vec<u8>) {
        self.shared.lock().folders.push(folder);
        self.shared.wake.notify_one();
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
    }
}

fn work(
    volume: usize,
    root: &Path,
    shared: &Shared,
    results: &Sender<Message>,
    stopping: &AtomicBool,
) {
    // SAFETY: 只改目前執行緒；CPU、磁碟與記憶體優先權一起降。
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
    while let Some(folder) = shared.next() {
        let listing = listing(root, &folder, stopping);
        // 列到一半的清單不能拿去用。
        if stopping.load(Ordering::Relaxed) {
            return;
        }
        let message = Message::Listed {
            volume,
            folder,
            listing,
        };
        if results.send(message).is_err() {
            return;
        }
    }
}

fn listing(root: &Path, folder: &[u8], stopping: &AtomicBool) -> Listed {
    let mut items = Listing::default();
    walk::list(&join(root, folder), |item| {
        if !(folder.is_empty() && skipped_at_root(&item.name)) {
            items.push(&item.name, item.meta);
        }
        !stopping.load(Ordering::Relaxed)
    })?;
    Ok(items)
}
