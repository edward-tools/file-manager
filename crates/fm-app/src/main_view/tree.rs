//! 側欄的資料夾樹：展開哪些、讀到什麼、鍵盤停在哪一列。
//!
//! 展開時才讀下一層、才監看；收起來就放掉。展開狀態只在這次開著的期間有效。

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fm_core::api::{Entry, EntryKind, ListEvent, Location, PlaceKind, WatchEvent};
use fm_core::fileops;
use fm_core::format::error_text;
use gpui_kit::*;

use super::{Main, Side};

/// 監看通知之後至少隔這麼久才讀下一次，一直有變化的資料夾不會一直重讀。
const WATCH_PAUSE: Duration = Duration::from_secs(1);

/// 樹上的一個資料夾。同一個資料夾在釘選與磁碟底下各算各的。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TreeKey {
    pub pin: bool,
    pub root: Location,
    /// 小寫：Windows 的路徑不分大小寫。
    folded: String,
}

impl TreeKey {
    pub(crate) fn new(pin: bool, root: &Location, path: &Path) -> Self {
        Self {
            pin,
            root: root.clone(),
            folded: fold(path),
        }
    }

    fn child(&self, path: &Path) -> Self {
        Self::new(self.pin, &self.root, path)
    }

    pub(crate) fn is_root(&self) -> bool {
        root_path(&self.root).is_some_and(|path| fold(&path) == self.folded)
    }
}

fn fold(path: &Path) -> String {
    let text = path.to_string_lossy().to_lowercase();
    // `\\伺服器\共用\x` 的上一層，Rust 會帶著結尾的反斜線。
    match text.starts_with(r"\\") {
        true => text.trim_end_matches('\\').to_owned(),
        false => text,
    }
}

/// `path` 在樹上是不是 `base` 本身或底下。`\\伺服器` 底下是它的共用：
/// Rust 把 `\\伺服器\共用` 當成另一種起點，只比路徑段認不出來。
fn under(path: &Path, base: &Path) -> bool {
    if fileops::is_under(path, base) {
        return true;
    }
    let base = fold(base);
    base.strip_prefix(r"\\")
        .is_some_and(|server| !server.contains('\\'))
        && fold(path).starts_with(&format!("{base}\\"))
}

/// 樹上的上一層，到樹根 `top` 為止；共用的上一層是 `\\伺服器`。
fn up(path: &Path, top: &Path) -> Option<PathBuf> {
    if fold(path) == fold(top) || !under(path, top) {
        return None;
    }
    let parent = match path.parent() {
        Some(parent) => match parent.to_str() {
            Some(text) if text.starts_with(r"\\") => text.trim_end_matches('\\').into(),
            _ => parent.to_path_buf(),
        },
        None => top.to_path_buf(),
    };
    under(&parent, top).then_some(parent)
}

/// 由近到遠的每一個上層，最後是樹根。
fn above<'a>(path: &Path, top: &'a Path) -> impl Iterator<Item = PathBuf> + 'a {
    std::iter::successors(up(path, top), move |folder| up(folder, top))
}

/// 從 `base` 往 `path` 走的第一層。
fn branch(path: &Path, base: &Path) -> Option<PathBuf> {
    std::iter::once(path.to_path_buf())
        .chain(above(path, base))
        .take_while(|a| fold(a) != fold(base))
        .last()
}

/// 可以展開的起點對應的路徑。
pub(crate) fn root_path(root: &Location) -> Option<PathBuf> {
    match root {
        Location::Folder(path) => Some(path.clone()),
        Location::Server(name) => Some(PathBuf::from(format!(r"\\{name}"))),
        _ => None,
    }
}

struct Kid {
    name: Arc<str>,
    path: PathBuf,
    hidden: bool,
}

#[derive(Default)]
struct Node {
    path: PathBuf,
    open: bool,
    kids: Option<Vec<Kid>>,
    /// 上次讀到的：有沒有子資料夾、有沒有不是隱藏的。收起來之後箭頭照它畫。
    known: Option<(bool, bool)>,
    error: Option<SharedString>,
    slow: bool,
    load: Option<Task<()>>,
    watch: Option<Task<()>>,
}

impl Node {
    fn drop_work(&mut self) {
        self.kids = None;
        self.error = None;
        self.slow = false;
        self.load = None;
        self.watch = None;
    }

    fn childless(&self, show_hidden: bool) -> bool {
        self.known
            .is_some_and(|(any, plain)| !if show_hidden { any } else { plain })
    }
}

/// 鍵盤停得到的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SideRow {
    /// 不能展開的：最近、常用位置、本機。
    Place(Location),
    Tree(TreeKey),
    /// 「讀不到」那一列，Enter 再試。
    Retry(TreeKey),
    Site(String),
}

/// 展開的資料夾底下要畫的一列。
pub(crate) struct TreeRow {
    pub depth: usize,
    pub row: TreeContent,
}

pub(crate) enum TreeContent {
    Folder {
        key: TreeKey,
        name: Arc<str>,
        path: PathBuf,
        /// `None` 沒有箭頭；`Some(開著嗎)`。
        arrow: Option<bool>,
    },
    Loading {
        slow: bool,
    },
    Failed {
        key: TreeKey,
        message: SharedString,
    },
}

pub(crate) struct Tree {
    nodes: HashMap<TreeKey, Node>,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub cursor: Option<SideRow>,
    /// 鍵盤移動或展開到目前資料夾：下次畫的時候捲到游標那一列。
    pub follow: Cell<bool>,
    /// 游標那一列畫在哪裡；選單鍵開在那裡。
    pub cursor_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Tree {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            nodes: HashMap::new(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            cursor: None,
            follow: Cell::default(),
            cursor_bounds: Rc::default(),
        }
    }

    pub(crate) fn arrow(&self, key: &TreeKey, show_hidden: bool) -> Option<bool> {
        match self.nodes.get(key) {
            None => Some(false),
            Some(node) if node.childless(show_hidden) => None,
            Some(node) => Some(node.open),
        }
    }

    /// `key` 底下目前看得到的列。
    pub(crate) fn rows(&self, key: &TreeKey, show_hidden: bool) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        self.push_rows(key, 1, show_hidden, &mut rows);
        rows
    }

    fn push_rows(&self, key: &TreeKey, depth: usize, show_hidden: bool, rows: &mut Vec<TreeRow>) {
        let Some(node) = self.nodes.get(key).filter(|node| node.open) else {
            return;
        };
        let Some(kids) = &node.kids else {
            let row = match &node.error {
                Some(message) => TreeContent::Failed {
                    key: key.clone(),
                    message: message.clone(),
                },
                None => TreeContent::Loading { slow: node.slow },
            };
            rows.push(TreeRow { depth, row });
            return;
        };
        for kid in kids.iter().filter(|kid| show_hidden || !kid.hidden) {
            let child = key.child(&kid.path);
            let arrow = self.arrow(&child, show_hidden);
            rows.push(TreeRow {
                depth,
                row: TreeContent::Folder {
                    key: child.clone(),
                    name: kid.name.clone(),
                    path: kid.path.clone(),
                    arrow,
                },
            });
            if arrow == Some(true) {
                self.push_rows(&child, depth + 1, show_hidden, rows);
            }
        }
    }

    fn node(&mut self, key: &TreeKey, path: &Path) -> &mut Node {
        self.nodes.entry(key.clone()).or_insert_with(|| Node {
            path: path.to_path_buf(),
            ..Node::default()
        })
    }

    pub(crate) fn path_of(&self, key: &TreeKey) -> Option<PathBuf> {
        if key.is_root() {
            return root_path(&key.root);
        }
        let under = |node: &Node| {
            node.kids
                .iter()
                .flatten()
                .find(|kid| fold(&kid.path) == key.folded)
                .map(|kid| kid.path.clone())
        };
        self.nodes
            .iter()
            .filter(|(k, _)| k.pin == key.pin && k.root == key.root)
            .find_map(|(_, node)| under(node))
    }

    fn open(&mut self, key: &TreeKey, path: &Path) {
        let node = self.node(key, path);
        node.open = true;
        // 上次讀不到的，再展開就是再試。
        node.error = None;
    }

    /// 收起來：自己與底下的都不再讀、不再監看；底下哪些開著照記。
    fn close(&mut self, key: &TreeKey) {
        let Some(path) = self.nodes.get(key).map(|node| node.path.clone()) else {
            return;
        };
        for (other, node) in &mut self.nodes {
            if other.pin == key.pin && other.root == key.root && under(&node.path, &path) {
                node.drop_work();
                if other == key {
                    node.open = false;
                }
            }
        }
    }

    /// FM 自己要改名、搬走、丟掉 `held`：裡面的監看先放掉，做完再讀。
    pub(crate) fn release(&mut self, held: &[PathBuf]) {
        for node in self.nodes.values_mut() {
            if held.iter().any(|h| fileops::is_under(&node.path, h)) {
                node.drop_work();
            }
        }
    }

    /// 這個磁碟要退出或中斷了：上面展開的都收起來。
    pub(crate) fn forget_drive(&mut self, root: &Path) {
        self.nodes
            .retain(|_, node| !fileops::is_under(&node.path, root));
    }

    /// 從起點到 `key` 的父層是不是一路都開著。
    fn reachable(&self, key: &TreeKey, path: &Path) -> bool {
        let Some(top) = root_path(&key.root) else {
            return false;
        };
        above(path, &top).all(|a| self.nodes.get(&key.child(&a)).is_some_and(|node| node.open))
    }
}

/// 這一種地方的項目前面有沒有箭頭。
pub(crate) fn expandable(kind: PlaceKind) -> bool {
    matches!(
        kind,
        PlaceKind::Drive | PlaceKind::Disc | PlaceKind::Removable | PlaceKind::Network
    )
}

impl Main {
    /// 現在側欄上可以展開的起點。
    fn tree_roots(&self) -> Vec<(bool, Location)> {
        let pins = self.settings.pins.iter().map(|p| (true, Location::from(p)));
        let places = self
            .places
            .iter()
            .filter(|p| expandable(p.kind))
            .map(|p| (false, p.location.clone()));
        pins.chain(places)
            .filter(|(_, location)| root_path(location).is_some())
            .collect()
    }

    /// 側欄的這一項是不是樹上的（可以展開的起點或它底下的資料夾）。
    pub(crate) fn in_tree(&self, side: &Side) -> bool {
        let Side::Place(location) = side else {
            return false;
        };
        let known = |p: &fm_core::api::Place| p.kind == PlaceKind::Known && p.location == *location;
        root_path(location).is_some()
            && (self.tree_roots().iter().any(|(_, root)| root == location)
                || !self.places.iter().any(known))
    }

    /// 畫之前：開著卻還沒讀的去讀；起點不在了的丟掉。
    pub(crate) fn sync_tree(&mut self, cx: &mut Context<Self>) {
        if self.tree.nodes.is_empty() {
            return;
        }
        if !self.places.is_empty() {
            let roots = self.tree_roots();
            self.tree
                .nodes
                .retain(|key, _| roots.contains(&(key.pin, key.root.clone())));
        }
        let due: Vec<(TreeKey, bool)> = self
            .tree
            .nodes
            .iter()
            .filter(|(key, node)| {
                node.open
                    && node.load.is_none()
                    && node.error.is_none()
                    && (node.kids.is_none() || node.watch.is_none())
                    && !self.is_held(&node.path)
                    && self.tree.reachable(key, &node.path)
            })
            .map(|(key, node)| (key.clone(), node.kids.is_none()))
            .collect();
        for (key, unread) in due {
            if unread {
                self.load_node(&key, cx);
            } else {
                self.watch_node(&key, cx);
            }
        }
    }

    fn load_node(&mut self, key: &TreeKey, cx: &mut Context<Self>) {
        let Some(node) = self.tree.nodes.get_mut(key) else {
            return;
        };
        let location = match key.is_root() {
            true => key.root.clone(),
            false => Location::Folder(node.path.clone()),
        };
        let receiver = self.backend.list(&location);
        let key = key.clone();
        node.load = Some(cx.spawn(async move |this, cx| {
            let mut folders = Vec::new();
            loop {
                let result = match receiver.recv().await {
                    Ok(ListEvent::Batch(entries)) => {
                        let is_folder = |e: &Entry| e.kind != EntryKind::File;
                        folders.extend(entries.into_iter().filter(is_folder));
                        continue;
                    }
                    Ok(ListEvent::Slow) => {
                        let _ = this.update(cx, |main, cx| {
                            if let Some(node) = main.tree.nodes.get_mut(&key) {
                                node.slow = true;
                                cx.notify();
                            }
                        });
                        continue;
                    }
                    Ok(ListEvent::Done) => Ok(folders),
                    Ok(ListEvent::Failed(error)) => Err(error_text(&error).into()),
                    Err(_) => Err(fm_core::t!(app_list::tree::no_answer).into()),
                };
                let _ = this.update(cx, |main, cx| main.node_loaded(&key, result, cx));
                break;
            }
        }));
    }

    fn node_loaded(
        &mut self,
        key: &TreeKey,
        result: Result<Vec<Entry>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        let show_hidden = self.ws.show_hidden();
        let Some(node) = self.tree.nodes.get_mut(key) else {
            return;
        };
        node.load = None;
        node.slow = false;
        cx.notify();
        let mut entries = match result {
            Ok(entries) => entries,
            Err(message) => {
                node.error = Some(message);
                node.kids = None;
                node.watch = None;
                return;
            }
        };
        entries.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        let hidden = |e: &Entry| e.flags.hidden || e.flags.system;
        node.known = Some((!entries.is_empty(), entries.iter().any(|e| !hidden(e))));
        node.kids = Some(
            entries
                .into_iter()
                .map(|e| Kid {
                    hidden: hidden(&e),
                    name: e.display,
                    path: e.location,
                })
                .collect(),
        );
        if node.childless(show_hidden) {
            node.open = false;
            node.drop_work();
        }
        // 改名、刪掉的子資料夾：它底下記的一併丟掉。
        let parent = node.path.clone();
        let present: std::collections::HashSet<String> = node
            .kids
            .iter()
            .flatten()
            .map(|kid| fold(&kid.path))
            .collect();
        if node.kids.is_some() {
            self.tree.nodes.retain(|other, child| {
                let below = other.pin == key.pin
                    && other.root == key.root
                    && other != key
                    && under(&child.path, &parent);
                if !below {
                    return true;
                }
                // `parent` 的直接子資料夾那一層還在不在。
                branch(&child.path, &parent).is_some_and(|top| present.contains(&fold(&top)))
            });
        }
    }

    fn watch_node(&mut self, key: &TreeKey, cx: &mut Context<Self>) {
        let Some(node) = self.tree.nodes.get_mut(key) else {
            return;
        };
        // 伺服器的共用清單沒有東西可以監看。
        if key.is_root() && matches!(key.root, Location::Server(_)) {
            node.watch = Some(Task::ready(()));
            return;
        }
        let receiver = self.backend.watch(&node.path);
        let key = key.clone();
        node.watch = Some(cx.spawn(async move |this, cx| {
            while let Ok(mut event) = receiver.recv().await {
                while let Ok(next) = receiver.try_recv() {
                    event = next;
                }
                // 監看斷了就不再看，重讀一次：讀不到（離線、拔掉了）顯示重試；
                // 讀得到（例如這台伺服器的監看名額滿了）就停在最新的內容。
                if matches!(event, WatchEvent::Lost) {
                    let _ = this.update(cx, |main, cx| main.load_node(&key, cx));
                    break;
                }
                let alive = this.update(cx, |main, cx| {
                    if !main.tree.nodes.get(&key).is_some_and(|n| n.load.is_some()) {
                        main.load_node(&key, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(WATCH_PAUSE).await;
            }
        }));
    }

    /// F5：開著的全部重讀。
    pub(crate) fn refresh_tree(&mut self, cx: &mut Context<Self>) {
        for node in self.tree.nodes.values_mut() {
            node.drop_work();
            // 「是空的」也要重看：裡面可能新增了子資料夾。
            node.known = None;
        }
        cx.notify();
    }

    pub(crate) fn toggle_node(&mut self, key: &TreeKey, cx: &mut Context<Self>) {
        let Some(open) = self.tree.arrow(key, self.ws.show_hidden()) else {
            return;
        };
        if open {
            self.tree.close(key);
        } else if let Some(path) = self.tree.path_of(key) {
            self.tree.open(key, &path);
        }
        cx.notify();
    }

    pub(crate) fn retry_node(&mut self, key: &TreeKey, cx: &mut Context<Self>) {
        if let Some(node) = self.tree.nodes.get_mut(key) {
            node.drop_work();
            self.tree.cursor = Some(SideRow::Tree(key.clone()));
            cx.notify();
        }
    }

    /// 把樹展開到目前的資料夾。`from` 是按右鍵的那一個起點（含得到目前資料夾才用它）。
    pub fn expand_to_current(&mut self, from: Option<Location>, cx: &mut Context<Self>) {
        let target = match &self.ws.pane().location {
            location @ (Location::Folder(_) | Location::Server(_)) => root_path(location),
            _ => None,
        };
        let found = target.as_deref().and_then(|target| {
            let holds = |(_, root): &(bool, Location)| {
                root_path(root).is_some_and(|top| under(target, &top))
            };
            let length = |root: &Location| root_path(root).map_or(0, |p| p.as_os_str().len());
            let roots: Vec<_> = self.tree_roots().into_iter().filter(holds).collect();
            roots
                .iter()
                .find(|(_, root)| Some(root) == from.as_ref())
                // 先用磁碟與網路位置（最長的那一個），都沒有才用釘選。
                .or_else(|| roots.iter().max_by_key(|(pin, root)| (!pin, length(root))))
                .cloned()
        });
        let (Some(target), Some((pin, root))) = (target, found) else {
            return self.say(fm_core::t!(app_list::tree::not_in_sidebar), cx);
        };
        let Some(top) = root_path(&root) else {
            return;
        };
        let chain: Vec<PathBuf> = above(&target, &top).collect();
        for folder in chain.into_iter().rev() {
            let key = TreeKey::new(pin, &root, &folder);
            self.tree.open(&key, &folder);
        }
        self.tree.cursor = Some(SideRow::Tree(TreeKey::new(pin, &root, &target)));
        self.tree.follow.set(true);
        cx.notify();
    }

    /// 側欄由上到下鍵盤停得到的列。順序要跟畫面一樣。
    pub(crate) fn side_order(&self) -> Vec<SideRow> {
        self.side_rows().into_iter().map(|(row, _)| row).collect()
    }

    /// 同上，每一列帶著它指向的位置（「重試」與遠端連線沒有）：找某個位置
    /// 時不用一列一列回頭翻整棵樹。
    fn side_rows(&self) -> Vec<(SideRow, Option<Location>)> {
        let show_hidden = self.ws.show_hidden();
        let place =
            |location: &Location| (SideRow::Place(location.clone()), Some(location.clone()));
        let mut order = vec![place(&Location::Recent)];
        let add = |order: &mut Vec<(SideRow, Option<Location>)>, pin: bool, location: &Location| {
            let Some(path) = root_path(location) else {
                order.push(place(location));
                return;
            };
            let key = TreeKey::new(pin, location, &path);
            order.push((SideRow::Tree(key.clone()), Some(location.clone())));
            for row in self.tree.rows(&key, show_hidden) {
                match row.row {
                    TreeContent::Folder { key, path, .. } => {
                        order.push((SideRow::Tree(key), Some(Location::Folder(path))));
                    }
                    TreeContent::Failed { key, .. } => order.push((SideRow::Retry(key), None)),
                    TreeContent::Loading { .. } => {}
                }
            }
        };
        for saved in &self.settings.pins {
            add(&mut order, true, &Location::from(saved));
        }
        for wanted in [PlaceKind::Known, PlaceKind::Drive, PlaceKind::Network] {
            if wanted == PlaceKind::Drive {
                order.push(place(&Location::ThisPc));
            }
            for shown in &self.places {
                let section = match shown.kind {
                    PlaceKind::Disc | PlaceKind::Removable => PlaceKind::Drive,
                    other => other,
                };
                if section != wanted {
                    continue;
                }
                if expandable(shown.kind) {
                    add(&mut order, false, &shown.location);
                } else {
                    order.push(place(&shown.location));
                }
            }
            // 資源回收筒排在本機那一段的最後。
            if wanted == PlaceKind::Drive {
                order.push(place(&Location::RecycleBin));
            }
        }
        if self.can_connect() {
            let sites = self.settings.sites.iter();
            order.extend(sites.map(|s| (SideRow::Site(s.id.clone()), None)));
        }
        order
    }

    pub(crate) fn row_location(&self, row: &SideRow) -> Option<Location> {
        match row {
            SideRow::Place(location) => Some(location.clone()),
            SideRow::Tree(key) if key.is_root() => Some(key.root.clone()),
            SideRow::Tree(key) => self.tree.path_of(key).map(Location::Folder),
            SideRow::Retry(_) | SideRow::Site(_) => None,
        }
    }

    /// 鍵盤移到側欄，停在目前位置那一列。
    pub fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.side_rows();
        if !self
            .tree
            .cursor
            .as_ref()
            .is_some_and(|cursor| rows.iter().any(|(row, _)| row == cursor))
        {
            let here = &self.ws.pane().location;
            let at = rows.iter().find(|(_, at)| at.as_ref() == Some(here));
            self.tree.cursor = at.or(rows.first()).map(|(row, _)| row.clone());
        }
        self.tree.follow.set(true);
        self.tree.focus.clone().focus(window, cx);
        cx.notify();
    }

    pub fn sidebar_focused(&self, window: &Window) -> bool {
        self.tree.focus.is_focused(window)
    }

    /// 上下、Home、End。
    pub(crate) fn side_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let order = self.side_order();
        let at = self
            .tree
            .cursor
            .as_ref()
            .and_then(|row| order.iter().position(|r| r == row))
            .unwrap_or(0);
        let next = (at as isize)
            .saturating_add(step)
            .clamp(0, order.len().saturating_sub(1) as isize) as usize;
        self.tree.cursor = order.get(next).cloned();
        self.tree.follow.set(true);
        cx.notify();
    }

    pub(crate) fn side_right(&mut self, cx: &mut Context<Self>) {
        let Some(SideRow::Tree(key)) = self.tree.cursor.clone() else {
            return;
        };
        match self.tree.arrow(&key, self.ws.show_hidden()) {
            Some(false) => self.toggle_node(&key, cx),
            Some(true) => {
                // 下一列是子項目才往下走。
                let order = self.side_order();
                let here = SideRow::Tree(key.clone());
                let next = order.iter().skip_while(|r| **r != here).nth(1);
                let inside = match next {
                    Some(SideRow::Tree(child)) => !child.is_root(),
                    Some(SideRow::Retry(_)) => true,
                    _ => false,
                };
                if inside {
                    self.side_step(1, cx);
                }
            }
            None => {}
        }
    }

    pub(crate) fn side_left(&mut self, cx: &mut Context<Self>) {
        let key = match self.tree.cursor.clone() {
            Some(SideRow::Tree(key)) => key,
            Some(SideRow::Retry(key)) => {
                self.tree.cursor = Some(SideRow::Tree(key));
                self.tree.follow.set(true);
                return cx.notify();
            }
            _ => return,
        };
        if self.tree.arrow(&key, self.ws.show_hidden()) == Some(true) {
            return self.toggle_node(&key, cx);
        }
        if key.is_root() {
            return;
        }
        let parent = root_path(&key.root)
            .zip(self.tree.path_of(&key))
            .and_then(|(top, path)| up(&path, &top));
        if let Some(parent) = parent {
            self.tree.cursor = Some(SideRow::Tree(key.child(&parent)));
            self.tree.follow.set(true);
            cx.notify();
        }
    }

    pub(crate) fn side_open(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.tree.cursor.clone() else {
            return;
        };
        match &row {
            SideRow::Retry(key) => self.retry_node(key, cx),
            SideRow::Site(id) if new_tab => self.open_site_in_tab(id, cx),
            SideRow::Site(id) => self.open_site(id, window, cx),
            _ => {
                let Some(location) = self.row_location(&row) else {
                    return;
                };
                if new_tab {
                    self.open_in_new_tab(location, cx);
                } else {
                    self.go(location, window, cx);
                }
            }
        }
    }

    /// 選單鍵、Shift+F10。
    pub(crate) fn side_menu_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = match self.tree.cursor.clone() {
            Some(SideRow::Site(id)) => Side::Site(id),
            Some(row) => match self.row_location(&row) {
                Some(location) => Side::Place(location),
                None => Side::Sidebar,
            },
            None => Side::Sidebar,
        };
        let bounds = self.tree.cursor_bounds.get();
        let at = point(bounds.left() + px(24.), bounds.bottom());
        self.open_side_menu(at, side, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, branch, fold};

    #[test]
    fn the_first_level_below_a_server_is_its_share() {
        let branch = |path: &str, base: &str| branch(Path::new(path), Path::new(base));
        let is = |found: Option<PathBuf>, path: &str| {
            assert_eq!(found.map(|f| fold(&f)), Some(fold(Path::new(path))));
        };
        for path in [r"\\nas\home", r"\\nas\home\a", r"\\NAS\Home\a\b"] {
            is(branch(path, r"\\nas"), r"\\nas\home");
        }
        is(branch(r"\\nas\home\a\b", r"\\nas\home"), r"\\nas\home\a");
        is(branch(r"D:\a\b", r"D:\"), r"D:\a");
        assert_eq!(branch(r"\\nas", r"\\nas"), None);
    }
}
