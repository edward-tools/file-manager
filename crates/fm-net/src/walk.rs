//! 在背景連線上走遠端的資料夾樹（搜尋、算大小）。只列目錄，不跟著捷徑走。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fm_core::net::{Event, RemoteEntry, RemoteKind, RemotePath};
use fm_core::search::{FolderSize, REMOTE_LIMIT, UnderQuery};
use fm_core::site;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::engine::Shared;
use crate::pool::{Background, Host};
use crate::session::{Fail, Result};

const LINES: usize = 2;
/// 進度最多這麼常送一次。
const TICK: Duration = Duration::from_millis(200);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// 看到一個資料夾的內容。回傳接著要進去的資料夾。
trait Visit: Send + Sync + 'static {
    fn folder(&self, entries: Vec<RemoteEntry>, folders: u64) -> Vec<RemotePath>;
}

#[derive(Default)]
struct Counts {
    folders: u64,
    /// 進不去的資料夾。
    skipped: u64,
}

/// 還沒列的與正在列的放在同一個鎖下：兩個都空才是做完了。
#[derive(Default)]
struct Pending {
    /// 第二個值是斷線重試過了。
    queue: VecDeque<(RemotePath, bool)>,
    busy: usize,
}

struct Walk<V> {
    host: Arc<Host>,
    shared: Arc<Shared>,
    visit: V,
    pending: Mutex<Pending>,
    counts: Mutex<Counts>,
    failed: Mutex<Option<Fail>>,
    /// 走完了、夠了、取消或失敗。
    over: CancellationToken,
    root: RemotePath,
}

impl<V: Visit> Walk<V> {
    async fn worker(&self) -> Result<()> {
        let mut line: Option<Background> = None;
        loop {
            if self.host.wanted() {
                line = None;
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            let (empty, busy) = {
                let pending = lock(&self.pending);
                (pending.queue.is_empty(), pending.busy)
            };
            if empty {
                if busy == 0 {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
            let background = match &mut line {
                Some(background) => background,
                None => match self.host.background(&self.shared).await {
                    Ok(opened) => line.insert(opened),
                    // 第二條開不出來：有一條在做就夠了，等它。
                    Err(_) if lock(&self.pending).busy > 0 => {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        continue;
                    }
                    Err(fail) => return Err(fail),
                },
            };
            let next = {
                let mut pending = lock(&self.pending);
                let next = pending.queue.pop_front();
                if next.is_some() {
                    pending.busy += 1;
                }
                next
            };
            let Some((folder, retried)) = next else {
                continue;
            };
            let mut entries = Vec::new();
            let mut sink = |batch: Vec<RemoteEntry>| {
                entries.extend(batch);
                true
            };
            // 列完要接著做的，跟「這一個做完了」一起寫進去。
            let mut more = Vec::new();
            let mut again = None;
            match background.session.list(&folder, &mut sink).await {
                Ok(()) => {
                    let folders = {
                        let mut counts = lock(&self.counts);
                        counts.folders += 1;
                        counts.folders
                    };
                    more = self.visit.folder(entries, folders);
                }
                Err(fail) if fail.lost => {
                    line = None;
                    if retried {
                        return Err(fail);
                    }
                    again = Some((folder, true));
                }
                Err(fail) => {
                    // 起點讀不到才算整個失敗。
                    if folder == self.root {
                        return Err(fail);
                    }
                    lock(&self.counts).skipped += 1;
                }
            }
            let mut pending = lock(&self.pending);
            if let Some(again) = again {
                pending.queue.push_front(again);
            }
            pending
                .queue
                .extend(more.into_iter().map(|path| (path, false)));
            pending.busy -= 1;
        }
    }
}

/// 走完 `root` 底下全部。取消回 `None`。
async fn walk<V: Visit>(
    shared: Arc<Shared>,
    host: Arc<Host>,
    root: RemotePath,
    visit: V,
    over: CancellationToken,
) -> Arc<Walk<V>> {
    let walk = Arc::new(Walk {
        host,
        shared,
        visit,
        pending: Mutex::new(Pending {
            queue: VecDeque::from([(root.clone(), false)]),
            busy: 0,
        }),
        counts: Default::default(),
        failed: Mutex::new(None),
        over,
        root,
    });
    let mut workers = JoinSet::new();
    for _ in 0..LINES {
        let walk = walk.clone();
        workers.spawn(async move {
            // 停止時連同正在列的、正在等連線的一起丟掉。
            let result = tokio::select! {
                () = walk.over.cancelled() => return,
                result = walk.worker() => result,
            };
            if let Err(fail) = result {
                lock(&walk.failed).get_or_insert(fail);
            }
            // 有一個做完（或失敗）就是全部做完：另一個可能還在等第二條連線。
            walk.over.cancel();
        });
    }
    while workers.join_next().await.is_some() {}
    walk
}

struct Find {
    shared: Arc<Shared>,
    id: u64,
    query: UnderQuery,
    found: AtomicUsize,
    truncated: Mutex<bool>,
    told: Mutex<Instant>,
    /// 名稱解不出來、進不去的資料夾。
    unreadable: AtomicU64,
    enough: CancellationToken,
}

impl Visit for Arc<Find> {
    fn folder(&self, entries: Vec<RemoteEntry>, folders: u64) -> Vec<RemotePath> {
        let matches = self.query.matcher();
        let mut more = Vec::new();
        let mut hits = Vec::new();
        for (at, entry) in entries.into_iter().enumerate() {
            if entry.kind == RemoteKind::Folder
                && (self.query.show_hidden || !entry.name.starts_with('.'))
            {
                match &entry.path {
                    Some(path) => more.push(path.clone()),
                    None => {
                        self.unreadable.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            if entry.path.is_some() && matches(&site::entry("", &entry, at)) {
                if self.found.fetch_add(1, Ordering::SeqCst) < REMOTE_LIMIT {
                    hits.push(entry);
                } else {
                    *lock(&self.truncated) = true;
                    self.enough.cancel();
                    break;
                }
            }
        }
        if !hits.is_empty() {
            self.shared.send(Event::Hits {
                id: self.id,
                entries: hits,
            });
        }
        let mut told = lock(&self.told);
        if told.elapsed() >= TICK {
            *told = Instant::now();
            self.shared.send(Event::Searching {
                id: self.id,
                folders,
            });
        }
        more
    }
}

pub async fn search(
    shared: Arc<Shared>,
    host: Arc<Host>,
    id: u64,
    folder: RemotePath,
    query: UnderQuery,
    cancel: CancellationToken,
) {
    let over = cancel.child_token();
    let find = Arc::new(Find {
        shared: shared.clone(),
        id,
        query,
        found: AtomicUsize::new(0),
        truncated: Mutex::new(false),
        told: Mutex::new(Instant::now()),
        unreadable: AtomicU64::new(0),
        enough: over.clone(),
    });
    let done = walk(shared.clone(), host, folder, find.clone(), over).await;
    if cancel.is_cancelled() {
        return;
    }
    if let Some(fail) = lock(&done.failed).take() {
        shared.send(Event::Failed {
            id,
            kind: fail.kind,
            message: fail.message,
        });
        return;
    }
    let counts = lock(&done.counts);
    shared.send(Event::Searched {
        id,
        folders: counts.folders,
        skipped: counts.skipped + find.unreadable.load(Ordering::SeqCst),
        truncated: *lock(&find.truncated),
    });
}

struct Sum {
    shared: Arc<Shared>,
    id: u64,
    size: Mutex<(FolderSize, Instant)>,
}

impl Visit for Arc<Sum> {
    fn folder(&self, entries: Vec<RemoteEntry>, folders: u64) -> Vec<RemotePath> {
        let mut more = Vec::new();
        let mut sum = lock(&self.size);
        let (size, told) = &mut *sum;
        size.folders = folders;
        for entry in entries {
            match (entry.kind, entry.path) {
                (RemoteKind::Folder, Some(path)) => more.push(path),
                // 名稱解不出來、進不去。
                (RemoteKind::Folder, None) => size.unreadable += 1,
                (RemoteKind::File, _) => match entry.size {
                    Some(bytes) => {
                        size.bytes += bytes;
                        size.files += 1;
                    }
                    None => size.unreadable += 1,
                },
                _ => {}
            }
        }
        if told.elapsed() >= TICK {
            *told = Instant::now();
            self.shared.send(Event::Sized {
                id: self.id,
                size: *size,
                done: false,
            });
        }
        more
    }
}

pub async fn size(
    shared: Arc<Shared>,
    host: Arc<Host>,
    id: u64,
    folder: RemotePath,
    cancel: CancellationToken,
) {
    let sum = Arc::new(Sum {
        shared: shared.clone(),
        id,
        size: Mutex::new((FolderSize::default(), Instant::now())),
    });
    let done = walk(
        shared.clone(),
        host,
        folder,
        sum.clone(),
        cancel.child_token(),
    )
    .await;
    if cancel.is_cancelled() {
        return;
    }
    if let Some(fail) = lock(&done.failed).take() {
        shared.send(Event::Failed {
            id,
            kind: fail.kind,
            message: fail.message,
        });
        return;
    }
    let mut size = lock(&sum.size).0;
    let counts = lock(&done.counts);
    (size.folders, size.unreadable) = (counts.folders, size.unreadable + counts.skipped);
    shared.send(Event::Sized {
        id,
        size,
        done: true,
    });
}
