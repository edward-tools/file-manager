//! 資料夾大小：使用者要求才算，結果填進大小欄。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use fm_core::api::EntryKind;
use fm_core::format::size_text;
use fm_core::search::{FolderSize, SizeEvent, Sizes};
use gpui_kit::*;

use super::Main;

pub enum SizeState {
    Running,
    Done,
    Failed,
}

pub struct Measured {
    pub size: FolderSize,
    pub state: SizeState,
    /// 內容有變過：淡色顯示，不自動重算。
    pub stale: bool,
    /// 開始算時資料夾的修改時間，重新列出後比對。
    modified: Option<SystemTime>,
    task: Option<Task<()>>,
}

impl Measured {
    pub fn text(&self) -> String {
        let at_least = if self.size.unreadable > 0 {
            fm_core::t!(app_list::sizes::at_least)
        } else {
            ""
        };
        match self.state {
            SizeState::Running if self.size.bytes == 0 => {
                fm_core::t!(app_list::sizes::calculating).into()
            }
            SizeState::Running => format!("{}…", size_text(self.size.bytes)),
            SizeState::Done => format!("{at_least}{}", size_text(self.size.bytes)),
            SizeState::Failed => fm_core::t!(app_list::sizes::failed).into(),
        }
    }
}

pub struct Sizer {
    pub(crate) backend: Option<Arc<dyn Sizes>>,
    pub measured: HashMap<PathBuf, Measured>,
    /// `measured` 裡的大小每變一次加一。
    pub(crate) version: u64,
}

impl Sizer {
    pub(crate) fn new(backend: Option<Arc<dyn Sizes>>) -> Self {
        Self {
            backend,
            measured: HashMap::new(),
            version: 0,
        }
    }

    pub(crate) fn running(&self) -> bool {
        self.measured
            .values()
            .any(|m| matches!(m.state, SizeState::Running))
    }
}

impl Main {
    pub fn can_measure(&self) -> bool {
        self.sizes.backend.is_some()
    }

    /// 選取的資料夾；`all` 是這裡的所有資料夾。
    pub(crate) fn folders_here(&self, all: bool) -> Vec<(PathBuf, Option<SystemTime>)> {
        let listing = &self.ws.pane().listing;
        // 收合起來的組裡的資料夾也算「這裡的」；它們排在看得到的後面，不會是選取中。
        listing
            .matched_entries()
            .enumerate()
            .filter(|&(row, _)| all || listing.is_selected(row))
            .map(|(_, entry)| entry)
            .filter(|e| e.kind == EntryKind::Folder && !fm_core::site::is_key(&e.location))
            .map(|e| (e.location.clone(), e.modified))
            .collect()
    }

    pub fn measure_folders(
        &mut self,
        folders: Vec<(PathBuf, Option<SystemTime>)>,
        cx: &mut Context<Self>,
    ) {
        let Some(sizes) = self.sizes.backend.clone() else {
            return;
        };
        for (folder, modified) in folders {
            if fm_core::site::is_key(&folder) {
                continue;
            }
            let receiver = sizes.folder_size(&folder);
            let key = folder.clone();
            let task = cx.spawn(async move |this, cx| {
                while let Ok(event) = receiver.recv().await {
                    let last = !matches!(event, SizeEvent::Progress(_));
                    let alive = this.update(cx, |main, cx| main.size_event(&key, event, cx));
                    if last || alive.is_err() {
                        break;
                    }
                }
            });
            let measured = Measured {
                size: FolderSize::default(),
                state: SizeState::Running,
                stale: false,
                modified,
                task: Some(task),
            };
            self.sizes.measured.insert(folder, measured);
            self.sizes.version += 1;
        }
        cx.notify();
    }

    /// 丟掉工作就丟掉 `Receiver`，後端停止計算。算到一半的不留。
    pub fn stop_measuring(&mut self, cx: &mut Context<Self>) {
        self.sizes
            .measured
            .retain(|_, m| !matches!(m.state, SizeState::Running));
        self.sizes.version += 1;
        cx.notify();
    }

    fn size_event(&mut self, folder: &Path, event: SizeEvent, cx: &mut Context<Self>) {
        self.sizes.version += 1;
        let Some(measured) = self.sizes.measured.get_mut(folder) else {
            return;
        };
        match event {
            SizeEvent::Progress(size) => measured.size = size,
            SizeEvent::Done(size) => {
                measured.size = size;
                measured.state = SizeState::Done;
                self.fill_size(folder, size.bytes);
            }
            SizeEvent::Failed(error) => {
                measured.state = SizeState::Failed;
                self.notice = Some(
                    fm_core::t!(app_list::sizes::cannot(
                        &fm_core::fileops::file_name(folder),
                        &fm_core::format::error_text(&error)
                    ))
                    .into(),
                );
            }
        }
        cx.notify();
    }

    /// 算好的大小填進所有看得到它的清單，照大小排序才對。
    fn fill_size(&mut self, folder: &Path, bytes: u64) {
        let ids: Vec<u64> = self.panes.keys().copied().collect();
        for id in ids {
            if let Some(pane) = self.ws.pane_by_id_mut(id) {
                pane.listing.set_size(folder, bytes);
            }
        }
    }

    /// 清單換新之後把算過的填回去；資料夾改過的變淡。
    pub(crate) fn fill_sizes(&mut self, pane: u64) {
        if self.sizes.measured.is_empty() {
            return;
        }
        let Some(pane) = self.ws.pane_by_id_mut(pane) else {
            return;
        };
        let mut known = Vec::new();
        // 被過濾藏起來的也要填，不然之後排序當成不知道大小。
        for entry in pane.listing.all_entries() {
            let Some(measured) = self.sizes.measured.get_mut(&entry.location) else {
                continue;
            };
            if entry.modified != measured.modified {
                measured.stale = true;
            }
            if matches!(measured.state, SizeState::Done) {
                known.push((entry.location.clone(), measured.size.bytes));
            }
        }
        for (folder, bytes) in known {
            pane.listing.set_size(&folder, bytes);
        }
    }

    /// `changed` 裡面有東西變了：它和它上層算過的大小都舊了。
    pub(crate) fn sizes_changed(&mut self, changed: &Path) {
        for (folder, measured) in &mut self.sizes.measured {
            if fm_core::fileops::is_under(changed, folder) && measured.task.is_some() {
                measured.stale = true;
            }
        }
    }
}
