//! 每個指令（第二批工具在 `tools`）。每個都先過白名單，回覆裡不出現範圍外的任何東西。

use fm_core::t;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use async_channel::{Receiver, TryRecvError};
use fm_core::ai_job::StartupPlace;
use fm_core::api::{Entry, EntryKind, ListEvent, Location};
use fm_core::remote::{AiSwitches, Answer, AppCall, Ask, Item, Items, Refusal, State, StatePane};
use fm_core::search::{Query, Scope};

use super::extra::ImageAsk;
use super::guard::{self, Allowed};
use super::server::Shared;
use super::sites::AddAsk;
use crate::keep_out::{KeepOut, Place};

/// 一次最多回幾筆。
const MOST: usize = 500;
fn indexing() -> &'static str {
    t!(win_ai::indexing)
}
const LONGEST_SEARCH: usize = 1000;
const POLL: Duration = Duration::from_millis(2);

pub(super) fn no_app() -> &'static str {
    t!(win_ai::no_app)
}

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
    /// AI 給的共用編號。
    pub task: Option<&'a str>,
}

pub(super) fn refuse(code: Refusal, message: impl Into<String>) -> Answer {
    Answer::Error {
        code,
        message: message.into(),
    }
}

pub(super) fn not_allowed() -> Answer {
    refuse(Refusal::NotAllowed, t!(win_ai::not_allowed))
}

/// 這些東西（資料夾, 名稱；名稱還不知道就給 `None`）都可以讓 AI 寫嗎（見 [`crate::keep_out`]）。
/// 回傳其中要先問使用者的「啟動」資料夾位置。
#[allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則
pub(super) fn writable(
    targets: impl IntoIterator<Item = (PathBuf, Option<String>)>,
) -> Result<Vec<StartupPlace>, Answer> {
    let keep = KeepOut::new();
    let mut places: Vec<StartupPlace> = Vec::new();
    for (folder, name) in targets {
        let target = name.as_ref().map_or(folder.clone(), |n| folder.join(n));
        match keep.place(&target) {
            Place::Free => {}
            Place::Refused => return Err(refuse(Refusal::NotAllowed, t!(win_ai::keep_out))),
            Place::Startup { all_users } => {
                let at = places.iter().position(|p| p.folder == folder);
                let at = at.unwrap_or_else(|| {
                    places.push(StartupPlace {
                        folder,
                        names: Vec::new(),
                        all_users,
                    });
                    places.len() - 1
                });
                let names = &mut places[at].names;
                names.extend(name.filter(|n| !names.contains(n)));
            }
        }
    }
    Ok(places)
}

/// 要寫東西進去的資料夾：在允許的範圍內，或是「啟動」資料夾（要先問使用者，不必先加進
/// 允許清單）。讀取的範圍不因此變大。
pub(super) fn destination(allowed: &Allowed, folder: &str) -> Option<PathBuf> {
    allowed.folder(folder).or_else(|| {
        let path = guard::acceptable(folder)?;
        // 網路路徑光是開就會送出帳號資訊。
        if path.to_string_lossy().starts_with(r"\\") {
            return None;
        }
        let real = guard::resolve(&path)?;
        let startup = matches!(KeepOut::new().place(&real.path), Place::Startup { .. });
        (real.folder && startup).then_some(real.path)
    })
}

fn timed_out() -> Answer {
    refuse(Refusal::Busy, t!(win_ai::timed_out))
}

/// 紀錄上寫的那一行。
pub(super) fn describe(ask: &Ask) -> String {
    match ask {
        Ask::State => t!(win_ai::log_state).to_string(),
        Ask::List { folder } => t!(win_ai::log_list(folder)),
        Ask::Search { text, under: None } => t!(win_ai::log_search(text)),
        Ask::Search {
            text,
            under: Some(under),
        } => t!(win_ai::log_search_under(text, under)),
        Ask::Open { path } => t!(win_ai::log_open(path)),
        Ask::ArchiveList { archive, .. } => t!(win_ai::log_archive_list(archive)),
        Ask::Hash { path } => t!(win_ai::log_hash(path)),
        Ask::Compare { first, second, .. } => t!(win_ai::log_compare(first, second)),
        Ask::Duplicates { folder, .. } => t!(win_ai::log_duplicates(folder)),
        Ask::GitStatus { folder, .. } => t!(win_ai::log_git_status(folder)),
        Ask::WhoLocks { file } => t!(win_ai::log_who_locks(file)),
        Ask::Image { sources, .. } => t!(win_ai::log_image(sources)),
        Ask::Encode { file, to, .. } => t!(win_ai::log_encode(file, to)),
        Ask::Split { file, .. } => t!(win_ai::log_split(file)),
        Ask::Join { file } => t!(win_ai::log_join(file)),
        Ask::Extract {
            archive,
            into: None,
            ..
        } => t!(win_ai::log_extract(archive)),
        Ask::Extract {
            archive,
            into: Some(into),
            ..
        } => t!(win_ai::log_extract_into(archive, into)),
        Ask::Compress { output, .. } => t!(win_ai::log_compress(output)),
        Ask::Mount { iso } => t!(win_ai::log_mount(iso)),
        Ask::Unmount { iso } => t!(win_ai::log_unmount(iso)),
        Ask::Space { folder, .. } => t!(win_ai::log_space(folder)),
        Ask::Overview { folder } => t!(win_ai::log_overview(folder)),
        Ask::UndoList => t!(win_ai::log_undo_list).to_string(),
        Ask::ProposePlan { steps } => t!(win_ai::log_propose_plan(steps.len())),
        Ask::Undo { id } => t!(win_ai::log_undo(*id)),
        Ask::Job {
            id, cancel: false, ..
        } => t!(win_ai::log_job(*id)),
        Ask::Job {
            id, cancel: true, ..
        } => t!(win_ai::log_cancel_job(*id)),
        Ask::RemoteSites => t!(win_ai::log_remote_sites).to_string(),
        Ask::RemoteAdd {
            name,
            host,
            user,
            direct,
            ..
        } => t!(win_ai::log_remote_add(name, user, host, *direct)),
        Ask::RemoteList {
            connection, folder, ..
        } => t!(win_ai::log_remote_list(connection, folder.as_deref())),
        Ask::RemoteDownload {
            connection,
            paths,
            into,
        } => t!(win_ai::log_remote_download(connection, paths, into)),
        Ask::RemoteUpload {
            connection,
            sources,
            into,
            replace,
        } => t!(win_ai::log_remote_upload(
            connection, sources, into, *replace
        )),
        Ask::RemoteRename {
            connection,
            path,
            name,
        } => t!(win_ai::log_remote_rename(connection, path, name)),
        Ask::RemoteDelete { connection, paths } => {
            t!(win_ai::log_remote_delete(connection, paths))
        }
        Ask::RemoteMove {
            connection,
            paths,
            into,
            ..
        } => t!(win_ai::log_remote_move(connection, paths, into)),
        Ask::ProposeRename { items } => t!(win_ai::log_propose_rename(items.len())),
        Ask::ProposeMove { paths, into, .. } => t!(win_ai::log_propose_move(paths.len(), into)),
        Ask::ProposeTrash { paths } => t!(win_ai::log_propose_trash(paths.len())),
        // 紀錄上只寫主機與檔名。
        Ask::DownloadUrl { url, into } => {
            t!(win_ai::log_download_url(
                &fm_core::ai_log::url_target(url),
                into
            ))
        }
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
            Ask::Space { folder, limit } => self.space(&allowed, folder, *limit),
            Ask::Overview { folder } => self.overview(&allowed, folder),
            Ask::UndoList => self.undo_list(&allowed),
            Ask::Undo { id } => self.undo(&allowed, *id),
            Ask::ProposePlan { steps } => self.propose_plan(&allowed, steps),
            Ask::Job { id, cancel, .. } => self.job(&allowed, *id, *cancel, ask.waits().is_some()),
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
            Ask::ProposeRename { items } => self.propose_rename(&allowed, items),
            Ask::ProposeMove {
                paths,
                into,
                replace,
            } => self.propose_move(&allowed, paths, into, *replace),
            Ask::ProposeTrash { paths } => self.propose_trash(&allowed, paths),
            Ask::DownloadUrl { url, into } => self.download_url(&allowed, url, into),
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
            return refuse(Refusal::Failed, no_app());
        }
        let Some(mut state): Option<State> = self.receive(&raw) else {
            return refuse(Refusal::Failed, no_app());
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
            return refuse(Refusal::BadRequest, t!(win_ai::bad_search));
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
            note: found.partial.then(|| indexing().to_owned()),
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
            return refuse(Refusal::Failed, no_app());
        }
        match self.receive(&result) {
            Some(Ok(())) => Answer::Opened {
                folder: folder.to_string_lossy().into_owned(),
            },
            Some(Err(reason)) => refuse(Refusal::Failed, reason),
            None => refuse(Refusal::Failed, t!(win_ai::open_unsure)),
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
