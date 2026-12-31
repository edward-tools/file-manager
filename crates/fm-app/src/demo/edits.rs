//! 假的「編輯」副本：只記在記憶體裡，不寫任何檔案。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fm_core::edit::{Edit, Edits, Stamp};
use fm_core::net::RemotePath;

use super::words::d;

struct Copy {
    version: u64,
    since: Instant,
    /// 自動「存檔」做過了。
    saved: bool,
}

#[derive(Default)]
struct State {
    next: u64,
    copies: HashMap<PathBuf, Copy>,
    gone: Vec<PathBuf>,
    records: Vec<Edit>,
    save_after: Option<Duration>,
    /// 下載到的那一份在伺服器上的大小與時間。
    downloaded: HashMap<PathBuf, (u64, i64)>,
    /// 下載到的大小：副本的樣子跟著它。
    sizes: HashMap<PathBuf, u64>,
}

#[derive(Default)]
pub struct DemoEdits {
    state: Mutex<State>,
}

impl DemoEdits {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 副本出現多久後假裝存了一次檔。
    pub fn save_after(&self, time: Duration) {
        self.state().save_after = Some(time);
    }

    /// 使用者在編輯器裡存了檔（測試用）。
    pub fn save(&self, file: &Path) {
        if let Some(copy) = self.state().copies.get_mut(file) {
            copy.version += 1;
        }
    }

    /// 示範主機下載好一份副本。
    pub(super) fn fetched(&self, file: PathBuf, size: u64, modified: i64) {
        let mut state = self.state();
        state.sizes.insert(file.clone(), size);
        state.downloaded.insert(file, (size, modified));
    }

    /// 放一筆「上次沒上傳」的（示範與測試用）。
    pub fn leave_unsent(&self) {
        // 示範主機上有這個檔，大小記得不一樣：按上傳會看到「遠端那份被改過」。
        let local = PathBuf::from(r"D:\FM 暫存\edit\0\f").join("readme.txt");
        let mut state = self.state();
        state.copies.insert(
            local.clone(),
            Copy {
                version: 2,
                since: Instant::now(),
                saved: true,
            },
        );
        state.records.push(Edit {
            site: "a".into(),
            site_name: d("示範主機", "Demo server").into(),
            remote: RemotePath::parse("/home/demo/readme.txt").expect("固定的路徑"),
            local,
            remote_size: Some(1),
            remote_modified: Some(0),
            synced: Stamp {
                size: 1,
                modified: 1,
            },
        });
    }

    /// 還留著紀錄的副本（測試用）。
    pub fn records(&self) -> Vec<Edit> {
        self.state().records.clone()
    }

    /// 副本還在不在（測試用）。
    pub fn exists(&self, file: &Path) -> bool {
        !self.state().gone.iter().any(|g| g == file)
    }
}

impl Edits for DemoEdits {
    fn folder(&self) -> io::Result<PathBuf> {
        let mut state = self.state();
        state.next += 1;
        Ok(PathBuf::from(format!(r"D:\FM 暫存\edit\{}\f", state.next)))
    }

    fn save(&self, edit: &Edit) -> io::Result<()> {
        let mut state = self.state();
        state.records.retain(|r| r.local != edit.local);
        state.records.push(edit.clone());
        Ok(())
    }

    fn load(&self) -> Vec<Edit> {
        self.records()
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        let mut state = self.state();
        if state.gone.iter().any(|g| g == file) {
            return None;
        }
        let after = state.save_after;
        let copy = state.copies.entry(file.to_path_buf()).or_insert(Copy {
            version: 1,
            since: Instant::now(),
            saved: false,
        });
        if !copy.saved && after.is_some_and(|after| copy.since.elapsed() >= after) {
            copy.saved = true;
            copy.version += 1;
        }
        let modified = copy.version;
        Some(Stamp {
            size: state.sizes.get(file).copied().unwrap_or(1),
            modified,
        })
    }

    fn downloaded(&self, file: &Path) -> Option<(u64, i64)> {
        self.state().downloaded.get(file).copied()
    }

    fn forget(&self, file: &Path) {
        let mut state = self.state();
        state.records.retain(|r| r.local != file);
        state.copies.remove(file);
        state.gone.push(file.to_path_buf());
    }

    fn drop_copy(&self, file: &Path) {
        self.state().gone.push(file.to_path_buf());
    }

    fn discard(&self, file: &Path) -> io::Result<()> {
        self.forget(file);
        Ok(())
    }

    fn keep(&self, file: &Path, into: &Path) -> io::Result<PathBuf> {
        Ok(into.join(file.file_name().unwrap_or_default()))
    }
}
