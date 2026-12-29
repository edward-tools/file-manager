//! 假資料夾的現況：沒改過的由劇本產生，改過的記在這裡。

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use fm_core::api::{Entry, EntryKind, FileId, Receiver, WatchEvent};

use super::{folder, sort_key};

/// 一個項目連同底下所有內容。
#[derive(Clone)]
pub(super) struct Tree {
    pub entry: Entry,
    pub children: Vec<Tree>,
}

impl Tree {
    /// 換成新的檔案編號（複製出來的是另一個檔）。
    pub fn renumber(&mut self, next: &AtomicU64) {
        if let Some(id) = &mut self.entry.id {
            let number = next.fetch_add(1, Ordering::Relaxed);
            id.file[8..].copy_from_slice(&number.to_le_bytes());
        }
        self.children.iter_mut().for_each(|c| c.renumber(next));
    }
}

pub(super) fn demo_id(path: &Path) -> FileId {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    let mut file = [0; 16];
    file[..8].copy_from_slice(&hasher.finish().to_le_bytes());
    FileId { volume: 1, file }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

pub(super) fn same_name(a: &Entry, name: &str) -> bool {
    a.name.to_string_lossy().to_lowercase() == name.to_lowercase()
}

#[derive(Default)]
pub(super) struct World {
    watchers: Mutex<Vec<(PathBuf, async_channel::Sender<WatchEvent>)>>,
    /// `None`：這個資料夾已經不在了。
    changed: Mutex<HashMap<String, Option<Vec<Entry>>>>,
    next: AtomicU64,
    /// 掛著的光碟：（映像檔, 磁碟根目錄）。
    discs: Mutex<Vec<(PathBuf, PathBuf)>>,
    /// 中斷連線過的網路磁碟與共用。
    disconnected: Mutex<Vec<PathBuf>>,
}

impl World {
    pub fn watch(&self, folder: &Path) -> Receiver<WatchEvent> {
        let (sender, receiver) = async_channel::unbounded();
        let mut watchers = self.watchers.lock().unwrap();
        watchers.retain(|(_, sender)| !sender.is_closed());
        watchers.push((folder.to_owned(), sender));
        receiver
    }

    pub fn watching(&self, folder: &Path) -> usize {
        let watchers = self.watchers.lock().unwrap();
        watchers
            .iter()
            .filter(|(watched, sender)| watched == folder && !sender.is_closed())
            .count()
    }

    pub fn touch(&self, folder: &Path) {
        for (watched, sender) in self.watchers.lock().unwrap().iter() {
            if watched == folder {
                let _ = sender.try_send(WatchEvent::Changed);
            }
        }
    }

    pub fn next_id(&self) -> &AtomicU64 {
        &self.next
    }

    /// 掛載；已經掛著就回原本的磁碟。
    pub fn mount(&self, iso: &Path) -> PathBuf {
        if let Some(root) = self.mounted(iso) {
            return root;
        }
        let mut discs = self.discs.lock().unwrap();
        let root = ('E'..='Y')
            .map(|letter| PathBuf::from(format!("{letter}:\\")))
            .find(|root| discs.iter().all(|(_, used)| used != root))
            .expect("磁碟代號用完了");
        for (folder, entries) in super::disc_content(&root) {
            self.set(&folder, Some(entries));
        }
        discs.push((iso.to_owned(), root.clone()));
        root
    }

    pub fn mounted(&self, iso: &Path) -> Option<PathBuf> {
        let discs = self.discs.lock().unwrap();
        let found = discs.iter().find(|(file, _)| key(file) == key(iso));
        found.map(|(_, root)| root.clone())
    }

    /// `target` 是映像檔或磁碟根目錄。
    pub fn disc(&self, target: &Path) -> Option<(PathBuf, PathBuf)> {
        let discs = self.discs.lock().unwrap();
        discs
            .iter()
            .find(|(iso, root)| key(iso) == key(target) || key(root) == key(target))
            .cloned()
    }

    pub fn disconnect(&self, root: &Path) {
        self.disconnected.lock().unwrap().push(root.to_owned());
    }

    pub fn disconnected(&self, root: &Path) -> bool {
        let gone = self.disconnected.lock().unwrap();
        gone.iter().any(|g| key(g) == key(root))
    }

    pub fn disc_roots(&self) -> Vec<PathBuf> {
        let discs = self.discs.lock().unwrap();
        discs.iter().map(|(_, root)| root.clone()).collect()
    }

    pub fn unmount(&self, root: &Path) {
        self.discs.lock().unwrap().retain(|(_, used)| used != root);
        for (folder, _) in super::disc_content(root) {
            self.set(&folder, None);
            self.touch(&folder);
        }
    }

    /// 資料夾內容；不存在是 `None`。
    pub fn entries(&self, path: &Path) -> Option<Vec<Entry>> {
        if let Some(found) = self.changed.lock().unwrap().get(&key(path)) {
            return found.clone();
        }
        path.to_str().and_then(folder)
    }

    pub fn find(&self, path: &Path) -> Option<Entry> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        self.entries(path.parent()?)?
            .into_iter()
            .find(|e| same_name(e, &name))
    }

    fn set(&self, path: &Path, entries: Option<Vec<Entry>>) {
        self.changed.lock().unwrap().insert(key(path), entries);
    }

    /// 讀出整棵，不改動。
    pub fn peek(&self, path: &Path) -> Option<Tree> {
        let entry = self.find(path)?;
        let children = if entry.kind == EntryKind::Folder {
            let inside = self.entries(&entry.location).unwrap_or_default();
            inside
                .iter()
                .filter_map(|e| self.peek(&e.location))
                .collect()
        } else {
            Vec::new()
        };
        Some(Tree { entry, children })
    }

    fn forget(&self, tree: &Tree) {
        if tree.entry.kind == EntryKind::Folder {
            tree.children.iter().for_each(|c| self.forget(c));
            self.set(&tree.entry.location, None);
        }
    }

    /// 從原位置拿走。
    pub fn take(&self, path: &Path) -> Option<Tree> {
        let tree = self.peek(path)?;
        let parent = path.parent()?;
        let mut entries = self.entries(parent)?;
        entries.retain(|e| e.location != tree.entry.location);
        self.forget(&tree);
        self.set(parent, Some(entries));
        self.touch(parent);
        Some(tree)
    }

    /// 放進 `parent`，叫 `name`。呼叫前要確定沒有同名的。
    pub fn put(&self, parent: &Path, mut tree: Tree, name: &str) -> PathBuf {
        let location = parent.join(name);
        tree.entry.name = name.into();
        tree.entry.display = name.into();
        tree.entry.sort_key = sort_key(name).into();
        tree.entry.location = location.clone();
        let mut entries = self.entries(parent).unwrap_or_default();
        entries.push(tree.entry.clone());
        self.set(parent, Some(entries));
        if tree.entry.kind == EntryKind::Folder {
            self.set(&location, Some(Vec::new()));
            for child in tree.children {
                let name = child.entry.name.to_string_lossy().into_owned();
                self.put(&location, child, &name);
            }
        }
        self.touch(parent);
        location
    }
}
