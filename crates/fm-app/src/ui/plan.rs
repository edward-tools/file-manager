//! AI 的整個計畫（1.6 Q3）：勾選用的視窗與做的時候的進度面板。
//! 樣子照 AI 提議搬移的視窗與檔案工作的結果面板。

use fm_core::ai_plan::{PlanKind, PlanStep, StepState};
use fm_core::plan_sheet::StepTable;
use fm_core::t;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::activity::{band, row};
use super::ai_ask::{hover, short};
use super::dialogs::note;
use super::overlay::{button, buttons, card, disabled};
use super::{icon, line, text_button};
use crate::main_view::Main;
use crate::main_view::plan::{PlanAsk, PlanRun};
use crate::main_view::plan_run::startup_names;
use crate::main_view::plan_words;
use crate::theme::{Palette, SMALL};

fn visible(text: &str) -> String {
    fm_core::format::visible(text)
}

/// 路徑的最後一段。
fn leaf(path: &str) -> &str {
    let path = path.trim_end_matches(['\\', '/']);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn parent(path: &str) -> &str {
    let path = path.trim_end_matches(['\\', '/']);
    path.rfind(['\\', '/']).map_or("", |at| &path[..at])
}

/// 「1. 搬移（3 項）」。
fn heading(at: usize, step: &PlanStep) -> String {
    let what = match step.kind {
        PlanKind::NewFolder => t!(app_ai::plan_new_folder),
        PlanKind::Rename => t!(app_ai::plan_rename),
        PlanKind::Move => t!(app_ai::plan_move),
        PlanKind::Trash => t!(app_ai::plan_trash),
        PlanKind::Compress => t!(app_ai::plan_compress),
        PlanKind::Extract => t!(app_ai::plan_extract),
        PlanKind::Upload => t!(app_ai::plan_upload),
        PlanKind::Download => t!(app_ai::plan_download),
    };
    t!(app_ai::plan_step(at + 1, what, step.items.len()))
}

/// 這一步做到哪裡：目的資料夾、壓縮檔、連線（`site` 是它的名稱）；位置照算好的表。
fn destination(step: &PlanStep, table: &StepTable, site: Option<&str>) -> Option<String> {
    let into = match step.kind {
        // 建在哪裡寫在項目那一行。
        PlanKind::NewFolder => return None,
        PlanKind::Compress => table.outputs.first().map(|o| &o.to),
        _ => table.into.as_ref(),
    };
    let into = visible(into.or(step.into.as_ref())?);
    Some(match (step.kind, site) {
        (PlanKind::Upload, Some(name)) => t!(app_ai::plan_upload_to(&visible(name), &into)),
        (PlanKind::Download, Some(name)) => t!(app_ai::plan_download_to(&visible(name), &into)),
        (PlanKind::Compress, _) => t!(app_ai::plan_compress_to(&into)),
        (PlanKind::Extract, _) => t!(app_ai::plan_extract_to(&into)),
        _ => t!(app_ai::ask_move_to(&into)),
    })
}

fn tick(table: &StepTable) -> IconName {
    match (table.on(), table.items.iter().all(|row| row.on)) {
        (false, _) => IconName::Square,
        (true, true) => IconName::SquareCheck,
        (true, false) => IconName::SquareMinus,
    }
}

/// 這一步勾著的東西會放進「啟動」資料夾：提醒，加上每一個完整位置。
fn startup_warning(ask: &PlanAsk, at: usize, colors: Palette) -> Option<impl IntoElement> {
    let places = ask.startup.get(at).map(Vec::as_slice).unwrap_or_default();
    let mut all_users = false;
    let mut paths = Vec::new();
    for place in startup_names(&ask.sheet.table().steps[at], places) {
        all_users |= place.all_users;
        for name in &place.names {
            paths.push(visible(&place.folder.join(name).to_string_lossy()));
        }
    }
    let warning = match (paths.is_empty(), all_users) {
        (true, _) => return None,
        (false, true) => t!(app_ai::startup_warning_all),
        (false, false) => t!(app_ai::startup_warning),
    };
    Some(
        div()
            .id(("plan-startup", at))
            .flex()
            .flex_col()
            .text_size(px(SMALL))
            .text_color(colors.warning)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(warning))
            .children(paths.into_iter().map(|path| div().child(path)))
            .test_support(),
    )
}

impl Main {
    pub(super) fn plan_card(&self, ask: &PlanAsk, colors: Palette, cx: &mut Context<Self>) -> Div {
        let sheet = &ask.sheet;
        let count = sheet.plan().steps.len();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, step) in sheet.plan().steps.iter().enumerate() {
            let table = &sheet.table().steps[at];
            let site = self.plan_site(step);
            let tint = if table.on() {
                colors.accent
            } else {
                colors.muted
            };
            rows.push(
                div()
                    .id(("plan-step", at))
                    .flex()
                    .flex_shrink_0()
                    .items_start()
                    .gap(px(6.))
                    .on_click(cx.listener(move |m, _, _, cx| m.toggle_plan_step(at, cx)))
                    .child(icon(tick(table), 15., tint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(line(heading(at, step)).font_weight(FontWeight::SEMIBOLD))
                            .when_some(destination(step, table, site.as_deref()), |this, to| {
                                this.child(div().text_size(px(SMALL)).child(to))
                            })
                            .children(startup_warning(ask, at, colors)),
                    )
                    .test_support()
                    .into_any_element(),
            );
            for index in 0..step.items.len() {
                rows.push(self.plan_item(ask, at, index, colors, cx));
            }
        }
        let chosen = (0..count).filter(|&s| sheet.step_on(s)).count();
        let ok = button("plan-ok", t!(app_ai::ask_ok), false, colors);
        let ok = if sheet.anything() {
            ok.on_click(cx.listener(|m, _, w, cx| m.answer_plan(true, w, cx)))
        } else {
            disabled(ok, colors)
        };
        card(t!(app_ai::plan_title(count)), colors)
            .w(px(640.))
            .child(note(t!(app_ai::ask_by_ai), colors))
            .child(
                div()
                    .id("plan-list")
                    .min_h_0()
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .track_scroll(&ask.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(rows)
                    .test_support(),
            )
            .child(note(t!(app_ai::plan_count(chosen, count)), colors))
            .child(
                buttons()
                    .child(
                        button("dialog-cancel", t!(app_remote::cancel), true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                            .test_support(),
                    )
                    .child(ok.test_support()),
            )
    }

    fn plan_item(
        &self,
        ask: &PlanAsk,
        step_at: usize,
        index: usize,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = ask.sheet.plan().steps[step_at].kind;
        // 從哪裡、到哪裡、要寫的話全部看算好的表。
        let item = &ask.sheet.table().steps[step_at].items[index];
        let said = plan_words::notes(&ask.sheet, step_at, index);
        let on = item.on;
        let symbol = if on {
            IconName::SquareCheck
        } else {
            IconName::Square
        };
        let tint = if on { colors.accent } else { colors.muted };
        // 建資料夾沒有來源：列新的那個。
        let main = item.from.as_deref().or(item.to.as_deref()).unwrap_or("");
        let full = match (&item.from, &item.to) {
            (Some(from), Some(to)) => format!("{from} → {to}"),
            _ => main.to_owned(),
        };
        let new_name = match (kind, &item.to) {
            (PlanKind::Rename, Some(to)) => Some(format!("→ {}", short(leaf(to)))),
            _ => None,
        };
        let small = || div().text_size(px(SMALL));
        hover(
            ("plan-item", step_at * 100_000 + index),
            String::new(),
            &full,
        )
        .flex()
        .flex_shrink_0()
        .items_start()
        .gap(px(6.))
        .pl(px(21.))
        .when(said.blocked.is_some(), |this| this.opacity(0.6))
        .on_click(cx.listener(move |m, _, _, cx| m.toggle_plan_item(step_at, index, cx)))
        .child(icon(symbol, 15., tint))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(line(short(leaf(main))))
                .when_some(new_name, |this, name| this.child(line(name)))
                .child(
                    line(short(parent(main)))
                        .text_size(px(SMALL))
                        .text_color(colors.muted),
                )
                .when_some(said.replaces, |this, old| {
                    let text = t!(app_ai::plan_replaces(&short(&old)));
                    this.child(small().text_color(colors.danger).child(text))
                })
                .when_some(said.note, |this, note| {
                    this.child(small().text_color(colors.muted).child(visible(&note)))
                })
                .when_some(said.blocked, |this, text| {
                    this.child(small().text_color(colors.warning).child(text))
                }),
        )
        .test_support()
        .into_any_element()
    }

    /// 按了確定之後：每一步做到哪。
    pub(super) fn plan_panel(
        &self,
        run: &PlanRun,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = run.id;
        let steps = &run.plan.steps;
        let done = steps.iter().filter(|s| s.state == StepState::Done).count();
        // 沒勾的不算。
        let total = steps
            .iter()
            .filter(|s| s.state != StepState::Skipped)
            .count();
        let title = match run.finished {
            false if run.stopping => t!(app_ai::plan_stopping).to_owned(),
            false => t!(app_ai::plan_running(done, total)),
            true if done == total => t!(app_ai::plan_done(done)),
            true => t!(app_ai::plan_stopped(done, total)),
        };
        let header = row()
            .flex_wrap()
            .justify_end()
            .child(line(title).flex_1().min_w(px(160.)))
            // 停下來問的時候，下面那一列已經有「停在這裡」。
            .when(
                !run.finished && !run.stopping && run.question.is_none(),
                |this| {
                    this.child(
                        text_button(
                            ("plan-halt", id as usize),
                            t!(app_ai::plan_halt),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, w, cx| m.stop_plan(id, w, cx)))
                        .test_support(),
                    )
                },
            )
            .when(run.finished, |this| {
                this.child(
                    text_button(
                        ("plan-close", id as usize),
                        t!(app_ai::close_notice),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(move |m, _, _, cx| m.close_plan(id, cx)))
                    .test_support(),
                )
            });
        let lines = steps
            .iter()
            .zip(&run.reasons)
            .enumerate()
            .map(|(at, (step, reason))| {
                let (symbol, word, tint) = match step.state {
                    StepState::Waiting => {
                        (IconName::Square, t!(app_ai::plan_waiting), colors.muted)
                    }
                    StepState::Running => (IconName::Play, t!(app_ai::plan_doing), colors.accent),
                    StepState::Asking => (IconName::Info, t!(app_ai::plan_asking), colors.warning),
                    StepState::Done => (IconName::Check, t!(app_ai::plan_step_done), colors.accent),
                    StepState::Failed => (IconName::Close, t!(app_ai::plan_failed), colors.danger),
                    StepState::Skipped => (IconName::Minus, t!(app_ai::plan_skipped), colors.muted),
                    StepState::NotRun => {
                        (IconName::Minus, t!(app_ai::plan_not_run), colors.warning)
                    }
                };
                let mut text = format!("{} — {word}", heading(at, step));
                if let Some(reason) = reason {
                    text = t!(app_ai::plan_why(&text, &visible(reason)));
                }
                row()
                    .flex_shrink_0()
                    .items_start()
                    .child(icon(symbol, 14., tint))
                    .child(div().flex_1().min_w_0().child(text))
            });
        let question = run.question.as_ref().map(|(question, _)| {
            row()
                .flex_wrap()
                .justify_end()
                .child(
                    // 要取代的檔全部列出來，可能很長。
                    div()
                        .id(("plan-question", id as usize))
                        .flex_1()
                        .min_w(px(200.))
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .child(visible(question)),
                )
                .child(
                    text_button(
                        ("plan-go", id as usize),
                        t!(app_ai::plan_go_on),
                        false,
                        colors,
                    )
                    .on_click(
                        cx.listener(move |m, _, w, cx| m.answer_plan_question(id, true, w, cx)),
                    )
                    .test_support(),
                )
                .child(
                    text_button(
                        ("plan-stop", id as usize),
                        t!(app_ai::plan_stop),
                        false,
                        colors,
                    )
                    .on_click(
                        cx.listener(move |m, _, w, cx| m.answer_plan_question(id, false, w, cx)),
                    )
                    .test_support(),
                )
        });
        band(colors)
            .id(("plan-panel", id as usize))
            .child(header)
            .child(
                div()
                    .id(("plan-progress", id as usize))
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .track_scroll(&run.scroll)
                    .flex()
                    .flex_col()
                    .children(lines),
            )
            .children(question)
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn extracting_does_not_say_it_moves() {
        let into = |kind| {
            let step = PlanStep {
                kind,
                into: Some(r"D:\x".into()),
                ..PlanStep::default()
            };
            destination(&step, &StepTable::default(), None).unwrap()
        };
        assert_ne!(into(PlanKind::Extract), into(PlanKind::Move));
        let made = PlanStep {
            kind: PlanKind::NewFolder,
            ..PlanStep::default()
        };
        let table = StepTable {
            into: Some(r"D:\x".into()),
            ..StepTable::default()
        };
        assert_eq!(destination(&made, &table, None), None);
        assert!(into(PlanKind::Extract).contains(r"D:\x"));
    }
}
