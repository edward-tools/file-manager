//! 截圖用：示範模式擺出 AI 整個計畫的幾個樣子（`FM_DEMO_PLAN`）。不動任何檔案。

use fm_core::ai_job::{AiJob, AiTicket};
use fm_core::ai_plan::{Plan, PlanItem, PlanKind, PlanStep, StepState};
use fm_core::plan_disk::Seen;
use fm_core::plan_sheet::{Facts, Sheet};
use fm_core::t;
use gpui_kit::*;

use super::words::d;
use crate::main_view::Main;
use crate::main_view::plan::PlanAnswer;

fn item(from: String, to: String) -> PlanItem {
    let some = |s: String| (!s.is_empty()).then_some(s);
    PlanItem {
        from: some(from),
        to: some(to),
        checked: true,
    }
}

fn step(kind: PlanKind, into: String, items: Vec<PlanItem>) -> PlanStep {
    PlanStep {
        kind,
        into: (!into.is_empty()).then_some(into),
        connection: (kind == PlanKind::Upload).then(|| d("家裡 NAS", "Home NAS").to_owned()),
        items,
        ..PlanStep::default()
    }
}

/// 二十步：有會取代的、有使用者沒勾的、有跟著取消的。
fn sample() -> Option<Sheet> {
    let base = d(r"D:\動作測試", r"D:\Action tests");
    let at = |name: &str| format!(r"{base}\{name}");
    let folder = at(d("整理", "Sorted"));
    let zip = at(d("整理.zip", "Sorted.zip"));
    let inside = |name: &str| format!(r"{folder}\{name}");

    let report = d("報告.docx", "Report.docx");
    let budget = d("預算 2027.xlsx", "Budget 2027.xlsx");
    // 併進去的資料夾裡已經有同名的預算表。
    let old = inside(budget);
    let mut steps = vec![
        step(
            PlanKind::NewFolder,
            String::new(),
            vec![item(String::new(), folder.clone())],
        ),
        PlanStep {
            replace: true,
            ..step(
                PlanKind::Move,
                folder.clone(),
                vec![
                    item(at(report), inside(report)),
                    item(at(budget), inside(budget)),
                ],
            )
        },
        step(
            PlanKind::Compress,
            zip.clone(),
            vec![item(folder.clone(), zip.clone())],
        ),
        step(
            PlanKind::Upload,
            "/backup".into(),
            vec![item(
                zip,
                d("/backup/整理.zip", "/backup/Sorted.zip").into(),
            )],
        ),
    ];
    for n in 1..=16 {
        let old = at(&format!("{} ({n}).pdf", d("掃描", "Scan")));
        let new = at(&format!("{} {n:02}.pdf", d("收據", "Receipt")));
        steps.push(step(PlanKind::Rename, String::new(), vec![item(old, new)]));
    }
    // 沒有真的檔案：下面這些當作已經在，其他的都沒有。
    let mut files = vec![at(report), at(budget), old];
    files.extend(
        steps
            .iter()
            .filter(|s| s.kind == PlanKind::Rename)
            .flat_map(|s| {
                let items = s.items.iter();
                items.filter_map(|item| item.from.clone())
            }),
    );
    let base = base.to_owned();
    let look = move |path: &str| {
        let up = path == folder || base.starts_with(path);
        (up || files.iter().any(|file| file == path)).then_some(Seen {
            folder: up,
            link: false,
        })
    };
    let facts = Facts::new(steps.len());
    let mut sheet = Sheet::open_on(Plan { steps }, facts, std::sync::Arc::new(look)).ok()?;
    sheet.set_items(2, &[0], false);
    Some(sheet)
}

impl Main {
    /// `stage`：`ask` 勾選視窗、`run` 進行中、`question` 停下來問、`done` 停下收尾、`holders` 誰占用視窗。
    pub fn demo_plan(&mut self, stage: &str, window: &mut Window, cx: &mut Context<Self>) {
        // 「誰占用」視窗也在這裡擺。
        if stage == "holders" {
            let file = d(r"D:\動作測試\使用中.docx", r"D:\Action tests\In use.docx");
            return self.show_holders(file.into(), window, cx);
        }
        let ticket = AiTicket(AiJob::new(1, "propose_plan", String::new(), Vec::new()));
        let stage = stage.to_owned();
        let shown = stage.clone();
        let answer = Box::new(
            move |main: &mut Main,
                  ticket: AiTicket,
                  answer: PlanAnswer,
                  _: &mut Window,
                  cx: &mut Context<Main>| {
                if !matches!(answer, PlanAnswer::Run(_)) {
                    return;
                }
                let id = ticket.id;
                main.plan_progress(id, 0, StepState::Done, None, cx);
                main.plan_progress(id, 1, StepState::Done, None, cx);
                match stage.as_str() {
                    "question" => {
                        main.plan_progress(id, 4, StepState::Asking, None, cx);
                        // 跟真的停下來問一樣的句子（第 5 步是改名）。
                        let taken = d("收據 01.pdf", "Receipt 01.pdf");
                        let question = t!(app_ai::plan_ask_taken(taken));
                        let reply = Box::new(
                            |_: &mut Main, _: bool, _: &mut Window, _: &mut Context<Main>| {},
                        );
                        main.plan_question(id, question, reply, cx);
                    }
                    "done" => {
                        let why = d(
                            "別的程式正在使用，沒有動。",
                            "Another program is using it, so it wasn't changed.",
                        );
                        main.plan_progress(id, 4, StepState::Failed, Some(why.into()), cx);
                        main.plan_finished(id, cx);
                    }
                    _ => main.plan_progress(id, 4, StepState::Running, None, cx),
                }
            },
        );
        let Some(sheet) = sample() else {
            return;
        };
        self.show_plan(ticket, sheet, answer, window, cx);
        if shown != "ask" {
            self.answer_plan(true, window, cx);
        }
    }
}
