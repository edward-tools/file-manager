//! AI 的整個計畫（1.6 Q3）的畫面：勾選、連帶取消、進度與停下來問。

use std::sync::Mutex;

use fm_app::main_view::Dialog;
use fm_app::main_view::plan::{PlanAnswer, PlanAsk};
use fm_core::ai_job::{AiJob, AiTicket};
use fm_core::ai_plan::{Plan, PlanItem, PlanKind, PlanStep, StepState};
use fm_core::plan_disk::Seen;
use fm_core::plan_sheet::{Facts, Sheet};

use super::*;

/// 壓縮後上傳。
fn two_steps() -> Sheet {
    let step = |kind, into: &str, from: &str, to: &str| PlanStep {
        kind,
        into: Some(into.into()),
        connection: matches!(kind, PlanKind::Upload).then(|| "nas".into()),
        items: vec![PlanItem {
            from: Some(from.into()),
            to: Some(to.into()),
            checked: true,
        }],
        ..PlanStep::default()
    };
    let plan = Plan {
        steps: vec![
            step(
                PlanKind::Compress,
                r"D:\w\all.zip",
                r"D:\w\all",
                r"D:\w\all.zip",
            ),
            step(PlanKind::Upload, "/in", r"D:\w\all.zip", "/in/all.zip"),
        ],
    };
    let look = |path: &str| {
        (!path.ends_with("all.zip")).then_some(Seen {
            folder: true,
            link: false,
        })
    };
    Sheet::open_on(plan, Facts::new(2), Arc::new(look)).unwrap()
}

type Answers = Arc<Mutex<Vec<(bool, Vec<bool>)>>>;

/// 開出計畫視窗，回傳收到的回答：（按了確定沒有、每一步做不做）。
fn show(app: &mut App, job: &Arc<AiJob>) -> Answers {
    let answers = Answers::default();
    let (main, ticket, got) = (app.main.clone(), AiTicket(job.clone()), answers.clone());
    app.cx.update(|window, cx| {
        main.update(cx, |main, cx| {
            let answer = Box::new(
                move |_: &mut Main,
                      ticket: AiTicket,
                      answer,
                      _: &mut gpui_kit::Window,
                      _: &mut gpui_kit::Context<Main>| {
                    let (yes, sheet) = match answer {
                        PlanAnswer::Run(sheet) => (true, sheet),
                        PlanAnswer::Declined(sheet, _) => (false, sheet),
                    };
                    let on = sheet.table().steps.iter().map(|s| s.on()).collect();
                    got.lock().unwrap().push((yes, on));
                    drop(ticket);
                },
            );
            main.show_plan(ticket, two_steps(), answer, window, cx);
        });
    });
    app.settle();
    app.advance(1_000);
    answers
}

fn job() -> Arc<AiJob> {
    AiJob::new(1, "propose_plan", String::new(), Vec::new())
}

impl App {
    fn plan_click(&mut self, id: &'static str, index: usize) {
        self.cx.update(|window, cx| window.click((id, index), cx));
        self.settle();
    }

    fn shows(&mut self, id: &'static str, index: usize) -> bool {
        self.cx
            .update(|window, _| window.try_find((id, index)).is_some())
    }

    fn asked(&mut self, check: impl FnOnce(&PlanAsk) -> Vec<bool>) -> Vec<bool> {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::AiPlan(ask)) => check(ask),
            _ => panic!("沒有計畫視窗"),
        })
    }
}

#[gpui_kit::test]
fn unticking_a_step_takes_the_one_that_needs_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let job = job();
    let answers = show(&mut app, &job);
    let both = |ask: &PlanAsk| vec![ask.sheet.on(0, 0), ask.sheet.on(1, 0)];
    assert_eq!(app.asked(both), [true, true]);
    app.plan_click("plan-step", 0);
    assert_eq!(app.asked(both), [false, false]);
    // 跟著取消的按不動。
    app.plan_click("plan-item", 100_000);
    app.plan_click("plan-step", 1);
    assert_eq!(app.asked(both), [false, false]);
    // 一項都不做：「確定」按不下去。
    app.click("plan-ok");
    assert!(answers.lock().unwrap().is_empty());
    app.plan_click("plan-item", 0);
    app.plan_click("plan-item", 100_000);
    assert_eq!(app.asked(both), [true, false]);
    app.click("plan-ok");
    assert_eq!(*answers.lock().unwrap(), [(true, vec![true, false])]);
    assert!(app.shows("plan-panel", 1));
}

/// 截圖用的每個樣子都擺得出來（`FM_DEMO_PLAN`）。
#[gpui_kit::test]
fn every_demo_stage_shows_the_plan(cx: &mut TestAppContext) {
    for stage in ["ask", "running", "question", "done"] {
        let mut app = open(cx, PROJECT);
        let main = app.main.clone();
        app.cx
            .update(|window, cx| main.update(cx, |m, cx| m.demo_plan(stage, window, cx)));
        app.settle();
        if stage == "ask" {
            let steps = app.asked(|ask| {
                let steps = 0..ask.sheet.plan().steps.len();
                steps.map(|at| ask.sheet.step_on(at)).collect()
            });
            // 沒勾壓縮，上傳跟著取消；其他的都做。
            assert_eq!(steps.len(), 20);
            assert_eq!(steps[..4], [true, true, false, false]);
            assert!(steps[4..].iter().all(|on| *on));
        } else {
            assert!(app.shows("plan-panel", 1), "{stage}");
            let asks = app.read(|m| m.ai.plans[0].question.is_some());
            assert_eq!(asks, stage == "question");
        }
    }
}

#[gpui_kit::test]
fn cancelling_runs_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let job = job();
    let answers = show(&mut app, &job);
    app.keys("escape");
    assert_eq!(*answers.lock().unwrap(), [(false, vec![true, true])]);
    assert!(!app.shows("plan-panel", 1));
}

#[gpui_kit::test]
fn the_panel_asks_shows_where_it_stopped_and_can_then_be_closed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let job = job();
    show(&mut app, &job);
    app.click("plan-ok");
    let asked = Arc::new(Mutex::new(None));
    let (main, got) = (app.main.clone(), asked.clone());
    app.cx.update(|_, cx| {
        main.update(cx, |main, cx| {
            main.plan_progress(1, 0, StepState::Done, None, cx);
            main.plan_progress(1, 1, StepState::Asking, None, cx);
            let reply = Box::new(
                move |_: &mut Main,
                      go_on,
                      _: &mut gpui_kit::Window,
                      _: &mut gpui_kit::Context<Main>| {
                    *got.lock().unwrap() = Some(go_on);
                },
            );
            main.plan_question(1, "目的地多了同名的檔案。".into(), reply, cx);
        });
    });
    app.settle();
    assert!(!app.shows("plan-close", 1));
    app.plan_click("plan-stop", 1);
    assert_eq!(*asked.lock().unwrap(), Some(false));
    assert!(!app.shows("plan-stop", 1));
    let main = app.main.clone();
    app.cx
        .update(|_, cx| main.update(cx, |main, cx| main.plan_finished(1, cx)));
    app.settle();
    let states = app.read(|m| {
        let steps = &m.ai.plans[0].plan.steps;
        steps.iter().map(|s| s.state).collect::<Vec<_>>()
    });
    assert_eq!(states, [StepState::Done, StepState::NotRun]);
    app.plan_click("plan-close", 1);
    assert!(!app.shows("plan-panel", 1));
}

#[gpui_kit::test]
fn stop_reaches_the_runner_once_and_the_panel_says_what_was_not_done(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let job = job();
    show(&mut app, &job);
    app.click("plan-ok");
    let stopped = Arc::new(Mutex::new(0));
    let (main, got) = (app.main.clone(), stopped.clone());
    app.cx.update(|_, cx| {
        main.update(cx, |main, cx| {
            main.plan_on_stop(
                1,
                Box::new(
                    move |_: &mut Main,
                          _: &mut gpui_kit::Window,
                          _: &mut gpui_kit::Context<Main>| {
                        *got.lock().unwrap() += 1;
                    },
                ),
            );
            main.plan_progress(1, 0, StepState::Done, None, cx);
            main.plan_progress(1, 1, StepState::Running, None, cx);
        });
    });
    app.settle();
    app.plan_click("plan-halt", 1);
    assert_eq!(*stopped.lock().unwrap(), 1);
    assert!(!app.shows("plan-halt", 1));
    let main = app.main.clone();
    app.cx
        .update(|_, cx| main.update(cx, |main, cx| main.plan_finished(1, cx)));
    app.settle();
    let states = app.read(|m| {
        let steps = &m.ai.plans[0].plan.steps;
        steps.iter().map(|s| s.state).collect::<Vec<_>>()
    });
    assert_eq!(states, [StepState::Done, StepState::NotRun]);
    assert!(app.shows("plan-close", 1));
}

/// 功能搜尋框開著時 AI 的視窗排在後面：選了功能不執行，留著 AI 的視窗。
#[gpui_kit::test]
fn a_command_does_not_run_over_a_waiting_ai_window(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-shift-p");
    app.type_text("雙欄");
    let job = job();
    let answers = show(&mut app, &job);
    app.keys("enter");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::AiPlan(_)))));
    assert!(!app.read(|m| m.ws.tab().dual));
    // 焦點留在 AI 的視窗上：Esc 是回答它。
    app.advance(1_000);
    app.keys("escape");
    assert_eq!(answers.lock().unwrap().len(), 1);
}
