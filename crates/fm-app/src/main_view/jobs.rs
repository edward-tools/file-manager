//! 一個動作的一生：檢查 → 問使用者 → 動手 → 結果。

use fm_core::t;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fm_core::ai_job::{AiJob, JobStatus};
use fm_core::api::{ErrorKind, FmError, Location};
use fm_core::fileops::UNDO_LIMIT;
use fm_core::fileops::{self, Summary};
use fm_core::format::error_text;
use fm_core::ops::*;
use fm_core::path;
use gpui_kit::*;

use super::Main;
use super::ai_jobs::{self, AiNext, AiOp, prefix};
use super::archive::{Chain, JobAsk};
use super::files::{Dialog, Toast};
use super::rename::NewFolder;

/// 做超過這麼久才顯示進度。
pub(super) const SHOW_AFTER: Duration = Duration::from_secs(1);
/// 成功的那一行留多久。
const TOAST_FOR: Duration = Duration::from_secs(8);
/// 沒關掉的問題清單最多留幾份。
const REPORTS_KEPT: usize = 50;

fn same_archive_job(first: &Request, second: &Request) -> bool {
    match (first, second) {
        (Request::Extract(a), Request::Extract(b)) => {
            fileops::is_under(&a.archive, &b.archive)
                && fileops::is_under(&b.archive, &a.archive)
                && a.into == b.into
                && a.mode == b.mode
                && a.entries == b.entries
                && a.base == b.base
        }
        (Request::Compress(a), Request::Compress(b)) => {
            a.into == b.into && a.name == b.name && a.items == b.items && a.format == b.format
        }
        _ => false,
    }
}

/// 按下時記住的事，之後用來收尾。
pub struct Op {
    pub key: u64,
    pub request: Request,
    pane: u64,
    location: Location,
    /// 按下時的選取次數；之後變了就代表使用者改選了別的。
    pub(crate) epoch: u64,
    offset: Pixels,
    /// 「剪下」貼上時的剪貼簿序號。
    pub(crate) paste: Option<u32>,
    /// 做完要不要選取新的項目。
    pub(crate) reveal: bool,
    /// 復原動作本身；取消時放回去。
    pub(crate) undo: Option<(u64, UndoToken)>,
    /// 衝突裡使用者選略過的來源。
    skipped: Vec<PathBuf>,
    /// 「各自解壓縮」後面還有哪些。
    pub(crate) chain: Option<Box<Chain>>,
    /// 使用者替這件打過密碼。
    pub(crate) typed: bool,
    /// AI 要求的。
    pub(crate) ai: Option<AiOp>,
    /// 來源在暫存資料夾：這件丟掉時一起清。
    pub(crate) staged: Option<super::external::Staged>,
}

impl Running {
    /// 回答 `OpEvent::Ask`。
    pub(crate) fn answer(&self, go: bool) {
        self.job.answer(go);
    }
}

impl Op {
    pub(crate) fn is_rename(&self) -> bool {
        matches!(self.request, Request::Rename { .. })
    }

    pub(crate) fn is_undo(&self) -> bool {
        matches!(self.request, Request::Undo(_))
    }
}

/// 這個動作會把哪些項目從原處拿走；同一個不能同時送兩次。
fn taken_away(request: &Request) -> &[Target] {
    match request {
        Request::Move { items, .. }
        | Request::Recycle { items }
        | Request::Restore { items }
        | Request::Purge { items }
        | Request::RenameMany { items, .. } => items,
        Request::Rename { item, .. } => std::slice::from_ref(item),
        _ => &[],
    }
}

pub struct Preparing {
    pub(crate) ai: Option<Arc<AiJob>>,
    pub key: u64,
    pub title: SharedString,
    pub show: bool,
    request: Request,
    /// 取消檢查時要放回去的復原標記。
    pub(crate) undo: Option<(u64, UndoToken)>,
    _task: Task<()>,
    _timer: Task<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Stalled,
}

impl Running {
    pub fn paused(&self) -> bool {
        self.job.gate.paused()
    }

    /// 複製與搬移可以暫停。
    pub fn pausable(&self) -> bool {
        matches!(self.op.request, Request::Copy { .. } | Request::Move { .. })
    }
}

pub struct Running {
    pub key: u64,
    pub title: SharedString,
    pub state: JobState,
    pub progress: Progress,
    pub show: bool,
    pub cancelling: bool,
    pub(crate) op: Op,
    job: Job,
    /// 這些路徑正在被改動：不監看、不取縮圖與預覽。
    pub(crate) held: Vec<PathBuf>,
    _task: Task<()>,
    _timer: Task<()>,
}

/// 改名、搬移、丟掉之前要放開的東西。
fn paths_to_hold(request: &Request) -> Vec<PathBuf> {
    match request {
        Request::Rename { item, .. } => vec![item.path.clone()],
        Request::Move { items, .. }
        | Request::Recycle { items }
        | Request::Restore { items }
        | Request::Purge { items }
        | Request::RenameMany { items, .. } => items.iter().map(|t| t.path.clone()).collect(),
        Request::CreateFolder { .. }
        | Request::CreateFile { .. }
        | Request::Copy { .. }
        | Request::Extract(_)
        | Request::Compress(_)
        | Request::Make(_)
        | Request::Undo(_) => Vec::new(),
    }
}

impl Main {
    pub(crate) fn new_op(&mut self, pane: u64, request: Request) -> Op {
        self.files.next_key += 1;
        let state = self.ws.pane_by_id(pane);
        Op {
            key: self.files.next_key,
            request,
            pane,
            location: state.map_or(Location::ThisPc, |p| p.location.clone()),
            epoch: state.map_or(0, |p| p.listing.epoch()),
            offset: self.scroll_offset(pane),
            paste: None,
            reveal: true,
            undo: None,
            skipped: Vec::new(),
            chain: None,
            typed: false,
            ai: None,
            staged: None,
        }
    }

    fn scroll_offset(&self, pane: u64) -> Pixels {
        self.panes
            .get(&pane)
            .map_or(px(0.), |ui| ui.scroll.0.borrow().base_handle.offset().y)
    }

    /// 還沒做完的「新增資料夾」會用掉哪些名稱。
    pub(crate) fn pending_folder_names(&self, folder: &Path) -> Vec<OsString> {
        self.files
            .running
            .iter()
            .filter_map(|r| match &r.op.request {
                Request::CreateFolder { parent, name }
                | Request::CreateFile { parent, name, .. }
                    if parent == folder =>
                {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// AI 的不算：Ctrl+Z 本來就不會選到它做的。
    pub(crate) fn newer_job_than(&self, order: u64) -> bool {
        self.files
            .running
            .iter()
            .any(|r| r.key > order && r.op.ai.as_ref().is_none_or(|ai| !ai.unattended()))
    }

    /// 這個路徑是不是正在被改動。
    pub(crate) fn is_held(&self, file: &Path) -> bool {
        self.files
            .running
            .iter()
            .any(|r| r.held.iter().any(|held| fileops::is_under(file, held)))
    }

    /// 檢查；這一步不改任何檔案。
    pub(crate) fn submit(&mut self, mut op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ops) = self.files.ops.clone() else {
            return;
        };
        if self.files.stopping {
            return self.abandon(op);
        }
        let wanted = taken_away(&op.request).len();
        let left = self.drop_in_flight(&mut op.request);
        // 剪下貼上不能只搬一部分：做完會清掉整份剪貼簿。
        if op.paste.is_some() && taken_away(&op.request).len() < wanted {
            return self.say(t!(app_archive::still_busy_paste), cx);
        }
        if !left {
            // AI 的工作一定要有回覆。
            if let Some(ai) = &op.ai
                && !matches!(op.request, Request::Extract(_) | Request::Compress(_))
            {
                return ai.ticket.fail(t!(app_ai::items_busy));
            }
            let archive = match &op.request {
                Request::Extract(extract) => fileops::file_name(&extract.archive),
                Request::Compress(compress) => compress.name.to_string_lossy().into_owned(),
                _ => return,
            };
            if let Some(ai) = &op.ai {
                ai.ticket.fail(t!(app_archive::archive_busy(&archive)));
                return;
            }
            // 一批裡的其他檔案照樣做。
            self.extract_next(op.chain.take(), window, cx);
            return self.say(t!(app_archive::archive_busy_skipped(&archive)), cx);
        }
        self.notice = None;
        let key = op.key;
        let title = job_title(&op);
        let ai = op.ai.as_ref().map(|ai| {
            ai.ticket.set_status(JobStatus::Running);
            ai.ticket.0.clone()
        });
        let receiver = ops.prepare(op.request.clone());
        // 引擎已經拿走一份；等檢查的這段期間畫面不留密碼。
        match &mut op.request {
            Request::Extract(extract) => extract.passwords.clear(),
            Request::Compress(compress) => compress.password = None,
            _ => {}
        }
        let (request, undo) = (op.request.clone(), op.undo.clone());
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                main.files.preparing.retain(|p| p.key != key);
                // 沒有東西要做的那條路不會另外通知重畫。
                cx.notify();
                match result {
                    Ok(result) => main.planned(op, result, window, cx),
                    Err(_) => {
                        main.say(t!(app_archive::check_failed), cx);
                        // 後面的也不做了。
                        main.abandon(op);
                    }
                }
                // 等著關的話：這件沒有東西要做時，不會有別的事件來叫。
                main.close_if_done(window, cx);
            });
        });
        let timer = self.after(SHOW_AFTER, cx, move |main| {
            if let Some(found) = main.files.preparing.iter_mut().find(|p| p.key == key) {
                found.show = true;
            }
        });
        self.files.preparing.push(Preparing {
            ai,
            key,
            title,
            show: false,
            request,
            undo,
            _task: task,
            _timer: timer,
        });
        cx.notify();
    }

    /// 還沒做完的動作（檢查中、問使用者中、動手中）的要求。
    pub(crate) fn pending_requests(&self) -> impl Iterator<Item = &Request> {
        let asking = self.files.dialog.iter().chain(&self.files.waiting);
        let asking = asking.filter_map(|d| match d {
            Dialog::Confirm { op, .. } | Dialog::Conflicts { op, .. } => Some(&op.request),
            Dialog::Password(form) => Some(&form.op.request),
            Dialog::Large(form) => Some(&form.op.request),
            _ => None,
        });
        self.files
            .preparing
            .iter()
            .map(|p| &p.request)
            .chain(self.files.running.iter().map(|r| &r.op.request))
            .chain(asking)
    }

    /// 已經在處理的項目不重送。回傳還有沒有東西要做。
    fn drop_in_flight(&self, request: &mut Request) -> bool {
        if matches!(request, Request::Extract(_) | Request::Compress(_)) {
            return !self
                .pending_requests()
                .any(|pending| same_archive_job(request, pending));
        }
        let (Request::Move { items, .. }
        | Request::Recycle { items }
        | Request::Restore { items }
        | Request::Purge { items }) = request
        else {
            return true;
        };
        let busy: Vec<&Target> = self.pending_requests().flat_map(taken_away).collect();
        items.retain(|item| {
            !busy
                .iter()
                .any(|taken| fileops::is_under(&item.path, &taken.path))
        });
        !items.is_empty()
    }

    pub(super) fn after(
        &mut self,
        delay: Duration,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Main) + 'static,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |main, cx| {
                then(main);
                cx.notify();
            });
        })
    }

    /// 放棄一個還沒動手的動作。
    pub(crate) fn abandon(&mut self, mut op: Op) {
        self.drop_chain(op.chain.take());
        if let Some((order, token)) = op.undo {
            self.files.undo.push(order, token);
        }
        if self.renaming_is(op.key) {
            self.files.rename = None;
        }
    }

    pub fn cancel_preparing(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.files.preparing.iter().position(|p| p.key == key) else {
            return;
        };
        // 丟掉工作就丟掉 Receiver，後端停止檢查。
        let cancelled = self.files.preparing.remove(at);
        if let Some(job) = &cancelled.ai {
            job.finish_cancelled(None);
        }
        if let Some((order, token)) = cancelled.undo {
            self.files.undo.push(order, token);
        }
        if self.renaming_is(cancelled.key) {
            self.files.rename = None;
            self.focus_pane(window, cx);
        }
        self.close_if_done(window, cx);
        cx.notify();
    }

    fn planned(
        &mut self,
        mut op: Op,
        result: Result<Plan, FmError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.stopping {
            return self.abandon(op);
        }
        let plan = match result {
            Ok(plan) => plan,
            Err(error) => {
                // 後端說已經沒有這件可以復原了，標記就不放回去。
                if error.kind == ErrorKind::NotFound {
                    op.undo = None;
                }
                if let Some(ai) = &op.ai {
                    ai.ticket.fail(error_text(&error));
                }
                // 這一個打不開不影響後面的。
                let chain = op.chain.take();
                self.refused(op, error_text(&error), cx);
                return self.extract_next(chain, window, cx);
            }
        };
        if matches!(plan.request, Request::Extract(_)) {
            op.request = plan.request.clone();
        }
        if let Some(need) = plan.need.clone() {
            if let Some(ai) = &op.ai {
                ai.ticket.set_status(JobStatus::WaitingUser);
            }
            return self.ask_need(op, need, window, cx);
        }
        if op.is_rename() {
            // 改名不提供取代：同名就留在框裡讓使用者改。
            let why = plan.blocked.first().map(|b| error_text(&b.error));
            let why = why.or_else(|| {
                (!plan.conflicts.is_empty()).then(|| t!(app_archive::same_name).to_owned())
            });
            if let Some(why) = why {
                return self.refused(op, why, cx);
            }
        }
        // 只有空資料夾的壓縮檔也是「0 個檔案」，照樣交給引擎解。
        let folders_only = matches!(op.request, Request::Extract(_)) && plan.blocked.is_empty();
        if plan.ready == 0 && plan.conflicts.is_empty() && !folders_only {
            let chain = op.chain.take();
            self.ai_nothing(&op, &plan);
            self.nothing_to_do(op, &plan);
            return self.extract_next(chain, window, cx);
        }
        let next = self.ai_planned(&mut op, &plan);
        if next == AiNext::Stop {
            return self.abandon(op);
        }
        let ask = next == AiNext::Ask;
        if ask && (!plan.blocked.is_empty() || !plan.warnings.is_empty()) {
            self.show_dialog(Dialog::Confirm { op, plan }, window, cx);
        } else {
            self.ask_conflicts(op, plan, window, cx);
        }
    }

    /// 整件都不能做。
    fn refused(&mut self, mut op: Op, why: String, cx: &mut Context<Self>) {
        if self.renaming_is(op.key) && self.rename_failed(&why, cx) {
            return;
        }
        if let Some((order, token)) = op.undo.take() {
            self.files.undo.push(order, token);
        }
        let title = t!(app_archive::did_nothing(&fileops::describe(&op.request)));
        self.push_report(fileops::Report {
            title,
            lines: vec![fileops::ReportLine {
                path: PathBuf::new(),
                text: why,
                uncertain: false,
            }],
        });
        cx.notify();
    }

    /// 背景回來的結果：只報告，不搬使用者的輸入焦點。
    fn nothing_to_do(&mut self, mut op: Op, plan: &Plan) {
        if plan.blocked.is_empty() {
            return;
        }
        let mut lines: Vec<_> = plan
            .blocked
            .iter()
            .map(|b| fileops::report_line(&op.request, &b.path, error_text(&b.error), false))
            .collect();
        // 檔案被改過或不在了，再試也做不成：拿掉標記，才輪得到更早的。
        let hopeless =
            |b: &Blocked| matches!(b.error.kind, ErrorKind::Changed | ErrorKind::NotFound);
        if op.is_undo() && plan.blocked.iter().all(hopeless) {
            op.undo = None;
            lines.push(fileops::ReportLine {
                path: PathBuf::new(),
                text: t!(app_archive::cannot_undo_step).to_owned(),
                uncertain: false,
            });
        }
        let title = t!(app_archive::did_nothing(&fileops::describe(&op.request))).to_string();
        // 全部因為想寫到目的資料夾外面而被拒：同解開一部分時的那一句。
        let why = plan.blocked.iter().map(|b| b.error.message.as_str());
        let title = fm_core::fileops::warn_escape(&op.request, why, title);
        self.push_report(fileops::Report { title, lines });
        // 其他原因被擋下的復原，標記留著，改好之後還能再按。
        self.abandon(op);
    }

    fn ask_conflicts(&mut self, op: Op, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choices) = Main::ai_choices(&op, &plan) {
            self.start(op, plan, choices, window, cx);
        } else if plan.conflicts.is_empty() {
            self.start(op, plan, Vec::new(), window, cx);
        } else {
            let choices = fileops::default_choices(&plan.conflicts);
            let dialog = Dialog::Conflicts {
                op,
                plan,
                choices,
                scroll: ScrollHandle::new(),
            };
            self.show_dialog(dialog, window, cx);
        }
    }

    /// 對話框的「繼續」。
    pub fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.files.dialog,
            Some(Dialog::Confirm { .. } | Dialog::Conflicts { .. })
        ) {
            return;
        }
        // AI 要求的工作：使用者按了確定，動作紀錄要記。
        let confirmed = |op: &Op| {
            if let Some(ai) = &op.ai {
                ai.ticket.confirm();
            }
        };
        match self.end_dialog(window, cx) {
            Some(Dialog::Confirm { op, plan }) => {
                confirmed(&op);
                self.ask_conflicts(op, plan, window, cx)
            }
            Some(Dialog::Conflicts {
                op, plan, choices, ..
            }) => {
                confirmed(&op);
                self.start(op, plan, choices, window, cx)
            }
            _ => {}
        }
    }

    pub fn choose_conflict(
        &mut self,
        index: Option<usize>,
        choice: Choice,
        cx: &mut Context<Self>,
    ) {
        if let Some(Dialog::Conflicts { plan, choices, .. }) = &mut self.files.dialog {
            match index {
                Some(index) => fileops::choose(choices, &plan.conflicts, index, choice),
                None => fileops::choose_all(choices, &plan.conflicts, choice),
            }
            cx.notify();
        }
    }

    fn start(
        &mut self,
        mut op: Op,
        mut plan: Plan,
        choices: Vec<Choice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ops) = self.files.ops.clone() else {
            return;
        };
        if self.files.stopping {
            return self.abandon(op);
        }
        // AI 要求的：等使用者看警告、排隊的期間位置被換成連結了就不動手。
        if let Some(ai) = &op.ai
            && !super::ai_jobs::still_in_place(&op.request)
        {
            ai.ticket.fail(super::ai_jobs::moved());
            return self.abandon(op);
        }
        op.skipped = fileops::skipped_by_choice(&plan.conflicts, &choices);
        let key = op.key;
        let held = self.hold(&op.request, &plan, &choices);
        self.release(&held, cx);
        let title = job_title(&op);
        if let Request::Extract(extract) = &mut op.request {
            if let Some(chain) = &mut op.chain
                && let Some(password) = extract.passwords.first()
            {
                chain.password = Some(password.clone());
            }
            extract.passwords.clear();
        }
        plan.by_ai = op.ai.as_ref().is_some_and(|ai| ai.unattended());
        plan.ai_grant = op
            .ai
            .as_ref()
            .map(|ai| ai.ticket.grant())
            .unwrap_or_default();
        plan.exact = op.ai.as_ref().and_then(|ai| ai.exact.clone());
        // 動手之前就讓別的視窗知道。
        self.share_with(self.folders_of(&op.request));
        let job = ops.start(plan, choices);
        let events = job.events.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                // 沒送結果就斷了：誰也不知道做了多少。
                let event = events.recv().await.ok();
                let last = matches!(event, None | Some(OpEvent::Finished(_)));
                let alive = this.update_in(cx, |main, window, cx| {
                    main.job_event(key, event, window, cx)
                });
                if last || alive.is_err() {
                    break;
                }
            }
        });
        let timer = self.after(SHOW_AFTER, cx, move |main| {
            if let Some(found) = main.running_mut(key) {
                found.show = true;
            }
        });
        self.spring_started(op.key);
        self.files.running.push(Running {
            key,
            title,
            state: JobState::Running,
            progress: Progress::default(),
            show: false,
            cancelling: false,
            op,
            job,
            held,
            _task: task,
            _timer: timer,
        });
        self.share_changes();
        cx.notify();
    }

    fn hold(&self, request: &Request, plan: &Plan, choices: &[Choice]) -> Vec<PathBuf> {
        let mut held = paths_to_hold(request);
        if let Request::Undo(token) = request {
            held = self
                .files
                .undo_paths
                .get(&token.id)
                .cloned()
                .unwrap_or_default();
        }
        // 要被取代的舊項目會進回收筒。
        let replaced = plan.conflicts.iter().zip(choices);
        held.extend(
            replaced
                .filter(|(_, choice)| **choice == Choice::Replace)
                .map(|(conflict, _)| conflict.existing.path.clone()),
        );
        held
    }

    /// 放開這些路徑本身與底下的監看、縮圖與預覽要求。
    pub(crate) fn release(&mut self, held: &[PathBuf], cx: &mut Context<Self>) {
        if held.is_empty() {
            return;
        }
        let inside = |file: &Path| held.iter().any(|h| fileops::is_under(file, h));
        let panes: Vec<u64> = self.panes.keys().copied().collect();
        for id in panes {
            if !self.folder_of(id).is_some_and(|folder| inside(&folder)) {
                continue;
            }
            if let Some(ui) = self.panes.get_mut(&id) {
                ui.watch = None;
                ui.load = None;
                ui.probe = None;
                ui.watch_lost = true;
                // 排好的重列也取消，免得做到一半又把資料夾開住；做完會全部重列。
                ui.later = None;
                ui.reload_again = false;
            }
            if let Some(pane) = self.ws.pane_by_id_mut(id) {
                pane.abandon_load();
            }
        }
        self.tree.release(held);
        self.images.drop_under(held, cx);
        if self.preview.as_ref().is_some_and(|p| inside(&p.path)) {
            self.drop_preview(cx);
        }
    }

    pub(crate) fn running_mut(&mut self, key: u64) -> Option<&mut super::jobs::Running> {
        self.files.running.iter_mut().find(|r| r.key == key)
    }

    pub fn pause_job(&mut self, key: u64, paused: bool, cx: &mut Context<Self>) {
        if let Some(running) = self.running_mut(key) {
            running.job.gate.pause(paused);
            running.show = true;
            cx.notify();
        }
    }

    /// 排隊中的不等前面那件，現在就做。
    pub fn start_job_now(&mut self, key: u64, cx: &mut Context<Self>) {
        if let Some(running) = self.running_mut(key) {
            running.job.gate.start_now();
            running.state = JobState::Running;
            cx.notify();
        }
    }

    pub fn cancel_job(&mut self, key: u64, cx: &mut Context<Self>) {
        if let Some(running) = self.running_mut(key) {
            running.job.cancel();
            // 正在等回答的話，一併回「停下來」。
            running.answer(false);
            running.cancelling = true;
            running.show = true;
            cx.notify();
        }
    }

    fn job_event(
        &mut self,
        key: u64,
        event: Option<OpEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(running) = self.running_mut(key) else {
            return;
        };
        match event {
            Some(OpEvent::Queued) => running.state = JobState::Queued,
            Some(OpEvent::Progress(progress)) => {
                running.state = JobState::Running;
                running.progress = progress;
            }
            Some(OpEvent::Stalled) => {
                running.state = JobState::Stalled;
                running.show = true;
                // 正在等它關：再問一次，這時可以直接關。
                if self.files.closing && !matches!(self.files.dialog, Some(Dialog::Closing)) {
                    self.show_dialog(Dialog::Closing, window, cx);
                }
            }
            Some(OpEvent::Ask(need)) => {
                if running.cancelling {
                    running.answer(false);
                } else {
                    running.show = true;
                    let ask = JobAsk { key, need };
                    self.show_dialog(Dialog::JobAsk(ask), window, cx);
                }
            }
            Some(OpEvent::Finished(outcome)) => self.finish(key, outcome, window, cx),
            None => self.finish(key, lost_outcome(), window, cx),
        }
        cx.notify();
    }

    fn finish(&mut self, key: u64, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.files.running.iter().position(|r| r.key == key) else {
            return;
        };
        let Running { mut op, held, .. } = self.files.running.remove(at);
        self.images.drop_custom_folders(&held, cx);
        let chain = op.chain.take();
        let mut summary = fileops::summarize(&op.request, &outcome, &op.skipped);
        let by_ai = op.ai.take();
        if let Request::Extract(extract) = &op.request
            && !outcome.cancelled
        {
            if !op.skipped.is_empty()
                && !outcome.items.is_empty()
                && outcome
                    .items
                    .iter()
                    .all(|item| matches!(item.result, ItemResult::Skipped))
            {
                summary = Summary::Done(t!(app_archive::all_skipped).into());
            } else if outcome.items.is_empty() {
                let name = fileops::file_name(&extract.archive);
                summary = Summary::Done(t!(app_archive::nothing_inside(&name)));
            }
        }
        for item in &outcome.items {
            self.sizes_changed(&item.source);
            if let ItemResult::Done { now: Some(now) } = &item.result {
                self.sizes_changed(now);
            }
        }
        let mut touched = super::mass_rename::request_folders(&op.request);
        let done = outcome.items.iter().flat_map(|item| match &item.result {
            ItemResult::Done { now } => [Some(&item.source), now.as_ref()],
            _ => [None, None],
        });
        touched.extend(
            done.flatten()
                .chain(&held)
                .filter_map(|p| p.parent().map(Path::to_path_buf)),
        );
        self.own_changed(touched, cx);
        self.note_busy(&op.request, &outcome);
        self.finish_rename(&op, &summary, window, cx);
        self.follow(&op.request, &outcome, cx);
        self.shelf_moved(key, &outcome, cx);
        if self.reveal_new(&op, &outcome) {
            self.rename_when_listed(&op, &outcome);
        }
        self.reload_all(cx);
        self.settle_clipboard(&op, &outcome, cx);
        let undo = self.remember_undo(
            &op,
            by_ai.as_ref().is_some_and(|ai| ai.unattended()),
            &outcome,
            held,
        );
        if let (Some(id), Some(ai)) = (undo, &by_ai) {
            self.ai_remember_undo(id, ai.ticket.0.clone(), &op.request, &outcome);
        }
        let from = if by_ai.is_some() { prefix() } else { "" };
        match summary {
            Summary::Done(text) => self.show_toast(format!("{from}{text}"), undo, cx),
            Summary::Problems(mut report) => {
                report.title.insert_str(0, from);
                self.push_report(report);
            }
        }
        if let Some(ai) = by_ai {
            ai_jobs::finished(ai, &op.request, &outcome);
        }
        self.drop_job_ask(key, window, cx);
        if outcome.cancelled {
            self.drop_chain(chain);
        } else {
            self.extract_next(chain, window, cx);
        }
        if self.files.running.is_empty() {
            self.files.jobs_open = false;
            if matches!(self.files.dialog, Some(Dialog::Closing)) {
                self.end_dialog(window, cx);
            }
        }
        self.close_if_done(window, cx);
    }

    /// 正在看的資料夾被改名或搬走就跟過去；被丟掉就回上一層。
    fn follow(&mut self, request: &Request, outcome: &Outcome, cx: &mut Context<Self>) {
        // 複製、新增、壓縮、解壓、轉檔與分割合併不會讓任何資料夾不見。
        // （壓縮的結果把每個來源對到壓縮檔，跟著走會走到檔案裡。）
        if matches!(
            request,
            Request::Copy { .. }
                | Request::CreateFolder { .. }
                | Request::Compress(_)
                | Request::Extract(_)
                | Request::Make(_)
                // 結果寫的是原本的路徑，不代表那裡的資料夾不見了。
                | Request::Restore { .. }
                | Request::Purge { .. }
        ) {
            return;
        }
        let ids: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .map(|p| p.id)
            .collect();
        for id in ids {
            let Some(folder) = self.folder_of(id) else {
                continue;
            };
            let moved = outcome.items.iter().find_map(|item| {
                let ItemResult::Done { now } = &item.result else {
                    return None;
                };
                if !fileops::is_under(&folder, &item.source) {
                    return None;
                }
                match now {
                    Some(now) => fileops::rebase(&folder, &item.source, now),
                    None => item.source.parent().map(Path::to_path_buf),
                }
            });
            if moved.is_some() {
                self.leave_search(id, cx);
            }
            if let (Some(to), Some(pane)) = (moved, self.ws.pane_by_id_mut(id)) {
                pane.relocate(Location::Folder(to));
                if let Some(ui) = self.panes.get_mut(&id) {
                    ui.scroll = UniformListScrollHandle::new();
                    ui.probe = None;
                }
                self.save_soon(cx);
            }
        }
    }

    /// 新增、改名、貼上後選取新的項目；使用者已經在看別的就不打擾。
    fn reveal_new(&mut self, op: &Op, outcome: &Outcome) -> bool {
        if !op.reveal {
            return false;
        }
        if self.showing_results(op.pane) {
            return false;
        }
        let offset = self.scroll_offset(op.pane);
        let Some(pane) = self.ws.pane_by_id_mut(op.pane) else {
            return false;
        };
        if pane.location != op.location || pane.listing.epoch() != op.epoch {
            return false;
        }
        let Some(folder) = path::folder(&pane.location).map(Path::to_path_buf) else {
            return false;
        };
        let new: Vec<PathBuf> = outcome
            .items
            .iter()
            .filter_map(|item| match &item.result {
                ItemResult::Done { now: Some(now) } => Some(now.clone()),
                _ => None,
            })
            .filter(|now| now.parent() == Some(folder.as_path()))
            .collect();
        if new.is_empty() {
            return false;
        }
        pane.reveal_later(new);
        if let Some(ui) = self.panes.get_mut(&op.pane) {
            ui.keep_scroll = offset != op.offset;
        }
        true
    }

    /// 新建的資料夾或檔案：清單出現後進入改名。
    fn rename_when_listed(&mut self, op: &Op, outcome: &Outcome) {
        if !matches!(
            op.request,
            Request::CreateFolder { .. } | Request::CreateFile { .. }
        ) {
            return;
        }
        let made = outcome.items.iter().find_map(|item| match &item.result {
            ItemResult::Done { now } => now.clone(),
            _ => None,
        });
        self.files.new_folder = made.map(|path| NewFolder {
            key: op.key,
            pane: op.pane,
            location: op.location.clone(),
            epoch: op.epoch,
            path,
        });
    }

    /// 兩欄與其他分頁都要是新的內容。
    pub(crate) fn reload_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.panes.keys().copied().collect();
        for id in ids {
            if self.is_visible(id) {
                self.reload(id, cx);
            } else if let Some(ui) = self.panes.get_mut(&id) {
                ui.stale = true;
                ui.load = None;
                if let Some(pane) = self.ws.pane_by_id_mut(id) {
                    pane.abandon_load();
                }
            }
        }
        self.sync_preview(cx);
    }

    /// 在主機上複製完：只有顯示目的資料夾（含併進去的那些）的欄重讀，來源欄不動。
    pub(crate) fn reload_copied(
        &mut self,
        site: &str,
        changed: &[fm_core::net::RemotePath],
        into: &fm_core::net::RemotePath,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<u64> = self.panes.keys().copied().collect();
        for id in ids {
            let shows = self.ws.pane_by_id(id).is_some_and(|p| {
                matches!(&p.location, Location::Site { id, path: Some(path) }
                    if id == site
                        && (path == into || changed.iter().any(|top| path.is_under(top))))
            });
            if !shows {
                continue;
            }
            if self.is_visible(id) {
                self.reload(id, cx);
            } else if let Some(ui) = self.panes.get_mut(&id) {
                ui.stale = true;
                ui.load = None;
                if let Some(pane) = self.ws.pane_by_id_mut(id) {
                    pane.abandon_load();
                }
            }
        }
        self.sync_preview(cx);
    }

    /// 剪下的東西全部貼成功才清掉。
    fn settle_clipboard(&mut self, op: &Op, outcome: &Outcome, cx: &mut Context<Self>) {
        let (Some(sequence), Some(ops)) = (op.paste, &self.files.ops) else {
            return;
        };
        let all = !outcome.cancelled
            && !outcome.items.is_empty()
            && outcome
                .items
                .iter()
                .all(|i| matches!(i.result, ItemResult::Done { .. }));
        if all {
            drop(ops.clear_clipboard(sequence));
        }
        // 貼過了就不再淡色顯示；沒全部成功時剪貼簿保留，可以再貼一次。
        if self.files.cut.as_ref().is_some_and(|c| c.1 == sequence) {
            self.files.cut = None;
            cx.notify();
        }
    }

    fn remember_undo(
        &mut self,
        op: &Op,
        by_ai: bool,
        outcome: &Outcome,
        held: Vec<PathBuf>,
    ) -> Option<u64> {
        // 復原本身不再放進復原清單。後端說還有沒復原掉的（或沒收到結果）就放回去。
        if let Some((order, token)) = &op.undo {
            if outcome.undo.is_some() || outcome.items.is_empty() {
                self.files.undo.push(*order, token.clone());
            }
            return None;
        }
        let token = outcome.undo.clone()?;
        let mut paths = held;
        for item in &outcome.items {
            if let ItemResult::Done { now: Some(now) } = &item.result {
                paths.push(now.clone());
            }
        }
        self.files.undo_paths.insert(token.id, paths);
        let id = token.id;
        if by_ai {
            self.files.undo.push_by_ai(op.key, token);
        } else {
            self.files.undo.push(op.key, token);
        }
        self.forget_old_undo_paths();
        Some(id)
    }

    pub(crate) fn show_toast(&mut self, text: String, undo: Option<u64>, cx: &mut Context<Self>) {
        let task = self.after(TOAST_FOR, cx, |main| main.files.toast = None);
        self.files.toast = Some(Toast {
            text: text.into(),
            undo,
            _task: task,
        });
        cx.notify();
    }

    /// 復原清單已經丟掉的，它的路徑也不用留（正在準備復原的還要用）。
    fn forget_old_undo_paths(&mut self) {
        let files = &mut self.files;
        if files.undo_paths.len() <= 2 * UNDO_LIMIT {
            return;
        }
        let preparing: Vec<u64> = files
            .preparing
            .iter()
            .filter_map(|p| p.undo.as_ref().map(|(_, token)| token.id))
            .collect();
        files
            .undo_paths
            .retain(|id, _| files.undo.contains(*id) || preparing.contains(id));
    }

    /// 問題清單只留最近的。
    pub(crate) fn push_report(&mut self, report: fileops::Report) {
        if self.files.reports.len() >= REPORTS_KEPT {
            self.files.reports.remove(0);
        }
        self.files.reports.push(report);
    }

    pub fn close_report(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.files.reports.len() {
            self.files.reports.remove(index);
            cx.notify();
        }
    }
}

impl Running {
    /// 狀態列上的字：目的地只寫資料夾名稱。
    pub(crate) fn short_title(&self) -> String {
        let title = fileops::describe_short(&self.op.request);
        match self.op.ai {
            Some(_) => format!("{}{title}", prefix()),
            None => title,
        }
    }
}

impl Main {
    /// 沒在做事的工作：暫停的幾件、排隊中的幾件。
    pub(crate) fn waiting_jobs(&self) -> (usize, usize) {
        let idle = self
            .files
            .running
            .iter()
            .filter(|r| r.state != JobState::Stalled && !r.cancelling);
        let paused = idle.clone().filter(|r| r.paused()).count();
        let queued = idle
            .filter(|r| !r.paused() && r.state == JobState::Queued)
            .count();
        (paused, queued)
    }
}

/// 工作列上的字。
fn job_title(op: &Op) -> SharedString {
    let title = fileops::describe(&op.request);
    match op.ai {
        Some(_) => format!("{}{title}", prefix()).into(),
        None => title.into(),
    }
}

fn lost_outcome() -> Outcome {
    Outcome {
        items: Vec::new(),
        cancelled: false,
        undo: None,
        notes: Vec::new(),
    }
}
