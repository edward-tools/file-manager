//! `propose_plan` 按了確定之後：一步一步做。每一步走單獨做那件事的同一套
//! （檔案動作、遠端傳輸），這裡只管順序、失敗就停與回報。
//!
//! 每一步確切做到哪裡只看算好的表（`fm_core::plan_sheet`）：做之前用現在的磁碟重算
//! （[`super::plan_check`]），一樣就照表交給引擎，不一樣就停下來問；做完把引擎回報的
//! 實際位置記進 `past`。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus, StartupPlace};
use fm_core::ai_plan::{Plan, PlanKind, PlanReport, StepReport, StepState};
use fm_core::archive::{Compress, Extract, ExtractMode, Level};
use fm_core::fileops;
use fm_core::net::RemotePath;
use fm_core::ops::{Exact, Request, Target};
use fm_core::plan_sheet::{Facts, Output, Past, Row, Sheet, StepTable, Table};
use fm_core::remote::{AiWork, Answer, Changed, PlanExtra, Problem, Proposed, Refusal};
use fm_core::t;
use gpui_kit::*;

use super::Main;
use super::ai_jobs::{AiOp, in_place};
use super::ai_net::ExactNames;
use super::ai_propose::{PATIENCE, Report};
use super::plan::PlanAnswer;
use super::plan_check::{self, Check, Checked};
use super::plan_known::{Known, Own};
use super::plan_words;

const TICK: Duration = Duration::from_millis(100);
/// 回給 AI 的結果每一步最多列幾項。
const LISTED: usize = 20;
/// 引擎一直說名稱有人用：試這麼多次就算做不成（遠端要一個一個試，本機重看就知道）。
const TRIES: (u32, u32) = (50, 3);

/// 步驟自己的工作編號：跟管道伺服器發的分開。
static STEP_JOB: AtomicU64 = AtomicU64::new(1 << 62);

enum Phase {
    Next,
    /// 用現在的磁碟重算這一步（在背景）。
    Checking(Arc<Mutex<Option<Checked>>>),
    /// 停下來問使用者；照做的話換上 `Checked` 的表。
    Asking(Instant, Box<Checked>),
    Running(Arc<AiJob>),
}

pub(super) struct PlanExec {
    ticket: AiTicket,
    sheet: Arc<Sheet>,
    extra: Vec<PlanExtra>,
    at: usize,
    reports: Vec<StepReport>,
    phase: Phase,
    /// 使用者同意的表：按確定時的，停下來問過的換成新的。
    table: Table,
    facts: Facts,
    past: Past,
    known: Known,
    own: Own,
    reply: Option<bool>,
    stop: bool,
    /// 這一步問過了。
    asked: bool,
    /// 引擎回報名稱有人用的，與這一步試了幾次。
    taken: Arc<Mutex<Vec<String>>>,
    tries: u32,
    /// 遠端已經有的（還沒問的）。
    remote: Vec<String>,
    /// 做完的裡面，實際位置跟表上不一樣的（還沒問的）。
    strayed: Vec<(String, String)>,
    /// 換了名稱之後，先看遠端有沒有人用；都沒有才拿這個問使用者。
    probe: Option<Checked>,
}

fn low(path: &str) -> String {
    path.to_lowercase()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn name_of(path: &str) -> String {
    fileops::file_name(Path::new(path))
}

/// 這一步要用的本機資料夾：還不存在的看最近的現有上一層。「啟動」資料夾另外核對。
/// `allowed`：在不在允許資料夾裡。
fn step_folders(
    kind: PlanKind,
    step: &StepTable,
    startup: &[StartupPlace],
    allowed: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut wanted: Vec<PathBuf> = Vec::new();
    // 項目看它所在的資料夾；只讀的來源本身就是允許資料夾時，看它自己，不看它的上層。
    let reads = matches!(kind, PlanKind::Compress | PlanKind::Upload);
    if !kind.remote_source() {
        let on = step.items.iter().filter(|row| row.on);
        for path in on.filter_map(|row| row.from.as_deref()).map(Path::new) {
            let up = path.parent();
            wanted.extend(match reads && allowed(path) && !up.is_some_and(&allowed) {
                true => Some(path.to_path_buf()),
                false => up.map(Path::to_path_buf),
            });
        }
    }
    if !kind.remote_target() {
        let outputs = step.outputs.iter();
        wanted.extend(outputs.filter_map(|o| Some(Path::new(&o.to).parent()?.to_path_buf())));
        wanted.extend(step.into.as_ref().map(PathBuf::from));
    }
    let mut out: Vec<PathBuf> = wanted
        .iter()
        .filter_map(|path| {
            let there = path.ancestors().find(|folder| folder.exists());
            there.map(Path::to_path_buf)
        })
        .collect();
    out.sort();
    out.dedup();
    out.retain(|path| {
        !startup
            .iter()
            .any(|place| fileops::is_under(path, &place.folder))
    });
    out
}

fn tool_of(kind: PlanKind) -> &'static str {
    match kind {
        PlanKind::NewFolder => "propose_plan",
        PlanKind::Rename => "propose_rename",
        PlanKind::Move => "propose_move",
        PlanKind::Trash => "propose_trash",
        PlanKind::Compress => "compress",
        PlanKind::Extract => "extract",
        PlanKind::Upload => "remote_upload",
        PlanKind::Download => "remote_download",
    }
}

fn target(path: &str) -> Target {
    Target {
        path: PathBuf::from(path),
        id: None,
    }
}

/// 改名成本來的名稱。
fn unchanged(kind: PlanKind, row: &Row) -> bool {
    kind == PlanKind::Rename && row.from == row.to
}

/// 一步做完的樣子。
struct Ended {
    done: Vec<Changed>,
    failed: Vec<Problem>,
    ok: bool,
}

/// 引擎說這個來源實際放到哪裡。遠端的來源分大小寫。
fn placed_at<'a>(kind: PlanKind, placed: &'a [(String, String)], source: &str) -> Option<&'a str> {
    let same = |from: &str| match kind.remote_source() {
        true => from == source,
        false => low(from) == low(source),
    };
    let found = placed.iter().find(|(from, _)| same(from));
    found.map(|(_, now)| now.as_str())
}

fn ended(job: &AiJob, kind: PlanKind, step: &StepTable) -> Ended {
    let chosen: Vec<_> = step.items.iter().filter(|row| row.on).collect();
    let named = |row: &Row| {
        let name = row.from.clone().or_else(|| row.to.clone());
        name.unwrap_or_default()
    };
    let one = |reason: String| {
        vec![Problem {
            name: chosen.first().map(|row| named(row)).unwrap_or_default(),
            reason,
        }]
    };
    let cancelled = job.status() == JobStatus::Cancelled;
    let (done, failed, ok) = match job.info().result.map(|a| *a) {
        Some(Answer::Proposed(mut p)) => {
            // 本來就叫這個名稱的，引擎不用動它。
            let same = chosen.iter().filter(|row| unchanged(kind, row));
            let same: Vec<_> = same
                .map(|row| Changed {
                    from: named(row),
                    to: row.to.clone(),
                })
                .collect();
            let count = p.done_total as usize + same.len();
            p.done.extend(same);
            (
                p.done,
                p.failed,
                p.failed_total == 0 && count == chosen.len(),
            )
        }
        Some(Answer::Compressed(c)) => {
            let ok = c.complete && !c.output.is_empty();
            let each = chosen.iter().filter(|_| !c.output.is_empty());
            let done = each.map(|row| Changed {
                from: named(row),
                to: Some(c.output.clone()),
            });
            (done.collect(), c.failed, ok)
        }
        Some(Answer::Extracted(e)) => {
            let each = e.outputs.iter().map(|output| Changed {
                from: e.archive.clone(),
                to: Some(output.clone()),
            });
            (each.collect(), e.failed, e.complete)
        }
        Some(Answer::Transferred(t)) => {
            // 引擎回報的「來源 → 實際位置」一對一；沒回報的那一項不算做完。
            let placed = job.placed();
            let (mut done, mut missing) = (Vec::new(), Vec::new());
            for row in &chosen {
                let from = named(row);
                match placed_at(kind, &placed, &from).map(str::to_owned) {
                    Some(to) => done.push(Changed { from, to: Some(to) }),
                    None => missing.push(Problem {
                        name: from,
                        reason: t!(app_ai::unsure).to_owned(),
                    }),
                }
            }
            let ok = t.complete && missing.is_empty();
            // 沒做完的，引擎自己有說原因。
            missing.retain(|_| t.complete);
            let failed = t
                .failed
                .into_iter()
                .map(|f| Problem {
                    name: f.path,
                    reason: f.reason,
                })
                .chain(t.skipped.into_iter().map(|name| Problem {
                    name,
                    reason: t!(app_ai::plan_exists).to_owned(),
                }))
                .chain(missing)
                .collect();
            (done, failed, ok)
        }
        Some(Answer::Error { message, .. }) => (Vec::new(), one(message), false),
        _ => (
            Vec::new(),
            one(t!(app_ai::plan_cancelled).to_owned()),
            false,
        ),
    };
    Ended {
        done,
        failed,
        ok: ok && !cancelled,
    }
}

/// 表上的這一個實際放到哪裡；引擎沒有另外說就是表上寫的位置。
fn actual(kind: PlanKind, step: &StepTable, output: &Output, job: &AiJob) -> Option<String> {
    let placed = job.placed();
    match kind {
        PlanKind::NewFolder | PlanKind::Trash => None,
        PlanKind::Rename | PlanKind::Move | PlanKind::Upload | PlanKind::Download => {
            let from = step.items.get(output.item)?.from.as_deref()?;
            placed_at(kind, &placed, from).map(str::to_owned)
        }
        PlanKind::Compress => match job.info().result.map(|a| *a) {
            Some(Answer::Compressed(c)) => Some(c.output).filter(|o| !o.is_empty()),
            _ => None,
        },
        PlanKind::Extract => {
            if placed.iter().any(|(_, now)| low(now) == low(&output.to)) {
                return None;
            }
            if step.wrapped {
                return placed.first().map(|(_, now)| now.clone());
            }
            let top = output.top()?;
            let found = placed
                .iter()
                .find(|(from, _)| low(&name_of(from)) == low(top));
            found.map(|(_, now)| now.clone())
        }
    }
}

/// 引擎放的位置跟表上不一樣的：（表上寫的、實際的）。
fn strayed(kind: PlanKind, step: &StepTable, job: &AiJob) -> Vec<(String, String)> {
    let same = |a: &str, b: &str| match kind.remote_target() {
        true => a == b,
        false => low(a) == low(b),
    };
    let all = step.outputs.iter();
    all.filter_map(|output| Some((output.to.clone(), actual(kind, step, output, job)?)))
        .filter(|(wanted, real)| !same(wanted, real))
        .collect()
}

/// 計畫自己這一步動了什麼。
fn own_changes(kind: PlanKind, step: &StepTable, job: &AiJob) -> Own {
    let mut own = Own {
        gone: step.replaces().map(str::to_owned).collect(),
        ..Own::default()
    };
    if kind == PlanKind::Trash {
        let on = step.items.iter().filter(|row| row.on);
        own.gone.extend(on.filter_map(|row| row.from.clone()));
    }
    for output in &step.outputs {
        let to = actual(kind, step, output, job).unwrap_or_else(|| output.to.clone());
        match kind {
            PlanKind::Rename | PlanKind::Move => {
                let from = step.items[output.item].from.clone();
                own.moved.extend(from.map(|from| (from, to)));
            }
            PlanKind::Upload | PlanKind::Trash => {}
            _ if output.merge => own.filled.extend(output.inside().iter().cloned()),
            _ => own.made.push(to),
        }
    }
    own
}

fn unchecked(plan: &Plan, step: &StepTable, at: usize) -> Vec<String> {
    let items = plan.steps[at].items.iter().zip(&step.items);
    items
        .filter(|(_, row)| !row.on)
        .filter_map(|(item, _)| item.from.clone().or_else(|| item.to.clone()))
        .take(LISTED)
        .collect()
}

/// 還沒做（或不做）的一步。
fn untouched(sheet: &Sheet, at: usize, reason: Option<String>) -> StepReport {
    let step = &sheet.table().steps[at];
    StepReport {
        step: at as u32 + 1,
        action: sheet.plan().steps[at].kind,
        state: match step.on() {
            true => StepState::NotRun,
            false => StepState::Skipped,
        },
        unchecked: unchecked(sheet.plan(), step, at),
        reason,
        ..StepReport::default()
    }
}

/// 這一步會寫進「啟動」資料夾的地方，只有表上寫的那些名稱。
pub(crate) fn startup_names(step: &StepTable, places: &[StartupPlace]) -> Vec<StartupPlace> {
    let mut out = places.to_vec();
    for place in &mut out {
        let folder = low(&text(&place.folder));
        let into = |o: &&Output| {
            let up = Path::new(&o.to).parent();
            up.is_some_and(|up| low(&text(up)) == folder)
        };
        place.names = step
            .outputs
            .iter()
            .filter(into)
            .map(|o| name_of(&o.to))
            .collect();
    }
    out.retain(|place| !place.names.is_empty());
    out
}

impl PlanExec {
    pub(super) fn id(&self) -> u64 {
        self.ticket.id
    }

    fn kind(&self) -> PlanKind {
        self.sheet.plan().steps[self.at].kind
    }

    /// 輪到的這一步，使用者同意的樣子。
    fn step(&self) -> &StepTable {
        &self.table.steps[self.at]
    }

    /// 往下一步。
    fn next(&mut self) {
        self.at += 1;
        self.phase = Phase::Next;
        self.asked = false;
        self.tries = 0;
    }

    /// 換上重算的結果（跟同意的一樣，或使用者說照做）。
    fn adopt(&mut self, facts: Facts, known: Known) {
        self.facts = facts;
        self.known = known;
        self.own = Own::default();
    }
}

impl Main {
    /// 列給使用者勾；按確定才開始做。
    pub(crate) fn ai_ask_plan(
        &mut self,
        ticket: AiTicket,
        mut plan: Plan,
        extra: Vec<PlanExtra>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.ops.is_none() {
            return ticket.fail(t!(app_ai::no_file_ops));
        }
        if let Err(answer) = self.ai_plan_sites(&mut plan, cx) {
            return ticket.finish(answer);
        }
        ticket.set_status(JobStatus::Running);
        let startup = extra.iter().map(|e| !e.startup.is_empty()).collect();
        let opened = plan_check::open(plan, startup, self.archives.clone());
        let opened = cx.background_executor().spawn(opened);
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update_in(cx, |main, window, cx| {
                if ticket.cancelled() {
                    return ticket.finish_cancelled(None);
                }
                match opened {
                    Ok((sheet, known)) => {
                        main.ai_show_plan(ticket, sheet, known, extra, window, cx);
                    }
                    Err(why) => ticket.fail(why),
                }
            });
        })
        .detach();
    }

    fn ai_show_plan(
        &mut self,
        ticket: AiTicket,
        sheet: Sheet,
        known: Known,
        extra: Vec<PlanExtra>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let startup = extra.iter().map(|e| e.startup.clone()).collect();
        let answer = Box::new(
            move |main: &mut Main,
                  ticket: AiTicket,
                  answer: PlanAnswer,
                  window: &mut Window,
                  cx: &mut Context<Main>| {
                match answer {
                    PlanAnswer::Run(sheet) => {
                        main.ai_run_plan(ticket, sheet, known, extra, window, cx);
                    }
                    PlanAnswer::Declined(sheet, why) => {
                        let steps = (0..sheet.plan().steps.len())
                            .map(|at| untouched(&sheet, at, None))
                            .collect();
                        let report = PlanReport::of(steps, vec![why]);
                        ticket.finish_cancelled(Some(Answer::Plan(report)));
                    }
                }
            },
        );
        self.show_plan_asking(ticket, sheet, startup, answer, window, cx);
    }

    /// 開著的期間設定收緊了、或這一步要用的地方被換掉了：回原因。`done` 是已經做完幾步。
    fn plan_refusal(&self, folders: &[PathBuf], kind: PlanKind, done: usize) -> Option<String> {
        let remote = &self.settings.remote;
        if !remote.enabled {
            return Some(t!(app_ai::ai_turned_off).to_owned());
        }
        if let Some(why) = remote
            .allow
            .refusal("propose_plan")
            .or_else(|| remote.allow.refusal(tool_of(kind)))
        {
            return Some(why);
        }
        if !folders
            .iter()
            .all(|path| super::ai_propose::inside(path, &remote.folders))
        {
            return Some(match done {
                0 => t!(app_ai::ask_folder_removed).to_owned(),
                done => t!(app_ai::plan_folder_removed_after(done)),
            });
        }
        (!folders.iter().all(|path| in_place(path))).then(|| match done {
            0 => t!(app_ai::moved_before_start).to_owned(),
            done => t!(app_ai::plan_moved_after(done)),
        })
    }

    fn ai_run_plan(
        &mut self,
        ticket: AiTicket,
        sheet: Sheet,
        mut known: Known,
        extra: Vec<PlanExtra>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = ticket.id;
        // 取消了幾項才變成會被取代的：表上寫了，現在的樣子算數。
        known.replaced(&sheet);
        self.ai.executing.push(PlanExec {
            ticket,
            table: sheet.table().clone(),
            facts: sheet.facts().clone(),
            sheet: Arc::new(sheet),
            extra,
            at: 0,
            reports: Vec::new(),
            phase: Phase::Next,
            past: Past::default(),
            known,
            own: Own::default(),
            reply: None,
            stop: false,
            asked: false,
            taken: Arc::default(),
            tries: 0,
            remote: Vec::new(),
            strayed: Vec::new(),
            probe: None,
        });
        self.plan_on_stop(
            id,
            Box::new(
                move |main: &mut Main, _: &mut Window, _: &mut Context<Main>| {
                    if let Some(exec) = main.ai.executing.iter_mut().find(|e| e.ticket.id == id) {
                        exec.stop = true;
                    }
                },
            ),
        );
        // 別的視窗可能剛關掉開關或移掉資料夾。
        self.reload_ai(cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let more = this.update_in(cx, |main, window, cx| main.plan_advance(id, window, cx));
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 往前走一點；`false` 是整個計畫結束了。
    fn plan_advance(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(found) = self.ai.executing.iter().position(|e| e.ticket.id == id) else {
            return false;
        };
        let mut exec = self.ai.executing.remove(found);
        if self.plan_step(&mut exec, window, cx) {
            self.ai.executing.push(exec);
            return true;
        }
        self.plan_close(exec, cx);
        // 視窗在等計畫停下才關。
        self.close_if_done(window, cx);
        false
    }

    fn plan_step(
        &mut self,
        exec: &mut PlanExec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let halted = exec.stop || exec.ticket.cancelled();
        match std::mem::replace(&mut exec.phase, Phase::Next) {
            Phase::Running(job) => {
                if halted {
                    job.cancel();
                    self.cancel_ai_transfer(job.id);
                }
                if !job.finished() {
                    exec.ticket.set_status(match job.status() {
                        JobStatus::WaitingUser => JobStatus::WaitingUser,
                        _ => JobStatus::Running,
                    });
                    exec.phase = Phase::Running(job);
                    return true;
                }
                let taken =
                    std::mem::take(&mut *exec.taken.lock().unwrap_or_else(PoisonError::into_inner));
                let probe = exec.probe.take();
                if !halted && !taken.is_empty() {
                    return self.plan_name_taken(exec, taken, cx);
                }
                let Some(agreed) = probe else {
                    return self.plan_step_ended(exec, &job, cx);
                };
                if halted {
                    return false;
                }
                if let Some(Answer::Error { message, .. }) = job.result() {
                    self.plan_fail(exec, message, cx);
                    return false;
                }
                self.plan_ask(exec, agreed, cx);
                true
            }
            _ if halted => false,
            Phase::Checking(slot) => {
                let found = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                match found {
                    Some(found) => self.plan_checked(exec, found, window, cx),
                    None => {
                        exec.phase = Phase::Checking(slot);
                        true
                    }
                }
            }
            Phase::Asking(since, agreed) => {
                let now = cx.background_executor().now();
                let waited = now.saturating_duration_since(since);
                match exec.reply.take() {
                    Some(true) => {
                        exec.adopt(agreed.facts, agreed.known);
                        exec.remote.clear();
                        exec.strayed.clear();
                        // 後面的步驟跟著變的也寫在問句裡了。
                        let steps = agreed.table.steps.into_iter().enumerate();
                        for (at, step) in steps.skip(exec.at) {
                            exec.table.steps[at] = step;
                        }
                        exec.asked = true;
                        // 回答的期間可能又變了：再看一次，一樣才做。
                        self.plan_check_step(exec, cx)
                    }
                    Some(false) => {
                        self.plan_fail(exec, t!(app_ai::plan_said_stop).to_owned(), cx);
                        false
                    }
                    None if waited >= PATIENCE => {
                        self.plan_fail(exec, t!(app_ai::plan_no_answer).to_owned(), cx);
                        false
                    }
                    None => {
                        exec.phase = Phase::Asking(since, agreed);
                        true
                    }
                }
            }
            Phase::Next => {
                if exec.at >= exec.table.steps.len() {
                    return false;
                }
                if !exec.sheet.step_on(exec.at) {
                    let why = plan_words::never(&exec.sheet, exec.at);
                    let report = untouched(&exec.sheet, exec.at, why);
                    self.plan_progress(exec.ticket.id, exec.at, StepState::Skipped, None, cx);
                    exec.reports.push(report);
                    let step = &exec.sheet.plan().steps[exec.at];
                    exec.past
                        .record(step, &exec.sheet.table().steps[exec.at], |_, _| None);
                    exec.next();
                    return true;
                }
                self.plan_check_step(exec, cx)
            }
        }
    }

    /// 用現在的磁碟重算這一步。
    fn plan_check_step(&mut self, exec: &mut PlanExec, cx: &mut Context<Self>) -> bool {
        exec.ticket.set_status(JobStatus::Running);
        let check = Check {
            sheet: exec.sheet.clone(),
            facts: exec.facts.clone(),
            past: exec.past.clone(),
            table: exec.table.clone(),
            at: exec.at,
            known: exec.known.clone(),
            own: exec.own.clone(),
            archives: self.archives.clone(),
            asked: exec.asked,
            remote: exec.remote.clone(),
            strayed: exec.strayed.clone(),
        };
        let slot = Arc::new(Mutex::new(None));
        exec.phase = Phase::Checking(slot.clone());
        cx.background_executor()
            .spawn(async move {
                let found = plan_check::check(check).await;
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
            })
            .detach();
        true
    }

    /// 重算好了：一樣就做，不一樣就問。
    fn plan_checked(
        &mut self,
        exec: &mut PlanExec,
        found: Checked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(gone) = &found.gone {
            let why = t!(app_ai::plan_source_gone(&name_of(&text(gone))));
            self.plan_fail(exec, why, cx);
            return false;
        }
        if found.question.is_none() {
            exec.table.steps[exec.at] = found.table.steps[exec.at].clone();
            exec.adopt(found.facts, found.known);
            return self.plan_start_step(exec, window, cx);
        }
        if exec.remote.is_empty() {
            self.plan_ask(exec, found, cx);
            return true;
        }
        let kind = exec.kind();
        let title = exec.ticket.title.clone();
        let job = AiJob::new(
            STEP_JOB.fetch_add(1, Ordering::Relaxed),
            tool_of(kind),
            title,
            Vec::new(),
        );
        exec.phase = Phase::Running(job.clone());
        let step = &found.table.steps[exec.at];
        self.plan_transfer(exec, step, true, AiTicket(job), window, cx);
        self.ai_watch_ticks(window, cx);
        exec.probe = Some(found);
        true
    }

    /// 停下來問；回答在 `exec.reply`。
    fn plan_ask(&mut self, exec: &mut PlanExec, agreed: Checked, cx: &mut Context<Self>) {
        let id = exec.ticket.id;
        let question = agreed.question.clone().unwrap_or_default();
        exec.phase = Phase::Asking(cx.background_executor().now(), Box::new(agreed));
        exec.reply = None;
        exec.ticket.set_status(JobStatus::WaitingUser);
        self.plan_progress(id, exec.at, StepState::Asking, None, cx);
        let reply = Box::new(
            move |main: &mut Main, go_on: bool, _: &mut Window, _: &mut Context<Main>| {
                if let Some(exec) = main.ai.executing.iter_mut().find(|e| e.ticket.id == id) {
                    exec.reply = Some(go_on);
                }
            },
        );
        self.plan_question(id, question, reply, cx);
    }

    /// 引擎說要用的名稱已經有人用，什麼都還沒傳：遠端的記下來重算（換了名稱再問一次有沒有
    /// 人用，都沒有才停下來問使用者）；本機的重看磁碟。
    fn plan_name_taken(
        &mut self,
        exec: &mut PlanExec,
        taken: Vec<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        exec.tries += 1;
        let remote = exec.kind().remote_target();
        if exec.tries > if remote { TRIES.0 } else { TRIES.1 } {
            self.plan_fail(exec, t!(app_ai::plan_exists).to_owned(), cx);
            return false;
        }
        if remote {
            let step = &exec.sheet.plan().steps[exec.at];
            let there = step.connection.clone().unwrap_or_default();
            exec.facts
                .remote
                .extend(taken.iter().map(|path| (there.clone(), path.clone())));
            exec.remote.extend(taken);
        }
        self.plan_check_step(exec, cx)
    }

    /// 停在現在這一步：它沒做。
    fn plan_fail(&mut self, exec: &mut PlanExec, why: String, cx: &mut Context<Self>) {
        let mut report = untouched(&exec.sheet, exec.at, Some(why.clone()));
        report.state = StepState::Failed;
        exec.reports.push(report);
        self.plan_progress(exec.ticket.id, exec.at, StepState::Failed, Some(why), cx);
    }

    fn plan_start_step(
        &mut self,
        exec: &mut PlanExec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let kind = exec.kind();
        if !exec.step().on() {
            let why = plan_words::why_not(exec.step());
            self.plan_fail(exec, why, cx);
            return false;
        }
        let folders = &self.settings.remote.folders;
        let used = step_folders(kind, exec.step(), &exec.extra[exec.at].startup, |path| {
            super::ai_propose::inside(path, folders)
        });
        let done = exec
            .reports
            .iter()
            .filter(|r| r.state == StepState::Done)
            .count();
        if let Some(why) = self.plan_refusal(&used, kind, done) {
            self.plan_fail(exec, why, cx);
            return false;
        }

        self.plan_progress(exec.ticket.id, exec.at, StepState::Running, None, cx);
        exec.ticket.set_status(JobStatus::Running);
        exec.ticket.progress(JobProgress {
            items_done: exec.at as u64,
            items_total: exec.table.steps.len() as u64,
            ..JobProgress::default()
        });

        let mut job = AiJob::new(
            STEP_JOB.fetch_add(1, Ordering::Relaxed),
            tool_of(kind),
            exec.ticket.title.clone(),
            used,
        );
        if let Some(own) = Arc::get_mut(&mut job) {
            // 這一步做的事之後可以復原，記在整個計畫名下。
            own.logged = exec.ticket.logged.clone();
            own.step = Some(exec.at as u32 + 1);
            if let Some(task) = exec.ticket.task.get() {
                let _ = own.task.set(task.clone());
            }
        }
        job.confirm();
        exec.phase = Phase::Running(job.clone());
        // 要建的資料夾已經有了（表上寫了，或問過了）：直接用它。名稱都沒變的也不用動。
        let step = exec.step();
        let mut on = step.items.iter().filter(|row| row.on);
        if step.existing || on.all(|row| unchanged(kind, row)) {
            let made = step.outputs.iter().filter(|_| step.existing);
            let done: Vec<_> = made
                .map(|output| Changed {
                    from: output.to.clone(),
                    to: Some(output.to.clone()),
                })
                .collect();
            job.finish(Answer::Proposed(Proposed {
                done_total: done.len() as u64,
                done,
                complete: true,
                ..Default::default()
            }));
            return true;
        }
        self.plan_submit(exec, AiTicket(job), window, cx);
        self.ai_watch_ticks(window, cx);
        true
    }

    /// 交給單獨做那件事的同一套；名稱、可以取代哪些全部照表。
    fn plan_submit(
        &mut self,
        exec: &PlanExec,
        ticket: AiTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = exec.kind();
        let step = exec.step();
        let extra = &exec.extra[exec.at];
        // 表上寫明、按了確定的「啟動」資料夾位置：只給這一步表上的那些名稱。
        let startup = startup_names(step, &extra.startup);
        if !startup.is_empty() {
            ticket.ask_startup(startup);
            ticket.allow_startup(None);
        }
        let on: Vec<_> = step.items.iter().filter(|row| row.on).collect();
        let froms: Vec<String> = on.iter().filter_map(|row| row.from.clone()).collect();
        let targets = || froms.iter().map(|p| target(p)).collect::<Vec<_>>();
        let into = PathBuf::from(step.into.clone().unwrap_or_default());
        let first = step.outputs.first().map(|o| PathBuf::from(&o.to));
        let first = first.unwrap_or_default();
        let leaf = |path: &Path| path.file_name().unwrap_or_default().to_owned();
        let from_of = |output: &Output| step.items[output.item].from.clone().unwrap_or_default();

        let exact = Exact {
            places: step
                .outputs
                .iter()
                .map(|output| {
                    let from = match kind {
                        // 包一層的，空的是整包。
                        PlanKind::Extract if step.wrapped => String::new(),
                        PlanKind::Extract => output.top().unwrap_or_default().to_owned(),
                        _ => from_of(output),
                    };
                    (PathBuf::from(from), PathBuf::from(&output.to))
                })
                .collect(),
            merge: step
                .outputs
                .iter()
                .filter(|o| o.merge)
                .map(|o| PathBuf::from(&o.to))
                .collect(),
            replace: step.replaces().map(PathBuf::from).collect(),
        };
        let replace = !exact.replace.is_empty() || !exact.merge.is_empty();
        // 改名、搬移、回收筒、建資料夾：照提議那一套記帳。
        let mut approved: Option<Vec<PathBuf>> = Some(froms.iter().map(PathBuf::from).collect());
        let request = match kind {
            PlanKind::NewFolder => {
                approved = Some(vec![first.clone()]);
                Request::CreateFolder {
                    parent: first.parent().unwrap_or(&first).to_path_buf(),
                    name: leaf(&first),
                }
            }
            PlanKind::Rename => {
                let all = step.outputs.iter();
                let all: Vec<_> = all
                    .filter(|o| !unchanged(kind, &step.items[o.item]))
                    .collect();
                Request::RenameMany {
                    items: all.iter().map(|o| target(&from_of(o))).collect(),
                    names: all.iter().map(|o| leaf(Path::new(&o.to))).collect(),
                }
            }
            PlanKind::Move => Request::Move {
                items: targets(),
                into,
            },
            PlanKind::Trash => Request::Recycle { items: targets() },
            PlanKind::Compress => {
                approved = None;
                let Some(format) = extra.format else {
                    return ticket.fail(t!(app_ai::unknown_job));
                };
                Request::Compress(Compress {
                    items: targets(),
                    into: first.parent().unwrap_or(&first).to_path_buf(),
                    name: leaf(&first),
                    format,
                    level: Level::Normal,
                    password: None,
                    replace,
                })
            }
            PlanKind::Extract => {
                approved = None;
                let archive = PathBuf::from(froms.first().cloned().unwrap_or_default());
                let mut extract = Extract::new(archive, into);
                extract.mode = match step.wrapped {
                    true => ExtractMode::NewFolder,
                    false => ExtractMode::Here,
                };
                Request::Extract(extract)
            }
            PlanKind::Upload | PlanKind::Download => {
                return self.plan_transfer(exec, step, false, ticket, window, cx);
            }
        };
        let follows = matches!(
            kind,
            PlanKind::Move | PlanKind::Compress | PlanKind::Extract
        );
        let pane = self.active_id();
        let mut op = self.new_op(pane, request);
        op.reveal = false;
        op.ai = Some(AiOp {
            ticket,
            replace,
            warnings: Vec::new(),
            report: approved.map(|approved| {
                Box::new(Report {
                    approved,
                    failed: Vec::new(),
                    unchecked: Vec::new(),
                    replaceable: Vec::new(),
                })
            }),
            blocked: Vec::new(),
            exact: follows.then_some(exact),
        });
        self.submit(op, window, cx);
    }

    /// 上傳、下載。`probe`：只看要用的名稱有沒有人用，不傳。
    fn plan_transfer(
        &mut self,
        exec: &PlanExec,
        step: &StepTable,
        probe: bool,
        ticket: AiTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = exec.kind();
        let connection = exec.sheet.plan().steps[exec.at].connection.clone();
        let (Some(connection), Some(into)) = (connection, step.into.clone()) else {
            return ticket.fail(t!(app_ai::unknown_job));
        };
        let froms: Vec<String> = step
            .outputs
            .iter()
            .filter_map(|o| step.items[o.item].from.clone())
            .collect();
        let work = match kind {
            PlanKind::Upload => RemotePath::parse(&into).map(|into| AiWork::RemoteUpload {
                connection,
                sources: froms.iter().map(PathBuf::from).collect(),
                into,
                replace: false,
            }),
            _ => {
                let paths: Option<Vec<_>> = froms.iter().map(|p| RemotePath::parse(p)).collect();
                paths.map(|paths| AiWork::RemoteDownload {
                    connection,
                    paths,
                    into: PathBuf::from(into),
                })
            }
        };
        let Some(work) = work else {
            return ticket.fail(t!(app_ai::unknown_job));
        };
        let leaf = |path: &str| match path.rsplit(['/', '\\']).next() {
            Some(name) => name.to_owned(),
            None => path.to_owned(),
        };
        let names = froms.iter().zip(&step.outputs);
        let exact = ExactNames {
            names: names.map(|(from, o)| (from.clone(), leaf(&o.to))).collect(),
            taken: exec.taken.clone(),
            probe,
        };
        self.ai_remote_as(ticket, work, Some(exact), window, cx);
    }

    /// 一步做完了；`false` 是沒做成、整個停下。
    fn plan_step_ended(
        &mut self,
        exec: &mut PlanExec,
        job: &AiJob,
        cx: &mut Context<Self>,
    ) -> bool {
        let kind = exec.kind();
        let mut result = ended(job, kind, exec.step());
        // 問過還是有人用的名稱：其他的照做了，這幾個沒做成。
        for (index, row) in exec.step().items.iter().enumerate() {
            if !row.on && exec.sheet.on(exec.at, index) {
                result.ok = false;
                result.failed.push(Problem {
                    name: row.from.clone().unwrap_or_default(),
                    reason: plan_words::why_not(exec.step()),
                });
            }
        }
        // 實際位置跟表上不一樣：後面還有要做的就先停下來問；沒有了就不算照表做完。
        let odd = strayed(kind, exec.step(), job);
        if result.ok && !odd.is_empty() {
            exec.strayed.extend(odd.iter().cloned());
            if !exec.table.steps[exec.at + 1..].iter().any(StepTable::on) {
                result.ok = false;
                let lines = std::mem::take(&mut exec.strayed);
                let lines = lines.iter().map(|(a, b)| plan_words::strayed(a, b));
                let named = odd.into_iter().zip(lines);
                let failed = named.map(|((name, _), reason)| Problem { name, reason });
                result.failed.extend(failed);
            }
        }
        let reason = result.failed.first().map(|p| p.reason.clone());
        // 使用者叫停、這一步什麼都還沒做：是沒做，不是做不成。
        let stopped = (exec.stop || exec.ticket.cancelled())
            && job.status() == JobStatus::Cancelled
            && result.done.is_empty();
        if stopped {
            result.failed.clear();
        }
        let state = match (result.ok, stopped) {
            (true, _) => StepState::Done,
            (false, true) => StepState::NotRun,
            (false, false) => StepState::Failed,
        };
        exec.own = own_changes(kind, exec.step(), job);
        let step = &exec.sheet.plan().steps[exec.at];
        let agreed = &exec.table.steps[exec.at];
        exec.past
            .record(step, agreed, |_, output| actual(kind, agreed, output, job));
        result.done.truncate(LISTED);
        result.failed.truncate(LISTED);
        exec.reports.push(StepReport {
            step: exec.at as u32 + 1,
            action: kind,
            state,
            done: result.done,
            failed: result.failed,
            unchecked: unchecked(
                exec.sheet.plan(),
                &exec.sheet.table().steps[exec.at],
                exec.at,
            ),
            reason: reason.clone().filter(|_| !result.ok),
        });
        self.plan_progress(
            exec.ticket.id,
            exec.at,
            state,
            reason.filter(|_| !result.ok),
            cx,
        );
        exec.next();
        result.ok
    }

    /// 收尾：沒輪到的寫沒做，結果回給 AI。
    fn plan_close(&mut self, mut exec: PlanExec, cx: &mut Context<Self>) {
        let id = exec.ticket.id;
        while exec.reports.len() < exec.table.steps.len() {
            let at = exec.reports.len();
            exec.reports.push(untouched(&exec.sheet, at, None));
        }
        let halted = exec.stop || exec.ticket.cancelled();
        let notes = halted
            .then(|| t!(app_ai::plan_cancelled).to_owned())
            .into_iter()
            .collect();
        let report = Answer::Plan(PlanReport::of(exec.reports, notes));
        if halted {
            exec.ticket.finish_cancelled(Some(report));
        } else if self.settings.remote.enabled {
            exec.ticket.finish(report);
        } else {
            exec.ticket.finish(Answer::error(
                Refusal::NotAllowed,
                t!(app_ai::ai_turned_off),
            ));
        }
        self.plan_finished(id, cx);
    }
}

#[cfg(test)]
mod tests {
    use fm_core::remote::Transferred;

    use super::*;

    /// 遠端分大小寫：`/A/x` 與 `/a/x` 是兩個檔，各對各的；少回報一個就不算全部做完。
    #[::core::prelude::v1::test]
    fn remote_sources_are_told_apart_by_case() {
        let row = |from: &str, to: &str| Row {
            on: true,
            from: Some(from.into()),
            to: Some(to.into()),
            ..Row::default()
        };
        let step = StepTable {
            items: vec![row("/A/x", r"D:\w\x"), row("/a/x", r"D:\w\x (2)")],
            ..StepTable::default()
        };
        let both = [
            ("/a/x".to_owned(), r"D:\w\x (2)".to_owned()),
            ("/A/x".to_owned(), r"D:\w\x".to_owned()),
        ];
        let run = |placed: &[(String, String)]| {
            let job = AiJob::new(1, "remote_download", String::new(), Vec::new());
            job.set_placed(placed.to_vec());
            job.finish(Answer::Transferred(Transferred {
                complete: true,
                ..Transferred::default()
            }));
            ended(&job, PlanKind::Download, &step)
        };
        let all = run(&both);
        assert!(all.ok);
        let to: Vec<_> = all.done.iter().filter_map(|c| c.to.as_deref()).collect();
        assert_eq!(to, [r"D:\w\x", r"D:\w\x (2)"]);
        let one = run(&both[..1]);
        assert!(!one.ok);
        assert_eq!((one.done.len(), one.failed.len()), (1, 1));
        assert_eq!(one.failed[0].name, "/A/x");
    }
}
