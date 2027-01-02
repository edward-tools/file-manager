//! `Prepare`：只看不動。找出要做什麼、哪些同名、哪些不能做。
//!
//! 上傳的資料夾遇到同名資料夾就併進去（跟 Windows 一樣）：沒有的傳上去，同名的
//! 檔案照樣詢問，遠端多出來的不動。下載遇到同名資料夾只能略過或保留兩者；例外是
//! 上次做到一半、由我們自己建的資料夾，再做一次會接著補。

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_core::net::{
    Clash, Event, Facts, Inside, Refused, RemoteEntry, RemoteKind, RemotePath, RemoteTarget, Work,
    valid_name,
};

use crate::engine::Shared;
use crate::local;
use crate::pool::{Host, Lane, retry};
use crate::resume::{Record, copies_of, copy_key, key};
use crate::run::numbered;
use crate::session::{Fail, Result, Stat};

/// 資料夾最多這麼多層，再深多半是繞圈。
const DEEPEST: usize = 100;

#[derive(Clone, Debug)]
pub enum Origin {
    Local(PathBuf),
    Remote(RemotePath),
}

impl Origin {
    pub fn shown(&self) -> String {
        match self {
            Self::Local(path) => path.display().to_string(),
            Self::Remote(path) => path.to_string(),
        }
    }
}

/// 要傳的一個檔案或資料夾。
#[derive(Debug)]
pub struct Node {
    pub from: Origin,
    /// 在目的地的名稱。
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<i64>,
    pub children: Vec<Node>,
    /// 在 `Plan::clashes` 的位置。
    pub clash: Option<usize>,
    /// 詢問時看到的舊檔（大小、時間）；取代前要跟它一樣。
    pub seen: Option<(Option<u64>, Option<i64>)>,
    /// 上次已經傳好了。
    pub same: bool,
    /// 目的地資料夾是上次我們建的，直接用。
    pub merge: bool,
    /// 下載時改過名（Windows 放不下原名）；撞名就加編號，不詢問。
    pub renamed: bool,
    /// 在同一個資料夾裡複製：自動取新名字，不詢問。
    pub fresh: bool,
}

impl Node {
    fn new(from: Origin, name: String, folder: bool, size: u64, modified: Option<i64>) -> Self {
        Self {
            from,
            name,
            folder,
            size,
            modified,
            children: Vec::new(),
            clash: None,
            seen: None,
            same: false,
            merge: false,
            renamed: false,
            fresh: false,
        }
    }

    fn bytes(&self) -> u64 {
        if self.same {
            return 0;
        }
        let own = if self.folder { 0 } else { self.size };
        own + self.children.iter().map(Node::bytes).sum::<u64>()
    }
}

/// 頂層的一項；報告是一項一筆。
#[derive(Debug)]
pub enum Top<T> {
    Ready(T),
    Refused { source: String, message: String },
}

#[derive(Debug)]
pub struct Move {
    pub item: RemoteTarget,
    pub clash: Option<usize>,
    pub seen: Option<(Option<u64>, Option<i64>)>,
}

#[derive(Debug)]
pub struct Delete {
    pub item: RemoteTarget,
    /// 由裡到外：刪的順序。`true` 是資料夾。
    pub inside: Vec<(RemotePath, bool)>,
}

#[derive(Debug)]
pub enum Task {
    CreateFolder(Top<RemotePath>),
    Rename(Top<(RemoteTarget, RemotePath)>),
    Move {
        items: Vec<Top<Move>>,
        into: RemotePath,
    },
    Delete(Vec<Top<Delete>>),
    /// 同一台主機內複製。
    Copy {
        items: Vec<Top<Node>>,
        into: RemotePath,
        /// 略過的捷徑與類型不明的項目。
        links: usize,
    },
    Upload {
        items: Vec<Top<Node>>,
        into: RemotePath,
    },
    Download {
        items: Vec<Top<Node>>,
        into: PathBuf,
    },
}

#[derive(Debug)]
pub struct Plan {
    pub site: String,
    /// AI 要求的。
    pub by_ai: bool,
    /// 使用者允許這一次寫進「啟動」資料夾的地方。
    pub grant: Vec<fm_core::ai_job::StartupPlace>,
    pub task: Task,
    pub clashes: Vec<Clash>,
    pub refused: Vec<Refused>,
    pub warnings: Vec<String>,
    pub inside: Vec<Inside>,
    /// 已經警告過「取代會直接蓋掉原檔」的資料夾。
    pub direct: HashSet<RemotePath>,
    ready: usize,
    bytes: u64,
}

impl Plan {
    pub fn prepared(&self, id: u64) -> Event {
        Event::Prepared {
            id,
            ready: self.ready,
            bytes: self.bytes,
            clashes: self.clashes.clone(),
            refused: self.refused.clone(),
            warnings: self.warnings.clone(),
            inside: self.inside.clone(),
        }
    }
}

struct Look<'a> {
    shared: &'a Arc<Shared>,
    host: &'a Arc<Host>,
    lane: Lane,
    site: String,
    clashes: Vec<Clash>,
    refused: Vec<Refused>,
    warnings: Vec<String>,
    inside: Vec<Inside>,
    direct: HashSet<RemotePath>,
    /// 正在排的這個頂層項目，「兩個都留」的紀錄開頭。
    copies: String,
    /// 確切要叫什麼；空的照平常的做法。
    exact: Vec<(String, String)>,
}

/// 資料夾裡的一項：路徑、種類、大小、修改時間。
type Found = (String, u8, Option<u64>, Option<i64>);

/// 跟伺服器列出的順序無關。
fn digest(mut found: Vec<Found>) -> u64 {
    found.sort();
    let mut hasher = DefaultHasher::new();
    found.hash(&mut hasher);
    hasher.finish()
}

fn unchanged(target: &RemoteTarget, now: &Stat) -> bool {
    target.kind == now.kind
        && (target.kind != RemoteKind::File
            || (target.size.is_none_or(|s| now.size == Some(s))
                && target
                    .modified
                    .is_none_or(|m| now.modified.is_none_or(|n| n == m))))
}

pub fn changed() -> &'static str {
    fm_core::t!(net::changed_since_listed)
}

fn facts(path: String, folder: bool, size: Option<u64>, modified: Option<i64>) -> Facts {
    Facts {
        path,
        folder,
        size: size.filter(|_| !folder),
        modified,
    }
}

impl Look<'_> {
    async fn stat(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        retry!(self.lane, self.host, self.shared, s => s.stat(path))
    }

    /// 之後要拿來刪、取代或往下走的：分辨得出捷徑的那一種。
    async fn stat_sure(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        retry!(self.lane, self.host, self.shared, s => s.stat_sure(path))
    }

    /// 目的地現在是什麼。第二個值是「看得到、但認不出是不是捷徑」的原因：那種不能取代。
    async fn existing(&mut self, dest: &RemotePath) -> Result<(Option<Stat>, Option<String>)> {
        match self.stat_sure(dest).await {
            Ok(there) => Ok((there, None)),
            Err(fail) if !fail.lost => match self.stat(dest).await? {
                Some(there) => Ok((Some(there), Some(fail.message))),
                None => Err(fail),
            },
            Err(fail) => Err(fail),
        }
    }

    async fn modified(&mut self, path: &RemotePath) -> Result<Option<i64>> {
        retry!(self.lane, self.host, self.shared, s => s.modified(path))
    }

    /// 清單只給大概時間的下載項目：本機有同名檔要比對時才另外問。
    async fn fill_time(&mut self, node: &mut Node) -> Result<()> {
        if !node.folder
            && node.modified.is_none()
            && let Origin::Remote(path) = &node.from
        {
            let path = path.clone();
            node.modified = self.modified(&path).await?;
        }
        Ok(())
    }

    async fn list(&mut self, folder: &RemotePath) -> Result<Vec<RemoteEntry>> {
        let mut again = true;
        loop {
            let session = self.lane.session(self.host, self.shared).await?;
            let mut found = Vec::new();
            let listed = {
                let mut sink = |batch: Vec<RemoteEntry>| {
                    found.extend(batch);
                    true
                };
                session.list(folder, &mut sink).await
            };
            match listed {
                Ok(()) => return Ok(found),
                Err(fail) if fail.lost && again => {
                    again = false;
                    self.lane.reset(self.host).await;
                }
                Err(fail) => return Err(fail),
            }
        }
    }

    /// 目的地必須是資料夾（或指向資料夾的連結）。
    async fn folder(&mut self, path: &RemotePath) -> Result<()> {
        match self.stat(path).await? {
            Some(s) if matches!(s.kind, RemoteKind::Folder | RemoteKind::Link) => Ok(()),
            Some(_) => Err(Fail::other(fm_core::t!(net::target_not_folder))),
            None => Err(Fail::new(
                fm_core::net::FailKind::NotFound,
                fm_core::t!(net::target_gone),
            )),
        }
    }

    /// 還是畫面上那一個就回現況；否則回不能做的原因。
    async fn same_item(
        &mut self,
        item: &RemoteTarget,
    ) -> Result<std::result::Result<Stat, String>> {
        Ok(match self.stat_sure(&item.path).await? {
            Some(now) if unchanged(item, &now) => Ok(now),
            Some(_) => Err(changed().to_owned()),
            None => Err(fm_core::t!(net::already_gone).to_owned()),
        })
    }

    fn refuse<T>(&mut self, source: String, message: impl Into<String>) -> Top<T> {
        let message = message.into();
        self.refused.push(Refused {
            path: source.clone(),
            message: message.clone(),
            kind: Default::default(),
        });
        Top::Refused { source, message }
    }

    fn note(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.refused.push(Refused {
            path: path.into(),
            message: message.into(),
            kind: Default::default(),
        });
    }

    fn clash(&mut self, incoming: Facts, existing: Facts, cannot: Option<&str>) -> usize {
        self.clashes.push(Clash {
            incoming,
            existing,
            cannot_replace: cannot.map(str::to_owned),
        });
        self.clashes.len() - 1
    }

    /// 照表上的名稱放時，目的地已經有的：列成衝突，不併、不取代。
    fn occupied(&mut self, node: &mut Node, existing: Facts) {
        let incoming = facts(
            node.from.shown(),
            node.folder,
            Some(node.size),
            node.modified,
        );
        let why = fm_core::t!(net::name_taken);
        node.clash = Some(self.clash(incoming, existing, Some(why)));
    }

    /// 這一項表上寫的名稱；沒有寫的不做。照平常的做法時是 `None`。
    fn exact_name(&self, source: &str) -> Option<std::result::Result<String, &'static str>> {
        (!self.exact.is_empty()).then(|| {
            let found = self.exact.iter().find(|(from, _)| from == source);
            found
                .map(|(_, name)| name.clone())
                .ok_or(fm_core::t!(win_ai::plan_not_listed))
        })
    }

    fn resumed(&self, direction: &str, source: &str, into: &str) -> Option<String> {
        self.shared
            .resume
            .get(&key(&["top", &self.site, direction, source, into]))
            .map(|r| r.name)
            .filter(|n| valid_name(n))
    }

    /// 上傳：跟遠端現有的比。
    async fn against_remote(
        &mut self,
        node: &mut Node,
        dest: &RemotePath,
        (existing, unsure): (Option<Stat>, Option<String>),
        ours: bool,
    ) -> Result<()> {
        let Some(there) = existing else {
            return Ok(());
        };
        // 認不出是不是捷徑的（`unsure`）不併進去：那可能指到別的地方。
        if node.folder && there.kind == RemoteKind::Folder && unsure.is_none() {
            node.merge = true;
            let inside: HashMap<String, Stat> = self
                .list(dest)
                .await?
                .into_iter()
                .filter_map(|e| {
                    let name = e.path.as_ref()?.name()?.to_owned();
                    let stat = Stat {
                        kind: e.kind,
                        size: e.size,
                        modified: e.modified.filter(|_| !e.approximate_time),
                    };
                    Some((name, stat))
                })
                .collect();
            let folded: HashSet<String> = inside.keys().map(|n| n.to_lowercase()).collect();
            for child in &mut node.children {
                if ours && self.sent_before(child, dest, &inside).await? {
                    child.same = true;
                    continue;
                }
                let Some(path) = dest.join(&child.name) else {
                    continue;
                };
                let (found, unsure) = match inside.get(&child.name) {
                    Some(found) => (Some(found.clone()), None),
                    // 有些伺服器的清單不列點開頭的檔；有些不分大小寫：另外問。
                    None if child.name.starts_with('.')
                        || folded.contains(&child.name.to_lowercase()) =>
                    {
                        self.existing(&path).await?
                    }
                    None => (None, None),
                };
                if let Some(mut found) = found {
                    // 只有同名的檔才另外問時間，之後「取代」的檢查用的也是同一種時間。
                    if found.kind == RemoteKind::File && found.modified.is_none() {
                        found.modified = self.modified(&path).await?;
                    }
                    Box::pin(self.against_remote(child, &path, (Some(found), unsure), ours))
                        .await?;
                }
            }
        } else if ours
            && !node.folder
            && there.kind == RemoteKind::File
            && there.size == Some(node.size)
            && node.modified.is_some()
            && there.modified == node.modified
        {
            node.same = true;
        } else {
            let cannot = if node.folder && there.kind == RemoteKind::Link {
                Some(fm_core::t!(net::server_has_link))
            } else if node.folder && there.kind != RemoteKind::Folder {
                Some(fm_core::t!(net::folder_over_file))
            } else if node.folder {
                Some(
                    unsure
                        .as_deref()
                        .unwrap_or(fm_core::t!(net::folder_not_replaced)),
                )
            } else if there.kind == RemoteKind::Folder {
                Some(fm_core::t!(net::file_over_folder))
            } else if there.kind == RemoteKind::Other {
                Some(fm_core::t!(net::not_regular_replace))
            } else {
                unsure.as_deref()
            };
            node.seen = Some((there.size, there.modified));
            node.clash = Some(self.clash(
                facts(
                    node.from.shown(),
                    node.folder,
                    Some(node.size),
                    node.modified,
                ),
                facts(
                    dest.to_string(),
                    there.kind == RemoteKind::Folder,
                    there.size,
                    there.modified,
                ),
                cannot,
            ));
        }
        Ok(())
    }

    /// 上次併這個資料夾時選「兩個都留」、真的寫出來的名稱。只認紀錄，不看旁邊長得像的。
    fn kept_as(&self, node: &Node, folder: &str) -> Option<Record> {
        self.shared
            .resume
            .get(&copy_key(&self.copies, &node.from.shown(), folder))
            .filter(|r| valid_name(&r.name))
    }

    /// 上次留下的另一份還在、內容對得上：這個檔傳好了。資料夾就接著併進那一個。
    async fn sent_before(
        &mut self,
        node: &mut Node,
        folder: &RemotePath,
        inside: &HashMap<String, Stat>,
    ) -> Result<bool> {
        let Some(record) = self.kept_as(node, &folder.to_string()) else {
            return Ok(false);
        };
        let Some(found) = inside.get(&record.name) else {
            return Ok(false);
        };
        if node.folder {
            if found.kind == RemoteKind::Folder {
                node.name = record.name;
            }
            return Ok(false);
        }
        if found.kind != RemoteKind::File
            || record.size != node.size
            || found.size != Some(node.size)
        {
            return Ok(false);
        }
        let modified = match (found.modified, folder.join(&record.name)) {
            (None, Some(path)) => self.modified(&path).await?,
            (known, _) => known,
        };
        Ok(node.modified.is_some() && modified == node.modified)
    }

    /// 下載版的 [`Self::sent_before`]。
    async fn received_before(&mut self, node: &mut Node, folder: &Path) -> Result<bool> {
        let Some(record) = self
            .kept_as(node, &folder.display().to_string())
            .filter(|r| local::windows_name(&r.name) == r.name)
        else {
            return Ok(false);
        };
        let Ok(there) = tokio::fs::symlink_metadata(folder.join(&record.name)).await else {
            return Ok(false);
        };
        if node.folder {
            if there.is_dir() {
                node.name = record.name;
            }
            return Ok(false);
        }
        if !there.is_file() || record.size != node.size || there.len() != node.size {
            return Ok(false);
        }
        self.fill_time(node).await?;
        Ok(node.modified.is_some()
            && there.modified().ok().and_then(local::seconds) == node.modified)
    }

    /// 下載：跟本機現有的比。
    async fn against_local(&mut self, node: &mut Node, dest: PathBuf, ours: bool) -> Result<()> {
        debug_assert!(!node.renamed);
        let Ok(there) = tokio::fs::symlink_metadata(&dest).await else {
            return Ok(());
        };
        if there.is_file() {
            self.fill_time(node).await?;
        }
        let modified = there.modified().ok().and_then(local::seconds);
        if ours && node.folder && there.is_dir() {
            node.merge = true;
            let mut taken: HashSet<String> = node
                .children
                .iter()
                .map(|c| c.name.to_uppercase())
                .collect();
            for child in &mut node.children {
                if child.renamed {
                    Box::pin(self.settle_renamed(child, &dest, true, &mut taken)).await?;
                } else if self.received_before(child, &dest).await? {
                    child.same = true;
                } else {
                    let path = dest.join(&child.name);
                    Box::pin(self.against_local(child, path, true)).await?;
                }
            }
        } else if ours
            && !node.folder
            && there.is_file()
            && there.len() == node.size
            && node.modified.is_some()
            && modified == node.modified
        {
            node.same = true;
        } else {
            let cannot = if node.folder || there.is_dir() {
                Some(fm_core::t!(net::folder_not_replaced).to_owned())
            } else if !there.is_file() {
                Some(fm_core::t!(net::link_not_replaced).to_owned())
            } else {
                let (bin, path) = (self.shared.bin.clone(), dest.clone());
                match tokio::task::spawn_blocking(move || bin.check(&path)).await {
                    Ok(Ok(warnings)) => {
                        for warning in warnings {
                            if !self.warnings.contains(&warning) {
                                self.warnings.push(warning);
                            }
                        }
                        None
                    }
                    Ok(Err(message)) => Some(message),
                    Err(_) => Some(fm_core::t!(net::bin_check_failed).to_owned()),
                }
            };
            node.seen = Some((Some(there.len()), modified));
            node.clash = Some(self.clash(
                facts(
                    node.from.shown(),
                    node.folder,
                    Some(node.size),
                    node.modified,
                ),
                facts(
                    dest.display().to_string(),
                    there.is_dir(),
                    Some(there.len()),
                    modified,
                ),
                cannot.as_deref(),
            ));
        }
        Ok(())
    }

    /// 改過名的項目放進 `folder`：撞到現有的或同批的就加編號，不蓋任何東西。
    /// `ours` 時，上次做到一半（同樣大小與時間的檔、我們建的資料夾）接著用。
    async fn settle_renamed(
        &mut self,
        node: &mut Node,
        folder: &Path,
        ours: bool,
        taken: &mut HashSet<String>,
    ) -> Result<()> {
        let base = node.name.clone();
        for n in 1..1000 {
            let name = if n == 1 {
                base.clone()
            } else {
                numbered(&base, node.folder, n)
            };
            if n > 1 && taken.contains(&name.to_uppercase()) {
                continue;
            }
            let path = folder.join(&name);
            let Ok(there) = tokio::fs::symlink_metadata(&path).await else {
                taken.insert(name.to_uppercase());
                node.name = name;
                return Ok(());
            };
            if ours && there.is_file() && there.len() == node.size {
                self.fill_time(node).await?;
            }
            let resumable = ours
                && if node.folder {
                    there.is_dir()
                } else {
                    there.is_file()
                        && there.len() == node.size
                        && node.modified.is_some()
                        && there.modified().ok().and_then(local::seconds) == node.modified
                };
            if resumable {
                taken.insert(name.to_uppercase());
                node.name = name;
                node.renamed = false;
                Box::pin(self.against_local(node, path, true)).await?;
                node.renamed = true;
                return Ok(());
            }
        }
        Err(Fail::other(fm_core::t!(net::no_new_name)))
    }

    async fn upload(&mut self, items: Vec<PathBuf>, into: RemotePath) -> Result<Vec<Top<Node>>> {
        self.folder(&into).await?;
        let mut tops = Vec::new();
        let mut taken = HashSet::new();
        for path in items {
            let source = path.display().to_string();
            let (scanned, skipped) = {
                let path = path.clone();
                tokio::task::spawn_blocking(move || {
                    let mut skipped = Vec::new();
                    (scan_local(&path, 0, &mut skipped), skipped)
                })
                .await
                .map_err(|_| Fail::other(fm_core::t!(net::read_folder_failed)))?
            };
            self.refused.extend(skipped);
            let mut node = match scanned {
                Ok(node) => node,
                Err(message) => {
                    tops.push(self.refuse(source, message));
                    continue;
                }
            };
            // 確認前後本機內容（含資料夾裡的）有沒有變，看這一筆。
            self.inside.push(local_inside(source.clone(), &node));
            let exact = match self.exact_name(&source) {
                None => false,
                Some(Ok(name)) => {
                    node.name = name;
                    true
                }
                Some(Err(why)) => {
                    tops.push(self.refuse(source, why));
                    continue;
                }
            };
            if !taken.insert(node.name.clone()) {
                tops.push(self.refuse(source, fm_core::t!(net::dup_first_only)));
                continue;
            }
            let resumed = self
                .resumed("up", &source, into.as_str())
                .filter(|_| !exact);
            if let Some(name) = &resumed {
                node.name.clone_from(name);
            }
            let Some(dest) = into.join(&node.name) else {
                tops.push(self.refuse(source, fm_core::t!(net::name_not_on_server)));
                continue;
            };
            let existing = self.existing(&dest).await?;
            self.copies = copies_of(&self.site, "up", into.as_str(), &source);
            if exact {
                if let (Some(there), _) = existing {
                    let folder = there.kind == RemoteKind::Folder;
                    let there = facts(dest.to_string(), folder, there.size, there.modified);
                    self.occupied(&mut node, there);
                }
            } else {
                self.against_remote(&mut node, &dest, existing, resumed.is_some())
                    .await?;
            }
            tops.push(Top::Ready(node));
        }
        self.warn_direct(&tops, &into).await?;
        Ok(tops)
    }

    /// 不能改名的伺服器上有可以取代的同名檔：選取代之前要先知道後果。
    async fn warn_direct(&mut self, tops: &[Top<Node>], into: &RemotePath) -> Result<()> {
        fn folders(
            node: &Node,
            parent: &RemotePath,
            clashes: &[Clash],
            found: &mut HashSet<RemotePath>,
            files: &mut Vec<RemotePath>,
        ) {
            let Some(path) = parent.join(&node.name) else {
                return;
            };
            if !node.folder
                && node
                    .clash
                    .and_then(|at| clashes.get(at))
                    .is_some_and(|c| c.cannot_replace.is_none())
            {
                found.insert(parent.clone());
                files.push(path.clone());
            }
            for child in &node.children {
                folders(child, &path, clashes, found, files);
            }
        }
        let mut found = HashSet::new();
        let mut files = Vec::new();
        for top in tops {
            if let Top::Ready(node) = top {
                folders(node, into, &self.clashes, &mut found, &mut files);
            }
        }
        let host = self.host;
        for folder in found {
            if retry!(self.lane, host, self.shared, s => host.direct(s, &folder))? {
                self.direct.insert(folder);
            }
        }
        let whole = !self.direct.is_empty();
        files.retain(|file| host.must_overwrite(file));
        if whole {
            self.warnings
                .push(fm_core::t!(shared::direct_overwrite).into());
        } else if !files.is_empty() {
            self.warnings
                .push(fm_core::t!(shared::direct_overwrite_some).into());
        }
        self.direct.extend(files);
        Ok(())
    }

    /// 遠端的一個項目與裡面的東西。連結不跟進去。
    async fn scan_remote(
        &mut self,
        node: &mut Node,
        path: &RemotePath,
        depth: usize,
    ) -> Result<()> {
        if depth > DEEPEST {
            return Err(Fail::other(fm_core::t!(net::too_deep_stop)));
        }
        let mut entries = self.list(path).await?;
        // 順序固定，重做時編出來的名稱才一樣。
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let mut children = Vec::new();
        for entry in entries {
            let shown = format!("{path}/{}", entry.name);
            let Some(child_path) = entry.path else {
                self.note(shown, fm_core::t!(net::bad_name_skipped));
                continue;
            };
            let Some(name) = child_path.name().map(str::to_owned) else {
                continue;
            };
            let folder = match entry.kind {
                RemoteKind::Folder => true,
                RemoteKind::File => false,
                RemoteKind::Link => {
                    self.note(shown, fm_core::t!(net::link_skipped));
                    continue;
                }
                RemoteKind::Other => {
                    self.note(shown, fm_core::t!(net::not_regular_skipped));
                    continue;
                }
            };
            let modified = entry.modified.filter(|_| !entry.approximate_time);
            let mut child = Node::new(
                Origin::Remote(child_path.clone()),
                name,
                folder,
                entry.size.unwrap_or(0),
                modified,
            );
            if folder {
                Box::pin(self.scan_remote(&mut child, &child_path, depth + 1)).await?;
            }
            children.push(child);
        }
        windows_names(
            &mut children.iter_mut().collect::<Vec<_>>(),
            &mut HashSet::new(),
        );
        node.children = children;
        Ok(())
    }

    /// 捷徑解開之後的實際位置；查不出來是 `None`。
    async fn real(&mut self, path: &RemotePath) -> Result<Option<RemotePath>> {
        retry!(self.lane, self.host, self.shared, s => s.real_path(path))
    }

    /// 同一台主機內複製：名稱照主機原樣，捷徑與類型不明的略過、數一數。
    async fn copy(
        &mut self,
        items: Vec<RemoteTarget>,
        into: &RemotePath,
    ) -> Result<(Vec<Top<Node>>, usize)> {
        self.folder(into).await?;
        let real_into = self.real(into).await?;
        let mut tops = Vec::new();
        let mut taken = HashSet::new();
        let mut links = 0;
        // 直接選到的捷徑：整批只有它們的話要講原因，不能什麼都沒發生。
        let mut skipped = Vec::new();
        for item in items {
            let source = item.path.to_string();
            let now = match self.same_item(&item).await? {
                Ok(now) => now,
                Err(message) => {
                    tops.push(self.refuse(source, message));
                    continue;
                }
            };
            let folder = match now.kind {
                RemoteKind::Folder => true,
                RemoteKind::File => false,
                RemoteKind::Link => {
                    skipped.push((source, fm_core::t!(net::link_skipped)));
                    continue;
                }
                RemoteKind::Other => {
                    skipped.push((source, fm_core::t!(net::not_regular_skipped)));
                    continue;
                }
            };
            let (Some(parent), Some(name)) = (item.path.parent(), item.path.name()) else {
                tops.push(self.refuse(source, fm_core::t!(net::copy_into_self)));
                continue;
            };
            let name = name.to_owned();
            let Some(dest) = into.join(&name) else {
                tops.push(self.refuse(source, fm_core::t!(net::name_not_on_server)));
                continue;
            };
            let same_folder =
                parent == *into || (real_into.is_some() && self.real(&parent).await? == real_into);
            if folder {
                let mut inside = into.is_under(&item.path);
                if !inside && let Some(real_into) = &real_into {
                    inside = self
                        .real(&item.path)
                        .await?
                        .is_some_and(|real| real_into.is_under(&real));
                }
                if inside {
                    tops.push(self.refuse(source, fm_core::t!(net::copy_into_self)));
                    continue;
                }
            }
            let mut node = Node::new(
                Origin::Remote(item.path.clone()),
                name,
                folder,
                now.size.unwrap_or(0),
                now.modified,
            );
            if folder {
                self.scan_copy(&mut node, &item.path, 0, &mut links).await?;
            }
            if same_folder {
                node.fresh = true;
            } else if !taken.insert(node.name.clone()) {
                tops.push(self.refuse(source, fm_core::t!(net::dup_first_only)));
                continue;
            } else {
                let existing = self.existing(&dest).await?;
                self.against_remote(&mut node, &dest, existing, false)
                    .await?;
            }
            tops.push(Top::Ready(node));
        }
        // 併下去會寫到這批來源自己裡面的同名檔：不能取代（還沒複製到的會被蓋掉）。
        // 只算確定會複製的：略過的捷徑不算。
        let mut sources = Vec::new();
        for top in &tops {
            if let Top::Ready(node) = top
                && let Origin::Remote(path) = &node.from
            {
                sources.push(path.clone());
                if let Some(real) = self.real(path).await?
                    && real != *path
                {
                    sources.push(real);
                }
            }
        }
        for top in &tops {
            if let Top::Ready(node) = top {
                for base in [Some(into), real_into.as_ref()].into_iter().flatten() {
                    if let Some(dest) = base.join(&node.name) {
                        keep_sources(node, &dest, &sources, &mut self.clashes);
                    }
                }
            }
        }
        if tops.is_empty() {
            for (source, why) in skipped {
                tops.push(self.refuse(source, why));
            }
        } else {
            links += skipped.len();
        }
        Ok((tops, links))
    }

    /// 要複製的資料夾裡面有什麼。不跟著捷徑走。
    async fn scan_copy(
        &mut self,
        node: &mut Node,
        path: &RemotePath,
        depth: usize,
        links: &mut usize,
    ) -> Result<()> {
        if depth > DEEPEST {
            return Err(Fail::other(fm_core::t!(net::too_deep_stop)));
        }
        let mut entries = self.list(path).await?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            let found = entry
                .path
                .as_ref()
                .and_then(|p| Some((p.clone(), p.name()?.to_owned())));
            let folder = match entry.kind {
                RemoteKind::Folder => true,
                RemoteKind::File => false,
                RemoteKind::Link | RemoteKind::Other => {
                    *links += 1;
                    continue;
                }
            };
            let Some((child_path, name)) = found else {
                self.note(
                    format!("{path}/{}", entry.name),
                    fm_core::t!(net::bad_name_skipped),
                );
                continue;
            };
            let mut child = Node::new(
                Origin::Remote(child_path.clone()),
                name,
                folder,
                entry.size.unwrap_or(0),
                entry.modified.filter(|_| !entry.approximate_time),
            );
            if folder {
                Box::pin(self.scan_copy(&mut child, &child_path, depth + 1, links)).await?;
            }
            node.children.push(child);
        }
        Ok(())
    }

    async fn download(&mut self, items: Vec<RemoteTarget>, into: &Path) -> Result<Vec<Top<Node>>> {
        if !tokio::fs::metadata(into).await.is_ok_and(|m| m.is_dir()) {
            return Err(Fail::other(fm_core::t!(net::local_target_gone)));
        }
        let into_text = into.display().to_string();
        let mut tops = Vec::new();
        let mut taken = HashSet::new();
        // 上次已經定好名稱的項目在 `tops` 裡的位置。
        let mut resumed = HashSet::new();
        for item in items {
            let source = item.path.to_string();
            let now = match self.same_item(&item).await? {
                Ok(now) => now,
                Err(message) => {
                    tops.push(self.refuse(source, message));
                    continue;
                }
            };
            let problem = match now.kind {
                RemoteKind::Link => Some(fm_core::t!(net::link_no_download)),
                RemoteKind::Other => Some(fm_core::t!(net::not_regular_skipped)),
                _ => None,
            };
            if let Some(problem) = problem {
                tops.push(self.refuse(source, problem));
                continue;
            }
            let folder = now.kind == RemoteKind::Folder;
            let mut node = Node::new(
                Origin::Remote(item.path.clone()),
                item.path.name().unwrap_or_default().to_owned(),
                folder,
                now.size.unwrap_or(0),
                now.modified,
            );
            if folder {
                self.scan_remote(&mut node, &item.path, 0).await?;
            }
            if let Some(name) = self.exact_name(&source) {
                match name {
                    Ok(name) if local::windows_name(&name) == name => node.name = name,
                    Ok(_) => {
                        tops.push(self.refuse(source, fm_core::t!(net::name_not_local)));
                        continue;
                    }
                    Err(why) => {
                        tops.push(self.refuse(source, why));
                        continue;
                    }
                }
                let dest = into.join(&node.name);
                if let Ok(there) = tokio::fs::symlink_metadata(&dest).await {
                    let modified = there.modified().ok().and_then(local::seconds);
                    let there = facts(
                        dest.display().to_string(),
                        there.is_dir(),
                        Some(there.len()),
                        modified,
                    );
                    self.occupied(&mut node, there);
                }
                tops.push(Top::Ready(node));
                continue;
            }
            if let Some(name) = self
                .resumed("down", &source, &into_text)
                .filter(|n| local::windows_name(n) == *n)
            {
                node.renamed = item.path.name() != Some(name.as_str());
                node.name = name;
                taken.insert(node.name.to_uppercase());
                resumed.insert(tops.len());
            }
            tops.push(Top::Ready(node));
        }
        if !self.exact.is_empty() {
            return Ok(tops);
        }
        // 先讓本來就能用的名稱占位，改名的再繞開。
        let mut fresh: Vec<&mut Node> = tops
            .iter_mut()
            .enumerate()
            .filter_map(|(at, top)| match top {
                Top::Ready(node) if !resumed.contains(&at) => Some(node),
                _ => None,
            })
            .collect();
        windows_names(&mut fresh, &mut taken);
        for (at, top) in tops.iter_mut().enumerate() {
            let Top::Ready(node) = top else {
                continue;
            };
            let ours = resumed.contains(&at);
            self.copies = copies_of(&self.site, "down", &into_text, &node.from.shown());
            if node.renamed {
                self.settle_renamed(node, into, ours, &mut taken).await?;
            } else {
                let dest = into.join(&node.name);
                self.against_local(node, dest, ours).await?;
            }
        }
        self.tell_renames(&tops);
        Ok(tops)
    }

    fn tell_renames(&mut self, tops: &[Top<Node>]) {
        fn visit(node: &Node, count: &mut usize, examples: &mut Vec<String>) {
            if node.renamed
                && let Origin::Remote(path) = &node.from
            {
                *count += 1;
                if examples.len() < 3 {
                    let old = path.name().unwrap_or_default();
                    examples.push(fm_core::t!(net::renamed_example(&old, &node.name)));
                }
            }
            for child in &node.children {
                visit(child, count, examples);
            }
        }
        let (mut count, mut examples) = (0, Vec::new());
        for top in tops {
            if let Top::Ready(node) = top {
                visit(node, &mut count, &mut examples);
            }
        }
        if count > 0 {
            self.warnings.push(fm_core::t!(net::renamed_warning(
                count,
                examples.join(fm_core::t!(net::list_gap))
            )));
        }
    }

    async fn move_items(
        &mut self,
        items: Vec<RemoteTarget>,
        into: &RemotePath,
    ) -> Result<Vec<Top<Move>>> {
        self.folder(into).await?;
        let mut tops = Vec::new();
        let mut taken = HashSet::new();
        for item in items {
            let source = item.path.to_string();
            if let Err(message) = self.same_item(&item).await? {
                tops.push(self.refuse(source, message));
                continue;
            }
            let Some(dest) = item.path.name().and_then(|n| into.join(n)) else {
                tops.push(self.refuse(source, fm_core::t!(net::cant_move)));
                continue;
            };
            let problem = if into.is_under(&item.path) {
                Some(fm_core::t!(net::move_into_self))
            } else if item.path.parent().as_ref() == Some(into) {
                Some(fm_core::t!(net::already_there))
            } else if !taken.insert(dest.clone()) {
                Some(fm_core::t!(net::dup_move_first))
            } else {
                None
            };
            if let Some(problem) = problem {
                tops.push(self.refuse(source, problem));
                continue;
            }
            let mut moving = Move {
                item,
                clash: None,
                seen: None,
            };
            let (there, unsure) = self.existing(&dest).await?;
            if let Some(there) = there {
                let folder = moving.item.kind == RemoteKind::Folder;
                let cannot = if folder || there.kind == RemoteKind::Folder {
                    Some(fm_core::t!(net::folder_not_replaced))
                } else {
                    unsure.as_deref()
                };
                moving.seen = Some((there.size, there.modified));
                moving.clash = Some(self.clash(
                    facts(source, folder, moving.item.size, moving.item.modified),
                    facts(
                        dest.to_string(),
                        there.kind == RemoteKind::Folder,
                        there.size,
                        there.modified,
                    ),
                    cannot,
                ));
            }
            tops.push(Top::Ready(moving));
        }
        Ok(tops)
    }

    /// 先把整棵列完整才准刪。
    async fn tree(
        &mut self,
        folder: &RemotePath,
        inside: &mut Vec<(RemotePath, bool)>,
        found: &mut Vec<Found>,
        depth: usize,
    ) -> Result<()> {
        if depth > DEEPEST {
            return Err(Fail::other(fm_core::t!(net::too_deep)));
        }
        for entry in self.list(folder).await? {
            let path = entry
                .path
                .ok_or_else(|| Fail::other(fm_core::t!(net::unworkable_name)))?;
            let is_folder = entry.kind == RemoteKind::Folder;
            if is_folder {
                Box::pin(self.tree(&path, inside, found, depth + 1)).await?;
            }
            found.push((
                path.to_string(),
                entry.kind as u8,
                entry.size,
                entry.modified,
            ));
            inside.push((path, is_folder));
        }
        Ok(())
    }

    async fn delete(&mut self, items: Vec<RemoteTarget>) -> Result<Vec<Top<Delete>>> {
        let mut tops = Vec::new();
        let (mut files, mut folders) = (0, 0);
        for item in items {
            let source = item.path.to_string();
            if item.path.parent().is_none() {
                tops.push(self.refuse(source, fm_core::t!(net::no_delete_root)));
                continue;
            }
            let now = match self.same_item(&item).await? {
                Ok(now) => now,
                Err(message) => {
                    tops.push(self.refuse(source, message));
                    continue;
                }
            };
            let mut inside = Vec::new();
            let mut found = Vec::new();
            if now.kind == RemoteKind::Folder {
                if let Err(fail) = self.tree(&item.path, &mut inside, &mut found, 0).await {
                    if fail.lost {
                        return Err(fail);
                    }
                    let message = fm_core::t!(net::incomplete_listing(&fail.message));
                    tops.push(self.refuse(source, message));
                    if let Some(refused) = self.refused.last_mut() {
                        refused.kind = fail.kind;
                    }
                    continue;
                }
                folders += 1;
            } else {
                files += 1;
            }
            let inner = inside.iter().filter(|(_, folder)| *folder).count();
            folders += inner;
            files += inside.len() - inner;
            if now.kind == RemoteKind::Folder {
                self.inside.push(Inside {
                    path: item.path.to_string(),
                    files: (inside.len() - inner) as u64,
                    folders: inner as u64,
                    digest: digest(found),
                });
            }
            tops.push(Top::Ready(Delete { item, inside }));
        }
        if files + folders > 0 {
            self.warnings
                .push(fm_core::t!(net::delete_warning(files, folders)));
        }
        Ok(tops)
    }

    /// `from` 是改名的原項目。
    async fn new_name(
        &mut self,
        parent: &RemotePath,
        name: &str,
        from: Option<&RemotePath>,
    ) -> Result<Top<RemotePath>> {
        let source = format!("{}/{name}", parent.as_str().trim_end_matches('/'));
        Ok(match parent.join(name) {
            None => self.refuse(source, fm_core::t!(net::bad_new_name)),
            Some(path) => {
                let listed = match from {
                    Some(from) => retry!(
                        self.lane,
                        self.host,
                        self.shared,
                        s => s.taken_for_case_rename(from, &path)
                    )?,
                    None => None,
                };
                let taken = match listed {
                    Some(taken) => taken,
                    None => self.stat(&path).await?.is_some(),
                };
                match taken {
                    true => self.refuse(source, fm_core::t!(net::name_taken)),
                    false => Top::Ready(path),
                }
            }
        })
    }
}

fn count<T>(tops: &[Top<T>]) -> usize {
    tops.iter().filter(|t| matches!(t, Top::Ready(_))).count()
}

/// 給同一個目的資料夾裡的項目定名：原名就能用的先占位，其餘換掉不能用的字，
/// 撞名（含只差大小寫）就加編號。
fn windows_names(nodes: &mut [&mut Node], taken: &mut HashSet<String>) {
    let original = |node: &Node| match &node.from {
        Origin::Remote(path) => path.name().unwrap_or_default().to_owned(),
        Origin::Local(_) => node.name.clone(),
    };
    let exact: Vec<bool> = nodes
        .iter()
        .map(|node| {
            let name = original(node);
            local::windows_name(&name) == name && taken.insert(name.to_uppercase())
        })
        .collect();
    for (node, exact) in nodes.iter_mut().zip(exact) {
        if exact {
            continue;
        }
        let old = original(node);
        let base = local::windows_name(&old);
        let mut name = base.clone();
        let mut n = 2;
        while !taken.insert(name.to_uppercase()) {
            name = numbered(&base, node.folder, n);
            n += 1;
        }
        node.renamed = name != old;
        node.name = name;
    }
}

/// 本機的一個項目。捷徑連結與 junction 不跟進去。
/// 一個要上傳的本機項目裡有什麼：路徑、種類、大小、修改時間。
fn local_inside(path: String, node: &Node) -> Inside {
    fn walk(at: String, node: &Node, found: &mut Vec<Found>, folders: &mut u64) {
        for child in &node.children {
            walk(format!("{at}/{}", child.name), child, found, folders);
        }
        *folders += u64::from(node.folder);
        found.push((at, u8::from(node.folder), Some(node.size), node.modified));
    }
    let (mut found, mut folders) = (Vec::new(), 0);
    walk(path.clone(), node, &mut found, &mut folders);
    Inside {
        path,
        files: found.len() as u64 - folders,
        folders,
        digest: digest(found),
    }
}

fn scan_local(
    path: &Path,
    depth: usize,
    skipped: &mut Vec<Refused>,
) -> std::result::Result<Node, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| local::explain(&e))?;
    if meta.is_symlink() {
        return Err(fm_core::t!(net::link_not_followed).into());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_name(n))
        .ok_or(fm_core::t!(net::name_not_sendable))?;
    let mut node = Node::new(
        Origin::Local(path.to_path_buf()),
        name.to_owned(),
        meta.is_dir(),
        if meta.is_dir() { 0 } else { meta.len() },
        meta.modified().ok().and_then(local::seconds),
    );
    if meta.is_dir() {
        if depth > DEEPEST {
            return Err(fm_core::t!(net::too_deep).into());
        }
        for child in std::fs::read_dir(path).map_err(|e| local::explain(&e))? {
            let child = child.map_err(|e| local::explain(&e))?.path();
            match scan_local(&child, depth + 1, skipped) {
                Ok(found) => node.children.push(found),
                Err(message) => skipped.push(Refused {
                    path: child.display().to_string(),
                    message,
                    kind: Default::default(),
                }),
            }
        }
    }
    Ok(node)
}

/// `node` 會寫到 `dest`：落在來源底下的同名檔標成不能取代。
fn keep_sources(node: &Node, dest: &RemotePath, sources: &[RemotePath], clashes: &mut [Clash]) {
    if !node.folder
        && let Some(clash) = node.clash.and_then(|at| clashes.get_mut(at))
        && sources.iter().any(|source| dest.is_under(source))
    {
        clash
            .cannot_replace
            .get_or_insert_with(|| fm_core::t!(net::copy_into_source).to_owned());
    }
    for child in &node.children {
        if let Some(dest) = dest.join(&child.name) {
            keep_sources(child, &dest, sources, clashes);
        }
    }
}

pub async fn prepare(
    shared: &Arc<Shared>,
    host: &Arc<Host>,
    work: Work,
    exact: Vec<(String, String)>,
) -> Result<Plan> {
    let mut browse = host.browse.lock().await;
    let mut look = Look {
        shared,
        host,
        lane: std::mem::take(&mut *browse),
        site: host.site().id,
        clashes: Vec::new(),
        refused: Vec::new(),
        warnings: Vec::new(),
        inside: Vec::new(),
        direct: HashSet::new(),
        copies: String::new(),
        exact,
    };
    // 先確定連得上。
    look.lane.session(host, shared).await?;
    let mut bytes = 0;
    let total = |tops: &[Top<Node>]| {
        tops.iter()
            .map(|t| match t {
                Top::Ready(node) => node.bytes(),
                Top::Refused { .. } => 0,
            })
            .sum()
    };
    let (task, ready) = match work {
        Work::CreateFolder { parent, name } => {
            look.folder(&parent).await?;
            let top = look.new_name(&parent, &name, None).await?;
            let ready = count(std::slice::from_ref(&top));
            (Task::CreateFolder(top), ready)
        }
        Work::Rename { item, name } => {
            let source = item.path.to_string();
            let top = match (look.same_item(&item).await?, item.path.parent()) {
                (Err(message), _) => look.refuse(source, message),
                (_, None) => look.refuse(source, fm_core::t!(net::no_rename_root)),
                (Ok(_), Some(parent)) => {
                    match look.new_name(&parent, &name, Some(&item.path)).await? {
                        Top::Ready(to) => Top::Ready((item, to)),
                        Top::Refused { source, message } => Top::Refused { source, message },
                    }
                }
            };
            let ready = count(std::slice::from_ref(&top));
            (Task::Rename(top), ready)
        }
        Work::Move { items, into } => {
            let items = look.move_items(items, &into).await?;
            let ready = count(&items);
            (Task::Move { items, into }, ready)
        }
        Work::Delete { items } => {
            let items = look.delete(items).await?;
            let ready = count(&items);
            (Task::Delete(items), ready)
        }
        Work::Copy { items, into } => {
            let (items, links) = look.copy(items, &into).await?;
            bytes = total(&items);
            let ready = count(&items);
            (Task::Copy { items, into, links }, ready)
        }
        Work::Upload { items, into } => {
            let items = look.upload(items, into.clone()).await?;
            bytes = total(&items);
            let ready = count(&items);
            (Task::Upload { items, into }, ready)
        }
        Work::Download { items, into } => {
            let items = look.download(items, &into).await?;
            bytes = total(&items);
            let ready = count(&items);
            (Task::Download { items, into }, ready)
        }
    };
    *browse = look.lane;
    Ok(Plan {
        site: String::new(),
        by_ai: false,
        grant: Vec::new(),
        task,
        clashes: look.clashes,
        refused: look.refused,
        warnings: look.warnings,
        inside: look.inside,
        direct: look.direct,
        ready,
        bytes,
    })
}
