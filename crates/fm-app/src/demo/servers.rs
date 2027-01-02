//! 假的遠端連線引擎：只在記憶體裡，不連任何地方，也不碰本機檔案。
//!
//! 主機名稱決定會遇到什麼，示範與測試都靠它：
//! - `new.` 開頭：第一次連線，要確認 SSH 主機指紋。
//! - `cert.` 開頭：要確認憑證。
//! - `changed.` 開頭：身分和記下的不同。
//! - `offline.` 開頭：連不上。
//! - `slow.` 開頭：一直沒有回應。
//!
//! 登入方式是密碼的要先輸入密碼（打 `wrong` 會被退回）；`otp.` 開頭再問一次驗證碼。

use super::words::{d, path as localized, zh};
use fm_core::search::{FolderSize, UnderQuery};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use base64::Engine as _;

use fm_core::api::Receiver;
use fm_core::net::{
    Answer, Clash, Command, Decision, Event, Facts, FailKind, Inside, ItemReport, ItemState, Login,
    Prompt, Protocol, Question, Refused, RemoteEntry, RemoteKind, RemotePath, Servers, Site,
    TlsVersion, Work, WorkProgress,
};

/// 2026-09-01 12:00 UTC。
const DAY: i64 = 1_788_264_000;
const STEPS: u64 = 100;
const STEP: Duration = Duration::from_millis(250);
const FINGERPRINT: &str = "SHA256:Jm3uQq0r8xkWc1Zr5n2yQm7b9dTg4hLs6vEo0aPiUcY";
/// FTPS 憑證的指紋是另一種寫法（`fm-net` 的 `ftp::tls::fingerprint`）。
const CERT_FINGERPRINT: &str = "SHA256:3A:7F:21:C4:9B:0E:5D:82:F6:14:AB:67:D9:30:8C:E5:\
    4B:92:1F:A8:06:7D:C3:58:EE:25:B0:49:6A:D7:13:9C";

#[derive(Clone)]
struct Node {
    kind: RemoteKind,
    size: u64,
    modified: i64,
}

type Tree = BTreeMap<RemotePath, Node>;

struct Waiting {
    site: String,
    list: (u64, Option<RemotePath>),
}

#[derive(Default)]
struct World {
    sites: HashMap<String, Site>,
    trees: HashMap<String, Tree>,
    connected: HashSet<String>,
    asks: HashMap<u64, Waiting>,
    next_ask: u64,
    prepared: HashMap<u64, (String, Work, Names, Vec<Clash>)>,
    running: HashMap<u64, Arc<AtomicBool>>,
    held: Vec<u64>,
    paused: std::collections::HashSet<u64>,
    hold: bool,
    fail_prepare: bool,
    /// 關閉時扣住的工作回「不確定」，帶這個訊息。
    close_note: Option<String>,
    /// 下一件做完之後，這個檔在伺服器上換成這麼大（別人改了）。
    change_next: Option<(String, u64)>,
    commands: Vec<Command>,
    passwords: usize,
}

pub struct DemoServers {
    instant: bool,
    world: Arc<Mutex<World>>,
    events: (async_channel::Sender<Event>, Receiver<Event>),
    edits: Arc<super::DemoEdits>,
}

fn path(text: &str) -> RemotePath {
    RemotePath::parse(text).expect("示範路徑")
}

fn sample_tree() -> Tree {
    use RemoteKind::{File, Folder, Link};
    let items: [(&str, RemoteKind, u64); 18] = [
        ("/", Folder, 0),
        ("/home", Folder, 0),
        ("/home/demo", Folder, 0),
        ("/home/demo/文件", Folder, 0),
        ("/home/demo/照片", Folder, 0),
        ("/home/demo/備份", Folder, 0),
        ("/home/demo/沒有權限", Folder, 0),
        ("/home/demo/.bashrc", File, 3_771),
        ("/home/demo/Readme.txt", File, 1_204),
        ("/home/demo/readme.txt", File, 88),
        ("/home/demo/報告.pdf", File, 2_480_000),
        ("/home/demo/旅行影片.mp4", File, 1_288_490_188),
        ("/home/demo/網站備份-20260901.tar.gz", File, 734_003_200),
        ("/home/demo/最新", Link, 0),
        ("/home/demo/文件/合約.docx", File, 48_200),
        ("/home/demo/文件/清單.csv", File, 12_900),
        ("/home/demo/照片/海邊.jpg", File, 3_400_000),
        ("/home/demo/備份/舊資料.zip", File, 90_000_000),
    ];
    items
        .into_iter()
        .enumerate()
        .map(|(index, (at, kind, size))| {
            let node = Node {
                kind,
                size,
                modified: DAY - index as i64 * 86_400,
            };
            (path(&localized(at)), node)
        })
        .collect()
}

fn children(tree: &Tree, folder: &RemotePath) -> Vec<RemoteEntry> {
    tree.iter()
        .filter(|(at, _)| at.parent().as_ref() == Some(folder))
        .map(|(at, node)| RemoteEntry {
            name: at.name().unwrap_or_default().to_owned(),
            path: Some(at.clone()),
            kind: node.kind,
            size: (node.kind == RemoteKind::File).then_some(node.size),
            modified: Some(node.modified),
            approximate_time: false,
        })
        .collect()
}

/// 含子資料夾搜尋：一次找完。回傳符合的、看過與略過的資料夾數。
fn search(tree: &Tree, folder: &RemotePath, query: &UnderQuery) -> (Vec<RemoteEntry>, u64, u64) {
    let matches = query.matcher();
    let (mut found, mut folders, mut skipped) = (Vec::new(), 0, 0);
    let mut queue = vec![folder.clone()];
    while let Some(folder) = queue.pop() {
        if folder.name().map(zh).as_deref() == Some("沒有權限") {
            skipped += 1;
            continue;
        }
        folders += 1;
        for (at, entry) in children(tree, &folder).into_iter().enumerate() {
            if entry.kind == RemoteKind::Folder
                && (query.show_hidden || !entry.name.starts_with('.'))
                && let Some(path) = &entry.path
            {
                queue.push(path.clone());
            }
            if matches(&fm_core::site::entry("", &entry, at)) {
                found.push(entry);
            }
        }
    }
    (found, folders, skipped)
}

fn facts(at: &RemotePath, node: &Node) -> Facts {
    Facts {
        path: at.to_string(),
        folder: node.kind == RemoteKind::Folder,
        size: (node.kind == RemoteKind::File).then_some(node.size),
        modified: Some(node.modified),
    }
}

/// 搬移、改名：自己與底下一起換位置。
fn relocate(tree: &mut Tree, from: &RemotePath, to: &RemotePath) {
    let moved: Vec<RemotePath> = tree.keys().filter(|p| p.is_under(from)).cloned().collect();
    for old in moved {
        let rest = &old.as_str()[from.as_str().len()..];
        if let (Some(node), Some(new)) =
            (tree.remove(&old), RemotePath::parse(&format!("{to}{rest}")))
        {
            tree.insert(new, node);
        }
    }
}

fn numbered(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} (2){}", &name[..dot], &name[dot..]),
        _ => format!("{name} (2)"),
    }
}

fn free_name(tree: &Tree, folder: &RemotePath, name: &str) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){extension}"))
        .find(|candidate| {
            folder
                .join(candidate)
                .is_some_and(|p| !tree.contains_key(&p))
        })
        .expect("總有沒用過的名稱")
}

/// 指定的名稱（來源、名稱）；空的是照來源的名稱。
type Names = Vec<(String, String)>;

/// `source` 要放成什麼名稱。
fn named(exact: &Names, source: &str, own: &str) -> String {
    let found = exact.iter().find(|(from, _)| from == source);
    found.map_or(own, |(_, name)| name).to_owned()
}

/// 一件動作裡的項目：來源的文字、做的事。
fn apply(
    tree: &mut Tree,
    work: &Work,
    exact: &Names,
    clashes: &[Clash],
    decisions: &[Decision],
) -> Vec<ItemReport> {
    let decide = |source: &str| {
        clashes
            .iter()
            .position(|c| c.incoming.path == source)
            .map(|index| decisions.get(index).copied().unwrap_or_default())
    };
    let report = |source: String, state: ItemState| ItemReport {
        source,
        state,
        brief: None,
    };
    let done = |source: String, now: Option<&RemotePath>| {
        report(
            source,
            ItemState::Done {
                now: now.map(ToString::to_string),
            },
        )
    };
    let file = |size| Node {
        kind: RemoteKind::File,
        size,
        modified: DAY,
    };
    match work {
        Work::CreateFolder { parent, name } => {
            let Some(made) = parent.join(name) else {
                return Vec::new();
            };
            let node = Node {
                kind: RemoteKind::Folder,
                size: 0,
                modified: DAY,
            };
            tree.insert(made.clone(), node);
            vec![done(made.to_string(), Some(&made))]
        }
        Work::Rename { item, name } => {
            let Some(to) = item.path.parent().and_then(|p| p.join(name)) else {
                return Vec::new();
            };
            relocate(tree, &item.path, &to);
            vec![done(item.path.to_string(), Some(&to))]
        }
        Work::Move { items, into } => items
            .iter()
            .filter_map(|item| {
                let source = item.path.to_string();
                let name = item.path.name()?;
                let name = match decide(&source) {
                    Some(Decision::Skip) => return Some(report(source, ItemState::Skipped)),
                    Some(Decision::KeepBoth) => free_name(tree, into, name),
                    _ => name.to_owned(),
                };
                let to = into.join(&name)?;
                relocate(tree, &item.path, &to);
                Some(done(source, Some(&to)))
            })
            .collect(),
        Work::Copy { items, into } => items
            .iter()
            .filter_map(|item| {
                let source = item.path.to_string();
                let name = item.path.name()?;
                let name = if item.path.parent().as_ref() == Some(into) {
                    free_name(tree, into, name)
                } else {
                    match decide(&source) {
                        Some(Decision::Skip) => {
                            return Some(report(source, ItemState::Skipped));
                        }
                        Some(Decision::KeepBoth) => free_name(tree, into, name),
                        _ => name.to_owned(),
                    }
                };
                let to = into.join(&name)?;
                let copied: Vec<_> = tree
                    .iter()
                    .filter(|(at, _)| at.is_under(&item.path))
                    .filter_map(|(at, node)| {
                        let rest = &at.as_str()[item.path.as_str().len()..];
                        let at = RemotePath::parse(&format!("{to}{rest}"))?;
                        Some((at, node.clone()))
                    })
                    .collect();
                tree.extend(copied);
                Some(done(source, Some(&to)))
            })
            .collect(),
        Work::Delete { items } => items
            .iter()
            .map(|item| {
                let source = item.path.to_string();
                if item.path.name().is_some_and(|n| zh(n).contains("不確定")) {
                    let message = d(
                        "連線中斷，不知道主機有沒有刪掉。",
                        "The connection dropped, so it's unknown whether the server deleted it.",
                    )
                    .into();
                    return report(source, ItemState::Uncertain { message });
                }
                tree.retain(|p, _| !p.is_under(&item.path));
                done(source, None)
            })
            .collect(),
        Work::Upload { items, into } => items
            .iter()
            .filter_map(|item| {
                let source = item.to_string_lossy().into_owned();
                let name = named(exact, &source, &item.file_name()?.to_string_lossy());
                let name = match decide(&source) {
                    Some(Decision::Skip) => return Some(report(source, ItemState::Skipped)),
                    Some(Decision::KeepBoth) => free_name(tree, into, &name),
                    _ => name,
                };
                let to = into.join(&name)?;
                tree.insert(to.clone(), file(2_000_000));
                Some(done(source, Some(&to)))
            })
            .collect(),
        Work::Download { items, into } => items
            .iter()
            .map(|item| {
                let source = item.path.to_string();
                if decide(&source) == Some(Decision::Skip) {
                    return report(source, ItemState::Skipped);
                }
                let name = named(exact, &source, item.path.name().unwrap_or_default());
                let name = match decide(&source) {
                    // 跟引擎一樣：另外取名。
                    Some(Decision::KeepBoth) => numbered(&name),
                    _ => name,
                };
                let now = Some(into.join(name).to_string_lossy().into_owned());
                report(source, ItemState::Done { now })
            })
            .collect(),
    }
}

/// 要刪的資料夾裡面有什麼，跟引擎一樣只有刪除才給。
fn inside(tree: &Tree, work: &Work) -> Vec<Inside> {
    if let Work::Upload { items, .. } = work {
        return items.iter().map(|item| local_inside(item)).collect();
    }
    let Work::Delete { items } = work else {
        return Vec::new();
    };
    let folders = items.iter().filter(|i| i.kind == RemoteKind::Folder);
    folders
        .map(|item| {
            let (mut files, mut folders) = (0, 0);
            let mut hasher = DefaultHasher::new();
            for (at, node) in tree {
                if *at == item.path || !at.is_under(&item.path) {
                    continue;
                }
                match node.kind {
                    RemoteKind::Folder => folders += 1,
                    _ => files += 1,
                }
                (at.as_str(), node.kind as u8, node.size, node.modified).hash(&mut hasher);
            }
            Inside {
                path: item.path.to_string(),
                files,
                folders,
                digest: hasher.finish(),
            }
        })
        .collect()
}

/// 上傳的本機項目：裡面每一項的大小與修改時間。
fn local_inside(item: &std::path::Path) -> Inside {
    fn walk(at: &std::path::Path, hasher: &mut DefaultHasher) -> (u64, u64) {
        let Ok(meta) = std::fs::metadata(at) else {
            return (0, 0);
        };
        (at, meta.len(), meta.modified().ok()).hash(hasher);
        if !meta.is_dir() {
            return (1, 0);
        }
        let mut children: Vec<_> = std::fs::read_dir(at)
            .map(|all| all.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        children.sort();
        children.iter().fold((0, 1), |sum, child| {
            let found = walk(child, hasher);
            (sum.0 + found.0, sum.1 + found.1)
        })
    }
    let mut hasher = DefaultHasher::new();
    let (files, folders) = walk(item, &mut hasher);
    Inside {
        path: item.to_string_lossy().into_owned(),
        files,
        folders,
        digest: hasher.finish(),
    }
}

fn prepare(
    tree: &Tree,
    work: &Work,
    exact: &Names,
) -> (usize, u64, Vec<Clash>, Vec<Refused>, Vec<String>) {
    let mut clashes = Vec::new();
    let mut refused = Vec::new();
    let mut warnings = Vec::new();
    let mut bytes = 0;
    let clash = |incoming: Facts, to: &RemotePath, node: &Node| Clash {
        incoming,
        existing: facts(to, node),
        cannot_replace: (node.kind == RemoteKind::Folder)
            .then(|| d("資料夾不能取代。", "A folder can't be replaced.").into()),
    };
    let count = match work {
        Work::CreateFolder { parent, name } => {
            if let Some((to, node)) = parent.join(name).and_then(|p| tree.get_key_value(&p)) {
                clashes.push(clash(facts(to, node), to, node));
            }
            1
        }
        Work::Rename { item, name } => {
            let to = item.path.parent().and_then(|p| p.join(name));
            if let Some((to, node)) = to.and_then(|p| tree.get_key_value(&p)) {
                clashes.push(clash(facts(to, node), to, node));
            }
            1
        }
        Work::Move { items, into } => {
            for item in items {
                let to = item.path.name().and_then(|n| into.join(n));
                if let (Some((to, node)), Some(from)) = (
                    to.and_then(|p| tree.get_key_value(&p)),
                    tree.get(&item.path),
                ) {
                    clashes.push(clash(facts(&item.path, from), to, node));
                }
            }
            items.len()
        }
        Work::Copy { items, into } => {
            for item in items {
                bytes += item.size.unwrap_or_default();
                if item.path.parent().as_ref() == Some(into) {
                    continue;
                }
                let to = item.path.name().and_then(|n| into.join(n));
                if let (Some((to, node)), Some(from)) = (
                    to.and_then(|p| tree.get_key_value(&p)),
                    tree.get(&item.path),
                ) {
                    clashes.push(clash(facts(&item.path, from), to, node));
                }
            }
            items.len()
        }
        Work::Delete { items } => {
            let (mut files, mut folders) = (0, 0);
            for (at, node) in tree {
                if items.iter().any(|i| at.is_under(&i.path)) {
                    match node.kind {
                        RemoteKind::Folder => folders += 1,
                        _ => files += 1,
                    }
                }
            }
            warnings.push(match fm_core::i18n::lang() {
                fm_core::i18n::Lang::Zh => {
                    format!("會永久刪除 {files} 個檔案、{folders} 個資料夾，不能復原。")
                }
                fm_core::i18n::Lang::En => format!(
                    "This will permanently delete files: {files}, folders: {folders}. This can't be undone."
                ),
            });
            items.len()
        }
        Work::Upload { items, into } => {
            for item in items {
                bytes += 2_000_000;
                let source = item.to_string_lossy();
                let to = item
                    .file_name()
                    .and_then(|n| into.join(&named(exact, &source, &n.to_string_lossy())));
                if let Some((to, node)) = to.and_then(|p| tree.get_key_value(&p)) {
                    let incoming = Facts {
                        path: item.to_string_lossy().into_owned(),
                        folder: false,
                        size: Some(2_000_000),
                        modified: Some(DAY),
                    };
                    clashes.push(clash(incoming, to, node));
                }
            }
            items.len()
        }
        Work::Download { items, into } => {
            for item in items {
                bytes += item.size.unwrap_or(1_000_000);
                let name = item.path.name().unwrap_or_default();
                // 示範：「下載」裡已經有一份報告。
                let wanted = into.join(named(exact, item.path.as_str(), name));
                let there = match exact.is_empty() {
                    true => zh(name) == "報告.pdf",
                    false => wanted.exists(),
                };
                if there && let Some(node) = tree.get(&item.path) {
                    clashes.push(Clash {
                        incoming: facts(&item.path, node),
                        existing: Facts {
                            path: wanted.to_string_lossy().into_owned(),
                            folder: false,
                            size: Some(1_100_000),
                            modified: Some(DAY - 40 * 86_400),
                        },
                        cannot_replace: None,
                    });
                }
                if zh(name).contains("沒權限") {
                    refused.push(Refused {
                        kind: Default::default(),
                        path: item.path.to_string(),
                        message: d(
                            "沒有權限讀這個檔案。",
                            "You don't have permission to read this file.",
                        )
                        .into(),
                    });
                }
            }
            items.len() - refused.len()
        }
    };
    (
        count.saturating_sub(clashes.len()),
        bytes,
        clashes,
        refused,
        warnings,
    )
}

impl DemoServers {
    /// `instant`：傳輸一按下就做完（測試用）。
    pub fn new(instant: bool) -> Self {
        Self {
            instant,
            world: Arc::default(),
            events: async_channel::unbounded(),
            edits: Arc::default(),
        }
    }

    /// 「編輯」的假副本（示範與測試不寫任何檔案）。
    pub fn demo_edits(&self) -> Arc<super::DemoEdits> {
        self.edits.clone()
    }

    pub fn emit(&self, event: Event) {
        let _ = self.events.0.try_send(event);
    }

    /// 收到過的指令（測試用）。
    pub fn commands(&self) -> Vec<Command> {
        self.world.lock().unwrap().commands.clone()
    }

    /// 之後開始的傳輸停在進行中，直到 `release`（測試用）。
    pub fn hold(&self) {
        self.world.lock().unwrap().hold = true;
    }

    /// 關閉時，扣住的工作回失敗與這段話（測試用）。
    pub fn fail_on_close(&self, message: &str) {
        self.world.lock().unwrap().close_note = Some(message.to_owned());
    }

    /// 下一次 `Prepare` 回失敗（測試用）。
    pub fn fail_next_prepare(&self) {
        self.world.lock().unwrap().fail_prepare = true;
    }

    /// 下一件傳輸做完的當下，別人把這個檔改了（測試用）。
    pub fn change_after_next(&self, at: &str, size: u64) {
        self.world.lock().unwrap().change_next = Some((at.to_owned(), size));
    }

    /// 伺服器上有沒有這個路徑（測試用）。
    pub fn has(&self, site: &str, at: &str) -> bool {
        self.world
            .lock()
            .unwrap()
            .trees
            .get(site)
            .is_some_and(|tree| tree.contains_key(&path(at)))
    }

    /// 在伺服器上多放一個檔案（測試用）。
    pub fn add(&self, site: &str, at: &str, size: u64) {
        let node = Node {
            kind: RemoteKind::File,
            size,
            modified: DAY,
        };
        let mut world = self.world.lock().unwrap();
        let tree = world.trees.entry(site.into()).or_insert_with(sample_tree);
        tree.insert(path(&localized(at)), node);
    }

    fn list(&self, world: &mut World, id: u64, at: &str, folder: Option<RemotePath>) {
        let fail = |kind, message: &str| {
            self.emit(Event::Failed {
                id,
                kind,
                message: message.into(),
            });
        };
        let Some(site) = world.sites.get(at).cloned() else {
            return fail(
                FailKind::Other,
                d("沒有這筆連線。", "This connection no longer exists."),
            );
        };
        if !world.connected.contains(at) {
            // 存著的一般 FTP 還沒同意過沒加密：跟引擎一樣先問。
            if site.protocol == Protocol::Ftp && !site.plain_accepted {
                let question = Question::PlainOnly { port: site.port };
                return self.ask(world, at, (id, folder), question);
            }
            // 「自動」：示範主機名稱 `plain.` 開頭的只有一般 FTP，其他是 SFTP。
            if site.protocol == Protocol::Auto {
                if site.host.starts_with("plain.") {
                    let question = Question::PlainOnly { port: 21 };
                    return self.ask(world, at, (id, folder), question);
                }
                self.detected(world, at, Protocol::Sftp);
                return self.list(world, id, at, folder);
            }
            let host = site.host.as_str();
            if host.starts_with("offline.") {
                return fail(
                    FailKind::Unreachable,
                    d("連不上這台主機。", "Can't connect to this server."),
                );
            }
            if host.starts_with("slow.") {
                return;
            }
            if host.starts_with("changed.") {
                return fail(
                    FailKind::IdentityChanged,
                    d(
                        "主機金鑰指紋跟上次記下的不一樣。",
                        "The server's key fingerprint differs from the one saved last time.",
                    ),
                );
            }
            let question = if site.trusted.is_none() && host.starts_with("new.") {
                Some(Question::HostKey {
                    algorithm: "ssh-ed25519".into(),
                    fingerprint: FINGERPRINT.into(),
                    known: false,
                })
            } else if site.trusted.is_none() && host.starts_with("cert.") {
                Some(Question::Certificate {
                    fingerprint: CERT_FINGERPRINT.into(),
                    subject: "nas.local".into(),
                    issuer: d("nas.local（自己簽的）", "nas.local (self-signed)").into(),
                    not_before: DAY - 300 * 86_400,
                    not_after: DAY + 800 * 86_400,
                    reason: d(
                        "簽發者不在 Windows 的信任清單",
                        "The issuer isn't trusted by Windows",
                    )
                    .into(),
                })
            } else if site.login == Login::Password {
                Some(password_question(&site, None))
            } else {
                None
            };
            if let Some(question) = question {
                return self.ask(world, at, (id, folder), question);
            }
            world.connected.insert(at.to_owned());
        }
        let tree = world.trees.entry(at.into()).or_insert_with(sample_tree);
        let folder = folder.unwrap_or_else(|| path("/home/demo"));
        if folder.name().map(zh).as_deref() == Some("沒有權限") {
            return fail(
                FailKind::Denied,
                d(
                    "沒有權限開啟這個資料夾。",
                    "You don't have permission to open this folder.",
                ),
            );
        }
        if tree.get(&folder).map(|n| n.kind) != Some(RemoteKind::Folder) {
            return fail(
                FailKind::NotFound,
                d(
                    "主機上沒有這個資料夾。",
                    "This folder doesn't exist on the server.",
                ),
            );
        }
        let mut entries = children(tree, &folder);
        // 名稱解不出來的：只能看。
        if folder == path("/home/demo") {
            entries.push(RemoteEntry {
                name: d("舊系統\u{fffd}\u{fffd}.doc", "Old syst\u{fffd}\u{fffd}.doc").into(),
                path: None,
                kind: RemoteKind::File,
                size: Some(20_480),
                modified: Some(DAY - 500 * 86_400),
                approximate_time: true,
            });
        }
        self.emit(Event::Entries {
            id,
            path: folder.clone(),
            entries,
        });
        self.emit(Event::Listed { id, path: folder });
    }

    fn detected(&self, world: &mut World, at: &str, protocol: Protocol) {
        let Some(site) = world.sites.get_mut(at) else {
            return;
        };
        site.protocol = protocol;
        if site.port == 0 {
            site.port = protocol.default_port();
        }
        site.plain_accepted = protocol == Protocol::Ftp;
        site.trusted = None;
        self.site_changed(site);
    }

    fn site_changed(&self, site: &Site) {
        self.emit(Event::SiteChanged {
            site: site.id.clone(),
            host: site.host.clone(),
            protocol: site.protocol,
            port: site.port,
            trusted: site.trusted.clone(),
            tls: TlsVersion::Auto,
            plain_accepted: site.plain_accepted,
        });
    }

    fn ask(
        &self,
        world: &mut World,
        at: &str,
        list: (u64, Option<RemotePath>),
        question: Question,
    ) {
        world.next_ask += 1;
        let ask = world.next_ask;
        world.asks.insert(
            ask,
            Waiting {
                site: at.to_owned(),
                list,
            },
        );
        self.emit(Event::Ask {
            ask,
            site: at.to_owned(),
            question,
        });
    }

    fn answer(&self, world: &mut World, ask: u64, answer: Answer) {
        let Some(waiting) = world.asks.remove(&ask) else {
            return;
        };
        let (id, folder) = waiting.list;
        let at = waiting.site;
        match answer {
            Answer::Cancel => self.emit(Event::Failed {
                id,
                kind: FailKind::Cancelled,
                message: d("已取消。", "Canceled.").into(),
            }),
            Answer::Trust => {
                let Some(site) = world.sites.get_mut(&at) else {
                    return;
                };
                // 還是「自動」時問的只有「沒有加密」那一題。
                if site.protocol == Protocol::Auto {
                    self.detected(world, &at, Protocol::Ftp);
                } else if site.protocol == Protocol::Ftp && !site.plain_accepted {
                    site.plain_accepted = true;
                    self.site_changed(site);
                } else {
                    site.trusted = Some(FINGERPRINT.into());
                    self.site_changed(site);
                }
                self.list(world, id, &at, folder);
            }
            Answer::Secrets { values, .. } => {
                let Some(site) = world.sites.get(&at).cloned() else {
                    return;
                };
                if values.iter().any(|v| v.0 == "wrong") {
                    let question = password_question(
                        &site,
                        Some(d("密碼不對，請再試一次。", "Wrong password. Try again.")),
                    );
                    return self.ask(world, &at, (id, folder), question);
                }
                world.passwords += 1;
                if site.host.starts_with("otp.") && world.passwords % 2 == 1 {
                    let question = Question::Secrets {
                        prompts: vec![Prompt {
                            text: d("手機上的 6 位數驗證碼", "6-digit code from your phone").into(),
                            echo: false,
                        }],
                        reason: None,
                        can_remember: false,
                    };
                    return self.ask(world, &at, (id, folder), question);
                }
                world.connected.insert(at.clone());
                self.list(world, id, &at, folder);
            }
        }
    }

    fn start(&self, world: &mut World, id: u64, decisions: Vec<Decision>) {
        let Some((at, work, exact, clashes)) = world.prepared.remove(&id) else {
            return;
        };
        let transfer = matches!(
            work,
            Work::Upload { .. } | Work::Download { .. } | Work::Copy { .. }
        );
        let cancel = Arc::new(AtomicBool::new(false));
        world.running.insert(id, cancel.clone());
        if world.hold {
            world.held.push(id);
            return;
        }
        if self.instant || !transfer {
            let tree = world.trees.entry(at.clone()).or_insert_with(sample_tree);
            let items = apply(tree, &work, &exact, &clashes, &decisions);
            if let Work::Download {
                items: sources,
                into,
            } = &work
            {
                for source in sources {
                    if let (Some(name), Some(size)) = (source.path.name(), source.size) {
                        let name = named(&exact, source.path.as_str(), name);
                        let modified = source.modified.unwrap_or_default();
                        self.edits.fetched(into.join(name), size, modified);
                    }
                }
            }
            world.running.remove(&id);
            if let Some((changed, size)) = world.change_next.take() {
                world.trees.entry(at).or_insert_with(sample_tree).insert(
                    path(&localized(&changed)),
                    Node {
                        kind: RemoteKind::File,
                        size,
                        modified: DAY,
                    },
                );
            }
            return self.emit(Event::Finished {
                left: Vec::new(),
                id,
                items,
                cancelled: false,
                resumable: false,
                from_start: false,
            });
        }
        let total: u64 = match &work {
            Work::Download { items, .. } | Work::Copy { items, .. } => {
                items.iter().filter_map(|i| i.size).sum()
            }
            Work::Upload { items, .. } => items.len() as u64 * 2_000_000,
            _ => 0,
        };
        let names: Vec<String> = match &work {
            Work::Download { items, .. } | Work::Copy { items, .. } => {
                items.iter().map(|i| i.path.to_string()).collect()
            }
            Work::Upload { items, .. } => items
                .iter()
                .map(|i| i.to_string_lossy().into_owned())
                .collect(),
            _ => Vec::new(),
        };
        let (shared, events) = (self.world.clone(), self.events.0.clone());
        thread::spawn(move || {
            for step in 1..=STEPS {
                thread::sleep(STEP);
                while !cancel.load(Ordering::Acquire) && shared.lock().unwrap().paused.contains(&id)
                {
                    thread::sleep(STEP);
                }
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let current = names
                    .get((step * names.len() as u64 / (STEPS + 1)) as usize)
                    .cloned()
                    .unwrap_or_default();
                let progress = WorkProgress {
                    items_done: (step * names.len() as u64 / STEPS) as usize,
                    items_total: names.len(),
                    bytes_done: total * step / STEPS,
                    bytes_total: total,
                    bytes_per_second: (total / STEPS).max(1) * 4,
                    current,
                    note: None,
                    direct: false,
                    overwriting: false,
                    relayed: false,
                    skipped_links: 0,
                };
                let _ = events.try_send(Event::Progress { id, progress });
            }
            let cancelled = cancel.load(Ordering::Acquire);
            let mut world = shared.lock().unwrap();
            world.running.remove(&id);
            let items = if cancelled {
                Vec::new()
            } else {
                let tree = world.trees.entry(at).or_insert_with(sample_tree);
                apply(tree, &work, &exact, &clashes, &decisions)
            };
            let _ = events.try_send(Event::Finished {
                left: Vec::new(),
                id,
                items,
                cancelled,
                resumable: cancelled,
                from_start: false,
            });
        });
    }
}

fn password_question(site: &Site, reason: Option<&str>) -> Question {
    Question::Secrets {
        prompts: vec![Prompt {
            text: if site.protocol == Protocol::Sftp && matches!(site.login, Login::Key(_)) {
                d("金鑰通行碼", "Key passphrase").into()
            } else {
                d("密碼", "Password").into()
            },
            echo: false,
        }],
        reason: reason.map(str::to_owned),
        can_remember: true,
    }
}

impl Servers for DemoServers {
    fn send(&self, command: Command) {
        let shared = self.world.clone();
        let mut world = shared.lock().unwrap();
        world.commands.push(command.clone());
        match command {
            Command::Preview {
                id,
                site,
                path,
                limit,
            } => {
                let size = world
                    .trees
                    .get(&site)
                    .and_then(|tree| tree.get(&path))
                    .map(|node| node.size);
                let Some(size) = size.filter(|_| world.connected.contains(&site)) else {
                    self.emit(Event::Failed {
                        id,
                        kind: FailKind::Unreachable,
                        message: d("連線中斷了。", "The connection was lost.").into(),
                    });
                    return;
                };
                let line = format!("{path}\n");
                let head: Vec<u8> = line
                    .bytes()
                    .cycle()
                    .take(size.min(limit).min(2000) as usize)
                    .collect();
                self.emit(Event::PreviewData {
                    id,
                    data: base64::engine::general_purpose::STANDARD.encode(head),
                });
                self.emit(Event::Previewed {
                    id,
                    more: size > limit,
                });
            }
            Command::Site { site } => {
                world.connected.remove(&site.id);
                world.sites.insert(site.id.clone(), *site);
            }
            Command::List { id, site, path } => self.list(&mut world, id, &site, path),
            Command::Prepare { id, .. } if std::mem::take(&mut world.fail_prepare) => {
                self.emit(Event::Failed {
                    id,
                    kind: FailKind::Unreachable,
                    message: d("連不上這台主機。", "Can't connect to this server.").into(),
                });
            }
            Command::Prepare {
                id,
                site,
                work,
                exact,
                ..
            } => {
                let tree = world.trees.entry(site.clone()).or_insert_with(sample_tree);
                let (ready, bytes, clashes, refused, warnings) = prepare(tree, &work, &exact);
                let inside = inside(tree, &work);
                let kept = (site, work, exact, clashes.clone());
                world.prepared.insert(id, kept);
                self.emit(Event::Prepared {
                    id,
                    ready,
                    bytes,
                    clashes,
                    refused,
                    warnings,
                    inside,
                });
            }
            Command::Start { id, decisions } => self.start(&mut world, id, decisions),
            Command::Pause { id, paused: true } => {
                world.paused.insert(id);
            }
            Command::Pause { id, paused: false } => {
                world.paused.remove(&id);
            }
            Command::Search {
                id,
                site,
                folder,
                text,
                kind,
                size,
                after,
                before,
                show_hidden,
            } => {
                let tree = world.trees.entry(site).or_insert_with(sample_tree);
                let query = UnderQuery {
                    text,
                    kind,
                    size,
                    after,
                    before,
                    show_hidden,
                    ..UnderQuery::default()
                };
                let (entries, folders, skipped) = search(tree, &folder, &query);
                self.emit(Event::Hits { id, entries });
                // 「先停著」：找到的送了，但還沒找完。
                if !world.hold {
                    self.emit(Event::Searched {
                        id,
                        folders,
                        skipped,
                        truncated: false,
                    });
                }
            }
            Command::Size { id, site, folder } => {
                let tree = world.trees.entry(site).or_insert_with(sample_tree);
                let all = UnderQuery {
                    show_hidden: true,
                    ..UnderQuery::default()
                };
                let (entries, folders, skipped) = search(tree, &folder, &all);
                let mut size = FolderSize {
                    folders,
                    unreadable: skipped,
                    ..FolderSize::default()
                };
                for entry in entries.iter().filter(|e| e.kind == RemoteKind::File) {
                    size.bytes += entry.size.unwrap_or(0);
                    size.files += 1;
                }
                self.emit(Event::Sized {
                    id,
                    size,
                    done: !world.hold,
                });
            }
            Command::Cancel { id } => {
                world.prepared.remove(&id);
                if let Some(cancel) = world.running.get(&id) {
                    cancel.store(true, Ordering::Release);
                }
                if let Some(at) = world.held.iter().position(|held| *held == id) {
                    world.held.remove(at);
                    world.running.remove(&id);
                    self.emit(Event::Finished {
                        left: Vec::new(),
                        id,
                        items: Vec::new(),
                        cancelled: true,
                        resumable: true,
                        from_start: false,
                    });
                }
            }
            Command::Answer { ask, answer } => self.answer(&mut world, ask, answer),
            Command::Disconnect { site } => {
                world.connected.remove(&site);
            }
            Command::Forget { .. } | Command::Language { .. } => {}
        }
    }

    fn events(&self) -> Receiver<Event> {
        self.events.1.clone()
    }

    fn active(&self) -> usize {
        self.world.lock().unwrap().running.len()
    }

    fn edits(&self) -> Option<Arc<dyn fm_core::edit::Edits>> {
        Some(self.edits.clone())
    }

    fn shut_down(&self) -> Receiver<()> {
        let mut world = self.world.lock().unwrap();
        for cancel in world.running.values() {
            cancel.store(true, Ordering::Release);
        }
        world.running.clear();
        if let Some(message) = world.close_note.take() {
            for id in std::mem::take(&mut world.held) {
                let item = ItemReport {
                    brief: None,
                    source: "/home/demo/a".into(),
                    state: ItemState::Failed {
                        message: message.clone(),
                        kind: Default::default(),
                    },
                };
                self.emit(Event::Finished {
                    left: Vec::new(),
                    id,
                    items: vec![item],
                    cancelled: true,
                    resumable: false,
                    from_start: false,
                });
            }
        }
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(());
        receiver
    }
}
