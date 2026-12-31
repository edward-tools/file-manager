//! AI 要求的工作：解壓、壓縮走跟使用者一樣的 `Op`；掛載、退出、看內容、雜湊、比對
//! 列在同一條工作列。進度與結果寫回 [`AiJob`]，由管道伺服器回給 AI。
//!
//! 密碼只在這個視窗裡輸入，不進任何回覆與紀錄。

use fm_core::t;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus};
use fm_core::archive::ExtractMode;
use fm_core::archive::{Compress, Extract, Level, Secret};
use fm_core::fileops::AiDone;
use fm_core::format::error_text;
use fm_core::ops::{Choice, Exact, ItemResult, Outcome, Plan, Request, Target, UndoToken};
use fm_core::remote::{
    AiWork, Answer, Changed, Compressed, Disc, Extracted, Made, Problem, Refusal, UndoEntry,
    UndoItem, Undone,
};
use fm_core::tools::{Make, join_verified};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Main;
use super::ai_propose::Report;
use super::files::Dialog;
use super::jobs::{JobState, Op};

/// 多久看一次取消與進度。
const TICK: Duration = Duration::from_millis(200);
/// 做超過這麼久才列在工作列（跟使用者的工作一樣）。
const SHOW_AFTER: Duration = Duration::from_secs(1);
/// 回覆裡最多列幾個輸出、幾個沒做成的、幾句注意事項。
pub(crate) const MOST: usize = 100;
pub(crate) const MOST_NOTES: usize = 10;

pub fn prefix() -> &'static str {
    fm_core::t!(shared::ai_prefix)
}

/// 一個由 AI 開的解壓或壓縮。丟掉（使用者在對話框按取消……）就是取消。
pub(crate) struct AiOp {
    pub ticket: AiTicket,
    pub replace: bool,
    /// 開始前的注意事項，放進結果。
    pub warnings: Vec<String>,
    /// 使用者在對照表按了確定的改名、搬移、丟回收筒：算他自己的動作（可以 Ctrl+Z），
    /// 做完照這本帳回給 AI。
    pub report: Option<Box<Report>>,
    /// 檢查時就知道做不成的（復原：逐項回原因）。
    pub blocked: Vec<Problem>,
    /// 整個計畫的一步：確切要放到哪裡。單獨做的是 `None`。
    pub exact: Option<Exact>,
}

impl AiOp {
    /// 這個工作是不是純粹 AI 的（使用者沒有逐項確認過）。
    pub(crate) fn unattended(&self) -> bool {
        self.report.is_none()
    }
}

/// 不走 `Op` 的工作。
pub struct AiRow {
    pub job: Arc<AiJob>,
    since: Instant,
}

impl AiRow {
    pub fn shown(&self) -> bool {
        !self.job.finished()
            && (self.since.elapsed() >= SHOW_AFTER || self.job.status() == JobStatus::WaitingUser)
    }
}

/// 看內容要密碼。
pub struct AiPasswordForm {
    pub job: Arc<AiJob>,
    pub name: String,
    pub wrong: bool,
    reply: async_channel::Sender<Secret>,
    pub input: Entity<InputState>,
    _typed: Subscription,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Dialog {
    /// 這個對話框是替哪個 AI 工作問的。
    pub(crate) fn ai_job(&self) -> Option<&Arc<AiJob>> {
        let op = match self {
            Dialog::Confirm { op, .. } | Dialog::Conflicts { op, .. } => op,
            Dialog::Password(form) => &form.op,
            Dialog::Large(form) => &form.op,
            Dialog::AiPassword(form) => return Some(&form.job),
            Dialog::AiAsk(ask) => return Some(ask.job()),
            Dialog::AiPlan(ask) => return Some(ask.job()),
            _ => return None,
        };
        op.ai.as_ref().map(|ai| &ai.ticket.0)
    }
}

impl Main {
    pub(crate) fn ai_work(
        &mut self,
        ticket: AiTicket,
        work: AiWork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ticket.cancelled() {
            return;
        }
        if self.files.stopping || self.closing_started() {
            return ticket.fail(t!(app_ai::closing));
        }
        self.ai_watch_ticks(window, cx);
        // 要寫進「啟動」資料夾：先問。提議與下載本來就有視窗，警告寫在那一個上面。
        let own_window = matches!(
            work,
            AiWork::Propose(_) | AiWork::DownloadUrl { .. } | AiWork::Plan { .. }
        );
        if !own_window && !ticket.startup().is_empty() && !ticket.startup_allowed() {
            return self.ai_ask_startup(ticket, work, window, cx);
        }
        match work {
            AiWork::Plan { plan, extra } => self.ai_ask_plan(ticket, *plan, extra, window, cx),
            AiWork::Undo { id } => self.ai_ask_undo(ticket, id, window, cx),
            AiWork::Extract {
                archive,
                into,
                replace,
            } => {
                let mut extract = Extract::new(archive, into);
                // 放進「啟動」資料夾的直接放，名稱才會跟視窗上列的一樣。
                if !ticket.startup().is_empty() {
                    extract.mode = ExtractMode::Here;
                }
                let request = Request::Extract(extract);
                self.ai_submit(ticket, request, replace, window, cx);
            }
            AiWork::Compress {
                sources,
                into,
                name,
                format,
                replace,
            } => {
                let items = sources
                    .into_iter()
                    .map(|path| Target { path, id: None })
                    .collect();
                let request = Request::Compress(Compress {
                    items,
                    into,
                    name,
                    format,
                    level: Level::Normal,
                    password: None,
                    replace,
                });
                self.ai_submit(ticket, request, replace, window, cx);
            }
            AiWork::Mount { iso } => self.ai_mount(ticket, iso, window, cx),
            AiWork::Unmount { iso } => self.ai_unmount(ticket, iso, window, cx),
            AiWork::Make(make) => self.ai_submit(ticket, Request::Make(make), false, window, cx),
            AiWork::Propose(propose) => self.ai_propose(ticket, propose, window, cx),
            AiWork::DownloadUrl { url, into } => {
                self.ai_ask_download(ticket, url, into, window, cx);
            }
            work @ (AiWork::RemoteList { .. }
            | AiWork::RemoteDownload { .. }
            | AiWork::RemoteUpload { .. }
            | AiWork::RemoteRename { .. }
            | AiWork::RemoteDelete { .. }
            | AiWork::RemoteMove { .. }) => self.ai_remote(ticket, work, window, cx),
        }
    }

    fn ai_submit(
        &mut self,
        ticket: AiTicket,
        request: Request,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.ops.is_none() {
            return ticket.fail(t!(app_ai::no_file_ops));
        }
        let pane = self.active_id();
        let mut op = self.new_op(pane, request);
        // 不動使用者的選取與捲動位置。
        op.reveal = false;
        op.ai = Some(AiOp {
            blocked: Vec::new(),
            ticket,
            replace,
            warnings: Vec::new(),
            report: None,
            exact: None,
        });
        self.submit(op, window, cx);
    }

    /// 這個工作不走 `Op`：列在工作列。
    pub(crate) fn ai_row(&mut self, job: Arc<AiJob>, window: &mut Window, cx: &mut Context<Self>) {
        self.ai.rows.retain(|row| !row.job.finished());
        self.ai.rows.push(AiRow {
            job,
            since: Instant::now(),
        });
        self.ai_watch_ticks(window, cx);
        cx.notify();
    }

    pub fn cancel_ai_job(&mut self, id: u64, cx: &mut Context<Self>) {
        self.cancel_ai_transfer(id);
        cx.notify();
        if let Some(row) = self.ai.rows.iter().find(|row| row.job.id == id) {
            row.job.cancel();
            cx.notify();
        }
    }

    fn ai_mount(
        &mut self,
        ticket: AiTicket,
        iso: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(discs) = self.discs.clone() else {
            return ticket.fail(t!(app_ai::no_mount));
        };
        if !in_place(&iso) {
            return ticket.fail(moved());
        }
        self.ai.rows.push(AiRow {
            job: ticket.0.clone(),
            since: Instant::now(),
        });
        let job = ticket.0.clone();
        let reply = discs.mount_unless(&iso, Box::new(move || job.cancelled()));
        // 跟使用者按的一樣：關視窗時等它一下。
        self.disc_pending += 1;
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                match result {
                    // 掛上去了就照實說，就算中途按過取消（光碟已經在了）。
                    Ok(Ok(root)) => {
                        main.ai.discs.retain(|(old, _)| *old != iso);
                        main.ai.discs.push((iso.clone(), root.clone()));
                        main.drives_changed(0, cx);
                        let what = t!(app_ai::mounted(
                            prefix(),
                            &fm_core::fileops::file_name(&iso),
                            text(&root).trim_end_matches('\\')
                        ));
                        main.say(what, cx);
                        ticket.finish(Answer::Mounted(Disc {
                            iso: text(&iso),
                            drive: text(&root),
                        }));
                    }
                    // 還沒掛就取消了。
                    Ok(Err(error))
                        if fm_core::either!(archive::disc_stopped)
                            .contains(&error.message.as_str()) =>
                    {
                        ticket.finish_cancelled(None);
                    }
                    Ok(Err(error)) => ticket.fail(t!(app_ai::not_mounted(&error_text(&error)))),
                    Err(_) => ticket.fail(t!(app_ai::mount_interrupted)),
                }
                main.disc_pending -= 1;
                main.close_if_done(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn ai_unmount(
        &mut self,
        ticket: AiTicket,
        iso: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.discs.is_none() {
            return ticket.fail(t!(app_ai::no_eject));
        }
        self.ai.rows.push(AiRow {
            job: ticket.0.clone(),
            since: Instant::now(),
        });
        self.eject(iso, Some(ticket), window, cx);
    }

    /// 退出的結果回給 AI。`drive` 是引擎說要退的磁碟。
    pub(crate) fn ai_ejected(
        &mut self,
        ticket: Option<AiTicket>,
        target: &Path,
        drive: Option<&Path>,
        error: Option<String>,
    ) {
        if error.is_none() {
            self.ai
                .discs
                .retain(|(iso, root)| iso != target && root != target && Some(&**root) != drive);
        }
        let Some(ticket) = ticket else {
            return;
        };
        match error {
            // 還沒退就取消了。
            Some(why)
                if ticket.cancelled()
                    && fm_core::either!(archive::disc_stopped)
                        .iter()
                        .any(|s| why.contains(s)) =>
            {
                ticket.finish_cancelled(None);
            }
            Some(why) => ticket.fail(t!(app_ai::not_ejected(&why))),
            None => ticket.finish(Answer::Unmounted(Disc {
                iso: text(target),
                drive: drive.map(text).unwrap_or_default(),
            })),
        }
    }

    pub(crate) fn ai_ask_password(
        &mut self,
        job: Arc<AiJob>,
        name: String,
        wrong: bool,
        reply: async_channel::Sender<Secret>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.secret_input(t!(app_ai::password), window, cx);
        let typed = cx.subscribe_in(&input, window, |m, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                m.confirm_ai_password(w, cx);
            }
        });
        let form = AiPasswordForm {
            job,
            name,
            wrong,
            reply,
            input,
            _typed: typed,
        };
        self.show_dialog(Dialog::AiPassword(Box::new(form)), window, cx);
    }

    pub fn confirm_ai_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::AiPassword(form)) = &self.files.dialog else {
            return;
        };
        if form.input.read(cx).value().is_empty() {
            return;
        }
        let Some(Dialog::AiPassword(form)) = self.end_dialog(window, cx) else {
            return;
        };
        let secret = Self::take_secret(&form.input, window, cx);
        let _ = form.reply.try_send(secret);
    }

    /// 檢查完了。AI 的工作不問同名與部分擋下：照它給的旗標做，沒做的寫在結果裡。
    pub(crate) fn ai_planned(&mut self, op: &mut Op, plan: &Plan) -> AiNext {
        let Some(ai) = &mut op.ai else {
            return AiNext::Ask;
        };
        ai.warnings = plan.warnings.clone();
        ai.blocked = plan
            .blocked
            .iter()
            .take(MOST)
            .map(|b| Problem {
                name: text(&b.path),
                reason: error_text(&b.error),
            })
            .collect();
        // 復原會永久拿掉東西之類的，照使用者自己按復原一樣再看一次。
        if matches!(op.request, Request::Undo(_)) && !plan.warnings.is_empty() {
            ai.ticket.set_status(JobStatus::WaitingUser);
            return AiNext::Ask;
        }
        // 排隊、等密碼的期間，核對過的位置被換成連結了。
        if !still_in_place(&op.request) {
            ai.ticket.fail(moved());
            return AiNext::Stop;
        }
        if let Some(report) = &mut ai.report {
            for blocked in &plan.blocked {
                report.fail(&blocked.path, error_text(&blocked.error));
            }
            // 使用者在對照表同意過了；回收筒會清掉舊東西這類的還是要他再看一次。
            if plan.warnings.is_empty() {
                return AiNext::Go;
            }
            ai.ticket.set_status(JobStatus::WaitingUser);
            return AiNext::Ask;
        }
        // 要取代、而且會讓回收筒永久清掉舊東西：這個還是要使用者決定。
        // 壓縮沒有同名清單，它的注意事項只有這一種。
        let replacing = !plan.conflicts.is_empty() || matches!(op.request, Request::Compress(_));
        if ai.replace && replacing && !plan.warnings.is_empty() {
            ai.ticket.set_status(JobStatus::WaitingUser);
            return AiNext::Ask;
        }
        AiNext::Go
    }

    /// AI 的同名處理：預設另外取名；`replace` 才取代，不能取代的照樣另外取名。
    pub(crate) fn ai_choices(op: &Op, plan: &Plan) -> Option<Vec<Choice>> {
        let ai = op.ai.as_ref()?;
        Some(
            plan.conflicts
                .iter()
                .map(|c| {
                    // 對照表的：只取代表上寫明的那幾個。
                    let shown = match (&ai.exact, &ai.report) {
                        (Some(exact), _) => exact.replaces(&c.existing.path),
                        (None, Some(r)) => r.replaceable.contains(&c.existing.path),
                        (None, None) => true,
                    };
                    if ai.replace && shown && c.cannot_replace.is_none() {
                        Choice::Replace
                    } else {
                        Choice::KeepBoth
                    }
                })
                .collect(),
        )
    }

    /// 沒有任何可以做的。
    pub(crate) fn ai_nothing(&self, op: &Op, plan: &Plan) {
        if let Some(ai) = &op.ai {
            if let Some(report) = &ai.report {
                let mut report = report.clone();
                for blocked in &plan.blocked {
                    report.fail(&blocked.path, error_text(&blocked.error));
                }
                return ai
                    .ticket
                    .finish(report.answer(Vec::new(), Vec::new(), false));
            }
            // 復原全部做不成：照樣逐項回原因。
            if let Request::Undo(token) = &op.request {
                let blocked = plan
                    .blocked
                    .iter()
                    .take(MOST)
                    .map(|b| Problem {
                        name: text(&b.path),
                        reason: error_text(&b.error),
                    })
                    .collect();
                let nothing = Outcome {
                    items: Vec::new(),
                    cancelled: false,
                    undo: None,
                    notes: Vec::new(),
                };
                return ai.ticket.finish(undone(token, &nothing, &[], blocked));
            }
            let why: Vec<String> = plan
                .blocked
                .iter()
                .take(MOST_NOTES)
                .map(|b| {
                    t!(app_ai::named_reason(
                        &fm_core::fileops::file_name(&b.path),
                        &error_text(&b.error)
                    ))
                })
                .collect();
            ai.ticket.fail(if why.is_empty() {
                t!(app_ai::nothing_to_do).to_owned()
            } else {
                t!(app_ai::did_nothing(&why))
            });
        }
    }

    /// 定時把進度寫回工作、處理取消；沒有 AI 工作了就停。
    pub(super) fn ai_watch_ticks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai.ticking {
            return;
        }
        self.ai.ticking = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let more = this.update_in(cx, |main, window, cx| {
                    let more = main.ai_tick(window, cx);
                    main.ai.ticking = more;
                    more
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn ai_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 取消：AI（`job --cancel`）或工作列舉的旗子。
        let running: Vec<u64> = self
            .files
            .running
            .iter()
            .filter(|r| !r.cancelling)
            .filter(|r| r.op.ai.as_ref().is_some_and(|ai| ai.ticket.cancelled()))
            .map(|r| r.key)
            .collect();
        for key in running {
            self.cancel_job(key, cx);
        }
        let preparing: Vec<u64> = self
            .files
            .preparing
            .iter()
            .filter(|p| p.ai.as_ref().is_some_and(|job| job.cancelled()))
            .map(|p| p.key)
            .collect();
        for key in preparing {
            self.cancel_preparing(key, window, cx);
        }
        let cancelled = |d: &Dialog| d.ai_job().is_some_and(|job| job.cancelled());
        for dialog in self.files.waiting.iter_mut().filter(|d| cancelled(d)) {
            Self::wipe_dialog(dialog, window, cx);
        }
        self.files.waiting.retain(|d| !cancelled(d));
        if self.files.dialog.as_ref().is_some_and(cancelled) {
            self.cancel_dialog(window, cx);
        }
        let mut live = !self.files.preparing.iter().all(|p| p.ai.is_none())
            || self
                .files
                .dialog
                .iter()
                .chain(&self.files.waiting)
                .any(|d| d.ai_job().is_some());
        for r in &self.files.running {
            let Some(ai) = &r.op.ai else {
                continue;
            };
            live = true;
            let asking = matches!(
                self.files.dialog, Some(Dialog::JobAsk(ref ask)) if ask.key == r.key
            ) || self
                .files
                .waiting
                .iter()
                .any(|d| matches!(d, Dialog::JobAsk(ask) if ask.key == r.key));
            ai.ticket.set_status(match r.state {
                _ if asking => JobStatus::WaitingUser,
                _ if r.paused() && !r.cancelling => JobStatus::Paused,
                JobState::Queued => JobStatus::Queued,
                JobState::Running | JobState::Stalled => JobStatus::Running,
            });
            let p = &r.progress;
            ai.ticket.progress(JobProgress {
                items_done: p.items_done as u64,
                items_total: p.items_total as u64,
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
            });
        }
        live |= self.ai_net_tick(window, cx);
        live |= self.ai_fetch_tick(cx);
        let before = self.ai.rows.len();
        self.ai.rows.retain(|row| !row.job.finished());
        live |= !self.ai.rows.is_empty();
        if before > 0 {
            cx.notify();
        }
        live
    }

    /// AI 做的可復原動作記下來，`undo_list` 才列得出來。
    pub(super) fn ai_remember_undo(
        &mut self,
        id: u64,
        job: Arc<AiJob>,
        request: &Request,
        outcome: &Outcome,
    ) {
        // 丟掉的記原本的位置；其他的也記做完在哪裡。
        let recycled = matches!(request, Request::Recycle { .. });
        let mut paths: Vec<PathBuf> = Vec::new();
        for item in &outcome.items {
            if let ItemResult::Done { now } = &item.result {
                let now = now.as_ref().filter(|_| !recycled);
                for path in std::iter::once(&item.source).chain(now) {
                    if !paths.contains(path) {
                        paths.push(path.clone());
                    }
                }
            }
        }
        self.files.undo.mark_ai(id, AiDone { job, paths });
    }

    /// 給管道伺服器的清單；哪些位置可以給 AI 看由它過濾。
    pub(super) fn ai_undo_entries(&self) -> Vec<UndoEntry> {
        self.files
            .undo
            .ai_list()
            .into_iter()
            // 丟掉的東西已經從回收筒清掉的，不列成可以復原。
            .filter(|(token, _)| {
                self.files
                    .ops
                    .as_ref()
                    .is_none_or(|ops| ops.still_undoable(token))
            })
            .map(|(token, done)| UndoEntry {
                item: UndoItem {
                    id: token.id,
                    what: token.label.clone(),
                    tool: done.job.tool.to_owned(),
                    task: done.job.task.get().cloned(),
                    at_ms: done.job.logged.get().copied(),
                    ..UndoItem::default()
                },
                paths: done.paths.clone(),
            })
            .collect()
    }

    /// 視窗上看到光碟已經不在了（使用者自己退的、別的程式退的）就拿掉。
    pub(crate) fn ai_check_discs(&mut self, cx: &mut Context<Self>) {
        let Some(discs) = self.discs.clone() else {
            return;
        };
        for (iso, root) in self.ai.discs.clone() {
            let reply = discs.mounted(&iso);
            cx.spawn(async move |this, cx| {
                let Ok(now) = reply.recv().await else {
                    return;
                };
                if !matches!(&now, Ok(Some(now)) if *now == root) {
                    let _ = this.update(cx, |main, cx| {
                        main.ai.discs.retain(|(_, old)| *old != root);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }
}

/// 檢查完之後 AI 的工作接下來怎麼走。
#[derive(PartialEq, Eq)]
pub(crate) enum AiNext {
    /// 照一般流程問使用者（不是 AI 的工作也是這個）。
    Ask,
    Go,
    /// 不做了，原因已經寫回工作。
    Stop,
}

pub(crate) fn moved() -> &'static str {
    t!(app_ai::moved_before_start)
}

/// 這個工作要讀寫的位置都還是原來那個地方嗎。
pub(crate) fn still_in_place(request: &Request) -> bool {
    paths(request).iter().all(|path| in_place(path))
}

/// 這個工作會讀寫的位置。
fn paths(request: &Request) -> Vec<PathBuf> {
    match request {
        Request::Extract(x) => vec![x.archive.clone(), x.into.clone()],
        Request::Compress(c) => c
            .items
            .iter()
            .map(|item| item.path.clone())
            .chain([c.into.clone()])
            .collect(),
        Request::Make(make) => make.sources(),
        // 改名、搬移、丟回收筒：項目所在的資料夾與目的地。
        Request::Move { items, into } => parents(items).chain([into.clone()]).collect(),
        Request::RenameMany { items, .. } | Request::Recycle { items } => parents(items).collect(),
        _ => Vec::new(),
    }
}

fn parents(items: &[Target]) -> impl Iterator<Item = PathBuf> {
    items
        .iter()
        .filter_map(|item| item.path.parent().map(Path::to_path_buf))
}

/// 伺服器交來的是真正位置；現在照它開到的還是不是同一個地方。
pub(crate) fn in_place(path: &Path) -> bool {
    let Ok(now) = std::fs::canonicalize(path) else {
        return false;
    };
    let now = now.to_string_lossy();
    let now = match now.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => now.strip_prefix(r"\\?\").unwrap_or(&now).to_owned(),
    };
    now.to_lowercase() == path.to_string_lossy().to_lowercase()
}

/// 引擎把整組分割記成一個結果（最後寫的 `.sha256`）：回給 AI 的要列出每一片。
fn split_outputs(outputs: &[String]) -> Vec<String> {
    let Some(sum) = outputs.first() else {
        return Vec::new();
    };
    let Some(name) = sum.strip_suffix(".sha256") else {
        return outputs.to_vec();
    };
    let parts =
        fm_tools::split::plan(Path::new(&format!("{name}.001"))).map_or(0, |plan| plan.parts);
    (1..=parts)
        .map(|n| fm_tools::split::part_name(name, n))
        .chain([sum.clone()])
        .collect()
}

/// 做完（或取消）：結果寫回工作。
pub(crate) fn finished(ai: AiOp, request: &Request, outcome: &Outcome) {
    let answer = match ai.report {
        Some(report) => proposed(*report, request, outcome, &ai.warnings),
        None => answer(request, outcome, &ai.warnings, ai.blocked),
    };
    ai.ticket.set_placed(
        outcome
            .items
            .iter()
            .filter_map(|item| match &item.result {
                ItemResult::Done { now: Some(now) } => Some((text(&item.source), text(now))),
                _ => None,
            })
            .collect(),
    );
    if outcome.cancelled {
        ai.ticket.finish_cancelled(Some(answer));
    } else {
        ai.ticket.finish(answer);
    }
}

/// 對照表確認後做完的帳。
fn proposed(
    mut report: Report,
    request: &Request,
    outcome: &Outcome,
    warnings: &[String],
) -> Answer {
    let recycled = matches!(request, Request::Recycle { .. });
    let mut done: Vec<Changed> = Vec::new();
    for item in &outcome.items {
        let reason = match &item.result {
            ItemResult::Done { now } => {
                if report.approved.contains(&item.source) {
                    done.push(Changed {
                        from: text(&item.source),
                        to: now.as_deref().filter(|_| !recycled).map(text),
                    });
                }
                continue;
            }
            ItemResult::Failed(failure) => failure.message.clone(),
            ItemResult::Skipped => t!(app_ai::not_done).to_owned(),
            ItemResult::Uncertain(why) => why.clone(),
        };
        report.fail(&item.source, reason);
    }
    // 引擎沒提到的（例如別的工作正在動它）也是沒做。
    for path in report.approved.clone() {
        let from = text(&path);
        if !done.iter().any(|d| d.from == from) {
            report.fail(&path, t!(app_ai::not_done));
        }
    }
    let notes = warnings
        .iter()
        .chain(&outcome.notes)
        .take(MOST_NOTES)
        .cloned()
        .collect();
    report.answer(done, notes, outcome.cancelled)
}

fn undone(
    token: &UndoToken,
    outcome: &Outcome,
    warnings: &[String],
    blocked: Vec<Problem>,
) -> Answer {
    let mut done = Vec::new();
    let mut failed = blocked;
    for item in &outcome.items {
        let reason = match &item.result {
            ItemResult::Done { now } => {
                done.push(Changed {
                    from: text(&item.source),
                    to: now.as_deref().map(text),
                });
                continue;
            }
            ItemResult::Failed(failure) => failure.message.clone(),
            ItemResult::Skipped => t!(app_ai::not_done).to_owned(),
            ItemResult::Uncertain(why) => why.clone(),
        };
        failed.push(Problem {
            name: text(&item.source),
            reason,
        });
    }
    let (done_total, failed_total) = (done.len() as u64, failed.len() as u64);
    done.truncate(MOST);
    failed.truncate(MOST);
    Answer::Undone(Undone {
        what: token.label.clone(),
        done,
        done_total,
        failed,
        failed_total,
        complete: !outcome.cancelled && failed_total == 0,
        notes: warnings
            .iter()
            .chain(&outcome.notes)
            .take(MOST_NOTES)
            .cloned()
            .collect(),
    })
}

fn answer(
    request: &Request,
    outcome: &Outcome,
    warnings: &[String],
    blocked: Vec<Problem>,
) -> Answer {
    if let Request::Undo(token) = request {
        return undone(token, outcome, warnings, blocked);
    }
    let archive = match request {
        Request::Extract(extract) => Some(extract.archive.as_path()),
        _ => None,
    };
    let mut outputs: Vec<String> = Vec::new();
    let mut failed = Vec::new();
    let mut failed_total = 0u64;
    for item in &outcome.items {
        let reason = match &item.result {
            ItemResult::Done { now: Some(now) } => {
                let now = text(now);
                if !outputs.contains(&now) {
                    outputs.push(now);
                }
                continue;
            }
            ItemResult::Done { now: None } => continue,
            ItemResult::Failed(failure) => failure.message.clone(),
            ItemResult::Skipped => t!(app_ai::not_done).to_owned(),
            ItemResult::Uncertain(why) => why.clone(),
        };
        failed_total += 1;
        if failed.len() < MOST {
            // 壓縮檔裡的項目寫它在裡面的路徑。
            let name = archive
                .and_then(|a| item.source.strip_prefix(a).ok())
                .filter(|inside| !inside.as_os_str().is_empty())
                .unwrap_or(&item.source);
            failed.push(Problem {
                name: text(name),
                reason,
            });
        }
    }
    if outputs.is_empty() && failed_total > 0 && !outcome.cancelled {
        let why: Vec<String> = failed
            .iter()
            .take(MOST_NOTES)
            .map(|p| t!(app_ai::named_reason(&p.name, &p.reason)))
            .collect();
        return Answer::error(
            Refusal::Failed,
            t!(app_ai::all_failed(failed_total as usize, &why)),
        );
    }
    let notes: Vec<String> = warnings
        .iter()
        .chain(&outcome.notes)
        .take(MOST_NOTES)
        .cloned()
        .collect();
    let complete = !outcome.cancelled && failed_total == 0;
    match request {
        Request::Compress(compress) => Answer::Compressed(Compressed {
            output: outputs
                .into_iter()
                .find(|o| Path::new(o).parent() == Some(compress.into.as_path()))
                .unwrap_or_default(),
            failed,
            failed_total,
            complete,
            notes,
        }),
        Request::Extract(extract) => {
            let outputs_total = outputs.len() as u64;
            outputs.truncate(MOST);
            Answer::Extracted(Extracted {
                archive: text(&extract.archive),
                into: text(&extract.into),
                outputs,
                outputs_total,
                failed,
                failed_total,
                complete,
                notes,
            })
        }
        Request::Make(make) => {
            if matches!(make, Make::Split { .. }) {
                outputs = split_outputs(&outputs);
            }
            let outputs_total = outputs.len() as u64;
            outputs.truncate(MOST);
            let verified = (matches!(make, Make::Join { .. }) && outputs_total > 0)
                .then(|| outcome.notes.iter().any(|note| note == join_verified()));
            Answer::Made(Made {
                verified,
                outputs,
                outputs_total,
                failed,
                failed_total,
                complete,
                notes,
            })
        }
        _ => Answer::error(Refusal::Failed, t!(app_ai::unknown_job)),
    }
}

impl Main {
    /// 換語言時重取 AI這一區快取住的字。
    pub(crate) fn relabel_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hints = match &self.files.dialog {
            Some(Dialog::AiPassword(form)) => vec![(&form.input, t!(app_ai::password))],
            Some(Dialog::Password(form)) => vec![(&form.input, t!(app_archive::password))],
            Some(Dialog::Where(form)) => vec![(&form.place, t!(app_archive::where_hint))],
            Some(Dialog::Pack(form)) => vec![
                (&form.name, t!(app_archive::file_name)),
                (&form.place, t!(app_archive::put_hint)),
                (&form.password, t!(app_archive::no_password_hint)),
                (&form.confirm, t!(app_archive::again_hint)),
            ],
            Some(Dialog::Browse(form)) => vec![
                (&form.filter, t!(app_archive::filter)),
                (&form.secret, t!(app_archive::password)),
            ],
            _ => Vec::new(),
        };
        for (input, hint) in hints {
            input.update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        }
    }
}
