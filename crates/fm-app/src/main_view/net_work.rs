//! 遠端的傳輸與改動：檢查 → 問使用者 → 動手 → 結果。
//!
//! 拖放（`drag` 分支）要接的是 `upload`、`download`、`remote_move`，
//! 來源用 `remote_selection`、目的地用 `remote_folder`。

use std::path::PathBuf;

use fm_core::api::Location;
use fm_core::fileops::{self, Report, ReportLine};
use fm_core::format::error_text;
use fm_core::net::{
    Clash, Command, Decision, FailKind, ItemReport, ItemState, Refused, RemoteKind, RemotePath,
    RemoteTarget, Work, WorkProgress, starts_moved_but, starts_uploaded_but, valid_name,
};
use fm_core::ops::{Choice, Conflict, Side};
use fm_core::{path, site};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Main;
use super::edit::Purpose;
use super::files::{Dialog, closing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Checking,
    /// 等使用者在視窗裡回答。
    Asking,
    Running,
}

pub struct Transfer {
    pub id: u64,
    pub site: String,
    pub title: SharedString,
    pub(crate) work: Work,
    /// 送出時所在的欄與位置；做完還在同一處才替使用者選取。
    pane: u64,
    location: Location,
    pub stage: Stage,
    pub progress: WorkProgress,
    pub cancelling: bool,
    pub paused: bool,
    /// 「編輯」的下載、上傳或查詢。
    pub(crate) edit: Option<Purpose>,
    /// 從「繼續」來的：還沒動手就失敗或取消時，「繼續」要留著。
    resumed: bool,
    /// 上次是直接上傳：「繼續」沒有半檔可接。
    from_start: bool,
}

impl Transfer {
    pub(crate) fn moves_files(&self) -> bool {
        matches!(
            self.work,
            Work::Upload { .. } | Work::Download { .. } | Work::Copy { .. }
        )
    }

    /// 只是問遠端那份現在的樣子：清單上不列。
    pub(crate) fn hidden(&self) -> bool {
        matches!(self.edit, Some(Purpose::Probe { .. }))
    }
}

/// 沒有全部成功時留在畫面上的內容。
pub struct NetReport {
    pub report: Report,
    /// 有做到一半的檔案：可以用同樣的內容再做一次。
    pub again: Option<(String, Work)>,
}

/// 程式內複製或剪下的遠端項目。
pub struct NetClip {
    pub site: String,
    pub items: Vec<RemoteTarget>,
    pub cut: bool,
    /// 那時 Windows 剪貼簿裡的檔案序號；之後變了代表使用者改複製了別的。
    pub(crate) windows: Option<u32>,
}

/// 傳輸與改動的對話框。
pub enum NetDialog {
    /// 有不能做的或要先知道的。
    Confirm {
        job: u64,
        ready: usize,
        refused: Vec<Refused>,
        warnings: Vec<String>,
        clashes: Vec<Clash>,
    },
    /// 永久刪除前一定問。
    Delete {
        job: u64,
        names: Vec<String>,
        folders: usize,
        refused: Vec<Refused>,
        warnings: Vec<String>,
    },
    Conflicts {
        job: u64,
        upload: bool,
        conflicts: Vec<Conflict>,
        choices: Vec<Choice>,
    },
    /// 「編輯」上傳前：遠端那份被改過（`changed`），或有要先知道的事。
    Edited {
        job: u64,
        name: String,
        changed: bool,
        /// 遠端現在有同名的（沒有＝被刪掉了）。
        clash: bool,
        warnings: Vec<String>,
    },
}

impl NetDialog {
    pub(crate) fn job(&self) -> u64 {
        match self {
            Self::Confirm { job, .. }
            | Self::Delete { job, .. }
            | Self::Conflicts { job, .. }
            | Self::Edited { job, .. } => *job,
        }
    }
}

/// 改名與新增資料夾的輸入框。
pub struct NameForm {
    pub site: String,
    pub(crate) rename: Option<RemoteTarget>,
    pub(crate) parent: RemotePath,
    pub input: Entity<InputState>,
    pub error: Option<SharedString>,
    _subscription: Subscription,
}

impl NameForm {
    pub(crate) fn is_rename(&self) -> bool {
        self.rename.is_some()
    }
}

/// 「要下載嗎」。
pub struct Fetch {
    pub site: String,
    pub items: Vec<RemoteTarget>,
    pub into: PathBuf,
}

fn name_of(path: &RemotePath) -> &str {
    path.name().unwrap_or("/")
}

fn what(items: &[RemoteTarget]) -> String {
    match items {
        [one] => fm_core::t!(app_remote::quoted(name_of(&one.path))),
        _ => fm_core::t!(app_remote::items_count(items.len())),
    }
}

fn local_what(items: &[PathBuf]) -> String {
    match items {
        [one] => fm_core::t!(app_remote::quoted(fileops::file_name(one))),
        _ => fm_core::t!(app_remote::items_count(items.len())),
    }
}

pub(super) fn describe(work: &Work) -> String {
    match work {
        Work::CreateFolder { name, .. } => fm_core::t!(app_remote::new_folder_named(&name)),
        Work::Rename { item, name } => {
            fm_core::t!(app_remote::rename_to(name_of(&item.path), &name))
        }
        Work::Move { items, into } => fm_core::t!(app_remote::move_to(what(items), &into)),
        Work::Delete { items } => fm_core::t!(app_remote::delete_what(what(items))),
        Work::Copy { items, into } => fm_core::t!(app_remote::copy_to(what(items), &into)),
        Work::Upload { items, into } => {
            fm_core::t!(app_remote::upload_to(local_what(items), &into))
        }
        Work::Download { items, into } => {
            fm_core::t!(app_remote::download_to(what(items), into.to_string_lossy()))
        }
    }
}

/// 做完的彙總。
/// 這件工作會寫到的遠端位置。
fn written(work: &Work) -> Vec<RemotePath> {
    match work {
        Work::Upload { items, into } => items
            .iter()
            .filter_map(|item| into.join(&item.file_name()?.to_string_lossy()))
            .collect(),
        Work::Rename { item, name } => item
            .path
            .parent()
            .and_then(|folder| folder.join(name))
            .into_iter()
            .collect(),
        Work::Move { items, into } | Work::Copy { items, into } => items
            .iter()
            .filter_map(|item| into.join(item.path.name()?))
            .collect(),
        _ => Vec::new(),
    }
}

/// 伺服器上哪些位置可能變了（下載不算）。
pub(crate) fn changed(work: &Work, items: &[ItemReport]) -> Vec<RemotePath> {
    if matches!(work, Work::Download { .. }) {
        return Vec::new();
    }
    let moves = matches!(
        work,
        Work::Rename { .. } | Work::Move { .. } | Work::Delete { .. }
    );
    let mut all = written(work);
    for item in items {
        if moves {
            all.extend(RemotePath::parse(&item.source));
        }
        if let ItemState::Done { now: Some(now) } = &item.state {
            all.extend(RemotePath::parse(now));
        }
    }
    all
}

fn done_line(work: &Work, done: u32) -> String {
    match work {
        Work::CreateFolder { .. } => fm_core::t!(app_remote::done_created(done)),
        Work::Rename { .. } => fm_core::t!(app_remote::done_renamed(done)),
        Work::Move { .. } => fm_core::t!(app_remote::done_moved(done)),
        Work::Delete { .. } => fm_core::t!(app_remote::done_deleted(done)),
        Work::Copy { .. } => fm_core::t!(app_remote::done_copied(done)),
        Work::Upload { .. } => fm_core::t!(app_remote::done_uploaded(done)),
        Work::Download { .. } => fm_core::t!(app_remote::done_downloaded(done)),
    }
}

fn side(facts: &fm_core::net::Facts) -> Side {
    Side {
        path: facts.path.clone().into(),
        folder: facts.folder,
        size: facts.size,
        modified: facts.modified.map(site::time),
    }
}

fn conflicts_of(clashes: Vec<Clash>) -> Vec<Conflict> {
    clashes
        .into_iter()
        .map(|c| Conflict {
            incoming: side(&c.incoming),
            existing: side(&c.existing),
            cannot_replace: c.cannot_replace,
        })
        .collect()
}

fn from_start_text() -> &'static str {
    fm_core::t!(app_remote::from_start)
}

/// 舊檔改了名、原檔不在了，或伺服器上可能留下暫存檔、不完整的檔案。
fn left_on_server(text: &str) -> bool {
    [".fmold", ".fmpart"]
        .into_iter()
        .chain(fm_core::either!(core_net::left_partial))
        .chain(fm_core::either!(core_net::check_server))
        .chain(fm_core::either!(core_net::original_gone))
        .any(|mark| text.contains(mark))
}

fn starts_with_any(text: &str, marks: [&str; 2]) -> bool {
    marks.iter().any(|mark| text.starts_with(mark))
}

fn line(path: impl Into<PathBuf>, text: impl Into<String>, uncertain: bool) -> ReportLine {
    ReportLine {
        path: path.into(),
        text: text.into(),
        uncertain,
    }
}

fn refused_lines(refused: &[Refused]) -> Vec<ReportLine> {
    refused
        .iter()
        .map(|r| line(&r.path, r.message.clone(), false))
        .collect()
}

impl Main {
    /// 上傳本機的檔案與資料夾。拖放直接呼叫這個。
    pub fn upload(
        &mut self,
        items: Vec<PathBuf>,
        at: String,
        into: RemotePath,
        cx: &mut Context<Self>,
    ) {
        // 遠端項目的鍵不是本機路徑。
        if items.iter().any(|p| site::is_key(p)) {
            return self.say(fm_core::t!(app_remote::two_servers), cx);
        }
        if !items.is_empty() {
            self.submit_work(at, Work::Upload { items, into }, cx);
        }
    }

    /// 下載到本機資料夾。拖放直接呼叫這個。
    pub fn download(
        &mut self,
        at: String,
        items: Vec<RemoteTarget>,
        into: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if site::is_key(&into) || into.as_os_str().is_empty() {
            return;
        }
        if !items.is_empty() {
            self.submit_work(at, Work::Download { items, into }, cx);
        }
    }

    /// 同一台主機內搬移。拖放直接呼叫這個。
    pub fn remote_move(
        &mut self,
        at: String,
        items: Vec<RemoteTarget>,
        into: RemotePath,
        cx: &mut Context<Self>,
    ) {
        // 放回原來的資料夾、放到自己底下：什麼都不做。
        let items: Vec<RemoteTarget> = items
            .into_iter()
            .filter(|i| i.path.parent().as_ref() != Some(&into) && !into.is_under(&i.path))
            .collect();
        if !items.is_empty() {
            self.submit_work(at, Work::Move { items, into }, cx);
        }
    }

    /// 這一欄選取的遠端項目。
    pub fn remote_selection(&self, pane: u64) -> Option<(String, Vec<RemoteTarget>)> {
        let at = self.remote_pane(pane)?;
        let listing = &self.ws.pane_by_id(pane)?.listing;
        let items: Vec<RemoteTarget> = listing
            .selected_entries()
            .filter_map(|e| e.remote.as_deref().cloned())
            .collect();
        Some((at, items))
    }

    pub(crate) fn submit_work(&mut self, at: String, work: Work, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        if self.closing_started() {
            return self.say(closing(), cx);
        }
        if self.net.jobs.iter().any(|j| j.site == at && j.work == work) {
            return self.say(fm_core::t!(app_remote::already_running), cx);
        }
        if !self.define(&at) {
            return self.say(fm_core::t!(app_remote::connection_gone), cx);
        }
        self.notice = None;
        self.net.live.insert(at.clone());
        let id = self.net.next_id();
        let pane = self.ws.pane();
        self.net.jobs.push(Transfer {
            id,
            site: at.clone(),
            title: describe(&work).into(),
            work: work.clone(),
            pane: pane.id,
            location: pane.location.clone(),
            stage: Stage::Checking,
            progress: WorkProgress::default(),
            cancelling: false,
            paused: false,
            edit: None,
            resumed: false,
            from_start: false,
        });
        self.net.send(Command::Prepare {
            id,
            site: at,
            work,
            by_ai: false,
            grant: Vec::new(),
            exact: Vec::new(),
        });
        cx.notify();
    }

    fn job(&self, id: u64) -> Option<&Transfer> {
        self.net.jobs.iter().find(|j| j.id == id)
    }

    fn drop_job(&mut self, id: u64) -> Option<Transfer> {
        let at = self.net.jobs.iter().position(|j| j.id == id)?;
        let job = self.net.jobs.remove(at);
        if matches!(job.work, Work::Download { .. }) {
            self.share_changes();
        }
        Some(job)
    }

    /// 放棄一個還沒動手的。
    pub(crate) fn abandon_job(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(job) = self.drop_job(id) {
            self.net.send(Command::Cancel { id });
            if let Some(purpose) = job.edit.clone() {
                self.edit_abandoned(purpose);
            }
            if job.resumed {
                self.keep_resumable(job, fm_core::t!(app_remote::cancelled_sentence));
            }
        }
        cx.notify();
    }

    /// 進度清單上的「取消」。
    /// 上傳、下載暫停或繼續。
    pub fn pause_transfer(&mut self, id: u64, paused: bool, cx: &mut Context<Self>) {
        if let Some(job) = self.net.jobs.iter_mut().find(|j| j.id == id) {
            job.paused = paused;
            self.net.send(Command::Pause { id, paused });
            cx.notify();
        }
    }

    pub fn cancel_transfer(&mut self, id: u64, cx: &mut Context<Self>) {
        match self.job(id).map(|j| j.stage) {
            Some(Stage::Running) => {
                self.net.send(Command::Cancel { id });
                if let Some(job) = self.net.jobs.iter_mut().find(|j| j.id == id) {
                    job.cancelling = true;
                }
            }
            Some(_) => self.abandon_job(id, cx),
            None => {}
        }
        cx.notify();
    }

    /// 傳的途中才發現不能改名、記進設定了：結果要講，也要講怎麼取消。
    pub(crate) fn say_no_rename(&mut self, name: &str, cx: &mut Context<Self>) {
        self.net.reports.push(NetReport {
            report: Report {
                title: fm_core::t!(app_remote::remembered_no_rename(&name)),
                lines: vec![line("", fm_core::t!(app_remote::remembered_hint), false)],
            },
            again: None,
        });
        cx.notify();
    }

    /// `Prepare` 失敗。回傳是哪個連線。
    pub(crate) fn transfer_failed(
        &mut self,
        id: u64,
        kind: FailKind,
        message: &str,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let job = self.drop_job(id)?;
        let site = job.site.clone();
        match job.edit.clone() {
            // 問不到遠端那份的樣子：副本照樣留著用，上傳時會當成改過、再問一次。
            Some(Purpose::Probe { edit, open }) => {
                self.probed(*edit, None, open, cx);
                return Some(site);
            }
            Some(purpose) => self.uploaded(purpose, false, cx),
            None => {}
        }
        if job.resumed {
            self.keep_resumable(job, message);
        } else if kind != FailKind::Cancelled {
            self.net.reports.push(NetReport {
                report: Report {
                    title: fm_core::t!(app_remote::nothing_done(&job.title)),
                    lines: vec![line("", message, false)],
                },
                again: None,
            });
        }
        cx.notify();
        Some(site)
    }

    /// 「繼續」會做什麼。
    fn resume_hint(from_start: bool) -> &'static str {
        if from_start {
            from_start_text()
        } else {
            fm_core::t!(app_remote::resume_partial)
        }
    }

    /// 「繼續」沒做成（例如伺服器還沒回來）：半檔還在，留著讓使用者再按一次。
    fn keep_resumable(&mut self, job: Transfer, message: &str) {
        self.net.reports.push(NetReport {
            report: Report {
                title: fm_core::t!(app_remote::not_resumed(&job.title)),
                lines: vec![
                    line("", message, false),
                    line("", Self::resume_hint(job.from_start), false),
                ],
            },
            again: Some((job.site, job.work)),
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepared(
        &mut self,
        id: u64,
        ready: usize,
        _bytes: u64,
        clashes: Vec<Clash>,
        refused: Vec<Refused>,
        warnings: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.net.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.stage = Stage::Asking;
        let (title, work) = (job.title.clone(), job.work.clone());
        match job.edit.clone() {
            Some(Purpose::Probe { edit, open }) => {
                self.drop_job(id);
                self.cancel_probe(id);
                return self.probed(*edit, clashes.first(), open, cx);
            }
            Some(Purpose::Upload { local, .. }) => {
                return self.upload_checked(id, &local, &clashes, &refused, warnings, window, cx);
            }
            _ => {}
        }
        if ready == 0 && clashes.is_empty() {
            self.drop_job(id);
            if !refused.is_empty() {
                self.net.reports.push(NetReport {
                    report: Report {
                        title: fm_core::t!(app_remote::nothing_done(&title)),
                        lines: refused_lines(&refused),
                    },
                    again: None,
                });
            }
            return;
        }
        let dialog = match &work {
            Work::Delete { items } => Some(NetDialog::Delete {
                job: id,
                names: items.iter().map(|i| name_of(&i.path).to_owned()).collect(),
                folders: items
                    .iter()
                    .filter(|i| i.kind == RemoteKind::Folder)
                    .count(),
                refused,
                warnings,
            }),
            // 改名與新增不提供取代。
            Work::Rename { .. } | Work::CreateFolder { .. } if !clashes.is_empty() => {
                self.drop_job(id);
                self.net.send(Command::Cancel { id });
                self.net.reports.push(NetReport {
                    report: Report {
                        title: fm_core::t!(app_remote::nothing_done(&title)),
                        lines: vec![line("", fm_core::t!(app_remote::name_exists), false)],
                    },
                    again: None,
                });
                return;
            }
            _ if !refused.is_empty() || !warnings.is_empty() => Some(NetDialog::Confirm {
                job: id,
                ready,
                refused,
                warnings,
                clashes,
            }),
            _ => return self.ask_clashes(id, clashes, window, cx),
        };
        if let Some(dialog) = dialog {
            self.show_dialog(Dialog::Net(Box::new(dialog)), window, cx);
        }
    }

    fn ask_clashes(
        &mut self,
        id: u64,
        clashes: Vec<Clash>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if clashes.is_empty() {
            return self.start_job(id, Vec::new(), cx);
        }
        let Some(job) = self.job(id) else {
            return;
        };
        let upload = !matches!(job.work, Work::Download { .. });
        let conflicts = conflicts_of(clashes);
        let choices = fileops::default_choices(&conflicts);
        let dialog = NetDialog::Conflicts {
            job: id,
            upload,
            conflicts,
            choices,
        };
        self.show_dialog(Dialog::Net(Box::new(dialog)), window, cx);
    }

    /// 傳輸視窗的「繼續」「永久刪除」。
    pub fn confirm_net(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Net(_))) {
            return;
        }
        let Some(Dialog::Net(dialog)) = self.end_dialog(window, cx) else {
            return;
        };
        if self.closing_started() {
            self.abandon_job(dialog.job(), cx);
            return self.say(closing(), cx);
        }
        match *dialog {
            NetDialog::Confirm { job, clashes, .. } => self.ask_clashes(job, clashes, window, cx),
            NetDialog::Delete { job, .. } => self.start_job(job, Vec::new(), cx),
            NetDialog::Edited { job, clash, .. } => self.send_upload(job, clash, cx),
            NetDialog::Conflicts { job, choices, .. } => {
                let decisions = choices
                    .into_iter()
                    .map(|c| match c {
                        Choice::Skip => Decision::Skip,
                        Choice::KeepBoth => Decision::KeepBoth,
                        Choice::Replace => Decision::Replace,
                    })
                    .collect();
                self.start_job(job, decisions, cx);
            }
        }
    }

    pub(crate) fn start_job(&mut self, id: u64, decisions: Vec<Decision>, cx: &mut Context<Self>) {
        let Some(job) = self.net.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.stage = Stage::Running;
        self.spring_transfer_started(id);
        let Some(job) = self.net.jobs.iter().find(|j| j.id == id) else {
            return;
        };
        if job.moves_files() {
            self.files.jobs_open = true;
        }
        self.share_changes();
        self.net.send(Command::Start { id, decisions });
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn transfer_finished(
        &mut self,
        id: u64,
        items: Vec<ItemReport>,
        cancelled: bool,
        resumable: bool,
        from_start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.drop_job(id) else {
            return;
        };
        // 被蓋掉、取代的遠端檔：大小與時間可能一模一樣，記著的預覽直接作廢。
        let written = written(&job.work);
        self.remote_preview_forget(&job.site, |p| written.iter().any(|w| p.is_under(w)));
        self.remote_changed(&job.site, &changed(&job.work, &items));
        if let Work::Download { into, .. } = &job.work {
            self.own_changed(vec![into.clone()], cx);
        }
        let mut lines = Vec::new();
        let (mut done, mut skipped) = (0, 0);
        for item in &items {
            match &item.state {
                ItemState::Done { .. } => done += 1,
                ItemState::Skipped => skipped += 1,
                ItemState::Failed { message, .. } => {
                    lines.push(line(&item.source, message.clone(), false))
                }
                ItemState::Uncertain { message } => lines.push(line(
                    &item.source,
                    fm_core::t!(app_remote::uncertain_result(&message)),
                    true,
                )),
            }
        }
        let ok = !cancelled && !items.is_empty() && done as usize == items.len();
        let links = job.progress.skipped_links;
        match job.edit.clone() {
            Some(Purpose::Fetch(edit)) if ok => {
                self.fetched(*edit, cx);
                return self.after_transfer(window, cx);
            }
            Some(purpose @ Purpose::Fetch(_)) => self.edit_abandoned(purpose),
            Some(purpose @ Purpose::Upload { .. }) => {
                self.uploaded(purpose, ok, cx);
                if ok {
                    self.reload_all(cx);
                    return self.after_transfer(window, cx);
                }
            }
            _ => {}
        }
        // 「編輯」的不給「繼續」：再按一次「編輯」或「上傳」就好。
        let resumable = resumable && job.edit.is_none();
        let again = resumable.then(|| (job.site.clone(), job.work.clone()));
        let left_behind = lines.iter().any(|l| left_on_server(&l.text));
        if lines.is_empty() && !resumable {
            let mut text = match (cancelled, done) {
                (true, 0) => fm_core::t!(app_remote::cancelled_head).to_owned(),
                (true, _) => fm_core::t!(app_remote::cancelled_after(done)),
                (false, _) => done_line(&job.work, done),
            };
            if skipped > 0 {
                text.push_str(&fm_core::t!(app_remote::skipped_tail(skipped)));
            }
            if links > 0 {
                text.push_str(&fm_core::t!(app_remote::links_skipped_tail(links)));
            }
            self.show_toast(text, None, cx);
        } else {
            let head = if cancelled {
                fm_core::t!(app_remote::cancelled_head)
            } else if lines
                .iter()
                .any(|l| starts_with_any(&l.text, fm_core::either!(app_remote::uncertain_mark)))
            {
                fm_core::t!(app_remote::uncertain_head)
            } else if lines.iter().all(|l| starts_uploaded_but(&l.text)) {
                if lines.iter().any(|l| l.text.contains(".fmold")) {
                    fm_core::t!(app_remote::backup_left)
                } else {
                    fm_core::t!(app_remote::temp_left)
                }
            } else if lines.iter().all(|l| starts_moved_but(&l.text)) {
                fm_core::t!(app_remote::moved_backup_left)
            } else {
                fm_core::t!(app_remote::not_all_done)
            };
            if resumable {
                lines.push(line("", Self::resume_hint(from_start), false));
            }
            self.net.reports.push(NetReport {
                report: Report {
                    title: fm_core::t!(app_remote::head_title(&head, &job.title)),
                    lines,
                },
                again,
            });
        }
        self.after_work(&job, &items, cx);
        self.shelf_transferred(id, &job.site, &items, cx);
        if let Work::Copy {
            items: sources,
            into,
        } = &job.work
        {
            let now = items.iter().filter_map(|item| match &item.state {
                ItemState::Done { now: Some(now) } => RemotePath::parse(now),
                _ => None,
            });
            let changed: Vec<RemotePath> = sources
                .iter()
                .filter_map(|s| into.join(s.path.name()?))
                .chain(now)
                .collect();
            self.reload_copied(&job.site, &changed, into, cx);
        } else {
            self.reload_all(cx);
        }
        if left_behind {
            self.stay_open();
        }
        self.after_transfer(window, cx);
    }

    fn after_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.running.is_empty() && self.net.jobs.is_empty() {
            self.files.jobs_open = false;
        }
        self.close_if_done(window, cx);
    }

    /// AI 的工作在伺服器上多留或少了東西：使用者也要看得到是哪一個。
    pub(crate) fn say_left_behind(
        &mut self,
        title: &str,
        items: &[ItemReport],
        cx: &mut Context<Self>,
    ) {
        let lines: Vec<ReportLine> = items
            .iter()
            .filter_map(|item| match &item.state {
                ItemState::Failed { message, .. } | ItemState::Uncertain { message }
                    if left_on_server(message) =>
                {
                    Some(line(&item.source, message.clone(), false))
                }
                _ => None,
            })
            .collect();
        if lines.is_empty() {
            return;
        }
        self.net.reports.push(NetReport {
            report: Report {
                title: fm_core::t!(app_remote::ai_not_all_done(
                    super::ai_jobs::prefix(),
                    &title
                )),
                lines,
            },
            again: None,
        });
        self.stay_open();
        cx.notify();
    }

    /// 正在關視窗的話先不關，讓使用者看得到檔名；再關一次才關。
    fn stay_open(&mut self) {
        self.net.closing = false;
        self.files.closing = false;
        self.files.stopping = false;
    }

    /// 看的資料夾被改名、搬走或刪掉就跟過去；新建與改名的選起來。
    fn after_work(&mut self, job: &Transfer, items: &[ItemReport], cx: &mut Context<Self>) {
        let done: Vec<(Option<RemotePath>, Option<RemotePath>)> = items
            .iter()
            .filter_map(|item| match &item.state {
                ItemState::Done { now } => Some((
                    RemotePath::parse(&item.source),
                    now.as_deref().and_then(RemotePath::parse),
                )),
                _ => None,
            })
            .collect();
        if matches!(
            job.work,
            Work::Rename { .. } | Work::Move { .. } | Work::Delete { .. }
        ) {
            self.follow_moved(&job.site, &done, cx);
        }
        if matches!(job.work, Work::Rename { .. } | Work::CreateFolder { .. }) {
            let keys: Vec<PathBuf> = done
                .iter()
                .filter_map(|(_, now)| now.as_ref())
                .map(|now| site::key(&job.site, now))
                .collect();
            if let Some(pane) = self.ws.pane_by_id_mut(job.pane)
                && pane.location == job.location
                && !keys.is_empty()
            {
                pane.reveal_later(keys);
            }
        }
    }

    /// 正在看的資料夾被改名、搬走或刪掉就跟過去。回傳換了位置的欄：清單清掉了，要重新列。
    pub(crate) fn follow_moved(
        &mut self,
        site: &str,
        done: &[(Option<RemotePath>, Option<RemotePath>)],
        cx: &mut Context<Self>,
    ) -> Vec<u64> {
        self.update_remote_results(site, done, cx);
        let mut followed = Vec::new();
        let ids: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .map(|p| p.id)
            .collect();
        for id in ids {
            let Some((at, folder)) = self.remote_folder(id) else {
                continue;
            };
            if at != site {
                continue;
            }
            let moved = done.iter().find_map(|(from, to)| {
                let from = from.as_ref()?;
                if !folder.is_under(from) {
                    return None;
                }
                match to {
                    Some(to) => {
                        let rest = &folder.as_str()[from.as_str().len()..];
                        RemotePath::parse(&format!("{to}{rest}"))
                    }
                    None => from.parent(),
                }
            });
            if moved.is_some() {
                self.leave_search(id, cx);
            }
            if let (Some(to), Some(pane)) = (moved, self.ws.pane_by_id_mut(id)) {
                pane.relocate(site::location(&at, Some(to)));
                followed.push(id);
            }
        }
        followed
    }

    /// 「繼續」：用同樣的內容再做一次。
    pub fn resume_report(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() || index >= self.net.reports.len() {
            return;
        }
        let report = self.net.reports.remove(index);
        if let Some((at, work)) = report.again.clone() {
            let jobs = self.net.jobs.len();
            self.submit_work(at, work, cx);
            if self.net.jobs.len() > jobs {
                if let Some(job) = self.net.jobs.last_mut() {
                    job.resumed = true;
                    job.from_start = report.report.lines.iter().any(|l| {
                        fm_core::either!(app_remote::from_start).contains(&l.text.as_str())
                    });
                }
            } else {
                // 這次沒送出去（例如一樣的動作還在做）：原本那則放回去。
                self.net.reports.insert(index, report);
            }
        }
        cx.notify();
    }

    pub fn close_net_report(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.net.reports.len() {
            self.net.reports.remove(index);
            cx.notify();
        }
    }

    pub fn choose_net_conflict(
        &mut self,
        index: Option<usize>,
        choice: Choice,
        cx: &mut Context<Self>,
    ) {
        let Some(Dialog::Net(dialog)) = &mut self.files.dialog else {
            return;
        };
        if let NetDialog::Conflicts {
            conflicts, choices, ..
        } = &mut **dialog
        {
            match index {
                Some(index) => fileops::choose(choices, conflicts, index, choice),
                None => fileops::choose_all(choices, conflicts, choice),
            }
            cx.notify();
        }
    }

    /// Delete 鍵與選單的「永久刪除」。先檢查，檢查完一定再問一次。
    pub(crate) fn delete_remote(&mut self, cx: &mut Context<Self>) {
        let Some((at, items)) = self.remote_selection(self.active_id()) else {
            return;
        };
        if self.ready_remote(&at, cx) && !items.is_empty() {
            self.submit_work(at, Work::Delete { items }, cx);
        }
    }

    /// 斷線時畫面上的清單只能看。
    pub(crate) fn ready_remote(&mut self, at: &str, cx: &mut Context<Self>) -> bool {
        if !self.net.live.contains(at) {
            self.say(fm_core::t!(app_remote::reconnect_first), cx);
            return false;
        }
        true
    }

    pub(crate) fn new_remote_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, parent)) = self.remote_folder(self.active_id()) else {
            return;
        };
        if !self.ready_remote(&at, cx) {
            return;
        }
        let names: Vec<_> = self.ws.pane().listing.all_names().cloned().collect();
        let name = fileops::free_folder_name(&names);
        self.show_name_form(at, None, parent, &name.to_string_lossy(), window, cx);
    }

    pub(crate) fn rename_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, parent)) = self.remote_folder(self.active_id()) else {
            return;
        };
        let Some((_, items)) = self.remote_selection(self.active_id()) else {
            return;
        };
        match &items[..] {
            [] => {}
            [item] => {
                if self.ready_remote(&at, cx) {
                    let old = name_of(&item.path).to_owned();
                    // 搜尋結果裡的項目不一定在目前這一層。
                    let parent = item.path.parent().unwrap_or(parent);
                    self.show_name_form(at, Some(item.clone()), parent, &old, window, cx);
                }
            }
            _ => self.say(fm_core::t!(app_remote::one_rename), cx),
        }
    }

    fn show_name_form(
        &mut self,
        at: String,
        rename: Option<RemoteTarget>,
        parent: RemotePath,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() {
            return;
        }
        if self.closing_started() {
            return self.say(closing(), cx);
        }
        let input = self.dialog_input(fm_core::t!(app_remote::name_label), value, window, cx);
        // Enter 由視窗接（`ui::net::name_card`）。
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(Dialog::RemoteName(form)) = &mut this.files.dialog
            {
                form.error = None;
                cx.notify();
            }
        });
        let folder = rename.as_ref().is_none_or(|r| r.kind == RemoteKind::Folder);
        let selected = 0..fileops::stem_len(value, folder);
        let form = NameForm {
            site: at,
            rename,
            parent,
            input: input.clone(),
            error: None,
            _subscription: subscription,
        };
        self.show_dialog(Dialog::RemoteName(Box::new(form)), window, cx);
        input.update(cx, |input, cx| {
            input.set_selected_range(selected, cx);
            input.focus(window, cx);
        });
    }

    pub fn confirm_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::RemoteName(form)) = &mut self.files.dialog else {
            return;
        };
        let name = form.input.read(cx).value().to_string();
        if !valid_name(&name) {
            form.error = Some(fm_core::t!(app_remote::bad_name).into());
            return cx.notify();
        }
        let unchanged = form
            .rename
            .as_ref()
            .is_some_and(|r| r.path.name() == Some(name.as_str()));
        let at = form.site.clone();
        let work = match form.rename.clone() {
            Some(item) => Work::Rename { item, name },
            None => Work::CreateFolder {
                parent: form.parent.clone(),
                name,
            },
        };
        self.end_dialog(window, cx);
        if !unchanged {
            self.submit_work(at, work, cx);
        }
    }

    /// 問要不要下載到「下載」資料夾。
    pub(crate) fn ask_fetch(
        &mut self,
        items: Vec<RemoteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.active_remote() else {
            return;
        };
        if items.is_empty() || self.files.dialog.is_some() || !self.ready_remote(&at, cx) {
            return;
        }
        let Some(into) = self.downloads_folder() else {
            return self.say(fm_core::t!(app_remote::no_downloads_folder), cx);
        };
        let fetch = Fetch {
            site: at,
            items,
            into,
        };
        self.show_dialog(Dialog::Fetch(Box::new(fetch)), window, cx);
    }

    pub fn confirm_fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Fetch(_))) {
            return;
        }
        if let Some(Dialog::Fetch(fetch)) = self.end_dialog(window, cx) {
            self.download(fetch.site, fetch.items, fetch.into, cx);
        }
    }

    /// Ctrl+C／Ctrl+X：只記在程式裡。
    pub(crate) fn copy_remote(&mut self, cut: bool, cx: &mut Context<Self>) {
        let Some((at, items)) = self.remote_selection(self.active_id()) else {
            return;
        };
        if items.is_empty() {
            return;
        }
        let count = items.len();
        self.net.clip = Some(NetClip {
            site: at,
            items,
            cut,
            windows: None,
        });
        self.files.cut = None;
        // 記下 Windows 剪貼簿現在的序號，之後才知道有沒有改複製別的。
        if let Some(ops) = &self.files.ops {
            let receiver = ops.clipboard();
            self.files.clip_task = Some(cx.spawn(async move |this, cx| {
                let Ok(result) = receiver.recv().await else {
                    return;
                };
                let _ = this.update(cx, |main, _| {
                    if let Some(clip) = &mut main.net.clip {
                        clip.windows = result.ok().flatten().map(|c| c.sequence);
                    }
                });
            }));
        }
        let text = if cut {
            fm_core::t!(app_remote::cut_count(count))
        } else {
            fm_core::t!(app_remote::copied_count(count))
        };
        self.say(text, cx);
    }

    /// Ctrl+V 貼到遠端資料夾：遠端來源是同主機搬移或複製；本機檔案是上傳。
    pub(crate) fn paste_to_remote(
        &mut self,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((at, into)) = self.remote_folder(pane) else {
            return;
        };
        if self.files.dialog.is_some() || !self.ready_remote(&at, cx) {
            return;
        }
        self.with_clipboard(window, cx, move |main, local, window, cx| {
            if let Some((items, cut)) = local {
                if cut {
                    main.say(fm_core::t!(app_remote::upload_copies), cx);
                }
                return main.upload(items, at, into, cx);
            }
            main.with_virtual(window, cx, move |main, found, _, cx| {
                let seen = main.net.clip.as_ref().and_then(|c| c.windows);
                match found {
                    Ok(Some((items, sequence, staged))) if seen != Some(sequence) => {
                        staged.keep();
                        main.upload(items, at, into, cx);
                    }
                    Err(error) => {
                        main.say(fm_core::t!(app_remote::not_pasted(error_text(&error))), cx)
                    }
                    _ => main.paste_remote_clip(at, into, cx),
                }
            });
        });
    }

    /// 程式內記著的遠端項目貼到遠端資料夾。
    fn paste_remote_clip(&mut self, at: String, into: RemotePath, cx: &mut Context<Self>) {
        let main = self;
        let Some(clip) = &main.net.clip else {
            return main.say(fm_core::t!(app_remote::clipboard_empty), cx);
        };
        if clip.site != at {
            return main.say(fm_core::t!(app_remote::two_servers), cx);
        }
        let items = clip.items.clone();
        // 複製的留著，可以再貼一次。
        if !clip.cut {
            return main.remote_copy(at, items, into, cx);
        }
        main.net.clip = None;
        main.remote_move(at, items, into, cx);
    }

    /// Ctrl+V 貼到本機資料夾、而程式內記著遠端項目。回傳是否由這裡處理。
    pub(crate) fn paste_from_remote(
        &mut self,
        pane: u64,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.net.clip.is_none() {
            return false;
        }
        self.with_clipboard(window, cx, move |main, local, window, cx| {
            // Windows 剪貼簿換了別的檔案：照平常貼。
            if local.is_some() {
                main.net.clip = None;
                return main.paste_into(pane, folder, window, cx);
            }
            main.with_virtual(window, cx, move |main, found, window, cx| {
                let seen = main.net.clip.as_ref().and_then(|c| c.windows);
                // 之後又複製了郵件附件：以最後一次複製的為準。
                if let Ok(Some((_, sequence, _))) = &found
                    && seen != Some(*sequence)
                {
                    main.net.clip = None;
                    return main.paste_into(pane, folder, window, cx);
                }
                let Some(clip) = &main.net.clip else {
                    return;
                };
                let (at, items, cut) = (clip.site.clone(), clip.items.clone(), clip.cut);
                if cut {
                    main.net.clip = None;
                    main.say(fm_core::t!(app_remote::download_copies), cx);
                }
                main.download(at, items, folder, cx);
            });
        });
        true
    }

    /// 讀 Windows 剪貼簿。`local` 是比程式內那份更新的本機檔案（路徑、是不是剪下）。
    fn with_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Main, Option<(Vec<PathBuf>, bool)>, &mut Window, &mut Context<Main>)
        + 'static,
    ) {
        let Some(ops) = self.files.ops.clone() else {
            return then(self, None, window, cx);
        };
        let receiver = ops.clipboard();
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                let seen = main.net.clip.as_ref().and_then(|c| c.windows);
                let has_own = main.net.clip.is_some();
                let local = match result {
                    Ok(Ok(Some(clip)))
                        if !clip.items.is_empty() && (!has_own || Some(clip.sequence) != seen) =>
                    {
                        let cut = clip.cut;
                        Some((clip.items.into_iter().map(|t| t.path).collect(), cut))
                    }
                    _ => None,
                };
                then(main, local, window, cx);
            });
        })
        .detach();
    }

    /// 同一台主機內複製。拖放直接呼叫這個。
    pub fn remote_copy(
        &mut self,
        at: String,
        items: Vec<RemoteTarget>,
        into: RemotePath,
        cx: &mut Context<Self>,
    ) {
        if !items.is_empty() {
            self.submit_work(at, Work::Copy { items, into }, cx);
        }
    }

    /// 「複製到另一欄」：同一台主機是複製，本機與遠端之間是上傳、下載。
    pub(crate) fn send_to_pane(
        &mut self,
        move_it: bool,
        items: Vec<RemoteTarget>,
        from: String,
        other: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some((at, into)) = self.remote_folder(other) {
            if at == from {
                if move_it {
                    self.remote_move(from, items, into, cx);
                } else {
                    self.remote_copy(from, items, into, cx);
                }
            }
        } else if !move_it
            && let Some(into) = self
                .ws
                .pane_by_id(other)
                .and_then(|p| path::folder(&p.location))
                .map(PathBuf::from)
        {
            self.download(from, items, into, cx);
        }
    }
}
