//! 狀態列上方的部分：進度、做完的那一行、沒成功的逐項原因。

use std::path::{Path, PathBuf};

use fm_core::ai_job::{AiJob, JobStatus};
use fm_core::fileops::{self, Report};
use fm_core::ops::Progress;
use fm_core::t;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::panels::{Fold, Panel};
use super::{icon, line, progress_bar, text_button};
use crate::main_view::ai_jobs::prefix;
use crate::main_view::{JobState, Main, Running};
use crate::theme::{self, Palette, SMALL};

fn percent(running: &Running) -> Option<u64> {
    let p = &running.progress;
    (p.bytes_done.min(p.bytes_total) * 100)
        .checked_div(p.bytes_total)
        .or_else(|| (p.items_total > 1).then(|| (p.items_done * 100 / p.items_total) as u64))
}

fn fraction_of(progress: &Progress) -> Option<f32> {
    (progress.bytes_total > 0)
        .then(|| progress.bytes_done.min(progress.bytes_total) as f32 / progress.bytes_total as f32)
}

/// 接收到哪裡了；不知道總大小時只說在接收。
fn received(progress: &Progress) -> String {
    match fraction_of(progress) {
        Some(fraction) => format!("{}%", (fraction * 100.) as u32),
        None => t!(app_archive::receiving).into(),
    }
}

/// 一個工作現在的狀況。
pub fn job_status(running: &Running) -> String {
    match running.state {
        _ if running.paused() && !running.cancelling => {
            percent(running).filter(|&n| n > 0).map_or_else(
                || t!(app_archive::paused).into(),
                |n| format!("{} {n}%", t!(app_archive::paused)),
            )
        }
        JobState::Stalled => t!(app_archive::stalled).into(),
        _ if running.cancelling => t!(app_archive::stopping).into(),
        JobState::Queued => t!(app_archive::queued).into(),
        JobState::Running => {
            let p = &running.progress;
            let mut text = percent(running)
                .map_or_else(|| t!(app_archive::working).into(), |n| format!("{n}%"));
            if p.items_total > 1 {
                text.push_str(&t!(app_archive::items_done(p.items_done, p.items_total)));
            }
            text
        }
    }
}

/// AI 的看內容、雜湊、比對、掛載、退出。
fn ai_status(job: &AiJob) -> String {
    let info = job.info();
    if job.cancelled() {
        return t!(app_archive::stopping).into();
    }
    if info.status == JobStatus::WaitingUser {
        return t!(app_archive::waiting_you).into();
    }
    info.progress.filter(|p| p.bytes_total > 0).map_or_else(
        || t!(app_archive::working).into(),
        |p| format!("{}%", p.bytes_done.min(p.bytes_total) * 100 / p.bytes_total),
    )
}

pub(super) fn band(colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .mx(px(theme::ROW_INSET))
        .mb(px(6.))
        .py(px(2.))
        .rounded(px(theme::ITEM_RADIUS))
        .border_1()
        .border_color(colors.border)
        .bg(colors.card_solid)
        .text_size(px(SMALL))
}

pub(super) fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(3.))
}

/// 狀態列上那一段的字。
pub struct JobWords {
    pub text: String,
    /// 目的地被縮短時的完整那一句（滑鼠停上去看）。
    pub full: Option<SharedString>,
    /// 字裡那一件以外，還有幾件在排隊。
    pub queued: usize,
}

impl Main {
    /// 有超過一秒的工作時，狀態列要寫什麼。
    pub fn job_words(&self) -> Option<JobWords> {
        let shown: Vec<&Running> = self.files.running.iter().filter(|r| r.show).collect();
        let preparing = self.files.preparing.iter().find(|p| p.show);
        let ai = self.ai.rows.iter().find(|row| row.shown());
        let receiving = self.files.receiving.iter().find(|r| r.show && !r.cancelled);
        let first = shown
            .iter()
            .find(|r| r.state != JobState::Queued)
            .or(shown.first());
        // 排隊中的幾件（字裡那一件不重複算）。
        let queued = self
            .files
            .running
            .iter()
            .filter(|r| r.state == JobState::Queued && !r.cancelling)
            .count()
            - first.map_or(0, |r| {
                usize::from(r.state == JobState::Queued && !r.cancelling)
            });
        // 目的地被縮短時，滑鼠停上去看得到完整的那一句。
        let mut full = None;
        let text = match (first, receiving, preparing, ai) {
            (Some(job), ..) => {
                let say = |title: &str| {
                    if job.paused() && !job.cancelling {
                        t!(app_archive::band_paused(
                            title,
                            percent(job).filter(|&n| n > 0)
                        ))
                    } else {
                        t!(app_archive::band_doing(title, &job_status(job)))
                    }
                };
                let short = job.short_title();
                if short != job.title.as_ref() {
                    full = Some(SharedString::from(say(&job.title)));
                }
                say(&short)
            }
            (None, Some(receiving), ..) => {
                t!(app_archive::band_doing(
                    &receiving.title,
                    &received(&receiving.progress)
                ))
            }
            (None, None, Some(check), _) => t!(app_archive::band_checking(&check.title)),
            (None, None, None, Some(row)) => {
                t!(app_archive::band_ai(
                    prefix(),
                    &row.job.title,
                    &ai_status(&row.job)
                ))
            }
            (None, None, None, None) => return None,
        };
        Some(JobWords { text, full, queued })
    }

    /// 有超過一秒的工作時，狀態列上的摘要。
    pub(super) fn job_summary(
        &self,
        tight: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        let JobWords { text, full, queued } = self.job_words()?;
        let more = self.files.running.len()
            + self.files.receiving.iter().filter(|r| !r.cancelled).count()
            + self.files.preparing.len()
            + self.ai.rows.iter().filter(|row| row.shown()).count();
        let label = match (self.files.jobs_open, more) {
            // 窄的時候用短的字，按鈕才不會把檢視按鈕擠出去。
            (true, _) if tight => t!(app_archive::collapse_short).to_owned(),
            (true, _) => t!(app_archive::collapse).to_owned(),
            // 窄的時候省掉件數。
            (false, n) if n > 1 && !tight => t!(app_archive::expand_more(n)),
            (false, _) if tight => t!(app_archive::expand_short).to_owned(),
            (false, _) => t!(app_archive::expand).to_owned(),
        };
        // 字與按鈕分開放進狀態列：放不下時只有字截尾，按鈕一直按得到。
        let text = line(text)
            .id("job-line")
            .max_w(px(420.))
            .min_w(px(if tight { 0. } else { 24. }))
            .text_color(colors.accent)
            .when_some(full, |this, full| {
                this.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            })
            .test_support()
            .into_any_element();
        let waiting = (queued > 0).then(|| {
            div()
                .id("job-queued")
                .flex_shrink_0()
                .text_color(colors.accent)
                .child(t!(app_archive::queued_count(queued)))
                .test_support()
                .into_any_element()
        });
        let toggle = div()
            .flex_shrink_0()
            .child(
                text_button("jobs-toggle", label, self.files.jobs_open, colors)
                    .on_click(cx.listener(|m, _, _, cx| {
                        m.files.jobs_open = !m.files.jobs_open;
                        // 自己打開的，矮視窗也要看得到。
                        m.panel_pick = m.files.jobs_open.then_some(Panel::Jobs);
                        cx.notify();
                    }))
                    .test_support(),
            )
            .into_any_element();
        Some(
            std::iter::once(text)
                .chain(waiting)
                .chain([toggle])
                .collect(),
        )
    }

    /// 進度清單、結果面板、成功的那一行。
    pub(super) fn activity(
        &self,
        fold: Fold,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        if self.files.jobs_open && self.job_summary(false, colors, cx).is_some() {
            parts.push(match fold.closed(Panel::Jobs) {
                true => self.panel_line(Panel::Jobs, colors, cx),
                false => self.job_list(fold.cap(Panel::Jobs), colors, cx),
            });
        }
        parts.extend(self.edit_bands(colors, cx));
        for run in &self.ai.plans {
            parts.push(self.plan_panel(run, colors, cx));
        }
        if fold.closed(Panel::Reports) && !self.files.reports.is_empty() {
            parts.push(self.panel_line(Panel::Reports, colors, cx));
        } else {
            // 限高時幾份結果分著用。
            let each = fold
                .cap(Panel::Reports)
                .map(|room| (room / self.files.reports.len().max(1) as f32 - 36.).max(40.));
            for (index, report) in self.files.reports.iter().enumerate() {
                let height = each.unwrap_or(108.).min(108.);
                let ask = report.lines.iter().map(|l| self.busy_file(&l.path));
                let ask: Vec<Option<PathBuf>> = ask.collect();
                parts.push(report_panel(index, report, &ask, height, colors, cx));
            }
        }
        for (index, notice) in self.net.ai_notices.iter().enumerate() {
            let site = notice.site.clone();
            let text = t!(app_ai::uploading_notice(
                &notice.since,
                notice.files,
                &notice.name
            ));
            // 窄視窗放不下時按鈕換到下一行。
            let line_box = row()
                .flex_wrap()
                .justify_end()
                .child(icon(IconName::Upload, 14., colors.warning))
                .child(line(text).flex_1().min_w(px(160.)))
                .child(
                    text_button(
                        ("ai-upload-log", index),
                        t!(app_ai::view_log),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.open_ai_log(cx)))
                    .test_support(),
                )
                .child(
                    text_button(
                        ("ai-upload-close", index),
                        t!(app_ai::close_notice),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(move |m, _, _, cx| {
                        m.net.ai_notices.retain(|n| n.site != site);
                        cx.notify();
                    }))
                    .test_support(),
                );
            parts.push(
                band(colors)
                    .id(("ai-upload", index))
                    .child(line_box)
                    .test_support()
                    .into_any_element(),
            );
        }
        if let Some(toast) = &self.files.toast {
            let undo = toast.undo.filter(|&id| self.files.undo.contains(id));
            let line_box = row()
                .child(icon(IconName::Check, 14., colors.accent))
                .child(line(toast.text.clone()))
                .when_some(undo, |this, id| {
                    this.child(
                        text_button("toast-undo", t!(app_archive::undo), false, colors)
                            .on_click(cx.listener(move |m, _, w, cx| m.undo(id, w, cx)))
                            .test_support(),
                    )
                });
            parts.push(
                band(colors)
                    .id("toast")
                    .child(line_box)
                    .test_support()
                    .into_any_element(),
            );
        }
        parts
    }

    fn job_list(&self, cap: Option<f32>, colors: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut list = band(colors)
            .id("job-list")
            .max_h(px(cap.map_or(160., |room| (room - 6.).min(160.))))
            .overflow_y_scroll();
        for running in &self.files.running {
            let key = running.key;
            let current = fileops::file_name(&running.progress.current);
            let fraction = percent(running).map(|n| n as f32 / 100.);
            list = list.child(
                // 窄視窗放不下時按鈕換到下一行，名稱不被擠掉。
                row()
                    .flex_wrap()
                    .justify_end()
                    .flex_shrink_0()
                    .child(line(running.title.clone()).flex_1().min_w(px(160.)))
                    .child(line(current).w(px(140.)).text_color(colors.muted))
                    .when_some(fraction, |this, fraction| {
                        this.child(progress_bar(90., Some(fraction), colors))
                    })
                    .child(div().flex_shrink_0().child(job_status(running)))
                    .when(
                        running.state == JobState::Queued && !running.cancelling,
                        |this| {
                            this.child(
                                text_button(
                                    ("start-job", key as usize),
                                    t!(app_archive::start_now),
                                    false,
                                    colors,
                                )
                                .on_click(cx.listener(move |m, _, _, cx| m.start_job_now(key, cx)))
                                .test_support(),
                            )
                        },
                    )
                    .when(
                        running.state != JobState::Queued
                            && running.pausable()
                            && !running.cancelling,
                        |this| {
                            let paused = running.paused();
                            this.child(
                                text_button(
                                    ("pause-job", key as usize),
                                    if paused {
                                        t!(app_archive::resume)
                                    } else {
                                        t!(app_archive::pause)
                                    },
                                    false,
                                    colors,
                                )
                                .on_click(
                                    cx.listener(move |m, _, _, cx| m.pause_job(key, !paused, cx)),
                                )
                                .test_support(),
                            )
                        },
                    )
                    .child(
                        text_button(
                            ("cancel-job", key as usize),
                            t!(app_archive::cancel),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, _, cx| m.cancel_job(key, cx)))
                        .test_support(),
                    ),
            );
        }
        for receiving in self.files.receiving.iter().filter(|r| !r.cancelled) {
            let key = receiving.key;
            let progress = &receiving.progress;
            let current = fileops::file_name(&progress.current);
            list = list.child(
                row()
                    .child(line(receiving.title.clone()).flex_1())
                    .child(line(current).w(px(140.)).text_color(colors.muted))
                    .when_some(fraction_of(progress), |this, fraction| {
                        this.child(progress_bar(90., Some(fraction), colors))
                    })
                    .child(div().flex_shrink_0().child(received(progress)))
                    .child(
                        text_button(
                            ("cancel-receive", key as usize),
                            t!(app_archive::cancel),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, w, cx| m.cancel_receiving(key, w, cx)))
                        .test_support(),
                    ),
            );
        }
        for check in &self.files.preparing {
            let key = check.key;
            list = list.child(
                row()
                    .child(line(check.title.clone()).flex_1())
                    .child(div().flex_shrink_0().child(t!(app_archive::checking)))
                    .child(
                        text_button(
                            ("cancel-check", key as usize),
                            t!(app_archive::cancel),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, w, cx| m.cancel_preparing(key, w, cx)))
                        .test_support(),
                    ),
            );
        }
        for row_of in self.ai.rows.iter().filter(|row| row.shown()) {
            let id = row_of.job.id;
            list = list.child(
                row()
                    .child(line(format!("{}{}", prefix(), row_of.job.title)).flex_1())
                    .child(div().flex_shrink_0().child(ai_status(&row_of.job)))
                    .child(
                        text_button(
                            ("cancel-ai", id as usize),
                            t!(app_archive::cancel),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, _, cx| m.cancel_ai_job(id, cx)))
                        .test_support(),
                    ),
            );
        }
        list.test_support().into_any_element()
    }
}

fn report_panel(
    index: usize,
    report: &Report,
    // 每一行要不要放「看是誰」，放的話查哪個檔案。
    ask: &[Option<PathBuf>],
    height: f32,
    colors: Palette,
    cx: &mut Context<Main>,
) -> AnyElement {
    let mut lines = div()
        .id(("report-lines", index))
        .max_h(px(height))
        .overflow_y_scroll()
        .px(px(30.))
        .pb(px(4.));
    for (row_index, (item, ask)) in report.lines.iter().zip(ask).enumerate() {
        let name = fileops::file_name(&item.path);
        let text = if name.is_empty() {
            item.text.clone()
        } else {
            t!(app_archive::report_line(&name, &item.text))
        };
        lines = lines.child(
            div()
                .flex_shrink_0()
                .py(px(1.))
                .when(item.uncertain, |this| this.text_color(colors.warning))
                .map(|this| match ask {
                    None => this.child(text),
                    Some(file) => this.child(
                        row()
                            .flex_wrap()
                            .child(div().min_w_0().child(text))
                            .child(see_who(("report-who", row_index).into(), file, colors, cx)),
                    ),
                }),
        );
    }
    band(colors)
        .id(("report", index))
        .border_color(colors.warning)
        .child(
            row()
                .child(icon(IconName::TriangleAlert, 14., colors.warning))
                .child(div().flex_1().min_w_0().child(report.title.clone()))
                .child(
                    text_button(
                        ("report-close", index),
                        t!(app_archive::close),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(move |m, _, _, cx| m.close_report(index, cx)))
                    .test_support(),
                ),
        )
        .child(lines)
        .test_support()
        .into_any_element()
}

/// 「在工作管理員 TM 看是誰」。
pub(super) fn see_who(
    id: ElementId,
    file: &Path,
    colors: Palette,
    cx: &mut Context<Main>,
) -> impl IntoElement + use<> {
    let file = file.to_path_buf();
    text_button(
        id,
        t!(app_tools::holders::see_in_task_manager),
        false,
        colors,
    )
    // 改名框旁的那一顆：按了不把焦點帶走。
    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
    .on_click(cx.listener(move |m, _, w, cx| m.ask_who(file.clone(), w, cx)))
    .test_support()
}
