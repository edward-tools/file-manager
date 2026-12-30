//! 每個指令（第二批工具在 `tools`）。每個都先過白名單，回覆裡不出現範圍外的任何東西。

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use async_channel::{Receiver, TryRecvError};
use fm_core::api::{Entry, EntryKind, ListEvent, Location};
use fm_core::remote::{AiSwitches, Answer, AppCall, Ask, Item, Items, Refusal, State, StatePane};
use fm_core::search::{Query, Scope};

use super::extra::ImageAsk;
use super::guard::{self, Allowed};
use super::server::Shared;
use super::sites::AddAsk;

/// 一次最多回幾筆。
const MOST: usize = 500;
const INDEXING: &str = "搜尋清單還在建立，結果可能不完整；過一下再查一次，先不要說找不到。NAS、USB、光碟不在清單裡，改用 list。";
const LONGEST_SEARCH: usize = 1000;
const POLL: Duration = Duration::from_millis(2);

pub(super) const NOT_ALLOWED: &str = "不在允許的資料夾。";
pub(super) const NO_APP: &str = "檔案總管沒有在回應。";

/// 一次要求。
pub(super) struct Request<'a> {
    pub shared: &'a Arc<Shared>,
    /// 收到要求時的設定版本；中途改了就不做也不回。
    pub generation: u64,
    pub folders: &'a [PathBuf],
    /// 四個開關現在開著哪些。
    pub allow: AiSwitches,
    pub deadline: Instant,
    /// 這次要求開的工作：回覆前設定撤掉了就停掉它。
    pub created: &'a Cell<Option<u64>>,
}

pub(super) fn refuse(code: Refusal, message: impl Into<String>) -> Answer {
    Answer::Error {
        code,
        message: message.into(),
    }
}

pub(super) fn not_allowed() -> Answer {
    refuse(Refusal::NotAllowed, NOT_ALLOWED)
}

fn timed_out() -> Answer {
    refuse(Refusal::Busy, "超過時間沒有完成。")
}

/// 紀錄上寫的那一行。
pub(super) fn describe(ask: &Ask) -> String {
    match ask {
        Ask::State => "查看狀態".to_string(),
        Ask::List { folder } => format!("列出：{folder}"),
        Ask::Search { text, under: None } => format!("搜尋：{text}"),
        Ask::Search {
            text,
            under: Some(under),
        } => format!("搜尋：{text}（{under}）"),
        Ask::Open { path } => format!("開啟：{path}"),
        Ask::ArchiveList { archive, .. } => format!("看壓縮檔：{archive}"),
        Ask::Hash { path } => format!("雜湊：{path}"),
        Ask::Compare { first, second, .. } => format!("比對：{first}、{second}"),
        Ask::Duplicates { folder, .. } => format!("找重複檔案：{folder}"),
        Ask::GitStatus { folder, .. } => format!("Git 狀態：{folder}"),
        Ask::WhoLocks { file } => format!("誰占用：{file}"),
        Ask::Image { sources, .. } => format!("轉換圖片：{}", sources.join("、")),
        Ask::Encode { file, to, .. } => format!("轉換編碼：{file}（{to}）"),
        Ask::Split { file, .. } => format!("分割：{file}"),
        Ask::Join { file } => format!("合併：{file}"),
        Ask::Extract {
            archive,
            into: None,
            ..
        } => format!("解壓縮：{archive}"),
        Ask::Extract {
            archive,
            into: Some(into),
            ..
        } => format!("解壓縮：{archive}（到 {into}）"),
        Ask::Compress { output, .. } => format!("壓縮：{output}"),
        Ask::Mount { iso } => format!("掛載：{iso}"),
        Ask::Unmount { iso } => format!("退出光碟：{iso}"),
        Ask::Job { id, cancel: false } => format!("查工作 {id}"),
        Ask::Job { id, cancel: true } => format!("取消工作 {id}"),
        Ask::RemoteSites => "查看遠端連線".to_string(),
        Ask::RemoteAdd {
            name,
            host,
            user,
            direct,
            ..
        } => format!(
            "新增遠端連線：{name}（{user}@{host}）{}",
            if *direct {
                "，直接用正式名稱上傳"
            } else {
                ""
            }
        ),
        Ask::RemoteList {
            connection, folder, ..
        } => format!(
            "列出遠端：{connection} {}",
            folder.as_deref().unwrap_or("起始資料夾")
        ),
        Ask::RemoteDownload {
            connection,
            paths,
            into,
        } => format!("從遠端下載：{connection} {}（到 {into}）", paths.join("、")),
        Ask::RemoteUpload {
            connection,
            sources,
            into,
            replace,
        } => format!(
            "上傳到遠端{}：{}（到 {connection} {into}）",
            if *replace { "並覆蓋" } else { "" },
            sources.join("、")
        ),
        Ask::RemoteRename {
            connection,
            path,
            name,
        } => format!("遠端改名：{connection} {path}（改成 {name}）"),
        Ask::RemoteDelete { connection, paths } => {
            format!("遠端刪除：{connection} {}", paths.join("、"))
        }
        Ask::RemoteMove {
            connection,
            paths,
            into,
            ..
        } => format!("遠端搬移：{connection} {}（到 {into}）", paths.join("、")),
    }
}

impl Request<'_> {
    pub(super) fn answer(&self, ask: &Ask) -> Answer {
        let allowed = Allowed::new(self.folders);
        match ask {
            Ask::State => self.state(&allowed),
            Ask::List { folder } => self.list(&allowed, folder),
            Ask::Search { text, under } => self.search(&allowed, text, under.as_deref()),
            Ask::Open { path } => self.open(&allowed, path),
            Ask::ArchiveList { archive, offset } => self.archive_list(&allowed, archive, *offset),
            Ask::Hash { path } => self.hash(&allowed, path),
            Ask::Compare {
                first,
                second,
                by_content,
                offset,
            } => self.compare(&allowed, first, second, *by_content, *offset),
            Ask::Duplicates { folder, offset } => self.duplicates(&allowed, folder, *offset),
            Ask::GitStatus { folder, offset } => self.git_status(&allowed, folder, *offset),
            Ask::WhoLocks { file } => self.who_locks(&allowed, file),
            Ask::Image {
                sources,
                to,
                percent,
                width,
                height,
                rotate,
                flip,
                quality,
            } => self.image(
                &allowed,
                sources,
                &ImageAsk {
                    to: to.as_deref(),
                    percent: *percent,
                    width: *width,
                    height: *height,
                    rotate: *rotate,
                    flip: flip.as_deref(),
                    quality: *quality,
                },
            ),
            Ask::Encode {
                file,
                to,
                from,
                newline,
            } => self.encode(&allowed, file, to, from.as_deref(), newline.as_deref()),
            Ask::Split { file, mb } => self.split(&allowed, file, *mb),
            Ask::Join { file } => self.join(&allowed, file),
            Ask::Extract {
                archive,
                into,
                replace,
            } => self.extract(&allowed, archive, into.as_deref(), *replace),
            Ask::Compress {
                output,
                sources,
                replace,
            } => self.compress(&allowed, output, sources, *replace),
            Ask::Mount { iso } => self.disc(&allowed, iso, false),
            Ask::Unmount { iso } => self.disc(&allowed, iso, true),
            Ask::Job { id, cancel } => self.job(&allowed, *id, *cancel),
            Ask::RemoteSites => self.remote_sites(),
            Ask::RemoteAdd {
                name,
                host,
                user,
                port,
                protocol,
                key,
                agent,
                start,
                direct,
            } => self.remote_add(&AddAsk {
                name,
                host,
                user,
                port: *port,
                protocol: protocol.as_deref(),
                key: key.as_deref(),
                agent: *agent,
                start: start.as_deref(),
                direct: *direct,
            }),
            Ask::RemoteList {
                connection,
                folder,
                offset,
            } => self.remote_list(connection, folder.as_deref(), *offset),
            Ask::RemoteDownload {
                connection,
                paths,
                into,
            } => self.remote_download(&allowed, connection, paths, into),
            Ask::RemoteUpload {
                connection,
                sources,
                into,
                replace,
            } => self.remote_upload(&allowed, connection, sources, into, *replace),
            Ask::RemoteRename {
                connection,
                path,
                name,
            } => self.remote_rename(connection, path, name),
            Ask::RemoteDelete { connection, paths } => self.remote_delete(connection, paths),
            Ask::RemoteMove {
                connection,
                paths,
                into,
                replace,
            } => self.remote_move(connection, paths, into, *replace),
        }
    }

    /// 等到期限、對方關掉或設定改了為止。
    pub(super) fn receive<T>(&self, from: &Receiver<T>) -> Option<T> {
        loop {
            match from.try_recv() {
                Ok(value) => return Some(value),
                Err(TryRecvError::Closed) => return None,
                Err(TryRecvError::Empty) => {}
            }
            if Instant::now() >= self.deadline || !self.shared.current(self.generation) {
                return None;
            }
            thread::sleep(POLL);
        }
    }

    fn state(&self, allowed: &Allowed) -> Answer {
        let (reply, raw) = async_channel::bounded(1);
        if self.shared.calls.try_send(AppCall::State(reply)).is_err() {
            return refuse(Refusal::Failed, NO_APP);
        }
        let Some(mut state): Option<State> = self.receive(&raw) else {
            return refuse(Refusal::Failed, NO_APP);
        };
        // 選取的項目整份回覆合計也只給 `MOST` 筆。
        let mut room = MOST;
        state.limit_selected(|_| {
            let fits = room > 0;
            room = room.saturating_sub(1);
            fits
        });
        for pane in state.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            filter(pane, allowed);
        }
        state.allowed = self
            .folders
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect();
        Answer::State(state)
    }

    fn list(&self, allowed: &Allowed, folder: &str) -> Answer {
        let Some(folder) = allowed.folder(folder) else {
            return not_allowed();
        };
        // 列完之前這個資料夾換不掉。
        let _pin = match guard::pin(&folder) {
            Ok(Some(pin)) => pin,
            Ok(None) => return not_allowed(),
            Err(failure) => {
                return refuse(Refusal::Failed, crate::error::from_io(&failure).message);
            }
        };
        let events = self.shared.backend.list(&Location::Folder(folder.clone()));
        let mut entries = Vec::new();
        loop {
            match self.receive(&events) {
                Some(ListEvent::Batch(batch)) => entries.extend(batch),
                Some(ListEvent::Slow) => {}
                Some(ListEvent::Done) => break,
                Some(ListEvent::Failed(failure)) => {
                    return refuse(Refusal::Failed, failure.message);
                }
                None => return timed_out(),
            }
        }
        entries.sort_by(|a, b| {
            let file = |e: &Entry| e.kind != EntryKind::Folder;
            (file(a), &a.sort_key).cmp(&(file(b), &b.sort_key))
        });
        let total = entries.len();
        let items: Vec<Item> = entries
            .iter()
            .take(MOST)
            .map(|entry| item(folder.join(&entry.name), entry))
            .collect();
        Answer::Items(Items {
            partial: total > items.len(),
            items,
            total,
            note: None,
        })
    }

    fn search(&self, allowed: &Allowed, text: &str, under: Option<&str>) -> Answer {
        if text.trim().is_empty() || text.chars().count() > LONGEST_SEARCH {
            return refuse(Refusal::BadRequest, "要找的文字是空的或太長。");
        }
        let scope = match under {
            Some(under) => allowed.folder(under).into_iter().collect(),
            None => allowed.roots.clone(),
        };
        // 空的範圍就是什麼都沒有，絕不能變成找全部。
        if scope.is_empty() {
            return not_allowed();
        }
        self.shared.search.wake();
        let reply = self.shared.search.find(Query {
            text: text.to_string(),
            scope: Scope::Under(scope.clone()),
            limit: MOST,
        });
        let found = match self.receive(&reply) {
            Some(Ok(found)) => found,
            Some(Err(failure)) => return refuse(Refusal::Failed, failure.message),
            None => return timed_out(),
        };
        let (items, dropped) = inside(&found.entries, &scope);
        let total = found.total.saturating_sub(dropped).max(items.len());
        Answer::Items(Items {
            partial: found.partial || total > items.len(),
            items,
            total,
            note: found.partial.then(|| INDEXING.to_owned()),
        })
    }

    fn open(&self, allowed: &Allowed, path: &str) -> Answer {
        let Some(real) = allowed.check(path) else {
            return not_allowed();
        };
        let (folder, select) = if real.folder {
            (real.path, None)
        } else {
            match real.path.parent() {
                Some(parent) => (parent.to_path_buf(), Some(real.path.clone())),
                None => return not_allowed(),
            }
        };
        if !self.shared.current(self.generation) {
            return not_allowed();
        }
        let (done, result) = async_channel::bounded(1);
        let call = AppCall::Open {
            folder: folder.clone(),
            select,
            done,
        };
        if self.shared.calls.try_send(call).is_err() {
            return refuse(Refusal::Failed, NO_APP);
        }
        match self.receive(&result) {
            Some(Ok(())) => Answer::Opened {
                folder: folder.to_string_lossy().into_owned(),
            },
            Some(Err(reason)) => refuse(Refusal::Failed, reason),
            None => refuse(Refusal::Failed, "檔案總管沒有回應，不確定有沒有切過去。"),
        }
    }
}

/// 畫面給的原始狀態 → 範圍內的部分；範圍外只留數量。
fn filter(pane: &mut StatePane, allowed: &Allowed) {
    // 遠端分頁給的是伺服器上的路徑，跟本機的白名單無關。
    if pane.remote.is_some() {
        pane.folder = None;
        return;
    }
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    pane.folder = pane
        .folder
        .take()
        .and_then(|folder| allowed.folder(&folder))
        .map(text);
    let selected = std::mem::take(&mut pane.selected);
    let count = selected.len();
    pane.selected = selected
        .iter()
        .filter_map(|path| allowed.name_of(path))
        .map(text)
        .collect();
    pane.selected_outside += count - pane.selected.len();
}

/// 不照單全收搜尋結果：所在資料夾現在的真正位置仍在範圍內才回。回傳丟掉幾個。
fn inside(entries: &[Entry], scope: &[PathBuf]) -> (Vec<Item>, usize) {
    let within = |path: &Path| scope.iter().any(|root| guard::within(path, root));
    let mut folders: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut items = Vec::new();
    for entry in entries.iter().take(MOST) {
        let path = &entry.location;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        if !within(path) {
            continue;
        }
        let real = folders.entry(parent.to_path_buf()).or_insert_with(|| {
            guard::resolve(parent)
                .filter(|real| real.folder && within(&real.path))
                .map(|real| real.path)
        });
        if let Some(folder) = real {
            items.push(item(folder.join(name), entry));
        }
    }
    let dropped = entries.len().min(MOST) - items.len();
    (items, dropped)
}

/// 連結只給名稱：不說指到哪、不給大小與日期。
fn item(path: PathBuf, entry: &Entry) -> Item {
    let link = entry.flags.link;
    let modified = entry
        .modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok());
    Item {
        path: path.to_string_lossy().into_owned(),
        folder: entry.kind == EntryKind::Folder,
        link,
        size: entry.size.filter(|_| !link),
        modified: modified.filter(|_| !link),
    }
}
