//! `propose_plan`（1.6 Q3）的畫面狀態：先列給使用者勾選，按確定之後顯示做到哪。
//!
//! 這裡只管畫面，真的動手的是呼叫的人：
//! 1. [`Main::show_plan`] 開視窗；回答經 `answer` 交回來（開著時設定有沒有收緊、
//!    路徑有沒有被換掉，由呼叫的人在拿到 `Run` 之後檢查）。
//! 2. 按了確定之後用 [`Main::plan_progress`] 更新每一步的狀態與原因。
//! 3. 某一步要停下來問：[`Main::plan_question`]。
//! 4. 全部做完或停下：[`Main::plan_finished`]；面板留著，使用者自己關。
//!
//! 使用者按面板上的「停下」：交給 [`Main::plan_on_stop`] 掛的那個。執行端用現有的取消
//! 方式停掉正在做的那一步，後面的都不做，再呼叫 `plan_finished`。

use std::sync::Arc;

use fm_core::ai_job::StartupPlace;
use fm_core::ai_job::{AiJob, AiTicket, JobStatus};
use fm_core::ai_plan::{Plan, StepState};
use fm_core::plan_sheet::Sheet;
use fm_core::t;
use gpui_kit::*;

use super::Main;
use super::ai_propose::PATIENCE;
use super::files::Dialog;

/// 使用者的回答。
pub enum PlanAnswer {
    /// 按了確定：照這張表做（[`Sheet::table`]）。
    Run(Sheet),
    /// 沒做：取消、等太久。第二欄是原因。
    Declined(Sheet, String),
}

pub type OnAnswer =
    Box<dyn FnOnce(&mut Main, AiTicket, PlanAnswer, &mut Window, &mut Context<Main>)>;
pub type OnStop = Box<dyn FnOnce(&mut Main, &mut Window, &mut Context<Main>)>;
pub type OnReply = Box<dyn FnOnce(&mut Main, bool, &mut Window, &mut Context<Main>)>;

/// 等使用者勾選的計畫。
pub struct PlanAsk {
    pub(crate) ticket: AiTicket,
    /// 勾選與算好的表；勾選一變就重算。
    pub sheet: Sheet,
    /// 每一步會寫進「啟動」資料夾的地方；沒有就是空的。
    pub(crate) startup: Vec<Vec<StartupPlace>>,
    pub(crate) scroll: ScrollHandle,
    answer: OnAnswer,
    _patience: Task<()>,
}

impl PlanAsk {
    pub(crate) fn job(&self) -> &Arc<AiJob> {
        &self.ticket.0
    }
}

/// 按了確定的計畫：面板照它畫。
pub struct PlanRun {
    pub id: u64,
    pub plan: Plan,
    /// 每一步沒做成的原因。
    pub reasons: Vec<Option<String>>,
    /// 停下來問的一句話與回答要交給誰。
    pub question: Option<(String, OnReply)>,
    pub finished: bool,
    /// 步驟多的時候跟著正在做的那一步捲。
    pub(crate) scroll: ScrollHandle,
    /// 使用者按了「停下」，還在等執行端收尾。
    pub stopping: bool,
    on_stop: Option<OnStop>,
}

impl Main {
    /// 列出計畫給使用者勾。
    pub fn show_plan(
        &mut self,
        ticket: AiTicket,
        sheet: Sheet,
        answer: OnAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_plan_asking(ticket, sheet, Vec::new(), answer, window, cx);
    }

    /// 同 [`Main::show_plan`]；`startup` 是每一步要在表上寫明的「啟動」資料夾位置。
    pub(crate) fn show_plan_asking(
        &mut self,
        ticket: AiTicket,
        sheet: Sheet,
        startup: Vec<Vec<StartupPlace>>,
        answer: OnAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ticket.set_status(JobStatus::WaitingUser);
        let job = ticket.id;
        let patience = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update_in(cx, |main, window, cx| main.plan_expired(job, window, cx));
        });
        let ask = PlanAsk {
            ticket,
            sheet,
            startup,
            scroll: ScrollHandle::new(),
            answer,
            _patience: patience,
        };
        self.show_dialog(Dialog::AiPlan(Box::new(ask)), window, cx);
    }

    fn asked_plan(&mut self) -> Option<&mut PlanAsk> {
        match &mut self.files.dialog {
            Some(Dialog::AiPlan(ask)) => Some(ask),
            _ => None,
        }
    }

    /// 勾或取消一整步。因為前面取消而跟著取消的步驟按不動。
    pub fn toggle_plan_step(&mut self, step: usize, cx: &mut Context<Self>) {
        let Some(ask) = self.asked_plan() else {
            return;
        };
        let Some(rows) = ask.sheet.table().steps.get(step).map(|s| &s.items) else {
            return;
        };
        // 能勾的都勾著了就全部取消，不然全部勾上。
        let free: Vec<usize> = (0..rows.len())
            .filter(|&i| rows[i].blocked.is_none())
            .collect();
        if free.is_empty() {
            return;
        }
        let items = &ask.sheet.plan().steps[step].items;
        let check = !free.iter().all(|&i| items[i].checked);
        ask.sheet.set_items(step, &free, check);
        cx.notify();
    }

    pub fn toggle_plan_item(&mut self, step: usize, item: usize, cx: &mut Context<Self>) {
        let Some(ask) = self.asked_plan() else {
            return;
        };
        if ask
            .sheet
            .row(step, item)
            .is_none_or(|row| row.blocked.is_some())
        {
            return;
        }
        let check = !ask.sheet.plan().steps[step].items[item].checked;
        ask.sheet.set_items(step, &[item], check);
        cx.notify();
    }

    /// 「確定」或「取消」。
    pub fn answer_plan(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asked_plan() else {
            return;
        };
        if yes && !ask.sheet.anything() {
            return;
        }
        let Some(Dialog::AiPlan(ask)) = self.end_dialog(window, cx) else {
            return;
        };
        let PlanAsk {
            ticket,
            sheet,
            answer,
            ..
        } = *ask;
        if ticket.cancelled() {
            return;
        }
        let reply = if yes {
            ticket.confirm();
            let mut plan = sheet.plan().clone();
            for (at, step) in plan.steps.iter_mut().enumerate() {
                if !sheet.step_on(at) {
                    step.state = StepState::Skipped;
                }
            }
            let reasons = vec![None; plan.steps.len()];
            self.ai.plans.push(PlanRun {
                id: ticket.id,
                plan,
                reasons,
                question: None,
                finished: false,
                scroll: ScrollHandle::new(),
                stopping: false,
                on_stop: None,
            });
            PlanAnswer::Run(sheet)
        } else {
            PlanAnswer::Declined(sheet, t!(app_ai::ask_declined).to_owned())
        };
        answer(self, ticket, reply, window, cx);
    }

    fn plan_expired(&mut self, job: u64, window: &mut Window, cx: &mut Context<Self>) {
        let is = |d: &Dialog| matches!(d, Dialog::AiPlan(ask) if ask.ticket.id == job);
        let ended = if self.files.dialog.as_ref().is_some_and(is) {
            self.end_dialog(window, cx)
        } else {
            let at = self.files.waiting.iter().position(is);
            at.and_then(|at| self.files.waiting.remove(at))
        };
        if let Some(Dialog::AiPlan(ask)) = ended {
            let PlanAsk {
                ticket,
                sheet,
                answer,
                ..
            } = *ask;
            let why = t!(app_ai::ask_timed_out).to_owned();
            answer(self, ticket, PlanAnswer::Declined(sheet, why), window, cx);
            self.say(t!(app_ai::ask_expired), cx);
        }
    }

    fn plan_run(&mut self, id: u64) -> Option<&mut PlanRun> {
        self.ai.plans.iter_mut().find(|run| run.id == id)
    }

    /// 按「停下」時要做的事。收到 `PlanAnswer::Run` 時掛上。
    pub fn plan_on_stop(&mut self, id: u64, stop: OnStop) {
        if let Some(run) = self.plan_run(id) {
            run.on_stop = Some(stop);
        }
    }

    /// 面板上的「停下」。正在問的那一句一起收掉。
    pub fn stop_plan(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.plan_run(id).filter(|r| !r.finished && !r.stopping) else {
            return;
        };
        run.stopping = true;
        run.question = None;
        let stop = run.on_stop.take();
        cx.notify();
        if let Some(stop) = stop {
            stop(self, window, cx);
        }
    }

    /// 第 `step` 步（從 0 起算）現在的狀態。
    pub fn plan_progress(
        &mut self,
        id: u64,
        step: usize,
        state: StepState,
        reason: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.plan_run(id) else {
            return;
        };
        if let Some(found) = run.plan.steps.get_mut(step) {
            found.state = state;
            run.reasons[step] = reason;
            if matches!(
                state,
                StepState::Running | StepState::Asking | StepState::Failed
            ) {
                run.scroll.scroll_to_item(step);
            }
            cx.notify();
        }
    }

    /// 停下來問使用者要不要照做；`reply` 收 `true`（照做）或 `false`（停在這裡）。
    pub fn plan_question(
        &mut self,
        id: u64,
        question: String,
        reply: OnReply,
        cx: &mut Context<Self>,
    ) {
        if let Some(run) = self.plan_run(id) {
            run.question = Some((question, reply));
            cx.notify();
        }
    }

    pub fn answer_plan_question(
        &mut self,
        id: u64,
        go_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = self.plan_run(id).and_then(|run| run.question.take());
        if let Some((_, reply)) = question {
            cx.notify();
            reply(self, go_on, window, cx);
        }
    }

    /// 做完或停下了：還在等的步驟標成沒做。
    pub fn plan_finished(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(run) = self.plan_run(id) else {
            return;
        };
        run.finished = true;
        run.question = None;
        for step in &mut run.plan.steps {
            if matches!(
                step.state,
                StepState::Waiting | StepState::Running | StepState::Asking
            ) {
                step.state = StepState::NotRun;
            }
        }
        cx.notify();
    }

    pub fn close_plan(&mut self, id: u64, cx: &mut Context<Self>) {
        self.ai.plans.retain(|run| run.id != id || !run.finished);
        cx.notify();
    }
}
