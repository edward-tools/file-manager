//! 側欄的「最近」：最近開過的檔案、最近去過的資料夾。
//!
//! 清單只用紀錄裡的字串組出來，不碰任何檔案，離線的 NAS 不會卡。
//! 紀錄只在設定資料夾的 `recent.dat`（DPAPI 加密）；AI 工具拿不到：
//! `fm-ai` 的狀態不回「最近」分頁的內容。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use fm_core::api::{Entry, EntryFlags, EntryKind, Location};
use fm_core::listing::{Listing, Sort, SortColumn};
use fm_core::pane::LoadState;
use fm_core::recent::{Recent, RecentItem, Seal};
use fm_core::settings::{SavedLocation, Store};
use fm_core::site;
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

/// 停下來這麼久才把新的紀錄寫出去；關視窗時補寫。
const WRITE_DELAY: Duration = Duration::from_secs(2);

/// 記憶體裡的紀錄與寫檔的排隊。
#[derive(Default)]
pub struct RecentState {
    pub list: Recent,
    /// 寫檔要照順序。
    task: Option<Task<()>>,
    /// 還沒寫到磁碟的新紀錄。
    pending: Vec<RecentItem>,
    timer: Option<Task<()>>,
    /// 已經關掉記錄：排在背景、還沒寫的也不寫。
    off: Arc<AtomicBool>,
    /// 清單上的遠端資料夾：鍵 → 位置。
    remote: HashMap<PathBuf, Location>,
}

/// 對磁碟上那一份做什麼。
enum Change {
    Read,
    Push(Vec<RecentItem>),
    Remove(SavedLocation),
    Clear,
}

impl Change {
    fn apply(&self, list: &mut Recent) {
        match self {
            Self::Read => {}
            Self::Push(items) => items.iter().for_each(|item| list.push(item.clone())),
            Self::Remove(at) => list.items.retain(|item| &item.at != at),
            Self::Clear => list.items.clear(),
        }
    }
}

fn on_disk(
    store: &Store,
    seal: &Seal,
    open: &Seal,
    change: &Change,
    off: &AtomicBool,
) -> io::Result<Recent> {
    match change {
        Change::Read => store.read_recent(open),
        change => store.update_recent(seal, open, |list| {
            // 拿到檔案鎖之後才看：等鎖的時候可能剛好關掉記錄。
            if !(matches!(change, Change::Push(_)) && off.load(Ordering::SeqCst)) {
                change.apply(list);
            }
        }),
    }
}

impl Main {
    /// 作用欄或某一欄是不是正在看「最近」。
    pub fn in_recent(&self, pane: u64) -> bool {
        self.ws
            .pane_by_id(pane)
            .is_some_and(|p| p.location == Location::Recent)
    }

    /// 排隊對磁碟上那一份做事；做完照磁碟上的（別的視窗也在記）。
    fn queue_recent(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let backend = self.backend.clone();
        let off = self.recent.off.clone();
        let clearing = matches!(change, Change::Clear);
        let before = self.recent.task.take();
        self.recent.task = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let read = cx
                .background_executor()
                .spawn(async move {
                    let seal = {
                        let backend = backend.clone();
                        move |bytes: &[u8]| backend.seal(bytes)
                    };
                    let open = move |bytes: &[u8]| backend.unseal(bytes);
                    on_disk(&store, &seal, &open, &change, &off)
                })
                .await;
            let _ = this.update(cx, |main, cx| match read {
                Ok(mut read) => {
                    for item in &main.recent.pending {
                        read.push(item.clone());
                    }
                    if main.recent.list != read {
                        main.recent.list = read;
                        main.refresh_recent(cx);
                    }
                }
                // 清不掉要講；畫面上的照舊留著。
                Err(error) if clearing => {
                    main.say(
                        fm_core::t!(app_list::recent::clear_failed(&error.to_string())),
                        cx,
                    );
                }
                Err(_) => {}
            });
        }));
    }

    /// 把還沒寫的紀錄寫出去。
    fn write_recent(&mut self, cx: &mut Context<Self>) {
        self.recent.timer = None;
        let items = std::mem::take(&mut self.recent.pending);
        if !items.is_empty() && !self.settings.recent_off {
            self.queue_recent(Change::Push(items), cx);
        }
    }

    /// 關視窗前補寫。回傳寫完的通知；沒有東西在寫就是 `None`。
    pub(crate) fn flush_recent(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<()>> {
        self.write_recent(cx);
        let writing = self.recent.task.take()?;
        let (done, wait) = async_channel::bounded(1);
        self.recent.task = Some(cx.spawn(async move |_, _| {
            writing.await;
            let _ = done.send(()).await;
        }));
        Some(wait)
    }

    pub(crate) fn load_recent(&mut self, cx: &mut Context<Self>) {
        self.queue_recent(Change::Read, cx);
    }

    /// 去過一個資料夾或開過一個檔案。
    pub(crate) fn note_recent(&mut self, location: &Location, file: bool, cx: &mut Context<Self>) {
        if self.settings.recent_off
            || !matches!(
                location,
                Location::Folder(_) | Location::Site { path: Some(_), .. }
            )
        {
            return;
        }
        let item = RecentItem::now(SavedLocation::from(location), file);
        self.recent.list.push(item.clone());
        if self.store.is_none() {
            return;
        }
        self.recent.pending.push(item);
        self.recent.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WRITE_DELAY).await;
            let _ = this.update(cx, |main, cx| main.write_recent(cx));
        }));
    }

    /// 記錄開關變了（自己按的或別的視窗改的）。
    pub(crate) fn sync_recording(&mut self) {
        let off = self.settings.recent_off;
        self.recent.off.store(off, Ordering::SeqCst);
        if off {
            self.recent.pending.clear();
            self.recent.timer = None;
        }
    }

    /// 畫面上的「最近」重新組一次。
    fn refresh_recent(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .panes
            .keys()
            .copied()
            .filter(|&id| self.in_recent(id) && !self.finder.results.contains_key(&id))
            .collect();
        for id in ids {
            self.show_recent(id, true, cx);
        }
        cx.notify();
    }

    /// 把紀錄放進這一欄；最新的在前面。
    pub(crate) fn show_recent(&mut self, id: u64, reload: bool, cx: &mut Context<Self>) {
        let entries = self.recent_entries();
        let show_hidden = self.ws.show_hidden();
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        let keep = reload && !matches!(pane.state, LoadState::Idle);
        let selected = keep.then(|| pane.listing.selected_paths());
        let filter = keep.then(|| pane.listing.filter().to_owned());
        let mut listing = if keep && !pane.listing.is_ranked() {
            Listing::new(pane.listing.sort(), show_hidden)
        } else {
            // 重列時照原本的；剛進來是「最近」自己的：開啟時間新到舊。
            let sort = match keep {
                true => pane.listing.sort(),
                false => Sort {
                    column: SortColumn::Modified,
                    descending: true,
                },
            };
            Listing::ranked(sort, show_hidden)
        };
        if keep {
            listing.group_like(&pane.listing);
        }
        if let Some(filter) = filter {
            listing.set_filter(&filter);
        }
        listing.append(entries);
        listing.refresh();
        if let Some(selected) = selected.filter(|s| !s.is_empty()) {
            listing.select_paths(&selected);
        }
        pane.listing = listing;
        pane.state = LoadState::Done;
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.load = None;
        }
        self.sync_preview(cx);
        cx.notify();
    }

    fn recent_entries(&mut self) -> Vec<Entry> {
        self.recent.remote.clear();
        let mut entries = Vec::with_capacity(self.recent.list.items.len());
        for item in &self.recent.list.items {
            let location = Location::from(&item.at);
            let (key, name, place) = match &location {
                Location::Folder(path) => {
                    let name = path
                        .file_name()
                        .map_or_else(|| path.as_os_str().to_owned(), ToOwned::to_owned);
                    let place = path.parent().unwrap_or(path);
                    (path.clone(), name, place.to_string_lossy().into_owned())
                }
                Location::Site {
                    id,
                    path: Some(path),
                } => {
                    // 連線刪掉了就不列。
                    let Some(connection) = self.settings.sites.iter().find(|s| &s.id == id) else {
                        continue;
                    };
                    let text = path.to_string();
                    let name = text.trim_end_matches('/').rsplit('/').next();
                    let name = match name {
                        Some(name) if !name.is_empty() => name.to_owned(),
                        _ => "/".to_owned(),
                    };
                    let key = site::key(id, path);
                    self.recent.remote.insert(key.clone(), location.clone());
                    (
                        key,
                        name.into(),
                        fm_core::t!(app_list::recent::remote_entry(&connection.name, &text)),
                    )
                }
                _ => continue,
            };
            let display = name.to_string_lossy().into_owned();
            entries.push(Entry {
                sort_key: site::sort_key(&display).into(),
                display: display.into(),
                name,
                location: key,
                kind: match item.file {
                    true => EntryKind::File,
                    false => EntryKind::Folder,
                },
                size: None,
                modified: UNIX_EPOCH.checked_add(Duration::from_secs(item.opened)),
                type_name: Arc::from(place.as_str()),
                flags: EntryFlags::default(),
                id: None,
                remote: None,
                created: None,
                media: None,
                drive: None,
            });
        }
        entries
    }

    /// 清單上的遠端資料夾要走去哪。
    pub(crate) fn recent_remote(&self, key: &Path) -> Option<Location> {
        self.recent.remote.get(key).cloned()
    }

    /// 複製路徑的對象：遠端項目換成它的網址。
    pub(crate) fn recent_targets(&self, keys: Vec<PathBuf>) -> Vec<PathBuf> {
        keys.into_iter()
            .map(|key| match self.recent.remote.get(&key) {
                Some(Location::Site {
                    id,
                    path: Some(path),
                }) => match self.site(id) {
                    Some(found) => site::url(found, path).into(),
                    None => key,
                },
                _ => key,
            })
            .collect()
    }

    /// 點了才發現不在了：從紀錄拿掉。
    pub(crate) fn forget_recent(&mut self, item: &Path, cx: &mut Context<Self>) -> bool {
        let at = SavedLocation::Folder(item.to_string_lossy().into_owned());
        if !self.recent.list.items.iter().any(|i| i.at == at) {
            return false;
        }
        self.recent.list.items.retain(|i| i.at != at);
        self.recent.pending.retain(|i| i.at != at);
        self.queue_recent(Change::Remove(at), cx);
        self.refresh_recent(cx);
        true
    }

    /// 清除前先問一次。
    pub fn ask_clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.recent.list.items.is_empty() {
            self.show_dialog(Dialog::ClearRecent, window, cx);
        }
    }

    pub fn confirm_clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.files.dialog, Some(Dialog::ClearRecent)) {
            self.end_dialog(window, cx);
            self.clear_recent(cx);
        }
    }

    /// 磁碟上清掉了畫面才清；清不掉要講。
    pub fn clear_recent(&mut self, cx: &mut Context<Self>) {
        self.recent.pending.clear();
        self.recent.timer = None;
        if self.store.is_none() {
            self.recent.list.items.clear();
            self.refresh_recent(cx);
            return;
        }
        self.queue_recent(Change::Clear, cx);
    }

    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        self.settings.recent_off = !self.settings.recent_off;
        self.sync_recording();
        self.save_soon(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn turning_recording_off_while_waiting_for_the_lock_writes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().to_path_buf());
        let off = Arc::new(AtomicBool::new(false));
        let plain = |bytes: &[u8]| Some(bytes.to_vec());
        let item = |name: &str| {
            let at = SavedLocation::Folder(name.into());
            Change::Push(vec![RecentItem::now(at, false)])
        };
        on_disk(&store, &plain, &plain, &item("先"), &off).unwrap();
        // 解開舊內容是在拿到鎖之後：在這時候關掉記錄。
        let switch = off.clone();
        let turned_off = move |bytes: &[u8]| {
            switch.store(true, Ordering::SeqCst);
            Some(bytes.to_vec())
        };
        let list = on_disk(&store, &plain, &turned_off, &item("後"), &off).unwrap();
        assert_eq!(list.items.len(), 1);
        assert_eq!(store.read_recent(&plain).unwrap().items.len(), 1);
    }
}
