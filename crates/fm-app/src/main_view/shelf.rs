//! 暫存籃（畫面這一邊）：加進去、拿出來、看還在不在、整籃複製／搬移／壓縮。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::api::{EntryKind, FileId, ListEvent, Location};
use fm_core::drag::Dragged;
use fm_core::net::{ItemReport, ItemState, RemotePath, RemoteTarget};
use fm_core::ops::{ItemResult, Outcome, Request, Target};
use fm_core::shelf::{self, ShelfItem};
use gpui_kit::*;

use super::{ArchiveItem, ArchiveRequest, Main};

/// 多久跟別的視窗對一次、看一次東西還在不在。
const EVERY: Duration = Duration::from_secs(3);

/// 本機項目看到的樣子。
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub id: Option<FileId>,
    pub folder: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfAction {
    Copy,
    Move,
    Compress,
}

#[derive(Default)]
pub struct ShelfState {
    pub items: Vec<ShelfItem>,
    /// 查過的本機項目；`None` 是找不到。
    pub found: HashMap<PathBuf, Option<Found>>,
    /// 按了「搬到這裡」送出的本機動作與傳輸：做成的那幾項才從籃子拿掉。
    moves: HashSet<u64>,
    transfers: HashSet<u64>,
    /// 讀寫籃子檔案的工作，一件接一件在背景做。
    io: Option<Task<()>>,
    /// 還沒寫完的次數；寫完之前讀到的是舊的。
    writing: u32,
    /// 這個視窗還開著的記號（見 `Store::hold_shelf`）。
    _alive: Option<std::fs::File>,
    timer: Option<Task<()>>,
    check: Option<Task<()>>,
    checking: bool,
    action: Option<Task<()>>,
}

impl ShelfState {
    pub fn missing(&self, item: &ShelfItem) -> bool {
        matches!(item, ShelfItem::Local(path) if matches!(self.found.get(path), Some(None)))
    }
}

/// 一個一個資料夾列出來找。打不開或列完沒看到的是找不到（`None`）；
/// 還沒回應的不放進結果（不知道在不在，不耽誤別的）。
async fn look(
    lists: Vec<(Vec<PathBuf>, async_channel::Receiver<ListEvent>)>,
) -> HashMap<PathBuf, Option<Found>> {
    let mut found = HashMap::new();
    for (paths, receiver) in lists {
        let mut wanted: HashMap<OsString, PathBuf> = paths
            .into_iter()
            .filter_map(|p| Some((p.file_name()?.to_owned(), p)))
            .collect();
        let mut listed = false;
        let mut answered = false;
        while let Ok(event) = receiver.recv().await {
            match event {
                ListEvent::Batch(batch) => {
                    listed = true;
                    for entry in batch {
                        if let Some(path) = wanted.remove(&entry.name) {
                            let folder = entry.kind != EntryKind::File;
                            found.insert(
                                path,
                                Some(Found {
                                    id: entry.id,
                                    folder,
                                }),
                            );
                        }
                    }
                    if wanted.is_empty() {
                        break;
                    }
                }
                ListEvent::Slow if !listed => break,
                ListEvent::Slow => {}
                ListEvent::Done | ListEvent::Failed(_) => {
                    answered = true;
                    break;
                }
            }
        }
        if answered {
            found.extend(wanted.into_values().map(|path| (path, None)));
        }
    }
    found
}

impl Main {
    pub(super) fn start_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        // 要排在第一個：它可能清掉上次留下的清單。
        self.shelf.io = Some(cx.spawn(async move |this, cx| {
            let held = cx.background_spawn(async move { store.hold_shelf().ok() });
            let held = held.await;
            let _ = this.update(cx, |main, _| main.shelf._alive = held);
        }));
        self.reload_shelf(window, cx);
        self.shelf.timer = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let alive = this.update_in(cx, |main, window, cx| {
                    main.reload_shelf(window, cx);
                    if window.is_window_active() {
                        main.check_shelf(window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// 別的視窗可能放了或拿了東西。
    pub(super) fn reload_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let backend = self.backend.clone();
        let before = self.shelf.io.take();
        self.shelf.io = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let read = cx.background_spawn(async move {
                store.read_shelf(&move |bytes: &[u8]| backend.unseal(bytes))
            });
            let Ok(items) = read.await else {
                return;
            };
            let _ = this.update_in(cx, |main, window, cx| {
                if main.shelf.writing == 0 && items != main.shelf.items {
                    main.shelf.items = items;
                    main.check_shelf(window, cx);
                    cx.notify();
                }
            });
        }));
    }

    /// 改籃子：畫面馬上改；磁碟上那一份（別的視窗也在用）在背景上鎖改。
    fn change_shelf(
        &mut self,
        change: impl Fn(&mut Vec<ShelfItem>) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.shelf.items);
        cx.notify();
        let Some(store) = self.store.clone() else {
            return;
        };
        let (seal, open) = (self.backend.clone(), self.backend.clone());
        self.shelf.writing += 1;
        let before = self.shelf.io.take();
        self.shelf.io = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let write = cx.background_spawn(async move {
                store.update_shelf(
                    &move |bytes: &[u8]| seal.seal(bytes),
                    &move |bytes: &[u8]| open.unseal(bytes),
                    change,
                )
            });
            let written = write.await;
            let _ = this.update(cx, |main, cx| {
                main.shelf.writing -= 1;
                match written {
                    Ok(items) if main.shelf.writing == 0 => main.shelf.items = items,
                    Ok(_) => {}
                    Err(error) => main.say(error.to_string(), cx),
                }
                cx.notify();
            });
        }));
    }

    pub fn shelf_add(
        &mut self,
        items: Vec<ShelfItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        self.change_shelf(move |list| shelf::add(list, &items), cx);
        self.check_shelf(window, cx);
    }

    /// 本機路徑加進籃子。
    pub(crate) fn shelf_add_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = paths
            .into_iter()
            .filter(|p| !fm_core::site::is_key(p))
            .map(ShelfItem::Local)
            .collect();
        self.shelf_add(items, window, cx);
    }

    /// 拖進籃子的。
    pub(super) fn shelf_add_dragged(
        &mut self,
        what: Dragged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match what {
            Dragged::Local { items, .. } => {
                let paths = items.into_iter().map(|t| t.path).collect();
                self.shelf_add_paths(paths, window, cx);
            }
            Dragged::External { paths, .. } => self.shelf_add_paths(paths, window, cx),
            Dragged::Remote { site, items } => self.shelf_add_remote(site, items, window, cx),
            Dragged::Blocked { .. } => {}
        }
    }

    pub(crate) fn shelf_add_remote(
        &mut self,
        site: String,
        items: Vec<RemoteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = items
            .into_iter()
            .map(|target| ShelfItem::Remote {
                site: site.clone(),
                target,
            })
            .collect();
        self.shelf_add(items, window, cx);
    }

    /// 移出籃子（不動檔案）。
    pub fn shelf_remove(&mut self, item: &ShelfItem, cx: &mut Context<Self>) {
        let item = item.clone();
        self.change_shelf(move |list| list.retain(|i| !i.same_place(&item)), cx);
    }

    pub fn shelf_clear(&mut self, cx: &mut Context<Self>) {
        self.change_shelf(Vec::clear, cx);
    }

    /// 在背景列出各項所在的資料夾。
    fn shelf_lists(&self) -> Vec<(Vec<PathBuf>, async_channel::Receiver<ListEvent>)> {
        let mut parents: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for item in &self.shelf.items {
            if let ShelfItem::Local(path) = item
                && let Some(parent) = path.parent()
            {
                parents
                    .entry(parent.to_owned())
                    .or_default()
                    .push(path.clone());
            }
        }
        parents
            .into_iter()
            .map(|(parent, paths)| (paths, self.backend.list(&Location::Folder(parent))))
            .collect()
    }

    /// 磁碟機沒有上一層：當作在。
    fn roots_found(&self, found: &mut HashMap<PathBuf, Option<Found>>) {
        for item in &self.shelf.items {
            if let ShelfItem::Local(path) = item
                && path.parent().is_none()
            {
                found.insert(
                    path.clone(),
                    Some(Found {
                        id: None,
                        folder: true,
                    }),
                );
            }
        }
    }

    fn shelf_looked(&mut self, mut found: HashMap<PathBuf, Option<Found>>, cx: &mut Context<Self>) {
        self.roots_found(&mut found);
        // 還沒回應的當作還在：沿用上次看到的，沒看過就只知道路徑。
        for item in &self.shelf.items {
            if let ShelfItem::Local(path) = item
                && !found.contains_key(path)
            {
                let known = self.shelf.found.get(path).copied().flatten();
                let assumed = Found {
                    id: None,
                    folder: false,
                };
                found.insert(path.clone(), Some(known.unwrap_or(assumed)));
            }
        }
        self.shelf.found = found;
        cx.notify();
    }

    /// 本機動作做完：「搬到這裡」做成的那幾項離開籃子。
    pub(super) fn shelf_moved(&mut self, key: u64, outcome: &Outcome, cx: &mut Context<Self>) {
        if !self.shelf.moves.remove(&key) {
            return;
        }
        let moved: Vec<PathBuf> = outcome
            .items
            .iter()
            .filter(|i| matches!(i.result, ItemResult::Done { .. }))
            .map(|i| i.source.clone())
            .collect();
        if !moved.is_empty() {
            self.change_shelf(
                move |list| {
                    list.retain(|i| !matches!(i, ShelfItem::Local(path) if moved.contains(path)))
                },
                cx,
            );
        }
    }

    /// 傳輸做完：同上，遠端的。
    pub(super) fn shelf_transferred(
        &mut self,
        id: u64,
        at: &str,
        items: &[ItemReport],
        cx: &mut Context<Self>,
    ) {
        if !self.shelf.transfers.remove(&id) {
            return;
        }
        let moved: Vec<RemotePath> = items
            .iter()
            .filter(|i| matches!(i.state, ItemState::Done { .. }))
            .filter_map(|i| RemotePath::parse(&i.source))
            .collect();
        if !moved.is_empty() {
            let at = at.to_owned();
            self.change_shelf(
                move |list| {
                    list.retain(|i| {
                        !matches!(i, ShelfItem::Remote { site, target }
                            if *site == at && moved.contains(&target.path))
                    })
                },
                cx,
            );
        }
    }

    /// 看一次東西還在不在；上一次還沒看完就不重來。
    pub(crate) fn check_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 重來會讓回應慢的地方永遠看不完：等這一次做完，下一輪再看新加的。
        if self.shelf.items.is_empty() || self.shelf.checking {
            return;
        }
        self.shelf.checking = true;
        let lists = self.shelf_lists();
        self.shelf.check = Some(cx.spawn_in(window, async move |this, cx| {
            let found = look(lists).await;
            let _ = this.update(cx, |main, cx| {
                main.shelf.checking = false;
                main.shelf_looked(found, cx);
            });
        }));
    }

    /// 目前這一欄收不收得下這個動作。
    pub(crate) fn shelf_accepts(&self, action: ShelfAction) -> bool {
        let pane = self.active_id();
        if self.showing_results(pane) {
            return false;
        }
        if self.remote_folder(pane).is_some() {
            return action != ShelfAction::Compress && self.can_change_files();
        }
        self.folder_of(pane).is_some() && self.can_change_files()
    }

    /// 全部複製到這裡、搬到這裡、壓縮：先看一次東西還在不在，不在的跳過。
    pub fn shelf_run(&mut self, action: ShelfAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shelf_accepts(action) {
            return;
        }
        let pane = self.active_id();
        let here: Option<Location> = self.ws.pane_by_id(pane).map(|p| p.location.clone());
        let lists = self.shelf_lists();
        // 只做按下當下在籃子裡的：查驗慢的磁碟時，別的視窗可能又加了東西。
        let chosen = self.shelf.items.clone();
        self.shelf.action = Some(cx.spawn_in(window, async move |this, cx| {
            let found = look(lists).await;
            let _ = this.update_in(cx, |main, window, cx| {
                main.shelf_looked(found, cx);
                // 等的時候換了地方就不做：不可以做到別的資料夾去。
                let now = main.ws.pane_by_id(pane).map(|p| p.location.clone());
                if now == here && main.active_id() == pane {
                    main.shelf_act(action, chosen, window, cx);
                }
            });
        }));
    }

    fn shelf_act(
        &mut self,
        action: ShelfAction,
        chosen: Vec<ShelfItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_id();
        let mut local: Vec<Target> = Vec::new();
        let mut folders = Vec::new();
        let mut remote: Vec<(String, Vec<RemoteTarget>)> = Vec::new();
        let mut missing = 0;
        // 查驗期間被拿出籃子的也不做。
        let still = chosen
            .iter()
            .filter(|c| self.shelf.items.iter().any(|i| i.same_place(c)));
        for item in still {
            match item {
                ShelfItem::Local(path) => match self.shelf.found.get(path) {
                    Some(Some(found)) => {
                        local.push(Target {
                            path: path.clone(),
                            id: found.id,
                        });
                        folders.push(found.folder);
                    }
                    _ => missing += 1,
                },
                ShelfItem::Remote { site, target } => {
                    match remote.iter_mut().find(|(at, _)| at == site) {
                        Some((_, items)) => items.push(target.clone()),
                        None => remote.push((site.clone(), vec![target.clone()])),
                    }
                }
            }
        }
        let mut skipped = 0;
        let remote_count = |list: &[(String, Vec<RemoteTarget>)]| -> usize {
            list.iter().map(|(_, items)| items.len()).sum()
        };
        if let Some((at, into)) = self.remote_folder(pane) {
            match action {
                ShelfAction::Copy => {
                    skipped = remote_count(&remote);
                    let paths = local.into_iter().map(|t| t.path).collect::<Vec<_>>();
                    if !paths.is_empty() {
                        self.upload(paths, at, into, cx);
                    }
                }
                ShelfAction::Move => {
                    skipped = local.len();
                    for (site, items) in remote {
                        if site != at {
                            skipped += items.len();
                            continue;
                        }
                        // 本來就在這裡的不用搬，留在籃子裡。
                        let items: Vec<RemoteTarget> = items
                            .into_iter()
                            .filter(|i| i.path.parent().as_ref() != Some(&into))
                            .collect();
                        let last = self.net.jobs.last().map(|j| j.id);
                        self.remote_move(site, items, into.clone(), cx);
                        let job = self.net.jobs.last().map(|j| j.id);
                        if job != last {
                            self.shelf.transfers.extend(job);
                        }
                    }
                }
                ShelfAction::Compress => {}
            }
        } else if let Some(into) = self.folder_of(pane) {
            match action {
                ShelfAction::Copy => {
                    for (site, items) in remote {
                        self.download(site, items, into.clone(), cx);
                    }
                    self.shelf_submit(pane, Request::Copy { items: local, into }, window, cx);
                }
                ShelfAction::Move => {
                    skipped = remote_count(&remote);
                    // 本來就在這裡的不用搬。
                    local.retain(|t| t.path.parent() != Some(into.as_path()));
                    let request = Request::Move { items: local, into };
                    let key = self.shelf_submit(pane, request, window, cx);
                    self.shelf.moves.extend(key);
                }
                ShelfAction::Compress => {
                    skipped = remote_count(&remote);
                    self.shelf_compress(pane, local, &folders, into, window, cx);
                }
            }
        }
        if missing > 0 || skipped > 0 {
            self.say(fm_core::t!(app_main::shelf::skipped(missing, skipped)), cx);
        }
    }

    fn shelf_submit(
        &mut self,
        pane: u64,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let empty = matches!(
            &request,
            Request::Copy { items, .. } | Request::Move { items, .. } if items.is_empty()
        );
        if empty || self.ready(cx).is_none() {
            return None;
        }
        let op = self.new_op(pane, request);
        let key = op.key;
        self.submit(op, window, cx);
        Some(key)
    }

    /// 開「壓縮…」視窗，跟右鍵的一樣。
    fn shelf_compress(
        &mut self,
        pane: u64,
        items: Vec<Target>,
        folders: &[bool],
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match (items.as_slice(), folders) {
            ([one], [folder]) => {
                let name = match folder {
                    true => one.path.file_name(),
                    false => one.path.file_stem(),
                };
                name.map(|n| n.to_string_lossy().into_owned())
            }
            _ => Path::new(&into)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned()),
        };
        if items.is_empty() {
            return;
        }
        let request = ArchiveRequest {
            item: ArchiveItem::CompressAsk,
            pane,
            sources: items.iter().map(|t| t.path.clone()).collect(),
            folder: Some(into),
            other: None,
            name: name.unwrap_or_else(|| fm_core::t!(app_main::shelf::title).to_owned()),
        };
        self.run_archive(request, items, window, cx);
    }
}
