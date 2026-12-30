//! 清單的唯一寫入者：一條執行緒收掃描結果與監看通知，改清單、發狀態、存快照。
//!
//! 監看在掃描之前就開始。掃描期間收到的通知當場套用並記下來，掃完再逐一核對。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fm_core::api::ErrorKind;
use fm_core::search::IndexStatus;
use fm_index::{ROOT, Tree};
use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};

use super::monitor::{self, Change, Monitor, Signal};
use super::scan::{Listed, Scanner};
use super::snapshot::{self, Writer};
use super::status::Hub;
use super::volumes::{self, join, skipped_at_root};
use crate::{path, walk};

/// 通知合併多久才套用；要在 3 秒內反映，久一點同一個檔只看一次。
const MERGE: Duration = Duration::from_secs(1);
/// 狀態最多多常送一次。
const PUBLISH: Duration = Duration::from_millis(200);
const SAVE_EVERY: Duration = Duration::from_secs(30 * 60);
/// 兩次整顆重掃至少隔多久。
const RESCAN_GAP: Duration = Duration::from_secs(10);
/// 關閉時套用還在等合併的變動，最多花這麼久；剩下的下次重掃補上。
const LAST_APPLY: Duration = Duration::from_millis(500);

pub(super) enum Message {
    Listed {
        volume: usize,
        folder: Vec<u8>,
        listing: Listed,
    },
    Signal(usize, Signal),
    Forget(PathBuf),
    Stop,
}

/// 查詢執行緒看得到的部分。
#[derive(Default)]
pub(super) struct Shared {
    trees: RwLock<Vec<Tree>>,
    loaded: (Mutex<bool>, Condvar),
    partial: AtomicBool,
    pub(super) status: Hub,
}

impl Shared {
    pub(super) fn read(&self) -> RwLockReadGuard<'_, Vec<Tree>> {
        self.trees.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Vec<Tree>> {
        self.trees.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn partial(&self) -> bool {
        self.partial.load(Ordering::Relaxed)
    }

    /// 等快照讀完（或確定沒有快照）。
    pub(super) fn wait_loaded(&self) {
        let (lock, ready) = &self.loaded;
        let loaded = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let _loaded = ready
            .wait_while(loaded, |loaded| !*loaded)
            .unwrap_or_else(PoisonError::into_inner);
    }

    fn set_loaded(&self) {
        *self.loaded.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.loaded.1.notify_all();
    }
}

/// 關閉旗標：比佇列裡還沒處理的通知優先。
type Stopping = Arc<AtomicBool>;

pub(super) struct Engine {
    stopping: Stopping,
    sender: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub(super) fn start(
        folder: PathBuf,
        roots: Option<Vec<PathBuf>>,
        shared: Arc<Shared>,
    ) -> Option<Self> {
        let (sender, incoming) = mpsc::channel();
        let own = sender.clone();
        shared.partial.store(true, Ordering::Relaxed);
        shared.status.publish(IndexStatus::Scanning {
            items: 0,
            usable: false,
        });
        let stopping = Stopping::default();
        let stop = stopping.clone();
        let thread = thread::Builder::new()
            .name("fm-index".into())
            .spawn(move || {
                let roots = roots.unwrap_or_else(volumes::fixed_drives);
                Indexer::new(folder, &roots, shared, &own, stop).run(&incoming);
            })
            .ok()?;
        Some(Self {
            stopping,
            sender,
            thread: Some(thread),
        })
    }

    pub(super) fn sender(&self) -> Sender<Message> {
        self.sender.clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // 只是叫醒它；停不停看旗標。
        let _ = self.sender.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            // 等它存完快照、放掉 handle。
            let _ = thread.join();
        }
    }
}

struct Volume {
    /// `\\?\` 形式。
    root: PathBuf,
    scanner: Scanner,
    monitor: Option<Monitor>,
    /// 送出去還沒回來的列目錄。
    outstanding: usize,
    /// 正在整顆掃。
    full: bool,
    rescan: bool,
    last_full: Option<Instant>,
    /// 合併中的通知。
    queue: Vec<Change>,
    queued: HashSet<Change>,
    /// 掃描中套用過的，掃完再核對一次。
    recheck: HashSet<Vec<u8>>,
    failed: bool,
}

impl Volume {
    fn submit(&mut self, folder: Vec<u8>) {
        self.outstanding += 1;
        self.scanner.submit(folder);
    }

    fn start_full(&mut self) {
        self.full = true;
        self.rescan = false;
        self.submit(Vec::new());
    }

    fn enqueue(&mut self, change: Change) {
        match change {
            Change::Touched(_) => {
                if self.queued.insert(change.clone()) {
                    self.queue.push(change);
                }
            }
            // 改名之後的同一路徑要重新看，不能被前面的合併掉。
            Change::Renamed { .. } => {
                self.queued.clear();
                self.queue.push(change);
            }
        }
    }
}

struct Indexer {
    stopping: Stopping,
    folder: PathBuf,
    shared: Arc<Shared>,
    volumes: Vec<Volume>,
    writer: Option<Writer>,
    /// 清單跟快照不一樣。
    dirty: bool,
    merge_due: Option<Instant>,
    published: Instant,
    publish_due: bool,
    saved: Instant,
}

fn parent_and_name(relative: &[u8]) -> (&[u8], &[u8]) {
    match relative.iter().rposition(|&c| c == b'\\') {
        Some(at) => (&relative[..at], &relative[at + 1..]),
        None => (b"", relative),
    }
}

fn child_path(folder: &[u8], name: &[u8]) -> Vec<u8> {
    if folder.is_empty() {
        name.to_vec()
    } else {
        [folder, b"\\", name].concat()
    }
}

impl Indexer {
    /// 讀快照、開監看、開始掃。
    fn new(
        folder: PathBuf,
        roots: &[PathBuf],
        shared: Arc<Shared>,
        sender: &Sender<Message>,
        stopping: Stopping,
    ) -> Self {
        let mut saved = snapshot::load(&folder);
        let mut trees = Vec::new();
        let mut volumes = Vec::new();
        for root in roots {
            let Some(absolute) = path::absolute(root) else {
                continue;
            };
            let plain = absolute.plain().into_os_string().into_encoded_bytes();
            let found = saved.iter().position(|t| t.root() == plain);
            trees.push(found.map_or_else(|| Tree::new(&plain), |at| saved.swap_remove(at)));
            volumes.push((absolute.verbatim(), volumes.len()));
        }
        *shared.write() = trees;
        shared.set_loaded();
        let volumes = volumes
            .into_iter()
            .map(|(root, index)| volume(root, index, sender, &stopping))
            .collect();
        Self {
            stopping,
            writer: Writer::claim(&folder),
            folder,
            shared,
            volumes,
            dirty: false,
            merge_due: None,
            published: Instant::now(),
            publish_due: true,
            saved: Instant::now(),
        }
    }

    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// 停下來時還沒收的通知不處理；已經收下、在等合併的先套用再存。快照沒有「完整」的記號：下次開啟一律整顆重掃核對，
    /// 漏掉的變動在那時補上。
    fn run(mut self, incoming: &Receiver<Message>) {
        for volume in &mut self.volumes {
            volume.start_full();
        }
        self.publish_due = true;
        while !self.stopping() {
            let message = match self.next_deadline() {
                Some(at) => incoming.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => incoming.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            if self.stopping() {
                break;
            }
            match message {
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(message) => self.handle(message),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick();
        }
        if self.merge_due.is_some() {
            self.apply_queued();
        }
        if self.dirty && self.volumes.iter().all(|v| !v.full) {
            self.save();
        }
    }

    /// 沒有待辦的事就回 `None`：完全睡著。
    fn next_deadline(&self) -> Option<Instant> {
        let rescans = self
            .volumes
            .iter()
            .filter(|v| v.rescan && !v.full)
            .filter_map(|v| v.last_full.map(|at| at + RESCAN_GAP));
        let publish = self.publish_due.then(|| self.published + PUBLISH);
        let save = (self.dirty && self.writer.is_some()).then(|| self.saved + SAVE_EVERY);
        rescans
            .chain(self.merge_due)
            .chain(publish)
            .chain(save)
            .min()
    }

    fn tick(&mut self) {
        if self.merge_due.is_some_and(|at| at <= Instant::now()) {
            self.apply_queued();
        }
        for volume in &mut self.volumes {
            let waited = volume.last_full.is_none_or(|at| at.elapsed() >= RESCAN_GAP);
            if volume.rescan && !volume.full && !volume.failed && waited {
                volume.start_full();
                self.publish_due = true;
            }
        }
        if self.publish_due && self.published.elapsed() >= PUBLISH {
            self.publish();
        }
        if self.dirty && self.saved.elapsed() >= SAVE_EVERY {
            self.save();
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Listed {
                volume,
                folder,
                listing,
            } => self.listed(volume, &folder, listing),
            Message::Signal(volume, Signal::Changes(changes)) => {
                for change in changes {
                    self.volumes[volume].enqueue(change);
                }
                self.merge_due.get_or_insert_with(|| Instant::now() + MERGE);
            }
            Message::Signal(volume, Signal::Overflow) => {
                self.volumes[volume].rescan = true;
                self.publish_due = true;
                self.update_partial();
            }
            Message::Signal(volume, Signal::Broken) => self.fail(volume),
            Message::Forget(path) => self.forget(&path),
            Message::Stop => {}
        }
    }

    fn fail(&mut self, volume: usize) {
        let state = &mut self.volumes[volume];
        state.failed = true;
        state.full = false;
        state.rescan = false;
        state.monitor = None;
        self.shared.write()[volume].clear(ROOT);
        self.publish_due = true;
        self.update_partial();
    }

    fn forget(&mut self, path: &Path) {
        let found = {
            let trees = self.shared.read();
            let roots: Vec<&[u8]> = trees.iter().map(Tree::root).collect();
            volumes::locate(&roots, path)
        };
        if let Some((volume, relative)) = found {
            self.check(volume, &relative);
        }
    }

    fn listed(&mut self, index: usize, folder: &[u8], listing: Listed) {
        let volume = &mut self.volumes[index];
        volume.outstanding = volume.outstanding.saturating_sub(1);
        if volume.failed {
            return;
        }
        let mut trees = self.shared.write();
        let tree = &mut trees[index];
        // 用路徑找：列的途中資料夾可能已經搬走或刪掉。
        let target = tree
            .resolve(folder)
            .filter(|&id| tree.meta(id).folder && !tree.meta(id).link);
        let mut gone = false;
        match (target, listing) {
            (Some(id), Ok(items)) => {
                for child in tree.sync(id, &items) {
                    volume.submit(child_path(folder, tree.name(child)));
                }
            }
            (Some(id), Err(failure)) if failure.kind == ErrorKind::NotFound => {
                gone = id == ROOT;
                tree.remove(id);
            }
            (Some(id), Err(_)) => {
                tree.clear(id);
                tree.set_skipped(id, true);
            }
            (None, _) => {}
        }
        drop(trees);
        self.dirty = true;
        self.publish_due = true;
        if gone {
            self.fail(index);
        } else if self.volumes[index].outstanding == 0 {
            self.scan_finished(index);
        }
    }

    fn scan_finished(&mut self, index: usize) {
        for relative in std::mem::take(&mut self.volumes[index].recheck) {
            if self.stopping() {
                return;
            }
            self.check(index, &relative);
        }
        let volume = &mut self.volumes[index];
        // 核對時發現新資料夾會再列，等它回來。
        if volume.outstanding > 0 || !volume.full {
            return;
        }
        volume.full = false;
        volume.last_full = Some(Instant::now());
        self.shared.write()[index].shrink();
        compact_heap();
        self.update_partial();
        if self.volumes.iter().all(|v| !v.full) {
            self.publish_due = true;
            self.save();
        }
    }

    fn apply_queued(&mut self) {
        self.merge_due = None;
        let mut give_up = None;
        for index in 0..self.volumes.len() {
            let volume = &mut self.volumes[index];
            volume.queued = HashSet::new();
            for change in std::mem::take(&mut volume.queue) {
                if self.stopping()
                    && *give_up.get_or_insert_with(|| Instant::now() + LAST_APPLY) <= Instant::now()
                {
                    return;
                }
                match change {
                    Change::Touched(relative) => self.check(index, &relative),
                    Change::Renamed { from, to } => self.renamed(index, &from, &to),
                }
            }
        }
    }

    fn renamed(&mut self, index: usize, from: &[u8], to: &[u8]) {
        let (parent, name) = parent_and_name(to);
        let mut moved_folder = false;
        {
            let mut trees = self.shared.write();
            let tree = &mut trees[index];
            if let (Some(id), Some(parent)) = (tree.resolve(from), tree.resolve(parent))
                && !(parent == ROOT && skipped_at_root(name))
                && tree.rename(id, parent, name)
            {
                // 下面的核對會看到「沒有變」，所以這裡就要記著存檔與發佈。
                self.dirty = true;
                self.publish_due = true;
                moved_folder = tree.meta(id).folder && !tree.meta(id).link;
            }
        }
        // 掃描中改名：舊路徑排著的列目錄會落空，新路徑要再列一次。
        if moved_folder && self.volumes[index].outstanding > 0 {
            self.volumes[index].submit(to.to_vec());
        }
        self.check(index, to);
        self.check(index, from);
    }

    /// 看這個路徑現在的樣子，讓清單跟上。
    fn check(&mut self, index: usize, relative: &[u8]) {
        let volume = &mut self.volumes[index];
        if relative.is_empty() || volume.failed {
            return;
        }
        if volume.outstanding > 0 {
            volume.recheck.insert(relative.to_vec());
        }
        let (parent_path, name) = parent_and_name(relative);
        let parent = self.shared.read()[index].resolve(parent_path);
        let Some(parent) = parent else {
            // 上層還不認得：補上上層，它會整個列進來。
            return self.check(index, parent_path);
        };
        if parent == ROOT && skipped_at_root(name) {
            return;
        }
        let Ok(now) = walk::stat(&join(&self.volumes[index].root, relative)) else {
            return;
        };
        let mut trees = self.shared.write();
        let tree = &mut trees[index];
        let holder = tree.meta(parent);
        if !holder.folder || holder.link {
            return;
        }
        let old = tree.child(parent, name);
        match now {
            Some(item) => {
                let same =
                    old.is_some_and(|id| tree.name(id) == item.name && tree.meta(id) == item.meta);
                if same {
                    return;
                }
                let (id, added) = tree.upsert(parent, &item.name, item.meta);
                let list = added && item.meta.folder && !item.meta.link;
                let path = list.then(|| tree.relative_path(id));
                drop(trees);
                if let Some(path) = path {
                    self.volumes[index].submit(path);
                }
            }
            None => match old {
                Some(id) => tree.remove(id),
                None => return,
            },
        }
        self.dirty = true;
        self.publish_due = true;
    }

    fn update_partial(&self) {
        let partial = self.volumes.iter().any(|v| v.full || v.rescan);
        self.shared.partial.store(partial, Ordering::Relaxed);
    }

    fn status(&self) -> IndexStatus {
        if self.volumes.iter().all(|v| v.failed) {
            return IndexStatus::Failed(fm_core::t!(win::search::no_disks).into());
        }
        let trees = self.shared.read();
        let items = trees.iter().map(|t| t.len() as u64).sum();
        if self.volumes.iter().any(|v| v.full) {
            IndexStatus::Scanning {
                items,
                usable: items > 0,
            }
        } else {
            IndexStatus::Ready {
                items,
                skipped: trees.iter().map(|t| t.skipped() as u64).sum(),
            }
        }
    }

    fn publish(&mut self) {
        self.update_partial();
        self.shared.status.publish(self.status());
        self.published = Instant::now();
        self.publish_due = false;
    }

    fn save(&mut self) {
        self.saved = Instant::now();
        if self.writer.is_none() {
            self.writer = Writer::claim(&self.folder);
        }
        let Some(writer) = &self.writer else {
            return;
        };
        let data = {
            let trees = self.shared.read();
            fm_index::encode(&trees.iter().collect::<Vec<_>>())
        };
        // 存不成（例如磁碟滿）下次再存，清單本身不受影響。
        self.dirty = writer.save(&self.folder, &data).is_err();
    }
}

/// 掃描留下很多零碎的空塊，還給系統。
fn compact_heap() {
    // SAFETY: 行程的預設堆積，有自己的鎖；只整理空塊。
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

/// 先開監看再掃描（呼叫端之後才 `start_full`）。
fn volume(root: PathBuf, index: usize, sender: &Sender<Message>, stopping: &Stopping) -> Volume {
    let signals = sender.clone();
    let monitor = monitor::start(&root, move |signal| {
        let _ = signals.send(Message::Signal(index, signal));
    });
    Volume {
        scanner: Scanner::start(index, &root, sender, stopping),
        monitor,
        root,
        outstanding: 0,
        full: false,
        rescan: false,
        last_full: None,
        queue: Vec::new(),
        queued: HashSet::new(),
        recheck: HashSet::new(),
        failed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 關閉時佇列裡還有一堆通知：不處理就停；下次開啟重掃後補上。
    #[test]
    fn stopping_beats_the_backlog_and_the_next_start_catches_up() {
        let base = std::env::temp_dir().join(format!("fm-engine-test-{}", std::process::id()));
        let root = base.join("root");
        let snapshot_folder = base.join("index");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.txt"), "x").unwrap();
        let start = |stopping: &Stopping| {
            let (sender, incoming) = mpsc::channel();
            let shared = Arc::new(Shared::default());
            let indexer = Indexer::new(
                snapshot_folder.clone(),
                std::slice::from_ref(&root),
                shared.clone(),
                &sender,
                stopping.clone(),
            );
            (indexer, sender, incoming, shared)
        };
        let has = |shared: &Shared, name: &str| {
            let trees = shared.read();
            trees[0].resolve(name.as_bytes()).is_some()
        };

        let stopping = Stopping::default();
        let (indexer, sender, incoming, shared) = start(&stopping);
        std::fs::write(root.join("late.txt"), "x").unwrap();
        for _ in 0..100_000 {
            sender.send(Message::Forget(root.join("late.txt"))).unwrap();
        }
        stopping.store(true, Ordering::SeqCst);
        sender.send(Message::Stop).unwrap();
        indexer.run(&incoming);
        assert!(!has(&shared, "late.txt"), "停止之後不再處理佇列");

        // 再開一次：照常整顆重掃。
        let stopping = Stopping::default();
        let (indexer, sender, incoming, shared) = start(&stopping);
        let stop = stopping.clone();
        let watched = shared.clone();
        let waiter = thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(60);
            while !has(&watched, "late.txt") && Instant::now() < until {
                thread::sleep(Duration::from_millis(10));
            }
            stop.store(true, Ordering::SeqCst);
            let _ = sender.send(Message::Stop);
        });
        indexer.run(&incoming);
        waiter.join().unwrap();
        assert!(has(&shared, "late.txt"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
