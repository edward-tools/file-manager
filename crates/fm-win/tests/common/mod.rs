//! 測試共用：在 worktree 的 `target/testdata/` 建資料、把事件收完。
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use fm_core::api::{Backend, Entry, FmError, ListEvent, Location, Receiver};
use fm_win::WindowsBackend;

/// 測試結束（含失敗）時清掉。
pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("target")
            .join("testdata")
            .join(format!("{name}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// `\\?\` 形式，用來建長路徑與結尾空白、點的名稱。
    pub fn verbatim(&self) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", self.0.display()))
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.verbatim());
    }
}

pub struct Listing {
    pub entries: Vec<Entry>,
    pub slow_at: Option<Duration>,
    pub first_batch_at: Option<Duration>,
    pub finished_at: Duration,
    pub result: Result<(), FmError>,
}

impl Listing {
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .entries
            .iter()
            .map(|e| e.name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

pub fn drain(events: Receiver<ListEvent>, start: Instant) -> Listing {
    let mut entries = Vec::new();
    let (mut slow_at, mut first_batch_at) = (None, None);
    loop {
        match events.recv_blocking().expect("沒有結束事件") {
            ListEvent::Batch(batch) => {
                first_batch_at.get_or_insert(start.elapsed());
                entries.extend(batch);
            }
            ListEvent::Slow => slow_at = Some(start.elapsed()),
            end => {
                let result = match end {
                    ListEvent::Failed(failure) => Err(failure),
                    _ => Ok(()),
                };
                return Listing {
                    entries,
                    slow_at,
                    first_batch_at,
                    finished_at: start.elapsed(),
                    result,
                };
            }
        }
    }
}

pub fn list(backend: &WindowsBackend, location: Location) -> Listing {
    let start = Instant::now();
    drain(backend.list(&location), start)
}

pub fn folder(backend: &WindowsBackend, path: &Path) -> Listing {
    list(backend, Location::Folder(path.to_path_buf()))
}

pub fn reply<T>(receiver: fm_core::api::Reply<T>) -> Result<T, FmError> {
    receiver.recv_blocking().expect("沒有回覆")
}

pub type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// 整棵樹的清單、大小、修改時間、內容（比對全部位元組，比雜湊嚴）。
pub fn snapshot(root: &Path) -> Snapshot {
    let mut found = Snapshot::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(&dir).unwrap() {
            let path = item.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let content = if meta.is_file() {
                fs::read(&path).unwrap()
            } else {
                if meta.is_dir() {
                    pending.push(path.clone());
                }
                Vec::new()
            };
            found.insert(path, (meta.len(), meta.modified().unwrap(), content));
        }
    }
    found
}

/// 24 位元 BMP，左半紅、右半藍。
pub fn bmp(width: u32, height: u32) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let mut data = Vec::new();
    data.extend_from_slice(b"BM");
    data.extend_from_slice(&(54 + row * height).to_le_bytes());
    data.extend_from_slice(&[0; 4]);
    data.extend_from_slice(&54u32.to_le_bytes());
    data.extend_from_slice(&40u32.to_le_bytes());
    data.extend_from_slice(&width.to_le_bytes());
    data.extend_from_slice(&height.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&24u16.to_le_bytes());
    data.extend_from_slice(&[0; 24]);
    for _ in 0..height {
        let start = data.len();
        for x in 0..width {
            let color = if x < width / 2 {
                [0, 0, 255]
            } else {
                [255, 0, 0]
            };
            data.extend_from_slice(&color);
        }
        data.resize(start + row as usize, 0);
    }
    data
}
