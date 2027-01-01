//! 假的 `FileOps`：只改記憶體裡的假資料夾，給 `--demo` 與測試用。
//!
//! 來源檔名開頭決定狀況：「慢速」慢慢做、「沒有回應」先停住、「使用中」做不成、
//! 「不確定」做完沒有不知道。大於 500 MB 的進不了回收筒，大於 100 MB 的會先警告。

use super::words::{d, zh};
use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use fm_core::api::{Entry, EntryKind, ErrorKind, FmError, Reply};
use fm_core::archive::{Compress, Extract, ExtractMode, Need};
use fm_core::fileops::{file_name, is_under, stem_len};
use fm_core::ops::*;
use fm_core::tools::Make;

use super::archive::{DEMO_PASSWORD, open_pack, too_large};
use super::world::{Tree, World, demo_id};

const TOO_BIG: u64 = 500 << 20;
const BIG: u64 = 100 << 20;

fn error(kind: ErrorKind, message: &str) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: None,
    }
}

fn changed() -> FmError {
    error(
        ErrorKind::Changed,
        d(
            "已經不是畫面上看到的那一個，沒有動它。",
            "This is no longer the item shown on screen, so it wasn't changed.",
        ),
    )
}

#[derive(Clone)]
enum Step {
    NewFolder {
        parent: PathBuf,
        name: String,
    },
    NewFile {
        parent: PathBuf,
        name: String,
    },
    /// 資源回收筒：放回原位置、永久刪除。
    Restore {
        key: u64,
    },
    Purge {
        key: u64,
    },
    /// `copy`：複製；否則搬移或改名。
    Put {
        from: Target,
        into: PathBuf,
        name: String,
        copy: bool,
    },
    Recycle(Target),
    Undo(Vec<Revert>),
    /// 解出一個最上層項目；`like` 是壓縮檔名，決定演哪種狀況。
    Make {
        into: PathBuf,
        name: String,
        tree: Box<Tree>,
        like: String,
    },
    /// 轉檔、分割、合併寫出的新檔：（名稱, 大小）。
    Output {
        into: PathBuf,
        files: Vec<(String, u64)>,
    },
    /// 壓進 `into\name`；同一件的每個來源都指到同一個檔。
    Pack {
        into: PathBuf,
        name: String,
        size: u64,
    },
}

#[derive(Clone, PartialEq)]
enum Revert {
    /// 把新增或複製出來的丟掉；`empty`：只有空資料夾才丟。
    Discard {
        path: Target,
        empty: bool,
    },
    MoveBack {
        now: Target,
        to: PathBuf,
    },
    Restore {
        key: u64,
        to: PathBuf,
    },
}

impl Revert {
    fn path(&self) -> &Path {
        match self {
            Revert::Discard { path, .. } => &path.path,
            Revert::MoveBack { now, .. } => &now.path,
            Revert::Restore { to, .. } => to,
        }
    }
}

#[derive(Clone)]
struct Action {
    source: PathBuf,
    step: Step,
    blocked: Option<FmError>,
    /// `Plan::conflicts` 裡的第幾個。
    conflict: Option<usize>,
}

#[derive(Default)]
struct State {
    next: u64,
    plans: HashMap<u64, Vec<Action>>,
    undo: HashMap<u64, Vec<Revert>>,
    clip: Option<Clip>,
    sequence: u32,
    unfinished: Vec<Unfinished>,
}

impl State {
    fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

struct Shared {
    world: Arc<World>,
    state: Mutex<State>,
    /// 正在複製、搬移的目的磁碟：同一顆一次一件。
    copying: Mutex<Vec<PathBuf>>,
}

/// 輪到自己；丟掉時讓出。
struct Turn<'a> {
    shared: &'a Shared,
    disk: PathBuf,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut busy = self
            .shared
            .copying
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(at) = busy.iter().position(|d| *d == self.disk) {
            busy.remove(at);
        }
    }
}

/// 要排隊的話，寫進哪一顆磁碟。同一顆磁碟裡的搬移只改名，不用排。
fn queue_disk(request: &Request) -> Option<PathBuf> {
    let drive = |path: &Path| path.components().take(1).collect::<PathBuf>();
    match request {
        Request::Copy { into, .. } => Some(drive(into)),
        Request::Move { items, into } => items
            .iter()
            .any(|item| drive(&item.path) != drive(into))
            .then(|| drive(into)),
        _ => None,
    }
}

pub struct DemoOps {
    shared: Arc<Shared>,
    instant: bool,
}

fn invalid(name: &str) -> Option<FmError> {
    const RESERVED: [&str; 8] = ["con", "prn", "aux", "nul", "com1", "com2", "lpt1", "lpt2"];
    let stem = name.split('.').next().unwrap_or_default().to_lowercase();
    let why = if name.trim().is_empty() {
        d("名稱不可以是空白。", "A name can't be blank.")
    } else if name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c)) {
        d(
            r#"名稱不可以有這些字元：\ / : * ? " < > |"#,
            r#"A file name can't contain any of these characters: \ / : * ? " < > |"#,
        )
    } else if name.ends_with(' ') || name.ends_with('.') {
        d(
            "名稱結尾不可以是空白或點。",
            "A name can't end with a space or a period.",
        )
    } else if RESERVED.contains(&stem.as_str()) {
        d(
            "這是系統保留的名稱。",
            "This name is reserved by the system.",
        )
    } else if name.chars().count() > 255 {
        d("名稱太長。", "The name is too long.")
    } else {
        return None;
    };
    Some(error(ErrorKind::InvalidName, why))
}

/// 「名稱 (2).副檔名」或「名稱 - 複製.副檔名」，挑還沒有的。
fn spare_name(name: &str, folder: bool, suffix: Option<&str>, taken: &[String]) -> String {
    let (stem, extension) = name.split_at(stem_len(name, folder));
    let free = |candidate: &String| !taken.contains(&candidate.to_lowercase());
    if let Some(suffix) = suffix {
        let first = format!("{stem}{suffix}{extension}");
        if free(&first) {
            return first;
        }
    }
    let base = format!("{stem}{}", suffix.unwrap_or_default());
    (2..)
        .map(|n| format!("{base} ({n}){extension}"))
        .find(free)
        .expect("總有沒用過的數字")
}

fn side(entry: &Entry) -> Side {
    Side {
        path: entry.location.clone(),
        folder: entry.kind == EntryKind::Folder,
        size: entry.size,
        modified: entry.modified,
    }
}

fn network(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.starts_with(r"\\") || text.starts_with("Z:")
}

/// 壓縮檔裡的資料夾樹。
#[derive(Default)]
struct Node {
    folder: bool,
    size: Option<u64>,
    children: BTreeMap<String, Node>,
}

impl Node {
    fn add(&mut self, parts: &[&str], folder: bool, size: Option<u64>) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        let child = self.children.entry((*first).to_owned()).or_default();
        if rest.is_empty() {
            child.folder = folder;
            child.size = size;
        } else {
            child.folder = true;
            child.add(rest, folder, size);
        }
    }

    /// 做成假資料夾裡的一棵。沒有子項目的最上層（`Default`）當資料夾。
    fn tree(&self, name: &str) -> Tree {
        let folder = self.folder || !self.children.is_empty() || self.size.is_none();
        let kind = if folder {
            EntryKind::Folder
        } else {
            EntryKind::File
        };
        let mut shell = super::Folder::new("");
        let entry = shell
            .push(name, kind, self.size.filter(|_| !folder))
            .clone();
        let children = self.children.iter().map(|(name, node)| node.tree(name));
        Tree {
            entry,
            children: children.collect(),
        }
    }
}

fn count_files(tree: &Tree) -> usize {
    match tree.entry.kind {
        EntryKind::Folder => tree.children.iter().map(count_files).sum(),
        _ => 1,
    }
}

/// 檢查時累積的內容。
#[derive(Default)]
struct Draft {
    actions: Vec<Action>,
    conflicts: Vec<Conflict>,
    warnings: Vec<String>,
    bytes: u64,
    need: Option<Need>,
}

impl Draft {
    fn add(&mut self, source: &Path, step: Step) {
        self.actions.push(Action {
            source: source.to_path_buf(),
            step,
            blocked: None,
            conflict: None,
        });
    }

    fn block(&mut self, source: &Path, why: FmError) {
        self.add(source, Step::Undo(Vec::new()));
        self.actions.last_mut().expect("剛加的").blocked = Some(why);
    }
}

impl Shared {
    fn names_in(&self, folder: &Path) -> Vec<String> {
        let entries = self.world.entries(folder).unwrap_or_default();
        entries
            .iter()
            .map(|e| e.name.to_string_lossy().to_lowercase())
            .collect()
    }

    /// 還是按下時看到的那一個才回傳。
    fn seen(&self, target: &Target) -> Option<Entry> {
        self.world
            .find(&target.path)
            .filter(|e| target.id.is_none() || e.id == target.id)
    }

    fn draft(&self, request: &Request) -> Result<Draft, FmError> {
        let mut draft = Draft::default();
        match request {
            Request::CreateFolder { parent, name } => {
                self.draft_folder(&mut draft, parent, name)?
            }
            Request::CreateFile { parent, name, .. } => {
                let name = name.to_string_lossy().into_owned();
                if self.names_in(parent).contains(&name.to_lowercase()) {
                    return Err(error(
                        ErrorKind::Exists,
                        d(
                            "已經有同名的項目。",
                            "An item with this name already exists.",
                        ),
                    ));
                }
                let step = Step::NewFile {
                    parent: parent.clone(),
                    name: name.clone(),
                };
                draft.add(&parent.join(&name), step);
            }
            Request::Rename { item, name } => self.draft_rename(&mut draft, item, name)?,
            Request::RenameMany { items, names } => self.draft_many(&mut draft, items, names)?,
            Request::Copy { items, into } => self.draft_put(&mut draft, items, into, true)?,
            Request::Move { items, into } => self.draft_put(&mut draft, items, into, false)?,
            Request::Recycle { items } => self.draft_recycle(&mut draft, items),
            Request::Restore { items } => self.draft_restore(&mut draft, items),
            Request::Purge { items } => self.draft_purge(&mut draft, items),
            Request::Undo(token) => self.draft_undo(&mut draft, token.id)?,
            Request::Extract(extract) => self.draft_extract(&mut draft, extract)?,
            Request::Compress(compress) => self.draft_pack(&mut draft, compress)?,
            Request::Make(make) => self.draft_make(&mut draft, make),
        }
        Ok(draft)
    }

    fn draft_extract(&self, draft: &mut Draft, extract: &Extract) -> Result<(), FmError> {
        let pack = open_pack(&extract.archive, extract.encoding)?;
        if self.world.entries(&extract.into).is_none() {
            return Err(error(
                ErrorKind::NotFound,
                d("找不到目的資料夾。", "Can't find the destination folder."),
            ));
        }
        let right = extract
            .passwords
            .iter()
            .any(|p| p.expose() == DEMO_PASSWORD);
        if pack.password && !right {
            draft.need = Some(Need::Password {
                wrong: !extract.passwords.is_empty(),
            });
            return Ok(());
        }
        if !extract.allow_large
            && let Some(need) = too_large(&extract.archive)
        {
            draft.need = Some(need);
            return Ok(());
        }
        let prefix = match extract.base.as_str() {
            "" => String::new(),
            base => format!("{base}/"),
        };
        let inside = |name: &str| {
            let mut text = extract.archive.as_os_str().to_os_string();
            text.push("\\");
            text.push(name.replace('/', "\\"));
            PathBuf::from(text)
        };
        let chosen = |index: u32| {
            let picked = extract.entries.as_ref();
            picked.is_none_or(|picked| picked.contains(&index))
        };
        let mut items = Vec::new();
        for entry in pack.entries.iter().filter(|e| chosen(e.index)) {
            if let Some(why) = &entry.problem {
                draft.block(&inside(&entry.path), error(ErrorKind::InvalidName, why));
                continue;
            }
            let path = entry.path.strip_prefix(&prefix).unwrap_or(&entry.path);
            items.push((path.split('/').collect::<Vec<_>>(), entry));
        }
        if items.is_empty() {
            return Ok(());
        }
        let like = file_name(&extract.archive);
        let stem = like[..stem_len(&like, false)].to_owned();
        let mut root = Node::default();
        for (parts, entry) in &items {
            root.add(parts, entry.folder, entry.size);
        }
        draft.bytes = items.iter().filter_map(|(_, e)| e.size).sum();
        let wrap = match extract.mode {
            ExtractMode::Here => false,
            ExtractMode::NewFolder => true,
            ExtractMode::Smart => root.children.len() > 1,
        };
        let tops = if wrap {
            vec![(stem, root)]
        } else {
            root.children.into_iter().collect()
        };
        for (name, node) in tops {
            let tree = node.tree(&name);
            let existing = self.world.find(&extract.into.join(&name));
            if let Some(found) = existing {
                let incoming = side(&tree.entry);
                draft.conflicts.push(Conflict {
                    incoming: Side {
                        path: inside(&name),
                        ..incoming
                    },
                    existing: side(&found),
                    cannot_replace: None,
                });
            }
            let conflict = self
                .world
                .find(&extract.into.join(&name))
                .map(|_| draft.conflicts.len() - 1);
            draft.add(
                &inside(&name),
                Step::Make {
                    into: extract.into.clone(),
                    name,
                    tree: Box::new(tree),
                    like: like.clone(),
                },
            );
            draft.actions.last_mut().expect("剛加的").conflict = conflict;
        }
        Ok(())
    }

    fn draft_pack(&self, draft: &mut Draft, compress: &Compress) -> Result<(), FmError> {
        if self.world.entries(&compress.into).is_none() {
            return Err(error(
                ErrorKind::NotFound,
                d("找不到目的資料夾。", "Can't find the destination folder."),
            ));
        }
        let name = compress.name.to_string_lossy().into_owned();
        if let Some(why) = invalid(&name) {
            return Err(why);
        }
        for item in &compress.items {
            let Some(entry) = self.seen(item) else {
                draft.block(&item.path, changed());
                continue;
            };
            let size = entry.size.unwrap_or(0);
            draft.bytes += size;
            let step = Step::Pack {
                into: compress.into.clone(),
                name: name.clone(),
                size,
            };
            draft.add(&item.path, step);
        }
        Ok(())
    }

    fn draft_make(&self, draft: &mut Draft, make: &Make) {
        for source in make.sources() {
            let Some(entry) = self.world.find(&source) else {
                draft.block(&source, changed());
                continue;
            };
            let size = entry.size.unwrap_or(0);
            draft.bytes += size;
            let name = entry.name.to_string_lossy().into_owned();
            let stem = &name[..stem_len(&name, false)];
            let into = source.parent().unwrap_or(&source).to_path_buf();
            let files = match make {
                Make::Images { edit, .. } => {
                    let output = match edit.format {
                        Some(kind) => format!("{stem}.{}", kind.extension()),
                        None => name.clone(),
                    };
                    vec![(output, size * 3 / 4)]
                }
                Make::Text { .. } => vec![(name.clone(), size)],
                Make::Split { part_size, .. } => {
                    let part = (*part_size).max(1);
                    let mut files: Vec<(String, u64)> = (0..size.div_ceil(part))
                        .map(|i| {
                            let bytes = part.min(size - i * part);
                            (format!("{name}.{:03}", i + 1), bytes)
                        })
                        .collect();
                    files.push((format!("{name}.sha256"), 96));
                    files
                }
                Make::Join { .. } => {
                    // 來源是第一片：`名稱.001`。
                    let total = self
                        .world
                        .entries(&into)
                        .unwrap_or_default()
                        .iter()
                        .filter(|e| {
                            let other = e.name.to_string_lossy();
                            fm_core::tools::parse_part(&other).is_some_and(|(s, _)| s == stem)
                        })
                        .filter_map(|e| e.size)
                        .sum();
                    vec![(stem.to_owned(), total)]
                }
            };
            draft.add(&source, Step::Output { into, files });
        }
    }

    fn draft_folder(&self, draft: &mut Draft, parent: &Path, name: &OsStr) -> Result<(), FmError> {
        let name = name.to_string_lossy().into_owned();
        if let Some(why) = invalid(&name) {
            return Err(why);
        }
        if self.names_in(parent).contains(&name.to_lowercase()) {
            return Err(error(
                ErrorKind::Exists,
                d(
                    "已經有同名的項目。",
                    "An item with this name already exists.",
                ),
            ));
        }
        let step = Step::NewFolder {
            parent: parent.to_path_buf(),
            name: name.clone(),
        };
        draft.add(&parent.join(&name), step);
        Ok(())
    }

    fn draft_rename(&self, draft: &mut Draft, item: &Target, name: &OsStr) -> Result<(), FmError> {
        let name = name.to_string_lossy().into_owned();
        if let Some(why) = invalid(&name) {
            return Err(why);
        }
        let Some(entry) = self.seen(item) else {
            draft.block(&item.path, changed());
            return Ok(());
        };
        let parent = item.path.parent().unwrap_or(&item.path).to_path_buf();
        let case_only = entry.name.to_string_lossy().to_lowercase() == name.to_lowercase();
        if !case_only && self.names_in(&parent).contains(&name.to_lowercase()) {
            draft.block(
                &item.path,
                error(
                    ErrorKind::Exists,
                    d(
                        "已經有同名的項目。",
                        "An item with this name already exists.",
                    ),
                ),
            );
            return Ok(());
        }
        let step = Step::Put {
            from: item.clone(),
            into: parent,
            name,
            copy: false,
        };
        draft.add(&item.path, step);
        Ok(())
    }

    /// 批次改名：任何一個不能改就整批不做；排成「先讓出名字」的順序。
    fn draft_many(
        &self,
        draft: &mut Draft,
        items: &[Target],
        names: &[OsString],
    ) -> Result<(), FmError> {
        if items.len() != names.len() || items.is_empty() {
            return Err(error(
                ErrorKind::InvalidName,
                d("名稱與項目對不起來。", "The names don't match the items."),
            ));
        }
        let parent = items[0].path.parent().unwrap_or(&items[0].path);
        let lower = |path: &Path| file_name(path).to_lowercase();
        let selected: Vec<String> = items.iter().map(|i| lower(&i.path)).collect();
        let others: Vec<String> = self
            .names_in(parent)
            .into_iter()
            .filter(|n| !selected.contains(n))
            .collect();
        let mut used = Vec::new();
        let mut why = None;
        for (item, name) in items.iter().zip(names) {
            let name = name.to_string_lossy().into_owned();
            let new = name.to_lowercase();
            if self.seen(item).is_none() {
                why = Some(changed());
            } else if let Some(bad) = invalid(&name) {
                why = Some(bad);
            } else if others.contains(&new) || used.contains(&new) {
                why = Some(error(
                    ErrorKind::Exists,
                    d(
                        "已經有同名的項目。",
                        "An item with this name already exists.",
                    ),
                ));
            }
            used.push(new);
        }
        let mut pending: Vec<usize> = (0..items.len()).collect();
        let mut order = Vec::new();
        while why.is_none() && !pending.is_empty() {
            let free = pending.iter().position(|&i| {
                pending
                    .iter()
                    .all(|&other| other == i || selected[other] != used[i])
            });
            match free {
                Some(at) => order.push(pending.remove(at)),
                None => {
                    why = Some(error(
                        ErrorKind::Unsupported,
                        d("名稱互相交換，做不到。", "Swapping names isn't possible."),
                    ))
                }
            }
        }
        if let Some(why) = why {
            for item in items {
                draft.block(&item.path, why.clone());
            }
            return Ok(());
        }
        for index in order {
            let step = Step::Put {
                from: items[index].clone(),
                into: parent.to_path_buf(),
                name: names[index].to_string_lossy().into_owned(),
                copy: false,
            };
            draft.add(&items[index].path, step);
        }
        Ok(())
    }

    fn draft_put(
        &self,
        draft: &mut Draft,
        items: &[Target],
        into: &Path,
        copy: bool,
    ) -> Result<(), FmError> {
        if self.world.entries(into).is_none() {
            return Err(error(
                ErrorKind::NotFound,
                d("找不到目的資料夾。", "Can't find the destination folder."),
            ));
        }
        // 這次會放進去的名稱，來源彼此同名也算衝突。
        let mut incoming: Vec<(String, Side)> = Vec::new();
        for item in items {
            let Some(entry) = self.seen(item) else {
                draft.block(&item.path, changed());
                continue;
            };
            if is_under(into, &item.path) {
                let why = d(
                    "不能放到自己或自己底下的資料夾。",
                    "Can't put a folder into itself or one of its subfolders.",
                );
                draft.block(&item.path, error(ErrorKind::Unsupported, why));
                continue;
            }
            let same_folder = item.path.parent() == Some(into);
            if same_folder && !copy {
                let why = d(
                    "本來就在這個資料夾，沒有動。",
                    "Already in this folder, so nothing was changed.",
                );
                draft.block(&item.path, error(ErrorKind::Unsupported, why));
                continue;
            }
            self.draft_one(draft, &entry, item, into, copy, &mut incoming);
        }
        Ok(())
    }

    fn draft_one(
        &self,
        draft: &mut Draft,
        entry: &Entry,
        item: &Target,
        into: &Path,
        copy: bool,
        incoming: &mut Vec<(String, Side)>,
    ) {
        let folder = entry.kind == EntryKind::Folder;
        let mut name = entry.name.to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        let taken = self.names_in(into);
        if copy && item.path.parent() == Some(into) {
            name = spare_name(&name, folder, Some(d(" - 複製", " - Copy")), &taken);
        }
        let existing = incoming
            .iter()
            .find(|(other, _)| *other == lower)
            .map(|(_, side)| side.clone())
            .or_else(|| self.world.find(&into.join(&name)).map(|e| side(&e)));
        incoming.push((lower, side(entry)));
        draft.bytes += entry.size.unwrap_or(0);
        let step = Step::Put {
            from: item.clone(),
            into: into.to_path_buf(),
            name,
            copy,
        };
        draft.add(&item.path, step);
        if let Some(existing) = existing {
            let cannot_replace = network(into).then(|| {
                d(
                    "網路位置不能取代。",
                    "Items in network locations can't be replaced.",
                )
                .to_owned()
            });
            draft.actions.last_mut().expect("剛加的").conflict = Some(draft.conflicts.len());
            draft.conflicts.push(Conflict {
                incoming: side(entry),
                existing,
                cannot_replace,
            });
        }
    }

    fn draft_recycle(&self, draft: &mut Draft, items: &[Target]) {
        for item in items {
            let Some(entry) = self.seen(item) else {
                draft.block(&item.path, changed());
                continue;
            };
            let size = entry.size.unwrap_or(0);
            let why = if network(&item.path) {
                d(
                    "網路位置沒有資源回收筒，所以不刪。",
                    "Network locations have no Recycle Bin, so it wasn't deleted.",
                )
            } else if size > TOO_BIG {
                d(
                    "比資源回收筒的上限大，所以不刪。",
                    "Larger than the Recycle Bin limit, so it wasn't deleted.",
                )
            } else {
                if size > BIG {
                    let text = d(
                        "放進這些之後會超過資源回收筒的上限，Windows 會清掉較舊的項目。",
                        "Adding these will exceed the Recycle Bin limit, and Windows will remove older items.",
                    );
                    draft.warnings.push(text.into());
                }
                draft.add(&item.path, Step::Recycle(item.clone()));
                continue;
            };
            draft.block(&item.path, error(ErrorKind::NotRecyclable, why));
        }
    }

    fn draft_restore(&self, draft: &mut Draft, items: &[Target]) {
        let mut taken: Vec<PathBuf> = Vec::new();
        for item in items {
            let Some(found) = self.world.bin_find(&item.path) else {
                draft.block(&item.path, changed());
                continue;
            };
            let original = found.original.clone();
            let here = self.world.find(&original);
            let conflict = (here.is_some() || taken.contains(&original)).then(|| {
                let incoming = Side {
                    path: original.clone(),
                    ..side(&found.entry())
                };
                let existing = here.as_ref().map_or_else(|| incoming.clone(), side);
                let cannot_replace = here
                    .is_none()
                    .then(|| d("同名的另一個也是這次要處理的，不能互相取代。", "The other item with this name is also in this operation, so they can't replace each other.").to_string());
                draft.conflicts.push(Conflict {
                    incoming,
                    existing,
                    cannot_replace,
                });
                draft.conflicts.len() - 1
            });
            taken.push(original.clone());
            draft.add(&original, Step::Restore { key: found.key });
            draft.actions.last_mut().expect("剛加的").conflict = conflict;
        }
    }

    fn draft_purge(&self, draft: &mut Draft, items: &[Target]) {
        for item in items {
            match self.world.bin_find(&item.path) {
                Some(found) => draft.add(&found.original, Step::Purge { key: found.key }),
                None => draft.block(&item.path, changed()),
            }
        }
    }

    /// 放回原位置；回傳現在位置與怎麼復原（再丟一次）。
    fn unbin(
        &self,
        key: u64,
        choice: Option<Choice>,
    ) -> Result<(Option<PathBuf>, Vec<Revert>), FmError> {
        let gone = || {
            error(
                ErrorKind::NotFound,
                d("已經不在資源回收筒。", "No longer in the Recycle Bin."),
            )
        };
        let found = self.world.bin_take(key).ok_or_else(gone)?;
        let parent = found.original.parent().ok_or_else(gone)?.to_path_buf();
        let mut name = file_name(&found.original);
        let folder = found.tree.entry.kind == EntryKind::Folder;
        let taken = self.names_in(&parent);
        let mut reverts = Vec::new();
        if taken.contains(&name.to_lowercase()) {
            match choice {
                Some(Choice::Replace) => {
                    let old = self.target(&found.original);
                    let key = self.discard(&old).ok_or_else(|| {
                        error(
                            ErrorKind::Other,
                            d(
                                "舊的進不了資源回收筒。",
                                "The old item couldn't be moved to the Recycle Bin.",
                            ),
                        )
                    })?;
                    reverts.push(Revert::Restore { key, to: old.path });
                }
                _ => name = spare_name(&name, folder, None, &taken),
            }
        }
        let now = self.world.put(&parent, found.tree, &name);
        reverts.push(Revert::Discard {
            path: self.target(&now),
            empty: false,
        });
        Ok((Some(now), reverts))
    }

    fn draft_undo(&self, draft: &mut Draft, token: u64) -> Result<(), FmError> {
        let reverts = self.state.lock().unwrap().undo.get(&token).cloned();
        let Some(reverts) = reverts else {
            return Err(error(
                ErrorKind::NotFound,
                d(
                    "這個動作已經不能復原了。",
                    "This action can't be undone anymore.",
                ),
            ));
        };
        // 後做的先復原。取代會有兩步（新的拿走、舊的放回），任一步不符就整項不動。
        for revert in reverts.iter().rev() {
            let path = revert.path().to_path_buf();
            match self.refusal(revert, &reverts) {
                Some(why) => draft.block(&path, why),
                None => draft.add(&path, Step::Undo(vec![revert.clone()])),
            }
        }
        Ok(())
    }

    /// 復原的這一步為什麼不能做。
    fn refusal(&self, revert: &Revert, all: &[Revert]) -> Option<FmError> {
        let occupied = |to: &Path| {
            // 原位置上如果是這次復原會先拿走的東西，不算佔用。
            let freed = all
                .iter()
                .any(|r| !matches!(r, Revert::Restore { .. }) && r.path() == to);
            (self.world.find(to).is_some() && !freed).then(|| {
                error(
                    ErrorKind::Exists,
                    d(
                        "原位置已經有別的東西，沒有動。",
                        "Something else is at the original location, so it wasn't moved.",
                    ),
                )
            })
        };
        match revert {
            Revert::Discard { path, empty } => {
                let entry = self.seen(path);
                let inside = self.world.entries(&path.path).unwrap_or_default();
                match entry {
                    None => Some(changed()),
                    Some(_) if *empty && !inside.is_empty() => Some(error(
                        ErrorKind::Changed,
                        d(
                            "資料夾裡已經有東西了，沒有動。",
                            "The folder isn't empty anymore, so it wasn't changed.",
                        ),
                    )),
                    Some(_) => None,
                }
            }
            Revert::MoveBack { now, to } => match self.seen(now) {
                None => Some(changed()),
                Some(_) => occupied(to),
            },
            Revert::Restore { key, to } => {
                if !self.world.bin_has(*key) {
                    return Some(error(
                        ErrorKind::NotFound,
                        d("已經不在資源回收筒。", "No longer in the Recycle Bin."),
                    ));
                }
                occupied(to)
            }
        }
    }

    fn plan(&self, mut request: Request) -> Result<Plan, FmError> {
        let draft = self.draft(&request)?;
        if let Request::Extract(extract) = &mut request
            && draft.need.is_none()
        {
            let encrypted = super::archive::open_pack(&extract.archive, extract.encoding)
                .is_ok_and(|pack| pack.entries.iter().any(|entry| entry.encrypted));
            extract
                .passwords
                .retain(|password| encrypted && password.expose() == super::archive::DEMO_PASSWORD);
            extract.passwords.truncate(1);
        }
        let blocked: Vec<Blocked> = draft
            .actions
            .iter()
            .filter_map(|a| {
                Some(Blocked {
                    path: a.source.clone(),
                    error: a.blocked.clone()?,
                })
            })
            .collect();
        let mut state = self.state.lock().unwrap();
        let id = state.number();
        let ready = draft.actions.len() - blocked.len();
        state.plans.insert(id, draft.actions);
        Ok(Plan {
            id,
            request,
            ready,
            bytes: draft.bytes,
            conflicts: draft.conflicts,
            blocked,
            warnings: draft.warnings,
            need: draft.need,
            by_ai: false,
            ai_grant: Vec::new(),
            exact: None,
        })
    }

    fn discard(&self, target: &Target) -> Option<u64> {
        let tree = self.world.take(&target.path)?;
        let key = self.state.lock().unwrap().number();
        self.world.bin_add(key, tree);
        // `bin_add` 給的號碼排在範例之後。
        Some(key + super::world::SAMPLES)
    }

    /// 做一步；回傳現在位置與怎麼復原。
    fn perform(
        &self,
        step: &Step,
        choice: Option<Choice>,
    ) -> Result<(Option<PathBuf>, Vec<Revert>), FmError> {
        let gone = || {
            error(
                ErrorKind::NotFound,
                d("找不到這個項目。", "Can't find this item."),
            )
        };
        match step {
            Step::Restore { key } => self.unbin(*key, choice),
            Step::Purge { key } => match self.world.bin_take(*key) {
                Some(_) => Ok((None, Vec::new())),
                None => Err(error(
                    ErrorKind::NotFound,
                    d("已經不在資源回收筒。", "No longer in the Recycle Bin."),
                )),
            },
            Step::NewFolder { parent, name } => {
                if self.names_in(parent).contains(&name.to_lowercase()) {
                    return Err(error(
                        ErrorKind::Exists,
                        d(
                            "已經有同名的項目。",
                            "An item with this name already exists.",
                        ),
                    ));
                }
                let entry = new_folder(parent, name, self.world.next_id());
                let children = Vec::new();
                let path = self.world.put(parent, Tree { entry, children }, name);
                let target = self.target(&path);
                let revert = Revert::Discard {
                    path: target,
                    empty: true,
                };
                Ok((Some(path), vec![revert]))
            }
            Step::NewFile { parent, name } => {
                let mut entry = new_folder(parent, name, self.world.next_id());
                entry.kind = EntryKind::File;
                entry.size = Some(0);
                entry.type_name = d("文字文件", "Text Document").into();
                let children = Vec::new();
                let path = self.world.put(parent, Tree { entry, children }, name);
                let target = self.target(&path);
                let revert = Revert::Discard {
                    path: target,
                    empty: false,
                };
                Ok((Some(path), vec![revert]))
            }
            Step::Put {
                from,
                into,
                name,
                copy,
            } => self.put(from, into, name, *copy, choice),
            Step::Recycle(target) => {
                self.seen(target).ok_or_else(changed)?;
                let key = self.discard(target).ok_or_else(gone)?;
                let to = target.path.clone();
                Ok((None, vec![Revert::Restore { key, to }]))
            }
            Step::Make {
                into, name, tree, ..
            } => self.make(into, name, tree, choice),
            Step::Output { into, files } => {
                let mut reverts = Vec::new();
                let mut first = None;
                for (name, size) in files {
                    let taken = self.names_in(into);
                    let name = if taken.contains(&name.to_lowercase()) {
                        spare_name(name, false, None, &taken)
                    } else {
                        name.clone()
                    };
                    let mut file = Node::default().tree(&name);
                    file.entry.kind = EntryKind::File;
                    file.entry.size = Some(*size);
                    file.entry.type_name = d("檔案", "File").into();
                    file.children.clear();
                    file.renumber(self.world.next_id());
                    let path = self.world.put(into, file, &name);
                    reverts.push(Revert::Discard {
                        path: self.target(&path),
                        empty: false,
                    });
                    first.get_or_insert(path);
                }
                Ok((first, reverts))
            }
            // 由 `Run` 處理：好幾個來源共用一個檔。
            Step::Pack { .. } => Err(gone()),
            Step::Undo(reverts) => {
                for revert in reverts {
                    self.revert(revert).ok_or_else(gone)?;
                }
                let now = reverts.first().map(|r| match r {
                    Revert::MoveBack { to, .. } | Revert::Restore { to, .. } => Some(to.clone()),
                    Revert::Discard { .. } => None,
                });
                Ok((now.flatten(), Vec::new()))
            }
        }
    }

    fn make(
        &self,
        into: &Path,
        name: &str,
        tree: &Tree,
        choice: Option<Choice>,
    ) -> Result<(Option<PathBuf>, Vec<Revert>), FmError> {
        let taken = self.names_in(into);
        let mut name = name.to_owned();
        let mut reverts = Vec::new();
        if taken.contains(&name.to_lowercase()) {
            let existing = into.join(&name);
            let folder = tree.entry.kind == EntryKind::Folder
                && self
                    .world
                    .find(&existing)
                    .is_some_and(|e| e.kind == EntryKind::Folder);
            match choice {
                // 跟真的引擎一樣：資料夾取代是合併，只換掉同名的檔案。
                Some(Choice::Replace) if folder => {
                    for child in &tree.children {
                        let child_name = child.entry.name.to_string_lossy();
                        let (_, more) = self.make(&existing, &child_name, child, choice)?;
                        reverts.extend(more);
                    }
                    return Ok((Some(existing), reverts));
                }
                Some(Choice::Replace) => {
                    let old = self.target(&into.join(&name));
                    let key = self.discard(&old).ok_or_else(|| {
                        error(
                            ErrorKind::Other,
                            d(
                                "舊的進不了資源回收筒。",
                                "The old item couldn't be moved to the Recycle Bin.",
                            ),
                        )
                    })?;
                    reverts.push(Revert::Restore { key, to: old.path });
                }
                _ => name = spare_name(&name, tree.entry.kind == EntryKind::Folder, None, &taken),
            }
        }
        let mut tree = tree.clone();
        tree.renumber(self.world.next_id());
        let path = self.world.put(into, tree, &name);
        reverts.push(Revert::Discard {
            path: self.target(&path),
            empty: false,
        });
        Ok((Some(path), reverts))
    }

    fn put(
        &self,
        from: &Target,
        into: &Path,
        name: &str,
        copy: bool,
        choice: Option<Choice>,
    ) -> Result<(Option<PathBuf>, Vec<Revert>), FmError> {
        let entry = self.seen(from).ok_or_else(changed)?;
        let folder = entry.kind == EntryKind::Folder;
        let taken = self.names_in(into);
        let mut name = name.to_owned();
        let mut reverts = Vec::new();
        let case_only = !copy && from.path == into.join(entry.name.as_os_str());
        if taken.contains(&name.to_lowercase()) && !case_only {
            match choice {
                Some(Choice::Replace) => {
                    let old = self.target(&into.join(&name));
                    let key = self.discard(&old).ok_or_else(|| {
                        error(
                            ErrorKind::Other,
                            d(
                                "舊的進不了資源回收筒。",
                                "The old item couldn't be moved to the Recycle Bin.",
                            ),
                        )
                    })?;
                    reverts.push(Revert::Restore { key, to: old.path });
                }
                // 檢查之後才冒出同名的也一樣改名，絕不覆蓋。
                _ => name = spare_name(&name, folder, None, &taken),
            }
        }
        let mut tree = if copy {
            self.world.peek(&from.path)
        } else {
            self.world.take(&from.path)
        }
        .ok_or_else(changed)?;
        if copy {
            tree.renumber(self.world.next_id());
        }
        let path = self.world.put(into, tree, &name);
        let now = self.target(&path);
        reverts.push(if copy {
            Revert::Discard {
                path: now,
                empty: false,
            }
        } else {
            let to = from.path.clone();
            Revert::MoveBack { now, to }
        });
        Ok((Some(path), reverts))
    }

    fn target(&self, path: &Path) -> Target {
        Target {
            path: path.to_path_buf(),
            id: self.world.find(path).and_then(|e| e.id),
        }
    }

    fn revert(&self, revert: &Revert) -> Option<()> {
        match revert {
            Revert::Discard { path, .. } => {
                self.discard(path)?;
            }
            Revert::MoveBack { now, to } => {
                let tree = self.world.take(&now.path)?;
                let name = file_name(to);
                self.world.put(to.parent()?, tree, &name);
            }
            Revert::Restore { key, to } => {
                let tree = self.world.bin_take(*key)?.tree;
                let name = file_name(to);
                self.world.put(to.parent()?, tree, &name);
            }
        }
        Some(())
    }
}

fn new_folder(parent: &Path, name: &str, next: &std::sync::atomic::AtomicU64) -> Entry {
    let mut id = demo_id(&parent.join(name));
    id.file[8..].copy_from_slice(&next.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    Entry {
        name: OsString::from(name),
        display: name.into(),
        location: parent.join(name),
        kind: EntryKind::Folder,
        size: None,
        modified: Some(std::time::SystemTime::now()),
        type_name: d("檔案資料夾", "File folder").into(),
        flags: Default::default(),
        sort_key: super::sort_key(name).into(),
        id: Some(id),
        remote: None,
        created: None,
        media: None,
        drive: None,
    }
}

/// 一件進行中的工作。
struct Run {
    gate: Arc<Gate>,
    shared: Arc<Shared>,
    events: async_channel::Sender<OpEvent>,
    cancel: Arc<AtomicBool>,
    instant: bool,
    progress: Progress,
    answers: async_channel::Receiver<bool>,
    /// 這次壓出來的檔。
    packed: Option<PathBuf>,
    /// 解開或壓進去的檔案數。
    files: usize,
    /// 停下來的原因。
    stopped: Option<String>,
}

impl Run {
    fn send(&self, event: OpEvent) {
        let _ = self.events.try_send(event);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    /// 使用者按了暫停就停在這裡。
    fn hold(&self) {
        while self.gate.paused() && !self.cancelled() {
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// 分段睡，取消時提早回來。
    fn pause(&self, millis: u64) {
        for _ in 0..millis / 100 {
            self.hold();
            if self.instant || self.cancelled() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// 依檔名演出慢、沒有回應；回傳 `None` 代表做到一半被取消。
    fn act_out(&mut self, name: &str, size: u64) -> Option<()> {
        let name = zh(name);
        if name.starts_with("慢速") {
            let before = self.progress.bytes_done;
            for step in 1..=20 {
                self.pause(500);
                if self.cancelled() {
                    return None;
                }
                self.progress.bytes_done = before + size * step / 20;
                self.send(OpEvent::Progress(self.progress.clone()));
            }
        }
        if name.starts_with("沒有回應") {
            self.pause(1_500);
            self.send(OpEvent::Stalled);
            self.pause(6_000);
        }
        Some(())
    }

    fn one(&mut self, action: &Action, choices: &[Choice], undo: &mut Vec<Revert>) -> ItemResult {
        if let Some(why) = &action.blocked {
            return ItemResult::Failed(why.clone());
        }
        let choice = action
            .conflict
            .map(|i| choices.get(i).copied().unwrap_or_default());
        if choice == Some(Choice::Skip) || self.cancelled() {
            return ItemResult::Skipped;
        }
        let name = match &action.step {
            Step::Make { like, .. } => like.clone(),
            _ => file_name(&action.source),
        };
        let script = zh(&name);
        let size = self.shared.world.find(&action.source).and_then(|e| e.size);
        self.progress.current = action.source.clone();
        self.send(OpEvent::Progress(self.progress.clone()));
        if self.act_out(&name, size.unwrap_or(0)).is_none() {
            return ItemResult::Skipped;
        }
        if let Step::Make { .. } = action.step {
            if script.contains("截斷") && self.files > 0 {
                let why = d(
                    "壓縮檔在中間壞掉了。",
                    "The archive is damaged partway through.",
                );
                self.stopped = Some(why.into());
                return ItemResult::Failed(error(ErrorKind::Other, why));
            }
            if script.contains("邊解邊問") && !self.asked_to_go_on() {
                return ItemResult::Skipped;
            }
        }
        if let Step::Pack {
            into,
            name: output,
            size,
        } = &action.step
        {
            if script.starts_with("使用中") {
                let why = d(
                    "沒有壓進去：別的程式正在使用。",
                    "Not added: another program is using it.",
                );
                return ItemResult::Failed(error(ErrorKind::InUse, why));
            }
            let path = self.pack_into(into, output, *size, undo);
            self.files += 1;
            return ItemResult::Done { now: Some(path) };
        }
        if script.starts_with("使用中") {
            let why = d(
                "別的程式正在使用，沒有動。",
                "Another program is using it, so it wasn't changed.",
            );
            return ItemResult::Failed(error(ErrorKind::InUse, why));
        }
        if script.starts_with("不確定") {
            return ItemResult::Uncertain(
                d(
                    "裝置中途沒有回報，請看一下兩邊。",
                    "The device stopped responding partway. Check both locations.",
                )
                .into(),
            );
        }
        match self.shared.perform(&action.step, choice) {
            Ok((now, mut reverts)) => {
                if let Step::Make { tree, .. } = &action.step {
                    self.files += count_files(tree);
                }
                undo.append(&mut reverts);
                ItemResult::Done { now }
            }
            Err(why) => ItemResult::Failed(why),
        }
    }

    /// 解到一半超過上限：問畫面。示範不等待的模式不問。
    fn asked_to_go_on(&mut self) -> bool {
        if self.instant {
            return true;
        }
        self.send(OpEvent::Ask(Need::HighRatio {
            unpacked: 48 << 30,
            packed: 4 << 20,
        }));
        let go = self.answers.recv_blocking().unwrap_or(false);
        if !go {
            self.stopped = Some(
                d(
                    "超過上限，停下來了。",
                    "Stopped because the limit was exceeded.",
                )
                .into(),
            );
        }
        go
    }

    /// 第一個來源建立輸出檔（同名自動換名字），其餘的沿用。
    fn pack_into(&mut self, into: &Path, name: &str, size: u64, undo: &mut Vec<Revert>) -> PathBuf {
        if let Some(path) = &self.packed {
            return path.clone();
        }
        let taken = self.shared.names_in(into);
        let name = if taken.contains(&name.to_lowercase()) {
            spare_name(name, false, None, &taken)
        } else {
            name.to_owned()
        };
        let mut file = Node::default().tree(&name);
        file.entry.kind = EntryKind::File;
        file.entry.size = Some(size * 3 / 5);
        file.entry.type_name = d("壓縮檔", "Compressed folder").into();
        file.children.clear();
        file.renumber(self.shared.world.next_id());
        let path = self.shared.world.put(into, file, &name);
        undo.push(Revert::Discard {
            path: self.shared.target(&path),
            empty: false,
        });
        self.packed = Some(path.clone());
        path
    }

    /// 復原做完：只拿掉做成的步驟。還有剩就回傳原本的標記。
    fn settle(
        &self,
        token: UndoToken,
        actions: &[Action],
        items: &[ItemOutcome],
    ) -> Option<UndoToken> {
        let done: Vec<&Revert> = actions
            .iter()
            .zip(items)
            .filter(|(_, item)| matches!(item.result, ItemResult::Done { .. }))
            .filter_map(|(action, _)| match &action.step {
                Step::Undo(reverts) => Some(reverts),
                _ => None,
            })
            .flatten()
            .collect();
        let mut state = self.shared.state.lock().unwrap();
        let reverts = state.undo.get_mut(&token.id)?;
        reverts.retain(|revert| !done.contains(&revert));
        if reverts.is_empty() {
            state.undo.remove(&token.id);
            return None;
        }
        Some(token)
    }

    fn all(
        mut self,
        actions: Vec<Action>,
        choices: Vec<Choice>,
        label: String,
        undoing: Option<UndoToken>,
    ) {
        self.progress.items_total = actions.len();
        let mut undo = Vec::new();
        let mut items = Vec::with_capacity(actions.len());
        for action in &actions {
            self.hold();
            let result = self.one(action, &choices, &mut undo);
            items.push(ItemOutcome {
                source: action.source.clone(),
                result,
            });
            self.progress.items_done = items.len();
            self.send(OpEvent::Progress(self.progress.clone()));
        }
        let mut notes = Vec::new();
        if actions.iter().any(|a| matches!(a.step, Step::Make { .. })) {
            let count = self.files;
            notes.push(match fm_core::i18n::lang() {
                fm_core::i18n::Lang::Zh => format!("解開了 {count} 個檔案"),
                fm_core::i18n::Lang::En if count == 1 => "Extracted 1 file".to_owned(),
                fm_core::i18n::Lang::En => format!("Extracted {count} files"),
            });
            if let Some(why) = &self.stopped {
                notes.push(format!("{}{why}", d("停下來的原因：", "Stopped because: ")));
            }
        }
        if actions.iter().any(|a| matches!(a.step, Step::Pack { .. })) {
            if self.cancelled() {
                // 取消的壓縮不留下任何檔案。
                if let Some(path) = self.packed.take() {
                    self.shared.discard(&self.shared.target(&path));
                }
                undo.clear();
                for item in &mut items {
                    item.result = ItemResult::Skipped;
                }
            } else if let Some(path) = &self.packed {
                let name = file_name(path);
                let count = self.files;
                notes.push(match fm_core::i18n::lang() {
                    fm_core::i18n::Lang::Zh => format!("壓好了「{name}」（{count} 個檔案）"),
                    fm_core::i18n::Lang::En => format!("Compressed \"{name}\" (files: {count})"),
                });
                let missing = items.len() - self.files;
                if missing > 0 {
                    notes.push(match fm_core::i18n::lang() {
                        fm_core::i18n::Lang::Zh => format!("有 {missing} 個項目沒壓進去"),
                        fm_core::i18n::Lang::En => format!("{missing} items weren't added"),
                    });
                }
            }
        }
        let token = match undoing {
            Some(token) => self.settle(token, &actions, &items),
            None => (!undo.is_empty()).then(|| {
                let mut state = self.shared.state.lock().unwrap();
                let id = state.number();
                state.undo.insert(id, undo);
                UndoToken { id, label }
            }),
        };
        let outcome = Outcome {
            items,
            cancelled: self.cancelled(),
            undo: token,
            notes,
        };
        self.send(OpEvent::Finished(outcome));
    }
}

fn undo_label(request: &Request) -> String {
    let count = |n: usize| format!(" {n} {}", d("個項目", "items"));
    match request {
        Request::CreateFolder { .. } => d("新增資料夾", "New folder").into(),
        Request::CreateFile { .. } => d("新增檔案", "New file").into(),
        Request::Rename { .. } => d("改名", "Rename").into(),
        Request::RenameMany { items, .. } => {
            format!("{}{}", d("批次改名", "Rename"), count(items.len()))
        }
        Request::Copy { items, .. } => format!("{}{}", d("複製", "Copy"), count(items.len())),
        Request::Move { items, .. } => format!("{}{}", d("搬移", "Move"), count(items.len())),
        Request::Recycle { items } => {
            format!("{}{}", d("丟到資源回收筒", "Recycle"), count(items.len()))
        }
        Request::Restore { items } => format!("{}{}", d("還原", "Restore"), count(items.len())),
        Request::Purge { items } => format!(
            "{}{}",
            d("永久刪除", "Permanently delete"),
            count(items.len())
        ),
        Request::Extract(_) => d("解壓縮", "Extract").into(),
        Request::Compress(_) => d("壓縮", "Compress").into(),
        Request::Make(make) => make.verb().into(),
        Request::Undo(_) => d("復原", "Undo").into(),
    }
}

impl DemoOps {
    pub(super) fn new(world: Arc<World>, instant: bool) -> Self {
        let shared = Arc::new(Shared {
            world,
            state: Mutex::default(),
            copying: Mutex::default(),
        });
        Self { shared, instant }
    }

    /// 假裝上次有沒做完的動作。
    pub fn with_unfinished(self, unfinished: Vec<Unfinished>) -> Self {
        self.shared.state.lock().unwrap().unfinished = unfinished;
        self
    }

    fn reply<T: Send + 'static>(&self, result: Result<T, FmError>) -> Reply<T> {
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(result);
        receiver
    }
}

impl FileOps for DemoOps {
    fn prepare(&self, request: Request) -> Reply<Plan> {
        self.reply(self.shared.plan(request))
    }

    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job {
        let (events, receiver) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let actions = {
            let mut state = self.shared.state.lock().unwrap();
            state.plans.remove(&plan.id).unwrap_or_default()
        };
        let undoing = match &plan.request {
            Request::Undo(token) => Some(token.clone()),
            _ => None,
        };
        let (answer, answers) = async_channel::unbounded();
        let gate = Arc::<Gate>::default();
        let run = Run {
            gate: gate.clone(),
            answers,
            packed: None,
            files: 0,
            stopped: None,
            shared: self.shared.clone(),
            events,
            cancel: cancel.clone(),
            instant: self.instant,
            progress: Progress {
                bytes_total: plan.bytes,
                ..Progress::default()
            },
        };
        let label = undo_label(&plan.request);
        let queued = queue_disk(&plan.request);
        if self.instant {
            run.all(actions, choices, label, undoing);
        } else {
            thread::spawn(move || {
                let shared = run.shared.clone();
                let _turn = queued.map(|disk| {
                    let mut told = false;
                    loop {
                        let mut busy = shared.copying.lock().unwrap_or_else(|e| e.into_inner());
                        if run.cancelled()
                            || run.gate.starts_now()
                            || (!run.gate.paused() && !busy.contains(&disk))
                        {
                            busy.push(disk.clone());
                            break;
                        }
                        drop(busy);
                        if !std::mem::replace(&mut told, true) {
                            run.send(OpEvent::Queued);
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                    Turn {
                        shared: &shared,
                        disk,
                    }
                });
                run.all(actions, choices, label, undoing);
            });
        }
        Job::new(receiver, cancel).asking(answer).gated(gate)
    }

    fn unfinished(&self) -> Reply<Vec<Unfinished>> {
        self.reply(Ok(self.shared.state.lock().unwrap().unfinished.clone()))
    }

    fn dismiss(&self, id: &str) -> Reply<()> {
        let mut state = self.shared.state.lock().unwrap();
        state.unfinished.retain(|u| u.id != id);
        drop(state);
        self.reply(Ok(()))
    }

    fn has_clipboard(&self) -> bool {
        let state = self.shared.state.lock().unwrap();
        state.clip.as_ref().is_some_and(|c| !c.items.is_empty())
    }

    fn clipboard(&self) -> Reply<Option<Clip>> {
        self.reply(Ok(self.shared.state.lock().unwrap().clip.clone()))
    }

    fn set_clipboard(&self, items: Vec<Target>, cut: bool) -> Reply<Clip> {
        let mut state = self.shared.state.lock().unwrap();
        state.sequence += 1;
        let clip = Clip {
            items,
            cut,
            sequence: state.sequence,
        };
        state.clip = Some(clip.clone());
        drop(state);
        self.reply(Ok(clip))
    }

    fn clear_clipboard(&self, sequence: u32) -> Reply<()> {
        let mut state = self.shared.state.lock().unwrap();
        if state.clip.as_ref().is_some_and(|c| c.sequence == sequence) {
            state.clip = None;
        }
        drop(state);
        self.reply(Ok(()))
    }
}
