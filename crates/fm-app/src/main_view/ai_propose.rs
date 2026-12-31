//! AI 提議改名、搬移、丟回收筒，與要求下載網址：先列給使用者看，按確定才做。
//!
//! 視窗照其他 AI 視窗（剛跳出來按什麼都不算、預設是取消）。做事走使用者自己用的
//! 那一套：改名、搬移、回收筒走檔案動作（可以 Ctrl+Z），下載交給下載清單。

use fm_core::t;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus, StartupPlace};
use fm_core::archive::{Listing, NameEncoding};
use fm_core::download::{AiTarget, Command, Connections, Item, ItemState, NewDownload, Options};
use fm_core::ops::{Request, Target};
use fm_core::remote::{AiWork, Answer, Fetched, Problem, Propose, Proposed, Refusal};
use fm_core::rename_many::name_problem;
use gpui_kit::*;

use super::Main;
use super::ai_jobs::{AiOp, MOST, in_place};
use super::download_url::{check_url, host};
use super::files::Dialog;

/// 等這麼久沒回答就當作沒同意。
pub const PATIENCE: Duration = Duration::from_secs(600);

/// 開視窗時看到的樣子：按確定時不一樣就不做那一項。
pub(super) type Stamp = Option<(u64, Option<SystemTime>)>;

pub(super) fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let size = if meta.is_dir() { 0 } else { meta.len() };
    let modified = (!meta.is_dir()).then(|| meta.modified().ok()).flatten();
    Some((size, modified))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) enum What {
    Rename,
    Move {
        into: PathBuf,
        replace: bool,
    },
    Trash,
    Download {
        url: String,
        into: PathBuf,
    },
    /// 復原 AI 做的一件事：整件，不能只挑幾個。
    Undo {
        id: u64,
        label: String,
    },
    /// 只問能不能寫進「啟動」資料夾；允許了接著做原來的事。
    Startup {
        work: Box<AiWork>,
        /// 解壓縮要放進去的名稱（開工作時還不知道）。
        names: Option<Vec<String>>,
    },
}

pub(crate) struct AskRow {
    pub from: PathBuf,
    /// 改名的新名稱。
    pub name: Option<OsString>,
    pub checked: bool,
    /// 做不成（原因在 `note`），不能勾。
    pub blocked: bool,
    /// 按確定會取代目的地的這個檔。
    pub replaces: Option<PathBuf>,
    pub note: Option<String>,
    stamp: Stamp,
}

pub struct AiAsk {
    pub(crate) ticket: AiTicket,
    pub(crate) what: What,
    pub(crate) rows: Vec<AskRow>,
    pub(crate) scroll: ScrollHandle,
    _patience: Task<()>,
}

impl AiAsk {
    /// 要寫進「啟動」資料夾的地方；沒有就是空的。
    pub(crate) fn startup(&self) -> Vec<StartupPlace> {
        let mut places = self.ticket.startup();
        if let What::Startup {
            names: Some(names), ..
        } = &self.what
        {
            places.iter_mut().for_each(|p| p.names = names.clone());
        }
        places
    }

    pub(crate) fn job(&self) -> &Arc<AiJob> {
        &self.ticket.0
    }

    pub(crate) fn tool(&self) -> &'static str {
        self.ticket.0.tool
    }
}

/// 改名、搬移、丟回收筒做完要回給 AI 的帳。
#[derive(Clone)]
pub struct Report {
    pub approved: Vec<PathBuf>,
    pub failed: Vec<Problem>,
    pub unchecked: Vec<String>,
    /// 使用者在表上看到「會取代」的那些目的檔；其他同名一律另外取名。
    pub replaceable: Vec<PathBuf>,
}

impl Report {
    pub(crate) fn fail(&mut self, path: &Path, reason: impl Into<String>) {
        let name = text(path);
        if !self.failed.iter().any(|p| p.name == name) {
            self.failed.push(Problem {
                name,
                reason: reason.into(),
            });
        }
    }

    pub(crate) fn answer(
        &self,
        done: Vec<fm_core::remote::Changed>,
        notes: Vec<String>,
        cancelled: bool,
    ) -> Answer {
        let complete = !cancelled
            && self.failed.is_empty()
            && self.unchecked.is_empty()
            && done.len() == self.approved.len();
        Answer::Proposed(Proposed {
            done_total: done.len() as u64,
            failed_total: self.failed.len() as u64,
            unchecked_total: self.unchecked.len() as u64,
            done,
            failed: self.failed.iter().take(MOST).cloned().collect(),
            unchecked: self.unchecked.clone(),
            complete,
            notes,
        })
    }
}

/// 照現在的磁碟判斷勾著的每一項：做不成的、會取代的、要另外取名的。
fn judge(what: &What, rows: &mut [AskRow]) {
    // 復原做不做得成由引擎判斷。
    if matches!(what, What::Undo { .. }) {
        return;
    }
    // 做不成的那幾項不會讓出名稱：判到不再變為止。
    let mut staying = HashSet::new();
    loop {
        judge_once(what, rows, &staying);
        let stuck: HashSet<String> = rows
            .iter()
            .filter(|r| r.blocked)
            .map(|r| low(&r.from))
            .collect();
        if stuck.is_subset(&staying) {
            break;
        }
        staying.extend(stuck);
    }
    for row in rows {
        row.checked &= !row.blocked;
    }
}

fn low(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// 勾著要改名的項目裡，名稱繞一圈換回自己的（引擎做不了）。
fn swapping(rows: &[AskRow]) -> HashSet<String> {
    let next: HashMap<String, String> = rows
        .iter()
        .filter(|r| r.checked)
        .filter_map(|r| {
            let to = low(&r.from.with_file_name(r.name.as_ref()?));
            let from = low(&r.from);
            (from != to).then_some((from, to))
        })
        .collect();
    next.keys()
        .filter(|&start| {
            let mut at = start;
            for _ in 0..next.len() {
                match next.get(at) {
                    Some(to) if to == start => return true,
                    Some(to) => at = to,
                    None => break,
                }
            }
            false
        })
        .cloned()
        .collect()
}

fn judge_once(what: &What, rows: &mut [AskRow], staying: &HashSet<String>) {
    let leaving: HashSet<String> = rows
        .iter()
        .filter(|r| r.checked && r.name.as_deref() != r.from.file_name())
        .map(|r| low(&r.from))
        .filter(|from| !staying.contains(from))
        .collect();
    let swaps = match what {
        What::Rename => swapping(rows),
        _ => HashSet::new(),
    };
    let mut taken = HashSet::new();
    for row in rows.iter_mut() {
        row.replaces = None;
        row.note = None;
        row.blocked = false;
        let now = stamp(&row.from);
        let problem = if now.is_none() {
            Some(t!(app_ai::ask_gone))
        } else if now != row.stamp {
            Some(t!(app_ai::ask_changed))
        } else {
            None
        };
        if let Some(problem) = problem {
            row.blocked = true;
            row.note = Some(problem.into());
            continue;
        }
        match what {
            What::Rename => {
                let Some(name) = &row.name else { continue };
                let target = row.from.with_file_name(name);
                let own = low(&target) == low(&row.from);
                let why = if let Some(problem) = name_problem(name) {
                    Some(problem)
                } else if row.from.file_name() == Some(name) {
                    Some(t!(app_ai::ask_same_name).to_owned())
                } else if swaps.contains(&low(&row.from)) {
                    Some(t!(app_ai::ask_name_swap).to_owned())
                } else if !own && stamp(&target).is_some() && !leaving.contains(&low(&target)) {
                    Some(t!(app_ai::ask_name_taken).to_owned())
                } else if row.checked && !taken.insert(low(&target)) {
                    Some(t!(app_ai::ask_name_twice).to_owned())
                } else {
                    None
                };
                row.blocked = why.is_some();
                row.note = why;
            }
            What::Move { into, replace } => {
                let Some(name) = row.from.file_name() else {
                    continue;
                };
                if row.from.parent().is_some_and(|p| low(p) == low(into)) {
                    row.blocked = true;
                    row.note = Some(t!(app_ai::ask_already_there).into());
                    continue;
                }
                let target = into.join(name);
                let twice = row.checked && !taken.insert(low(&target));
                let existing = std::fs::symlink_metadata(&target).ok();
                if existing.is_none() && !twice {
                    continue;
                }
                let files = !row.from.is_dir() && existing.as_ref().is_some_and(|m| !m.is_dir());
                if *replace && files && !twice {
                    row.note = Some(t!(app_ai::ask_replaces).into());
                    row.replaces = Some(target);
                } else {
                    row.note = Some(t!(app_ai::ask_keep_both).into());
                }
            }
            What::Trash | What::Download { .. } | What::Undo { .. } | What::Startup { .. } => {}
        }
    }
}

/// `path` 是不是在其中一個資料夾裡（兩邊都是解析後的位置）。
pub(super) fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    let parts = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let path = parts(path);
    roots.iter().any(|root| {
        let real = std::fs::canonicalize(root).ok().map(|real| {
            let real = real.to_string_lossy().into_owned();
            match real.strip_prefix(r"\\?\UNC\") {
                Some(share) => PathBuf::from(format!(r"\\{share}")),
                None => PathBuf::from(real.strip_prefix(r"\\?\").unwrap_or(&real)),
            }
        });
        path.starts_with(&parts(real.as_deref().unwrap_or(root)))
    })
}

/// 直接放進資料夾時最上層會出現的名稱。
pub(super) fn top_names(listing: &Listing) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for entry in listing.entries.iter().filter(|e| e.problem.is_none()) {
        let top = entry.path.split('/').next().unwrap_or("");
        if !top.is_empty() && !names.iter().any(|n| n == top) {
            names.push(top.to_owned());
        }
    }
    names
}

/// 下載視窗上的檔名：網址最後一段。空的由伺服器決定。
pub(crate) fn url_file_name(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    rest.split_once('/')
        .and_then(|(_, path)| path.rsplit('/').next())
        .unwrap_or("")
}

impl Main {
    fn ai_patience(&self, job: u64, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update_in(cx, |main, window, cx| main.ai_ask_expired(job, window, cx));
        })
    }

    fn show_ai_ask(
        &mut self,
        ticket: AiTicket,
        what: What,
        mut rows: Vec<AskRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        judge(&what, &mut rows);
        ticket.set_status(JobStatus::WaitingUser);
        let patience = self.ai_patience(ticket.id, window, cx);
        let ask = AiAsk {
            ticket,
            what,
            rows,
            scroll: ScrollHandle::new(),
            _patience: patience,
        };
        self.show_dialog(Dialog::AiAsk(Box::new(ask)), window, cx);
    }

    pub(crate) fn ai_propose(
        &mut self,
        ticket: AiTicket,
        propose: Propose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.ops.is_none() {
            return ticket.fail(t!(app_ai::no_file_ops));
        }
        let row = |from: PathBuf, name: Option<OsString>| AskRow {
            stamp: stamp(&from),
            from,
            name,
            checked: true,
            blocked: false,
            replaces: None,
            note: None,
        };
        let (what, rows) = match propose {
            Propose::Rename(items) => (
                What::Rename,
                items
                    .into_iter()
                    .map(|(from, name)| row(from, Some(name)))
                    .collect(),
            ),
            Propose::Move {
                paths,
                into,
                replace,
            } => (
                What::Move { into, replace },
                paths.into_iter().map(|from| row(from, None)).collect(),
            ),
            Propose::Trash(paths) => (
                What::Trash,
                paths.into_iter().map(|from| row(from, None)).collect(),
            ),
        };
        self.show_ai_ask(ticket, what, rows, window, cx);
    }

    /// AI 要復原它做過的一件事：列出動到哪些，按確定才做。
    pub(crate) fn ai_ask_undo(
        &mut self,
        ticket: AiTicket,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self
            .files
            .undo
            .ai_list()
            .into_iter()
            .find(|(token, _)| token.id == id)
            .map(|(token, done)| (token.label.clone(), done.paths.clone()));
        let Some((label, paths)) = found else {
            return ticket.fail(t!(app_ai::no_longer_undoable));
        };
        let rows = paths
            .into_iter()
            .map(|from| AskRow {
                from,
                name: None,
                checked: true,
                blocked: false,
                replaces: None,
                note: None,
                stamp: None,
            })
            .collect();
        self.show_ai_ask(ticket, What::Undo { id, label }, rows, window, cx);
    }

    /// 使用者按了確定：走使用者自己按復原的那一套。
    fn ai_undo(&mut self, ticket: AiTicket, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let original = self.files.undo.ai_done(id).map(|done| done.job.clone());
        // 先確認做得成才拿紀錄。後面排著的詢問窗不擋（`ready` 開著視窗就回沒有）。
        let can = self.files.ops.is_some() && !self.closing_started();
        let (true, Some(original), Some((order, token))) = (
            can,
            original.clone(),
            original.and_then(|_| self.files.undo.take(id)),
        ) else {
            return ticket.fail(t!(app_ai::no_longer_undoable));
        };
        if self.must_wait_before_undo(order) {
            self.files.undo.push(order, token);
            return ticket.fail(fm_core::t!(app_list::files::wait_before_undo));
        }
        // 整個計畫的每一步共用紀錄裡的同一行：還有別步沒復原時，那一行不標成已復原。
        let others = self.files.undo.ai_list();
        if let Some(at) = original.logged.get()
            && !others.iter().any(|(_, d)| d.job.logged.get() == Some(at))
        {
            let _ = ticket.undoes.set(*at);
        }
        if let (Some(at), Some(step)) = (original.logged.get(), original.step) {
            let _ = ticket.undoes_step.set((*at, step));
        }
        let pane = self.active_id();
        let mut op = self.new_op(pane, Request::Undo(token.clone()));
        op.reveal = false;
        op.undo = Some((order, token));
        op.ai = Some(AiOp {
            ticket,
            replace: false,
            warnings: Vec::new(),
            report: None,
            blocked: Vec::new(),
            exact: None,
        });
        self.submit(op, window, cx);
    }

    pub(crate) fn ai_ask_download(
        &mut self,
        ticket: AiTicket,
        url: String,
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_download() {
            return ticket.fail(t!(app_ai::no_downloads));
        }
        if let Err(why) = check_url(&url) {
            return ticket.fail(why);
        }
        self.show_ai_ask(ticket, What::Download { url, into }, Vec::new(), window, cx);
    }

    /// 要寫進「啟動」資料夾的其他工具：列出要放什麼，按「允許這一次」才做。
    pub(crate) fn ai_ask_startup(
        &mut self,
        ticket: AiTicket,
        work: AiWork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let AiWork::Extract { archive, .. } = &work else {
            let what = What::Startup {
                work: Box::new(work),
                names: None,
            };
            return self.show_ai_ask(ticket, what, Vec::new(), window, cx);
        };
        // 解壓縮要先看裡面有什麼，視窗上才列得出來。
        let Some(archives) = self.archives.clone() else {
            return ticket.fail(t!(app_ai::startup_unlisted));
        };
        ticket.set_status(JobStatus::Running);
        let reply = archives.list(archive, Vec::new(), NameEncoding::Auto, false);
        cx.spawn_in(window, async move |this, cx| {
            let listed = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                if ticket.cancelled() {
                    return ticket.finish_cancelled(None);
                }
                let names = match listed {
                    // 要密碼、太大而沒列完：列不全就不能請使用者同意。
                    Ok(Ok(listing)) if listing.need.is_some() => Vec::new(),
                    Ok(Ok(listing)) => top_names(&listing),
                    Ok(Err(error)) => return ticket.fail(error.message),
                    Err(_) => Vec::new(),
                };
                if names.is_empty() {
                    return ticket.fail(t!(app_ai::startup_unlisted));
                }
                let what = What::Startup {
                    work: Box::new(work),
                    names: Some(names),
                };
                main.show_ai_ask(ticket, what, Vec::new(), window, cx);
            });
        })
        .detach();
    }

    /// 勾選或取消一項。
    pub fn toggle_ai_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Dialog::AiAsk(ask)) = &mut self.files.dialog else {
            return;
        };
        if matches!(ask.what, What::Undo { .. }) {
            return;
        }
        if let Some(row) = ask.rows.get_mut(index).filter(|r| !r.blocked) {
            row.checked = !row.checked;
            cx.notify();
        }
    }

    /// 一個都沒做：回給 AI 全部沒做與原因。
    fn ai_not_done(ask: AiAsk, note: Option<&str>) {
        let startup = !ask.ticket.startup().is_empty();
        if let What::Undo { label, .. } = &ask.what {
            return ask
                .ticket
                .finish_cancelled(Some(Answer::Undone(fm_core::remote::Undone {
                    what: label.clone(),
                    notes: note.map(str::to_owned).into_iter().collect(),
                    ..Default::default()
                })));
        }
        // 只是問能不能寫進「啟動」資料夾、或要下載：沒有逐項的帳可以回。
        if matches!(ask.what, What::Download { .. } | What::Startup { .. }) {
            let answer = note.filter(|_| startup).map(|note| {
                Answer::error(
                    Refusal::NotAllowed,
                    format!("{} {note}", t!(app_ai::startup_not_allowed)),
                )
            });
            return ask.ticket.finish_cancelled(answer);
        }
        let report = Report {
            approved: Vec::new(),
            failed: Vec::new(),
            unchecked: ask.rows.iter().map(|r| text(&r.from)).collect(),
            replaceable: Vec::new(),
        };
        let notes = startup
            .then(|| t!(app_ai::startup_not_allowed).to_owned())
            .into_iter()
            .chain(note.map(str::to_owned))
            .collect();
        ask.ticket
            .finish_cancelled(Some(report.answer(Vec::new(), notes, true)));
    }

    fn ai_ask_expired(&mut self, job: u64, window: &mut Window, cx: &mut Context<Self>) {
        let is = |d: &Dialog| matches!(d, Dialog::AiAsk(ask) if ask.ticket.id == job);
        let ended = if self.files.dialog.as_ref().is_some_and(is) {
            self.end_dialog(window, cx)
        } else {
            let at = self.files.waiting.iter().position(is);
            at.and_then(|at| self.files.waiting.remove(at))
        };
        if let Some(Dialog::AiAsk(ask)) = ended {
            Self::ai_not_done(*ask, Some(t!(app_ai::ask_timed_out)));
            self.say(t!(app_ai::ask_expired), cx);
        }
    }

    /// 開著的期間設定收緊了：現在不准的回原因。
    fn ai_ask_refusal(&self, ask: &AiAsk) -> Option<String> {
        let remote = &self.settings.remote;
        if !remote.enabled {
            return Some(t!(app_ai::ai_turned_off).to_owned());
        }
        if let Some(why) = remote.allow.refusal(ask.tool()) {
            return Some(why);
        }
        (!ask
            .ticket
            .paths
            .iter()
            .all(|path| inside(path, &remote.folders)))
        .then(|| t!(app_ai::ask_folder_removed).to_owned())
    }

    /// 「確定」或「取消」。
    pub fn answer_ai_ask(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::AiAsk(ask)) = &self.files.dialog else {
            return;
        };
        // 一項都沒勾：「確定」按不下去。
        if yes && !ask.rows.is_empty() && !ask.rows.iter().any(|r| r.checked) {
            return;
        }
        let Some(Dialog::AiAsk(ask)) = self.end_dialog(window, cx) else {
            return;
        };
        let ask = *ask;
        if ask.ticket.cancelled() {
            return Self::ai_not_done(ask, None);
        }
        if !yes {
            return Self::ai_not_done(ask, Some(t!(app_ai::ask_declined)));
        }
        // 別的視窗可能剛關掉開關或移掉資料夾。
        self.reload_ai(cx);
        if let Some(why) = self.ai_ask_refusal(&ask) {
            return ask.ticket.fail(why);
        }
        // 路上的資料夾在視窗開著的時候被換成連結了。
        let places = ask.startup();
        let mut involved = ask
            .ticket
            .paths
            .iter()
            .chain(places.iter().map(|p| &p.folder));
        if !involved.all(|path| in_place(path)) {
            return ask.ticket.fail(t!(app_ai::moved_before_start));
        }
        ask.ticket.confirm();
        if !places.is_empty() {
            let names = match &ask.what {
                What::Startup { names, .. } => names.clone(),
                _ => None,
            };
            ask.ticket.allow_startup(names);
        }
        match ask.what {
            What::Startup { work, .. } => self.ai_work(ask.ticket, *work, window, cx),
            What::Download { url, into } => self.ai_fetch(ask.ticket, url, into, cx),
            What::Undo { id, .. } => self.ai_undo(ask.ticket, id, window, cx),
            what => self.ai_apply(ask.ticket, what, ask.rows, window, cx),
        }
    }

    fn ai_apply(
        &mut self,
        ticket: AiTicket,
        what: What,
        mut rows: Vec<AskRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 使用者勾著的，照現在的磁碟再判一次。
        let wanted: Vec<bool> = rows.iter().map(|r| r.checked).collect();
        let unticked: Vec<bool> = rows.iter().map(|r| !r.checked && !r.blocked).collect();
        let shown: Vec<Option<PathBuf>> = rows.iter().map(|r| r.replaces.clone()).collect();
        judge(&what, &mut rows);
        let mut report = Report {
            approved: Vec::new(),
            failed: Vec::new(),
            unchecked: Vec::new(),
            replaceable: Vec::new(),
        };
        let mut items = Vec::new();
        let mut names = Vec::new();
        let ticks = wanted.into_iter().zip(unticked);
        for ((row, (wanted, unticked)), shown) in rows.into_iter().zip(ticks).zip(shown) {
            if row.blocked && !unticked {
                report.fail(&row.from, row.note.unwrap_or_default());
            } else if !wanted {
                report.unchecked.push(text(&row.from));
            } else {
                // 表上沒寫會取代的，後來才出現同名也不取代。
                report
                    .replaceable
                    .extend(row.replaces.filter(|r| shown.as_ref() == Some(r)));
                report.approved.push(row.from.clone());
                names.extend(row.name);
                items.push(Target {
                    path: row.from,
                    id: None,
                });
            }
        }
        if items.is_empty() {
            return ticket.finish(report.answer(Vec::new(), Vec::new(), false));
        }
        let (request, replace) = match what {
            What::Rename => (Request::RenameMany { items, names }, false),
            What::Move { into, replace } => (Request::Move { items, into }, replace),
            What::Trash => (Request::Recycle { items }, false),
            What::Download { .. } | What::Undo { .. } | What::Startup { .. } => return,
        };
        let pane = self.active_id();
        let mut op = self.new_op(pane, request);
        op.reveal = false;
        op.ai = Some(AiOp {
            blocked: Vec::new(),
            exact: None,
            ticket,
            replace,
            warnings: Vec::new(),
            report: Some(Box::new(report)),
        });
        self.submit(op, window, cx);
    }

    fn ai_fetch(&mut self, ticket: AiTicket, url: String, into: PathBuf, cx: &mut Context<Self>) {
        if let Some(why) = self.loads.backend.as_ref().and_then(|d| d.blocked()) {
            return ticket.fail(why);
        }
        let id = self.next_download_id();
        ticket.set_status(JobStatus::Running);
        // 引擎寫入前照這份再核對；放進「啟動」資料夾的一定用視窗上列的檔名。
        let ai = AiTarget {
            folder: into.clone(),
            startup: ticket.grant(),
        };
        self.ai.fetches.push((id.clone(), ticket));
        self.loads.open = true;
        self.loads.trouble = None;
        self.say(t!(app_ai::fetch_started(host(&url))), cx);
        self.download_command(
            Command::Start(NewDownload {
                id,
                url,
                folder: into,
                connections: Connections::Auto,
                sha256: None,
                options: Options::default(),
                ai: Some(ai),
            }),
            cx,
        );
    }

    /// 下載清單的消息寫回 AI 的工作。
    pub(crate) fn ai_fetch_item(&mut self, item: &Item) {
        let Some(at) = self.ai.fetches.iter().position(|(id, _)| *id == item.id) else {
            return;
        };
        let ticket = &self.ai.fetches[at].1;
        ticket.progress(JobProgress {
            items_done: 0,
            items_total: 1,
            bytes_done: item.done,
            bytes_total: item.total.unwrap_or(0),
        });
        let paused = matches!(item.state, ItemState::Paused);
        ticket.set_note(paused.then(|| t!(app_ai::fetch_paused).to_owned()));
        match &item.state {
            ItemState::Paused => return ticket.set_status(JobStatus::WaitingUser),
            ItemState::Done => {
                let file = item.file.as_deref().map(text).unwrap_or_default();
                ticket.finish(Answer::Fetched(Fetched {
                    file,
                    size: item.done,
                }));
            }
            ItemState::Failed { message } => ticket.fail(message.clone()),
            ItemState::Changed | ItemState::Unsure | ItemState::WebPage => {
                return ticket.set_status(JobStatus::WaitingUser);
            }
            _ => return ticket.set_status(JobStatus::Running),
        }
        self.ai.fetches.remove(at);
    }

    /// 關檔案總管時還沒下載完的：項目留在下載清單，告訴 AI 還沒完。
    pub(crate) fn ai_fetch_closing(&mut self) {
        for (_, ticket) in std::mem::take(&mut self.ai.fetches) {
            ticket.fail(t!(app_ai::fetch_left_in_list));
        }
    }

    pub(crate) fn ai_fetch_removed(&mut self, id: &str) {
        self.ai.fetches.retain(|(known, _)| known != id);
    }

    /// AI 取消（或開關被關掉）的下載停掉。回傳還有沒有在下載的。
    pub(crate) fn ai_fetch_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped: Vec<String> = self
            .ai
            .fetches
            .iter()
            .filter(|(_, ticket)| ticket.cancelled())
            .map(|(id, _)| id.clone())
            .collect();
        for id in stopped {
            self.ai_fetch_removed(&id);
            self.download_command(Command::Cancel { id }, cx);
        }
        !self.ai.fetches.is_empty()
    }
}
