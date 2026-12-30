//! 假的整機搜尋與資料夾大小：走假資料夾樹。

use super::words::{path as localized, zh};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use fm_core::api::{Entry, EntryKind, Receiver, Reply};
use fm_core::search::{FolderSize, Found, IndexStatus, Query, Search, SizeEvent, Sizes};

use super::world::World;

/// 非即時模式下，「正在建立清單」停留這麼久。
const SCAN_TIME: Duration = Duration::from_secs(8);
/// 假索引收哪些地方（十萬列那個資料夾太慢，不收）。
const ROOTS: [&str; 5] = [
    r"D:\動作測試",
    r"D:\專案",
    r"D:\相片",
    r"D:\一萬個檔案",
    r"C:\Users",
];

pub struct DemoSearch {
    world: Arc<World>,
    instant: bool,
    forgotten: Mutex<HashSet<PathBuf>>,
}

impl DemoSearch {
    pub(super) fn new(world: Arc<World>, instant: bool) -> Self {
        Self {
            world,
            instant,
            forgotten: Mutex::default(),
        }
    }

    /// 被要求從索引拿掉的路徑（測試用）。
    pub fn forgotten(&self) -> Vec<PathBuf> {
        self.forgotten.lock().unwrap().iter().cloned().collect()
    }
}

fn walk(world: &World, folder: &Path, visit: &mut impl FnMut(Entry)) {
    for entry in world.entries(folder).unwrap_or_default() {
        let inside = (entry.kind == EntryKind::Folder).then(|| entry.location.clone());
        visit(entry);
        if let Some(inside) = inside {
            walk(world, &inside, visit);
        }
    }
}

/// 完全相同、開頭相同、包含；同級檔名短的先。
fn rank(name: &str, text: &str) -> (u8, usize) {
    let level = if name == text {
        0
    } else if name.starts_with(text) {
        1
    } else {
        2
    };
    (level, name.chars().count())
}

impl Search for DemoSearch {
    fn wake(&self) {}

    fn status(&self) -> Receiver<IndexStatus> {
        let (sender, receiver) = async_channel::unbounded();
        let ready = IndexStatus::Ready {
            items: 10_300,
            skipped: 0,
        };
        if self.instant {
            let _ = sender.try_send(ready);
        } else {
            let _ = sender.try_send(IndexStatus::Scanning {
                items: 128_400,
                usable: true,
            });
            thread::spawn(move || {
                thread::sleep(SCAN_TIME);
                let _ = sender.try_send(ready);
            });
        }
        receiver
    }

    fn find(&self, query: Query) -> Reply<Found> {
        let text = query.text.to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        let forgotten = self.forgotten.lock().unwrap();
        let mut hits = Vec::new();
        for root in ROOTS.map(localized) {
            walk(&self.world, Path::new(&root), &mut |mut entry| {
                let name = entry.name.to_string_lossy().to_lowercase();
                if words.iter().all(|w| name.contains(w)) && !forgotten.contains(&entry.location) {
                    entry.id = None;
                    hits.push((rank(&name, &text), entry));
                }
            });
        }
        hits.sort_by_key(|hit| hit.0);
        let total = hits.len();
        let entries = hits.into_iter().take(query.limit).map(|h| h.1).collect();
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(Ok(Found {
            entries,
            total,
            partial: !self.instant,
        }));
        receiver
    }

    fn forget(&self, path: &Path) {
        self.forgotten.lock().unwrap().insert(path.to_owned());
    }
}

pub struct DemoSizes {
    world: Arc<World>,
    instant: bool,
}

impl DemoSizes {
    pub(super) fn new(world: Arc<World>, instant: bool) -> Self {
        Self { world, instant }
    }
}

fn measure(world: &World, folder: &Path, total: &mut FolderSize) {
    if zh(&folder.to_string_lossy()).ends_with("沒有權限") {
        total.unreadable += 1;
        return;
    }
    for entry in world.entries(folder).unwrap_or_default() {
        if entry.flags.link {
            continue;
        }
        if entry.kind == EntryKind::Folder {
            total.folders += 1;
            measure(world, &entry.location, total);
        } else {
            total.files += 1;
            total.bytes += entry.size.unwrap_or(0);
        }
    }
}

impl Sizes for DemoSizes {
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent> {
        let (sender, receiver) = async_channel::unbounded();
        let (world, folder) = (self.world.clone(), folder.to_owned());
        let instant = self.instant;
        let run = move || {
            let mut total = FolderSize::default();
            measure(&world, &folder, &mut total);
            if !instant {
                for part in 1..=4 {
                    let mut so_far = total;
                    so_far.bytes = total.bytes * part / 5;
                    if sender.try_send(SizeEvent::Progress(so_far)).is_err() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            }
            let _ = sender.try_send(SizeEvent::Done(total));
        };
        if instant {
            run();
        } else {
            thread::spawn(run);
        }
        receiver
    }
}
