//! 記憶體裡的假伺服器，加上一個跑引擎的小架子。

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use fm_core::net::{
    Answer, Command, Decision, Event, FailKind, ItemReport, ItemState, Protocol, Question,
    RemoteEntry, RemoteKind, RemotePath, RemoteTarget, Secret, Site, Work,
};
use fm_net::cred::Vault;
use fm_net::engine::{Engine, Parts};
use fm_net::local::Recycler;
use fm_net::login::Login;
use fm_net::session::{Codec, Connect, Fail, Link, Reader, Result, Session, Sink, Stat, Writer};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// 測試用的暫存資料夾；丟掉時清掉。
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("fmnet-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 本機資料夾裡 `name` 的半檔（`name.<短雜湊>.fmpart`）。
pub fn local_parts(folder: &Path, name: &str) -> Vec<PathBuf> {
    let prefix = format!("{name}.");
    std::fs::read_dir(folder)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            file.starts_with(&prefix) && file.ends_with(".fmpart")
        })
        .map(|e| e.path())
        .collect()
}

pub fn bytes(length: usize, seed: u8) -> Vec<u8> {
    (0..length)
        .map(|i| (i % 251) as u8 ^ seed.wrapping_add((i >> 16) as u8))
        .collect()
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: RemoteKind,
    pub data: Vec<u8>,
    pub modified: i64,
}

#[derive(Default)]
pub struct Faults {
    /// 再寫／讀這麼多位元組就斷線；每個數字用一次。
    pub cut_after: Vec<usize>,
    /// 全部檔案加起來最多這麼大。
    pub capacity: Option<usize>,
    /// 這些路徑沒有權限。
    pub denied: HashSet<String>,
    /// 改名、刪除做完之後斷線（回覆遺失）。
    pub lose_changes: usize,
    /// 每一塊傳輸慢多久。
    pub slow: Option<Duration>,
    /// 同時最多幾條線；0 是不限。
    pub most_lines: usize,
    pub no_replace: bool,
    /// 跟真的 FTP 一樣：接著寫只能從現在的結尾開始，重疊一律拒絕。
    pub append_only: bool,
    /// 伺服器完全不讓人接著寫。
    pub refuse_append: bool,
    /// 清單只有大概的時間（沒有 `MLSD`）。
    pub rough_times: bool,
    /// 改名慢多久。
    pub slow_rename: Option<Duration>,
    /// 寫完這些檔之後，查它就不回覆（傳完正在核對）。
    pub hang_check: HashSet<String>,
    /// 名稱這樣開頭的檔收完之後，完成回覆遺失、連線全斷（各一次）。
    pub finish_lost: HashSet<String>,
    /// 回覆遺失時伺服器上只有一半。
    pub finish_short: bool,
    /// 回覆遺失之後就連不上了。
    pub finish_offline: bool,
    /// 這些檔收完之後，伺服器明確回錯。
    pub finish_error: HashSet<String>,
    /// 這些動作永遠不回覆（`stat 路徑`、`finish 路徑`、`mtime`、`replace`）。
    pub hang: HashSet<String>,
    /// 這些資料夾裡不准改名。
    pub no_rename: HashSet<String>,
    /// 改不存在的東西回「找不到」：事前試不出不能改名。
    pub probe_passes: bool,
    /// 不准刪檔案。
    pub keep_files: bool,
    /// 這些路徑只有 `stat` 沒有權限。
    pub deny_stat: HashSet<String>,
    /// 這些資料夾裡不准一步取代（改名試得過）。
    pub deny_replace: HashSet<String>,
    /// 連不上。
    pub offline: bool,
    /// 開這個新檔時：別人剛好放了同名檔，回覆沒收到就斷線。
    pub lose_open: HashSet<String>,
    /// 結尾是這些字的改動做完之後斷線（各一次）。
    pub lose_on: Vec<String>,
    /// `lose_on` 斷線之後就連不上了。
    pub lose_on_offline: bool,
    /// 這些檔 `stat` 問不到大小。
    pub no_size: HashSet<String>,
    /// 關掉一條線之後，接著幾次開線會被拒（伺服器還沒收掉舊的）。
    pub busy_after_drop: usize,
    /// 這些動作第一次不回覆（`rename to 路徑`）。
    pub hang_once: Vec<String>,
    /// 改名蓋得掉既有的檔（很多 FTP 伺服器這樣）。
    pub rename_overwrites: bool,
    /// 斷過線之後，第一次查左邊那個路徑時，有人把右邊那個檔寫成這個內容。
    pub appear: Option<(String, String, Vec<u8>)>,
    /// 查這個路徑時回沒有權限，同時整條連線斷掉（一次）。
    pub drop_on_stat: Option<String>,
    /// 捷徑解開之後的實際位置。
    pub real: HashMap<String, String>,
    /// 列一個資料夾要多久。
    pub slow_list: Option<Duration>,
}

#[derive(Default)]
pub struct State {
    pub items: BTreeMap<String, Item>,
    /// 列某個資料夾時多回的怪名稱。
    pub extra: HashMap<String, Vec<(Vec<u8>, RemoteKind)>>,
    pub faults: Faults,
    pub connects: usize,
    pub lines: usize,
    /// 做過的改動。
    pub log: Vec<String>,
    /// 開寫入時的起點。
    pub offsets: Vec<u64>,
    /// 卡住過幾次。
    pub hung: usize,
    generation: usize,
    /// 還要拒絕幾次開線。
    busy: usize,
}

#[derive(Clone, Default)]
pub struct Server(pub Arc<Mutex<State>>);

impl Server {
    pub fn new() -> Self {
        let server = Self::default();
        server.folder("/");
        server.folder("/home");
        server
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0)
    }

    pub fn put(&self, path: &str, kind: RemoteKind, data: &[u8]) {
        self.state().items.insert(
            path.to_owned(),
            Item {
                kind,
                data: data.to_vec(),
                modified: 1_700_000_000,
            },
        );
    }

    /// 現在的連線全部斷掉。
    pub fn disconnect(&self) {
        self.state().generation += 1;
    }

    pub fn folder(&self, path: &str) {
        self.put(path, RemoteKind::Folder, b"");
    }

    pub fn file(&self, path: &str, data: &[u8]) {
        self.put(path, RemoteKind::File, data);
    }

    pub fn data(&self, path: &str) -> Option<Vec<u8>> {
        self.state().items.get(path).map(|i| i.data.clone())
    }

    pub fn exists(&self, path: &str) -> bool {
        self.state().items.contains_key(path)
    }

    /// 伺服器上的半檔。
    pub fn parts(&self) -> Vec<String> {
        let mut all = self.leftovers();
        all.retain(|k| k.ends_with(".fmpart"));
        all
    }

    pub fn leftovers(&self) -> Vec<String> {
        self.state()
            .items
            .keys()
            .filter(|k| k.contains(".fmpart") || k.contains(".fmold"))
            .cloned()
            .collect()
    }
}

struct FakeLink {
    server: Server,
    generation: usize,
}

#[async_trait]
impl Link for FakeLink {
    async fn open(&self) -> Result<Box<dyn Session>> {
        let mut state = self.server.state();
        if state.generation != self.generation {
            return Err(Fail::lost("斷了"));
        }
        if state.faults.most_lines > 0 && state.lines >= state.faults.most_lines {
            return Err(Fail::other("too many connections"));
        }
        if state.busy > 0 {
            state.busy -= 1;
            return Err(Fail::other("too many connections"));
        }
        state.lines += 1;
        drop(state);
        Ok(Box::new(Line {
            server: self.server.clone(),
            generation: self.generation,
        }))
    }

    fn is_closed(&self) -> bool {
        self.server.state().generation != self.generation
    }

    async fn close(&self) {}
}

struct Line {
    server: Server,
    generation: usize,
}

impl Drop for Line {
    fn drop(&mut self) {
        let mut state = self.server.state();
        state.lines = state.lines.saturating_sub(1);
        state.busy = state.faults.busy_after_drop;
    }
}

fn parent(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((head, _)) => head,
    }
}

fn missing() -> Fail {
    Fail::new(FailKind::NotFound, "伺服器上找不到這個項目。")
}

impl Line {
    async fn hang(&self, what: &str) {
        let hangs = {
            let mut state = self.server.state();
            let once = state.faults.hang_once.iter().position(|h| h == what);
            let hangs = once.map(|at| state.faults.hang_once.remove(at)).is_some()
                || state.faults.hang.contains(what);
            state.hung += usize::from(hangs);
            hangs
        };
        if hangs {
            std::future::pending::<()>().await;
        }
    }

    fn enter(&self, path: &str) -> Result<MutexGuard<'_, State>> {
        let state = self.server.state();
        if state.generation != self.generation {
            return Err(Fail::lost("連線中斷了。"));
        }
        if state.faults.denied.contains(path) {
            return Err(Fail::new(FailKind::Denied, "沒有權限。"));
        }
        Ok(state)
    }

    fn changed(state: &mut State, what: String) -> Result<()> {
        let cut = state.faults.lose_on.iter().position(|s| what.ends_with(s));
        state.log.push(what);
        if let Some(at) = cut {
            state.faults.lose_on.remove(at);
            state.generation += 1;
            state.faults.offline = state.faults.lose_on_offline;
            return Err(Fail::lost("連線中斷了。"));
        }
        if state.faults.lose_changes > 0 {
            state.faults.lose_changes -= 1;
            state.generation += 1;
            return Err(Fail::lost("連線中斷了。"));
        }
        Ok(())
    }

    fn moved(state: &mut State, from: &str, to: &str) -> Result<()> {
        let inside: Vec<String> = state
            .items
            .keys()
            .filter(|k| *k == from || k.starts_with(&format!("{from}/")))
            .cloned()
            .collect();
        if inside.is_empty() {
            return Err(missing());
        }
        for key in inside {
            let item = state.items.remove(&key).ok_or_else(missing)?;
            state
                .items
                .insert(format!("{to}{}", &key[from.len()..]), item);
        }
        Ok(())
    }
}

#[async_trait]
impl Session for Line {
    async fn home(&mut self) -> Result<RemotePath> {
        Ok(RemotePath::parse("/home").unwrap())
    }

    async fn real_path(&mut self, path: &RemotePath) -> Result<Option<RemotePath>> {
        let state = self.enter(path.as_str())?;
        let real = state.faults.real.get(path.as_str());
        Ok(real.and_then(|r| RemotePath::parse(r)))
    }

    async fn list(&mut self, folder: &RemotePath, sink: &mut Sink<'_>) -> Result<()> {
        let slow = self.server.state().faults.slow_list;
        if let Some(slow) = slow {
            tokio::time::sleep(slow).await;
        }
        let mut entries: Vec<RemoteEntry> = {
            let state = self.enter(folder.as_str())?;
            if !state.items.contains_key(folder.as_str()) {
                return Err(missing());
            }
            let codec = Codec(Default::default());
            let prefix = format!("{}/", folder.as_str().trim_end_matches('/'));
            let mut entries: Vec<RemoteEntry> = state
                .items
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
                .filter(|(k, _)| k.len() > prefix.len() && !k[prefix.len()..].contains('/'))
                .filter_map(|(k, item)| {
                    codec.entry(
                        folder,
                        &k.as_bytes()[prefix.len()..],
                        item.kind,
                        Some(item.data.len() as u64),
                        Some(item.modified),
                        false,
                    )
                })
                .collect();
            for (name, kind) in state.extra.get(folder.as_str()).into_iter().flatten() {
                entries.extend(codec.entry(folder, name, *kind, Some(1), Some(1), false));
            }
            entries
        };
        if self.server.state().faults.rough_times {
            for entry in &mut entries {
                entry.approximate_time = true;
                entry.modified = entry.modified.map(|t| t - t % 86_400);
            }
        }
        for batch in entries.chunks(100) {
            if !sink(batch.to_vec()) {
                break;
            }
            tokio::task::yield_now().await;
        }
        Ok(())
    }

    async fn stat(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        self.hang(&format!("stat {path}")).await;
        let mut state = self.enter(path.as_str())?;
        if state.faults.drop_on_stat.as_deref() == Some(path.as_str()) {
            state.faults.drop_on_stat = None;
            state.generation += 1;
            return Err(Fail::new(FailKind::Denied, "沒有權限。"));
        }
        if state.generation > 0
            && state
                .faults
                .appear
                .as_ref()
                .is_some_and(|a| a.0 == path.as_str())
            && let Some((_, target, data)) = state.faults.appear.take()
        {
            state.items.insert(
                target,
                Item {
                    kind: RemoteKind::File,
                    data,
                    modified: 1_700_000_000,
                },
            );
        }
        if state.faults.deny_stat.contains(path.as_str()) {
            return Err(Fail::new(FailKind::Denied, "沒有權限。"));
        }
        Ok(state.items.get(path.as_str()).map(|item| Stat {
            kind: item.kind,
            size: (!state.faults.no_size.contains(path.as_str())).then_some(item.data.len() as u64),
            modified: Some(item.modified),
        }))
    }

    async fn make_folder(&mut self, path: &RemotePath) -> Result<()> {
        let mut state = self.enter(path.as_str())?;
        if state.items.contains_key(path.as_str()) {
            return Err(Fail::other("已經有了"));
        }
        state.items.insert(
            path.to_string(),
            Item {
                kind: RemoteKind::Folder,
                data: Vec::new(),
                modified: 1,
            },
        );
        Self::changed(&mut state, format!("mkdir {path}"))
    }

    async fn rename(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        let slow = self.server.state().faults.slow_rename;
        if let Some(slow) = slow {
            tokio::time::sleep(slow).await;
        }
        self.hang(&format!("rename to {to}")).await;
        let mut state = self.enter(to.as_str())?;
        if state.faults.no_rename.contains(parent(from.as_str()))
            && (!state.faults.probe_passes || state.items.contains_key(from.as_str()))
        {
            return Err(Fail::new(FailKind::Denied, "沒有權限。"));
        }
        if state.items.contains_key(to.as_str()) && !state.faults.rename_overwrites {
            return Err(Fail::other("目的地已經有了"));
        }
        Self::moved(&mut state, from.as_str(), to.as_str())?;
        Self::changed(&mut state, format!("rename {from} {to}"))
    }

    fn can_replace(&self) -> bool {
        !self.server.state().faults.no_replace
    }

    async fn replace(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        self.hang("replace").await;
        let mut state = self.enter(to.as_str())?;
        if state.faults.deny_replace.contains(parent(to.as_str())) {
            return Err(Fail::new(FailKind::Denied, "沒有權限。"));
        }
        state.items.remove(to.as_str());
        Self::moved(&mut state, from.as_str(), to.as_str())?;
        Self::changed(&mut state, format!("replace {from} {to}"))
    }

    async fn remove_file(&mut self, path: &RemotePath) -> Result<()> {
        self.hang(&format!("remove {path}")).await;
        let mut state = self.enter(path.as_str())?;
        match state.items.get(path.as_str()) {
            None => return Err(missing()),
            Some(i) if i.kind == RemoteKind::Folder => return Err(Fail::other("是資料夾")),
            Some(_) if state.faults.keep_files => {
                return Err(Fail::new(FailKind::Denied, "沒有權限。"));
            }
            Some(_) => {}
        }
        state.items.remove(path.as_str());
        Self::changed(&mut state, format!("remove {path}"))
    }

    async fn remove_folder(&mut self, path: &RemotePath) -> Result<()> {
        let mut state = self.enter(path.as_str())?;
        if state
            .items
            .keys()
            .any(|k| parent(k) == path.as_str() && k != path.as_str())
        {
            return Err(Fail::other("資料夾不是空的"));
        }
        state.items.remove(path.as_str()).ok_or_else(missing)?;
        Self::changed(&mut state, format!("rmdir {path}"))
    }

    async fn reader(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Reader>> {
        drop(self.enter(path.as_str())?);
        Ok(Box::new(Stream {
            server: self.server.clone(),
            generation: self.generation,
            path: path.to_string(),
            at: offset as usize,
        }))
    }

    async fn writer(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Writer>> {
        let mut state = self.enter(path.as_str())?;
        state.offsets.push(offset);
        if offset > 0 {
            let length = state.items.get(path.as_str()).map(|i| i.data.len() as u64);
            if state.faults.refuse_append || (state.faults.append_only && length != Some(offset)) {
                return Err(Fail::other("554 不接受這個起點"));
            }
        }
        if state.faults.lose_open.remove(path.as_str()) {
            state.items.insert(
                path.to_string(),
                Item {
                    kind: RemoteKind::File,
                    data: b"theirs".to_vec(),
                    modified: 2,
                },
            );
            state.generation += 1;
            return Err(Fail::lost("連線中斷了。"));
        }
        if offset == 0 {
            if state.items.contains_key(path.as_str()) {
                return Err(Fail::other("暫存檔已經有了"));
            }
            state.items.insert(
                path.to_string(),
                Item {
                    kind: RemoteKind::File,
                    data: Vec::new(),
                    modified: 1,
                },
            );
        }
        drop(state);
        Ok(Box::new(Stream {
            server: self.server.clone(),
            generation: self.generation,
            path: path.to_string(),
            at: offset as usize,
        }))
    }

    async fn overwriter(&mut self, path: &RemotePath) -> Result<Box<dyn Writer>> {
        let mut state = self.enter(path.as_str())?;
        let item = state.items.get_mut(path.as_str()).ok_or_else(missing)?;
        item.data.clear();
        drop(state);
        Ok(Box::new(Stream {
            server: self.server.clone(),
            generation: self.generation,
            path: path.to_string(),
            at: 0,
        }))
    }

    async fn set_modified(&mut self, path: &RemotePath, seconds: i64) -> Result<()> {
        self.hang("mtime").await;
        let mut state = self.enter(path.as_str())?;
        if let Some(item) = state.items.get_mut(path.as_str()) {
            item.modified = seconds;
        }
        Ok(())
    }

    fn fork(&self) -> Option<Box<dyn Session>> {
        self.server.state().lines += 1;
        Some(Box::new(Line {
            server: self.server.clone(),
            generation: self.generation,
        }))
    }
}

struct Stream {
    server: Server,
    generation: usize,
    path: String,
    at: usize,
}

impl Stream {
    async fn step(&mut self, wanted: usize) -> Result<usize> {
        let slow = self.server.state().faults.slow;
        if let Some(slow) = slow {
            tokio::time::sleep(slow).await;
        }
        let mut state = self.server.state();
        if state.generation != self.generation {
            return Err(Fail::lost("連線中斷了。"));
        }
        if let Some(left) = state.faults.cut_after.first_mut() {
            if *left == 0 {
                state.faults.cut_after.remove(0);
                state.generation += 1;
                return Err(Fail::lost("連線中斷了。"));
            }
            let allowed = wanted.min(*left);
            *left -= allowed;
            return Ok(allowed);
        }
        Ok(wanted)
    }
}

#[async_trait]
impl Reader for Stream {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let size = self.server.data(&self.path).ok_or_else(missing)?.len();
        let wanted = buffer
            .len()
            .min(size.saturating_sub(self.at))
            .min(64 * 1024);
        let count = self.step(wanted).await?;
        let data = self.server.data(&self.path).ok_or_else(missing)?;
        buffer[..count].copy_from_slice(&data[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }

    async fn finish(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
impl Writer for Stream {
    async fn write(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            let count = self.step(data.len().min(64 * 1024)).await?;
            let mut state = self.server.state();
            if let Some(capacity) = state.faults.capacity
                && state.items.values().map(|i| i.data.len()).sum::<usize>() + count > capacity
            {
                return Err(Fail::other("寫入失敗：伺服器硬碟滿了。"));
            }
            let item = state.items.get_mut(&self.path).ok_or_else(missing)?;
            if item.data.len() < self.at + count {
                item.data.resize(self.at + count, 0);
            }
            item.data[self.at..self.at + count].copy_from_slice(&data[..count]);
            drop(state);
            self.at += count;
            data = &data[count..];
        }
        Ok(())
    }

    async fn finish(self: Box<Self>) -> Result<()> {
        let hangs = {
            let mut state = self.server.state();
            let hangs = state.faults.hang.contains(&format!("finish {}", self.path));
            state.hung += usize::from(hangs);
            hangs
        };
        if hangs {
            std::future::pending::<()>().await;
        }
        let mut state = self.server.state();
        let mut lost = state.faults.finish_lost.iter();
        if let Some(lost) = lost.find(|p| self.path.starts_with(*p)).cloned() {
            state.faults.finish_lost.remove(&lost);
            state.generation += 1;
            state.faults.offline = state.faults.finish_offline;
            if state.faults.finish_short
                && let Some(item) = state.items.get_mut(&self.path)
            {
                item.data.truncate(item.data.len() / 2);
            }
            return Err(Fail::lost("連線中斷了。"));
        }
        if state.faults.finish_error.contains(&self.path) {
            return Err(Fail::other("寫入失敗：伺服器硬碟滿了。"));
        }
        if state.faults.hang_check.contains(&self.path) {
            let what = format!("stat {}", self.path);
            state.faults.hang.insert(what);
        }
        Ok(())
    }
}

pub struct Fake {
    pub server: Server,
    /// 有密碼就要登入。
    pub password: Option<String>,
}

#[async_trait]
impl Connect for Fake {
    async fn connect(&self, login: &mut Login) -> Result<Arc<dyn Link>> {
        if let Some(expected) = &self.password {
            let mut reason = None;
            loop {
                let secret = login.secret("密碼", reason).await?;
                if *secret == *expected {
                    break;
                }
                reason = Some("密碼不對。".to_owned());
            }
        }
        let mut state = self.server.state();
        if state.faults.offline {
            return Err(Fail::lost("連不上伺服器。"));
        }
        state.connects += 1;
        Ok(Arc::new(FakeLink {
            server: self.server.clone(),
            generation: state.generation,
        }))
    }
}

#[derive(Default)]
pub struct Memory(pub Mutex<HashMap<String, String>>);

impl Vault for Memory {
    fn read(&self, site: &str) -> Option<Zeroizing<String>> {
        lock(&self.0).get(site).cloned().map(Zeroizing::new)
    }

    fn write(&self, site: &str, _user: &str, secret: &str) -> Result<()> {
        lock(&self.0).insert(site.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, site: &str) -> Result<()> {
        lock(&self.0).remove(site);
        Ok(())
    }
}

/// 假的資源回收筒：搬到另一個資料夾。
pub struct Bin {
    pub folder: PathBuf,
    pub refuse: Option<String>,
}

impl Recycler for Bin {
    fn check(&self, _path: &Path) -> std::result::Result<Vec<String>, String> {
        self.refuse.clone().map_or(Ok(Vec::new()), Err)
    }

    fn recycle(&self, path: &Path) -> std::result::Result<(), String> {
        std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        std::fs::rename(path, self.folder.join(path.file_name().unwrap()))
            .map_err(|e| e.to_string())
    }
}

pub fn site() -> Site {
    Site {
        id: "s1".into(),
        name: "測試".into(),
        protocol: Protocol::Sftp,
        host: "127.0.0.1".into(),
        port: 22,
        user: "u".into(),
        login: Default::default(),
        start: String::new(),
        remember: false,
        encoding: Default::default(),
        tls: Default::default(),
        trusted: None,
        plain_accepted: false,
        direct: false,
        detected: false,
        ai_added: false,
        ai_uploaded: false,
        ai: Default::default(),
    }
}

pub fn path(text: &str) -> RemotePath {
    RemotePath::parse(text).unwrap()
}

/// 跑起來的引擎。
pub struct Rig {
    pub commands: mpsc::UnboundedSender<Command>,
    pub events: mpsc::UnboundedReceiver<Event>,
    pub server: Server,
    pub vault: Arc<Memory>,
    pub temp: Temp,
    pub engine: tokio::task::JoinHandle<()>,
    next: u64,
}

pub struct Setup {
    pub server: Server,
    pub password: Option<String>,
    pub bin_refuses: Option<String>,
    pub idle_after: Duration,
    pub protocol: Protocol,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            server: Server::new(),
            password: None,
            bin_refuses: None,
            idle_after: Duration::from_secs(600),
            protocol: Protocol::Sftp,
        }
    }
}

impl Rig {
    pub fn new() -> Self {
        Self::with(Setup::default())
    }

    pub fn with(setup: Setup) -> Self {
        let temp = Temp::new("flow");
        let vault = Arc::new(Memory::default());
        let (output, events) = mpsc::unbounded_channel();
        let engine = Engine::new(Parts {
            connect: Arc::new(Fake {
                server: setup.server.clone(),
                password: setup.password,
            }),
            vault: vault.clone(),
            bin: Arc::new(Bin {
                folder: temp.0.join("bin"),
                refuse: setup.bin_refuses,
            }),
            state_dir: Some(temp.0.join("state")),
            output: Box::new(move |event| {
                let _ = output.send(event);
            }),
            idle_after: setup.idle_after,
        });
        let (commands, incoming) = mpsc::unbounded_channel();
        let engine = tokio::spawn(engine.run(incoming));
        let rig = Self {
            commands,
            events,
            server: setup.server,
            vault,
            temp,
            engine,
            next: 0,
        };
        let mut site = site();
        site.protocol = setup.protocol;
        site.plain_accepted = setup.protocol == Protocol::Ftp;
        rig.send(Command::Site {
            site: Box::new(site),
        });
        rig
    }

    pub fn send(&self, command: Command) {
        self.commands.send(command).unwrap();
    }

    pub fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub async fn event(&mut self) -> Event {
        tokio::time::timeout(Duration::from_secs(60), self.events.recv())
            .await
            .expect("等不到事件")
            .expect("引擎結束了")
    }

    pub async fn until<T>(&mut self, mut pick: impl FnMut(Event) -> Option<T>) -> T {
        loop {
            let event = self.event().await;
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }

    pub fn list(&mut self, folder: Option<&str>) -> u64 {
        let id = self.id();
        self.send(Command::List {
            id,
            site: "s1".into(),
            path: folder.map(path),
        });
        id
    }

    /// 送 `Prepare`，回 `Prepared` 或 `Failed`。
    pub async fn prepare(&mut self, work: Work) -> (u64, Event) {
        let id = self.id();
        self.send(Command::Prepare {
            id,
            site: "s1".into(),
            work,
            by_ai: false,
            grant: Vec::new(),
            exact: Vec::new(),
        });
        let event = self
            .until(|e| {
                matches!(&e, Event::Prepared { id: i, .. } | Event::Failed { id: i, .. } if *i == id)
                    .then_some(e)
            })
            .await;
        (id, event)
    }

    pub async fn finish(&mut self, id: u64) -> Finished {
        self.until(|e| match e {
            Event::Finished {
                id: i,
                items,
                cancelled,
                resumable,
                from_start,
                ..
            } if i == id => Some(Finished {
                items,
                cancelled,
                resumable,
                from_start,
            }),
            _ => None,
        })
        .await
    }

    /// 檢查完直接照 `decision` 做。
    pub async fn work(&mut self, work: Work, decision: Decision) -> Finished {
        let (id, event) = self.prepare(work).await;
        let Event::Prepared { clashes, .. } = event else {
            panic!("{event:?}");
        };
        self.send(Command::Start {
            id,
            decisions: vec![decision; clashes.len()],
        });
        self.finish(id).await
    }

    pub fn answer(&self, ask: u64, password: &str, remember: bool) {
        self.send(Command::Answer {
            ask,
            answer: Answer::Secrets {
                values: vec![Secret(password.into())],
                remember,
            },
        });
    }

    pub async fn ask(&mut self) -> (u64, Question) {
        self.until(|e| match e {
            Event::Ask { ask, question, .. } => Some((ask, question)),
            _ => None,
        })
        .await
    }

    pub fn target(&self, text: &str) -> RemoteTarget {
        let state = self.server.state();
        let item = &state.items[text];
        RemoteTarget {
            path: path(text),
            kind: item.kind,
            size: Some(item.data.len() as u64),
            modified: Some(item.modified),
        }
    }
}

#[derive(Debug)]
pub struct Finished {
    pub items: Vec<ItemReport>,
    pub cancelled: bool,
    pub resumable: bool,
    pub from_start: bool,
}

impl Finished {
    pub fn all_done(&self) -> bool {
        self.items
            .iter()
            .all(|i| matches!(i.state, ItemState::Done { .. }))
    }

    pub fn failure(&self) -> String {
        self.items
            .iter()
            .find_map(|i| match &i.state {
                ItemState::Failed { message, .. } | ItemState::Uncertain { message } => {
                    Some(message.clone())
                }
                _ => None,
            })
            .unwrap_or_default()
    }
}
