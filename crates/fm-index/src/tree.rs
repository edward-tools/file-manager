//! 一顆磁碟（一個根）的清單。
//!
//! 每個項目固定大小，檔名集中放在一塊；路徑由父節點索引往上組，
//! 所以資料夾改名或搬走時，整棵子樹不用動。

use std::borrow::Cow;
use std::cmp::Ordering;

pub type NodeId = u32;
pub const ROOT: NodeId = 0;
const NONE: u32 = u32::MAX;
/// 垃圾檔名超過這麼多位元組、又超過總量四分之一時重新整理。
const COMPACT_MIN: usize = 4 << 20;

pub(crate) const FOLDER: u8 = 1;
pub(crate) const LINK: u8 = 2;
/// 沒有權限之類，內容沒有收進來。
pub(crate) const SKIPPED: u8 = 4;
const DEAD: u8 = 8;
/// `Node::bits` 的高 8 位是旗標，低 24 位是檔案屬性（Windows 定義到 0x00400000）。
const FLAG_SHIFT: u32 = 24;
const ATTRIBUTES: u32 = (1 << FLAG_SHIFT) - 1;

/// 一個項目除了名稱以外的資料。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub folder: bool,
    /// 捷徑資料夾、符號連結、掛接點；不進入。
    pub link: bool,
    pub attributes: u32,
    pub size: u64,
    /// 意義由呼叫端決定（Windows 是 FILETIME）；只用來比新舊。
    pub modified: u64,
}

/// 32 位元組；百萬個項目時每一位元組都是 MB。
#[derive(Clone, Copy)]
pub(crate) struct Node {
    name_at: u32,
    pub(crate) parent: u32,
    name_len: u16,
    bits: u32,
    /// 檔案是大小；資料夾是它在 `children` 裡的位置。
    value: u64,
    pub(crate) modified: u64,
}

impl Node {
    fn flags(&self) -> u8 {
        (self.bits >> FLAG_SHIFT) as u8
    }

    fn set_flags(&mut self, flags: u8) {
        self.bits = self.bits & ATTRIBUTES | u32::from(flags) << FLAG_SHIFT;
    }

    fn dir(&self) -> Option<usize> {
        (self.flags() & FOLDER != 0).then_some(self.value as usize)
    }
}

/// 比對用的小寫形式；不是合法 UTF-8 的片段（落單代理碼）原樣保留。
pub fn fold(name: &[u8]) -> Cow<'_, [u8]> {
    let cased = if name.is_ascii() {
        name.iter().any(u8::is_ascii_uppercase)
    } else {
        // 中文之類沒有大小寫，不必配置。
        name.utf8_chunks()
            .any(|c| c.valid().chars().any(|c| !c.to_lowercase().eq([c])))
    };
    if !cased {
        return Cow::Borrowed(name);
    }
    let mut out = Vec::with_capacity(name.len());
    fold_into(&mut out, name);
    Cow::Owned(out)
}

/// 接在 `out` 後面；查詢時重複用同一塊緩衝區。
pub(crate) fn fold_into(out: &mut Vec<u8>, name: &[u8]) {
    if name.is_ascii() {
        out.extend(name.iter().map(u8::to_ascii_lowercase));
        return;
    }
    for chunk in name.utf8_chunks() {
        for c in chunk.valid().chars() {
            for lower in c.to_lowercase() {
                out.extend_from_slice(lower.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        out.extend_from_slice(chunk.invalid());
    }
}

/// 不分大小寫的順序；排序時呼叫很多次，常見情況不配置記憶體。
fn fold_cmp(a: &[u8], b: &[u8]) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        let lower = u8::to_ascii_lowercase;
        a.iter().map(lower).cmp(b.iter().map(lower))
    } else {
        fold(a).cmp(&fold(b))
    }
}

/// 一個資料夾列出來的結果。名稱放同一塊，掃百萬個檔時不會留下滿地的小配置。
#[derive(Default)]
pub struct Listing {
    names: Vec<u8>,
    items: Vec<(u32, Meta)>,
}

impl Listing {
    pub fn push(&mut self, name: &[u8], meta: Meta) {
        self.names.extend_from_slice(name);
        self.items.push((self.names.len() as u32, meta));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[u8], Meta)> {
        let mut start = 0;
        self.items.iter().map(move |&(end, meta)| {
            let name = &self.names[start..end as usize];
            start = end as usize;
            (name, meta)
        })
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

pub struct Tree {
    root: Vec<u8>,
    pub(crate) nodes: Vec<Node>,
    pool: Vec<u8>,
    /// 每個資料夾的子項目，依（小寫名稱、原名稱）排序。
    children: Vec<Vec<NodeId>>,
    free_nodes: Vec<NodeId>,
    free_dirs: Vec<u32>,
    dead_bytes: usize,
    live: usize,
    skipped: usize,
}

impl Tree {
    /// `root` 是根的完整路徑（例如 `C:\`）。
    pub fn new(root: &[u8]) -> Self {
        let mut tree = Self {
            root: root.to_vec(),
            nodes: Vec::new(),
            pool: Vec::new(),
            children: Vec::new(),
            free_nodes: Vec::new(),
            free_dirs: Vec::new(),
            dead_bytes: 0,
            live: 0,
            skipped: 0,
        };
        let meta = Meta {
            folder: true,
            ..Meta::default()
        };
        tree.alloc(NONE, b"", meta);
        tree.live = 0;
        tree
    }

    pub fn root(&self) -> &[u8] {
        &self.root
    }

    /// 項目數，不含根。
    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// 內容沒收進來的資料夾數。
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub(crate) fn alive(&self, id: NodeId) -> bool {
        self.node(id).flags() & DEAD == 0
    }

    pub fn name(&self, id: NodeId) -> &[u8] {
        let node = self.node(id);
        &self.pool[node.name_at as usize..][..node.name_len as usize]
    }

    pub fn meta(&self, id: NodeId) -> Meta {
        let node = self.node(id);
        let folder = node.flags() & FOLDER != 0;
        Meta {
            folder,
            link: node.flags() & LINK != 0,
            attributes: node.bits & ATTRIBUTES,
            size: if folder { 0 } else { node.value },
            modified: node.modified,
        }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        Some(self.node(id).parent).filter(|&p| p != NONE)
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        match self.node(id).dir() {
            Some(dir) => &self.children[dir],
            None => &[],
        }
    }

    /// 名稱不分大小寫；大小寫都相符的優先。
    pub fn child(&self, parent: NodeId, name: &[u8]) -> Option<NodeId> {
        let list = self.children(parent);
        let start = list.partition_point(|&c| fold_cmp(self.name(c), name).is_lt());
        let mut same = list[start..]
            .iter()
            .copied()
            .take_while(|&c| fold_cmp(self.name(c), name).is_eq());
        let first = same.next()?;
        if self.name(first) == name {
            return Some(first);
        }
        Some(same.find(|&c| self.name(c) == name).unwrap_or(first))
    }

    /// 根底下以 `\` 分隔的相對路徑；空字串是根。
    pub fn resolve(&self, relative: &[u8]) -> Option<NodeId> {
        relative
            .split(|&c| c == b'\\')
            .filter(|part| !part.is_empty())
            .try_fold(ROOT, |dir, part| self.child(dir, part))
    }

    /// 根以下的部分，不含根。
    pub fn relative_path(&self, id: NodeId) -> Vec<u8> {
        self.join_names(id, Vec::new(), Self::name)
    }

    /// 完整路徑。
    pub fn path(&self, id: NodeId) -> Vec<u8> {
        self.join_names(id, self.root.clone(), Self::name)
    }

    fn join_names<'a>(
        &'a self,
        id: NodeId,
        mut out: Vec<u8>,
        name: impl Fn(&'a Self, NodeId) -> &'a [u8],
    ) -> Vec<u8> {
        let mut chain = Vec::new();
        let mut at = id;
        while at != ROOT {
            chain.push(at);
            at = self.node(at).parent;
        }
        for &part in chain.iter().rev() {
            if !out.is_empty() && !out.ends_with(b"\\") {
                out.push(b'\\');
            }
            out.extend_from_slice(name(self, part));
        }
        out
    }

    /// `id` 是不是在 `folder` 裡面（不含自己）。
    pub fn is_under(&self, id: NodeId, folder: NodeId) -> bool {
        let mut at = id;
        while let Some(parent) = self.parent(at) {
            if parent == folder {
                return true;
            }
            at = parent;
        }
        false
    }

    fn push_name(&mut self, name: &[u8]) -> (u32, u16) {
        // Windows 檔名最多 255 個 UTF-16 單位，不會超過 u16。
        let name = &name[..name.len().min(u16::MAX as usize)];
        let name_at = self.pool.len() as u32;
        self.pool.extend_from_slice(name);
        (name_at, name.len() as u16)
    }

    fn drop_name(&mut self, id: NodeId) {
        self.dead_bytes += self.node(id).name_len as usize;
    }

    fn alloc_dir(&mut self) -> u32 {
        self.free_dirs.pop().unwrap_or_else(|| {
            self.children.push(Vec::new());
            (self.children.len() - 1) as u32
        })
    }

    /// 只配置節點，不掛進父節點的清單。
    fn alloc(&mut self, parent: u32, name: &[u8], meta: Meta) -> NodeId {
        let (name_at, name_len) = self.push_name(name);
        let flags = u8::from(meta.folder) * FOLDER + u8::from(meta.link) * LINK;
        let value = if meta.folder {
            u64::from(self.alloc_dir())
        } else {
            meta.size
        };
        let node = Node {
            name_at,
            parent,
            name_len,
            bits: meta.attributes & ATTRIBUTES | u32::from(flags) << FLAG_SHIFT,
            value,
            modified: meta.modified,
        };
        self.live += 1;
        match self.free_nodes.pop() {
            Some(id) => {
                self.nodes[id as usize] = node;
                id
            }
            None => {
                self.nodes.push(node);
                (self.nodes.len() - 1) as NodeId
            }
        }
    }

    fn order(&self, a: NodeId, b: NodeId) -> Ordering {
        let (a, b) = (self.name(a), self.name(b));
        fold_cmp(a, b).then_with(|| a.cmp(b))
    }

    fn position(&self, parent: NodeId, id: NodeId) -> usize {
        self.children(parent)
            .partition_point(|&c| self.order(c, id).is_lt())
    }

    fn attach(&mut self, parent: NodeId, id: NodeId) {
        let at = self.position(parent, id);
        let dir = self.node(parent).value as usize;
        self.children[dir].insert(at, id);
    }

    fn detach(&mut self, id: NodeId) {
        let parent = self.node(id).parent;
        let dir = self.node(parent).value as usize;
        let from = self.position(parent, id);
        let found = self.children[dir][from..].iter().position(|&c| c == id);
        if let Some(offset) = found {
            self.children[dir].remove(from + offset);
        }
    }

    /// 掛到資料夾尾端，之後不排序；只給解碼用（快照本來就照順序寫）。
    pub(crate) fn append(&mut self, parent: NodeId, name: &[u8], meta: Meta) -> Option<NodeId> {
        let dir = self.nodes.get(parent as usize)?.dir()?;
        if name.is_empty() {
            return None;
        }
        let id = self.alloc(parent, name, meta);
        self.children[dir].push(id);
        Some(id)
    }

    /// 回傳 false 表示內容沒有變。名稱必須是同一個（只有大小寫可能不同）。
    fn update(&mut self, id: NodeId, name: &[u8], meta: Meta) -> bool {
        let renamed = self.name(id) != name;
        let changed = renamed || self.meta(id) != meta;
        if renamed {
            self.drop_name(id);
            let (name_at, name_len) = self.push_name(name);
            let node = &mut self.nodes[id as usize];
            (node.name_at, node.name_len) = (name_at, name_len);
        }
        let node = &mut self.nodes[id as usize];
        node.bits = node.bits & !ATTRIBUTES | meta.attributes & ATTRIBUTES;
        if node.flags() & FOLDER == 0 {
            node.value = meta.size;
        }
        node.modified = meta.modified;
        node.set_flags((node.flags() & !LINK) | (u8::from(meta.link) * LINK));
        if meta.link {
            self.clear(id);
        }
        changed
    }

    /// 新增或更新一個子項目。第二個值是「新增的」。
    pub fn upsert(&mut self, parent: NodeId, name: &[u8], meta: Meta) -> (NodeId, bool) {
        if let Some(id) = self.child(parent, name) {
            if self.meta(id).folder == meta.folder {
                if self.name(id) == name {
                    self.update(id, name, meta);
                } else {
                    // 大小寫改了，排序位置可能跟著變。
                    self.detach(id);
                    self.update(id, name, meta);
                    self.attach(parent, id);
                }
                return (id, false);
            }
            self.remove(id);
        }
        let id = self.alloc(parent, name, meta);
        self.attach(parent, id);
        (id, true)
    }

    /// 讓 `dir` 的內容跟剛列出的一樣。回傳要往下走的資料夾。
    pub fn sync(&mut self, dir: NodeId, listing: &Listing) -> Vec<NodeId> {
        self.set_skipped(dir, false);
        let holder = self.node(dir).value as usize;
        let mut next = Vec::with_capacity(listing.len());
        let mut kept = vec![false; self.children[holder].len()];
        for (name, meta) in listing.iter() {
            let existing = self
                .child(dir, name)
                .filter(|&id| self.meta(id).folder == meta.folder);
            let id = match existing {
                Some(id) => {
                    let at = self.position(dir, id);
                    let slot = self.children[holder][at..].iter().position(|&c| c == id);
                    match slot.map(|offset| at + offset) {
                        Some(slot) if !kept[slot] => kept[slot] = true,
                        // 同一次列表裡出現兩次（列的途中改名），只留一份。
                        _ => continue,
                    }
                    id
                }
                None => self.alloc(dir, name, meta),
            };
            next.push((id, name, meta));
        }
        let gone: Vec<NodeId> = self.children[holder]
            .iter()
            .zip(&kept)
            .filter(|(_, kept)| !**kept)
            .map(|(&id, _)| id)
            .collect();
        for id in gone {
            self.release(id);
        }
        let mut folders = Vec::new();
        for &(id, name, meta) in &next {
            self.update(id, name, meta);
            if meta.folder && !meta.link {
                folders.push(id);
            }
        }
        // 不可以用 `into_iter().collect()`：那會沿用大很多的舊緩衝區。
        let mut ids = Vec::with_capacity(next.len());
        ids.extend(next.iter().map(|&(id, ..)| id));
        ids.sort_unstable_by(|&a, &b| self.order(a, b));
        self.children[holder] = ids;
        self.maybe_compact();
        folders
    }

    /// 回收整棵子樹的節點（呼叫端負責把它從父節點清單拿掉）。
    fn release(&mut self, id: NodeId) {
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            if let Some(dir) = self.node(id).dir() {
                stack.append(&mut self.children[dir]);
                self.children[dir] = Vec::new();
                self.free_dirs.push(dir as u32);
            }
            self.drop_name(id);
            let node = &mut self.nodes[id as usize];
            if node.flags() & SKIPPED != 0 {
                self.skipped -= 1;
            }
            node.set_flags(DEAD);
            self.free_nodes.push(id);
            self.live -= 1;
        }
    }

    /// 拿掉一個項目與它底下的全部。根拿不掉。
    pub fn remove(&mut self, id: NodeId) {
        if id == ROOT || !self.alive(id) {
            return;
        }
        self.detach(id);
        self.release(id);
        self.maybe_compact();
    }

    /// 清掉資料夾的內容，資料夾本身留著。
    pub fn clear(&mut self, id: NodeId) {
        let Some(dir) = self.node(id).dir() else {
            return;
        };
        for child in std::mem::take(&mut self.children[dir]) {
            self.release(child);
        }
    }

    pub fn set_skipped(&mut self, id: NodeId, skipped: bool) {
        let node = &mut self.nodes[id as usize];
        let was = node.flags() & SKIPPED != 0;
        if was != skipped {
            node.set_flags(node.flags() ^ SKIPPED);
            if skipped {
                self.skipped += 1;
            } else {
                self.skipped -= 1;
            }
        }
    }

    pub(crate) fn is_skipped(&self, id: NodeId) -> bool {
        self.node(id).flags() & SKIPPED != 0
    }

    /// 改名或搬移（子樹跟著走）。目的地同名的會被取代。搬進自己底下回 false。
    pub fn rename(&mut self, id: NodeId, parent: NodeId, name: &[u8]) -> bool {
        if id == ROOT || parent == id || self.is_under(parent, id) || !self.meta(parent).folder {
            return false;
        }
        if let Some(other) = self.child(parent, name).filter(|&other| other != id) {
            // 只差大小寫的另一個檔（區分大小寫的資料夾）不算同名。
            if self.name(other) == name {
                if self.is_under(id, other) {
                    return false;
                }
                self.remove(other);
            }
        }
        self.detach(id);
        self.nodes[id as usize].parent = parent;
        let meta = self.meta(id);
        self.update(id, name, meta);
        self.attach(parent, id);
        true
    }

    fn maybe_compact(&mut self) {
        if self.dead_bytes < COMPACT_MIN || self.dead_bytes < self.pool.len() / 4 {
            return;
        }
        let old = std::mem::take(&mut self.pool);
        self.pool.reserve(old.len() - self.dead_bytes);
        for node in self.nodes.iter_mut().filter(|n| n.flags() & DEAD == 0) {
            let name_at = self.pool.len() as u32;
            self.pool
                .extend_from_slice(&old[node.name_at as usize..][..node.name_len as usize]);
            node.name_at = name_at;
        }
        self.dead_bytes = 0;
    }

    /// 掃描完把多預留的容量還回去。
    pub fn shrink(&mut self) {
        self.nodes.shrink_to_fit();
        self.pool.shrink_to_fit();
        self.children.shrink_to_fit();
        self.children.iter_mut().for_each(Vec::shrink_to_fit);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn file(size: u64) -> Meta {
        Meta {
            size,
            modified: size,
            ..Meta::default()
        }
    }

    fn folder() -> Meta {
        Meta {
            folder: true,
            ..Meta::default()
        }
    }

    /// 全部項目：相對路徑 → 資料。
    pub(crate) fn dump(tree: &Tree) -> BTreeMap<Vec<u8>, Meta> {
        let mut out = BTreeMap::new();
        let mut stack = vec![ROOT];
        while let Some(id) = stack.pop() {
            let children = tree.children(id);
            assert!(
                children.windows(2).all(|w| tree.order(w[0], w[1]).is_lt()),
                "子項目沒排好"
            );
            for &child in children {
                assert_eq!(tree.parent(child), Some(id));
                out.insert(tree.relative_path(child), tree.meta(child));
                stack.push(child);
            }
        }
        assert_eq!(out.len(), tree.len());
        out
    }

    fn build(model: &BTreeMap<Vec<u8>, Meta>) -> Tree {
        let mut tree = Tree::new(b"R:\\");
        // 排序過的路徑一定先看到父資料夾。
        for (path, meta) in model {
            let cut = path.iter().rposition(|&c| c == b'\\');
            let (parent, name) = match cut {
                Some(at) => (&path[..at], &path[at + 1..]),
                None => (&path[..0], &path[..]),
            };
            let parent = tree.resolve(parent).unwrap();
            tree.upsert(parent, name, *meta);
        }
        tree
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % limit as u64) as usize
        }
    }

    fn joined(parent: &[u8], name: &[u8]) -> Vec<u8> {
        if parent.is_empty() {
            name.to_vec()
        } else {
            [parent, b"\\", name].concat()
        }
    }

    /// 把 `from` 與底下的全部搬到 `to`。
    fn move_model(model: &mut BTreeMap<Vec<u8>, Meta>, from: &[u8], to: Option<&[u8]>) {
        let inside = [from, b"\\"].concat();
        let keys: Vec<Vec<u8>> = model
            .keys()
            .filter(|k| *k == from || k.starts_with(&inside))
            .cloned()
            .collect();
        for key in keys {
            let meta = model.remove(&key).unwrap();
            if let Some(to) = to {
                model.insert([to, &key[from.len()..]].concat(), meta);
            }
        }
    }

    #[test]
    fn random_changes_match_a_rebuild() {
        const NAMES: [&str; 7] = ["a", "B", "c.txt", "中文", "Éclair", "d d", "z9"];
        for seed in 1..=40u64 {
            let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut tree = Tree::new(b"R:\\");
            let mut model: BTreeMap<Vec<u8>, Meta> = BTreeMap::new();
            for step in 0..600u64 {
                let folders: Vec<Vec<u8>> = std::iter::once(Vec::new())
                    .chain(
                        model
                            .iter()
                            .filter(|(_, m)| m.folder)
                            .map(|(k, _): (&Vec<u8>, &Meta)| k.clone()),
                    )
                    .collect();
                let parent = &folders[random.below(folders.len())];
                let name = NAMES[random.below(NAMES.len())].as_bytes();
                let target = joined(parent, name);
                let keys: Vec<Vec<u8>> = model.keys().cloned().collect();
                match random.below(6) {
                    0..=2 => {
                        let meta = if random.below(3) == 0 {
                            folder()
                        } else {
                            file(step)
                        };
                        let at = tree.resolve(parent).unwrap();
                        let replaced = model
                            .get(&target)
                            .is_some_and(|m: &Meta| m.folder != meta.folder);
                        if replaced {
                            move_model(&mut model, &target, None);
                        }
                        model.insert(target, meta);
                        tree.upsert(at, name, meta);
                    }
                    3 if !keys.is_empty() => {
                        let gone = &keys[random.below(keys.len())];
                        tree.remove(tree.resolve(gone).unwrap());
                        move_model(&mut model, gone, None);
                    }
                    4 if !keys.is_empty() => {
                        let from = &keys[random.below(keys.len())];
                        let id = tree.resolve(from).unwrap();
                        let at = tree.resolve(parent).unwrap();
                        let into_self =
                            target != *from && target.starts_with(&[&from[..], b"\\"].concat());
                        let replaces_ancestor = from.starts_with(&[&target[..], b"\\"].concat());
                        let allowed = !into_self && !replaces_ancestor && parent != from;
                        assert_eq!(tree.rename(id, at, name), allowed, "{seed} {step}");
                        if allowed && target != *from {
                            move_model(&mut model, &target, None);
                            move_model(&mut model, from, Some(&target));
                        }
                    }
                    5 => {
                        // 重新列出一個資料夾：隨機丟掉、改大小一些子項目。
                        let at = tree.resolve(parent).unwrap();
                        let mut listing = Listing::default();
                        for &child in tree.children(at) {
                            if random.below(4) != 0 {
                                let mut meta = tree.meta(child);
                                if !meta.folder {
                                    meta.size += 1;
                                }
                                listing.push(tree.name(child), meta);
                            }
                        }
                        let before: Vec<Vec<u8>> = tree
                            .children(at)
                            .iter()
                            .map(|&c| tree.relative_path(c))
                            .collect();
                        tree.sync(at, &listing);
                        for path in before {
                            let name = path.rsplit(|&c| c == b'\\').next().unwrap();
                            match listing.iter().find(|(n, _)| *n == name) {
                                Some((_, meta)) => {
                                    model.insert(path, meta);
                                }
                                None => move_model(&mut model, &path, None),
                            }
                        }
                    }
                    _ => {}
                }
                if step % 97 == 0 {
                    assert_eq!(dump(&tree), model, "{seed} {step}");
                }
            }
            assert_eq!(dump(&tree), model, "{seed}");
            assert_eq!(dump(&build(&model)), model, "{seed}");
        }
    }

    #[test]
    fn names_ignore_case_but_prefer_the_exact_one() {
        let mut tree = Tree::new(b"C:\\");
        let (a, _) = tree.upsert(ROOT, b"Readme", file(1));
        assert_eq!(tree.child(ROOT, b"README"), Some(a));
        assert_eq!(tree.upsert(ROOT, b"README", file(2)), (a, false));
        assert_eq!(tree.name(a), b"README");
        assert_eq!(tree.path(a), b"C:\\README");
    }

    #[test]
    fn moving_a_folder_moves_everything_below() {
        let mut tree = Tree::new(b"C:\\");
        let (x, _) = tree.upsert(ROOT, b"x", folder());
        let (y, _) = tree.upsert(ROOT, b"y", folder());
        let (deep, _) = tree.upsert(x, b"deep", folder());
        let (leaf, _) = tree.upsert(deep, b"leaf", file(1));
        assert!(!tree.rename(x, deep, b"x"));
        assert!(tree.rename(x, y, b"moved"));
        assert_eq!(tree.path(leaf), b"C:\\y\\moved\\deep\\leaf");
        tree.remove(y);
        assert!(tree.is_empty());
    }

    #[test]
    fn nodes_stay_small() {
        assert_eq!(size_of::<Node>(), 32);
    }

    #[test]
    fn a_link_keeps_no_content() {
        let mut tree = Tree::new(b"C:\\");
        let (d, _) = tree.upsert(ROOT, b"d", folder());
        tree.upsert(d, b"f", file(1));
        tree.set_skipped(d, true);
        assert_eq!(tree.skipped(), 1);
        let link = Meta {
            link: true,
            ..folder()
        };
        tree.upsert(ROOT, b"d", link);
        assert_eq!(tree.len(), 1);
        tree.remove(d);
        assert_eq!(tree.skipped(), 0);
    }

    #[test]
    fn compaction_keeps_names() {
        let mut tree = Tree::new(b"C:\\");
        let (keep, _) = tree.upsert(ROOT, "保留Ab".as_bytes(), file(1));
        let long = vec![b'A'; 60_000];
        for round in 0..80 {
            let (id, _) = tree.upsert(ROOT, &long, file(round));
            tree.remove(id);
        }
        assert!(tree.pool.len() < COMPACT_MIN + 200_000);
        assert_eq!(tree.name(keep), "保留Ab".as_bytes());
    }
}
