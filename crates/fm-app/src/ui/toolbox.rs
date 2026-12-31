//! 「工具 ▸」各視窗的畫面。

use std::ops::Range;

use fm_core::fileops::file_name;
use fm_core::format::size_text;
use fm_core::tools::{
    CompareKind, CompareMeta, Diff, DiffKind, DiffSide, ImageKind, Newline, TextEncoding,
    ToolProgress, Turn,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::dialogs::{check, field, note, segments};
use super::overlay::{button, buttons, card, disabled};
use super::{icon_button, line, text_button};
use crate::main_view::toolbox::{
    CompareForm, DiffForm, DupForm, DupRow, EncodeForm, ImageForm, JoinForm, LargestForm, Load,
    ResizeMode, SPLIT_SIZES, SplitForm, ToolDialog, kind_index, pair_title, split_label,
};
use crate::main_view::{Dialog, Main, local_time_text};
use crate::theme::{self, MONO_FONT, Palette, SMALL};

const ROW: f32 = 24.;
const WIDE: f32 = 960.;

/// 長清單的高度：跟著視窗走，按鈕一定看得到。
fn list_height(rows: usize, window: &Window, used: f32) -> Pixels {
    let room = f32::from(window.viewport_size().height) - used;
    px((rows as f32 * ROW).clamp(ROW * 3., room.max(ROW * 3.)))
}

fn framed(colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .rounded(px(theme::ITEM_RADIUS))
        .border_1()
        .border_color(colors.border)
        .bg(colors.card_solid)
        .py(px(2.))
}

fn warning(text: impl Into<SharedString>, colors: Palette) -> Div {
    note(text, colors).text_color(colors.warning)
}

fn progress_block(progress: &ToolProgress, colors: Palette) -> Stateful<Div> {
    let mut text = if progress.phase.is_empty() {
        fm_core::t!(app_tools::progress::preparing).to_owned()
    } else {
        progress.phase.to_owned()
    };
    if progress.total > 0 {
        text = fm_core::t!(app_tools::progress::of(
            &text,
            &progress.done,
            &progress.total
        ));
    } else if progress.done > 0 {
        text = fm_core::t!(app_tools::progress::done(&text, &progress.done));
    }
    if progress.bytes_total > 0 {
        text = fm_core::t!(app_tools::progress::bytes(
            &text,
            &size_text(progress.bytes_done),
            &size_text(progress.bytes_total)
        ));
    }
    div()
        .id("tool-progress")
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(line(text))
        .child(
            line(progress.current.clone())
                .h(px(16.))
                .text_size(px(SMALL))
                .text_color(colors.muted),
        )
}

/// 一排互斥的小按鈕。
fn choices<T: Copy + PartialEq + 'static>(
    prefix: &'static str,
    options: impl IntoIterator<Item = (T, SharedString)>,
    picked: T,
    colors: Palette,
    cx: &mut Context<Main>,
    pick: impl Fn(&mut Main, T, &mut Context<Main>) + Clone + 'static,
) -> Div {
    let mut row = segments().flex_wrap().flex_1().min_w_0();
    for (at, (value, label)) in options.into_iter().enumerate() {
        let pick = pick.clone();
        row = row.child(
            text_button(
                SharedString::from(format!("{prefix}-{at}")),
                label,
                value == picked,
                colors,
            )
            .h(px(22.))
            .on_click(cx.listener(move |m, _, _, cx| pick(m, value, cx)))
            .test_support(),
        );
    }
    row
}

fn labeled(label: &'static str, content: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_start()
        .gap(px(8.))
        .child(div().w(px(84.)).flex_shrink_0().child(label))
        .child(content)
}

impl Main {
    fn close_button(
        &self,
        label: &'static str,
        primary: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        button("dialog-cancel", label, primary, colors)
            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
            .test_support()
    }

    pub(super) fn tool_card(
        &self,
        tool: &ToolDialog,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        match tool {
            ToolDialog::Duplicates(form) => self.dup_card(form, window, colors, cx),
            ToolDialog::Largest(form) => self.largest_card(form, window, colors, cx),
            ToolDialog::Compare(form) => self.compare_card(form, window, colors, cx),
            ToolDialog::Diff(form) => self.diff_card(form, window, colors, cx),
            ToolDialog::Images(form) => self.image_card(form, colors, cx),
            ToolDialog::Encode(form) => self.encode_card(form, window, colors, cx),
            ToolDialog::Split(form) => self.split_card(form, colors, cx),
            ToolDialog::Join(form) => self.join_card(form, colors, cx),
        }
    }

    // ---- 找重複 ----

    fn dup_card(
        &self,
        form: &DupForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let place = match form.roots.as_slice() {
            [one] => one.display().to_string(),
            many => fm_core::t!(app_tools::dup::selected(many.len())),
        };
        let mut body = card(fm_core::t!(app_tools::dup::title), colors)
            .w(px(720.))
            .child(line(place));
        let view = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button(
                        fm_core::t!(app_tools::cancel),
                        false,
                        colors,
                        cx,
                    )));
            }
            Load::Failed(why) => {
                return body.child(warning(why.clone(), colors)).child(
                    buttons().child(self.close_button(
                        fm_core::t!(app_tools::close),
                        true,
                        colors,
                        cx,
                    )),
                );
            }
            Load::Ready(view) => view,
        };
        let report = &view.report;
        let summary = if report.groups.is_empty() {
            fm_core::t!(app_tools::dup::none(report.scanned))
        } else {
            fm_core::t!(app_tools::dup::found(
                report.scanned,
                report.groups.len(),
                &size_text(report.wasted())
            ))
        };
        body = body.child(div().id("dup-summary").child(summary).test_support());
        if report.hard_links > 0 {
            body = body.child(note(
                fm_core::t!(app_tools::dup::hard_links(report.hard_links)),
                colors,
            ));
        }
        if !report.skipped.is_empty() {
            let first: Vec<String> = report
                .skipped
                .iter()
                .take(3)
                .map(|s| fm_core::t!(app_tools::name_why(&file_name(&s.path), &s.why)))
                .collect();
            let more = if report.skipped.len() > 3 { "…" } else { "" };
            body = body.child(
                div()
                    .id("dup-skipped")
                    .child(warning(
                        fm_core::t!(app_tools::dup::skipped(
                            report.skipped.len(),
                            &first.join(fm_core::t!(core_tools::list_sep)),
                            &more
                        )),
                        colors,
                    ))
                    .test_support(),
            );
        }
        if !view.rows.is_empty() {
            let list = uniform_list(
                "dup-list",
                view.rows.len(),
                cx.processor(move |main, range: Range<usize>, _, cx| {
                    main.dup_rows(range, colors, cx)
                }),
            )
            .h(list_height(view.rows.len(), window, 330.));
            body = body.child(framed(colors).child(list));
        }
        let picked = view.checked.len();
        if view.emptied_groups() > 0 {
            body = body.child(
                div()
                    .id("dup-empties")
                    .child(warning(
                        fm_core::t!(app_tools::dup::emptied(view.emptied_groups())),
                        colors,
                    ))
                    .test_support(),
            );
        }
        let chosen = if picked > 0 {
            fm_core::t!(app_tools::dup::chosen(
                picked,
                &size_text(view.picked_bytes())
            ))
        } else {
            fm_core::t!(app_tools::dup::nothing).to_owned()
        };
        body = body.child(note(chosen, colors));
        body.child(
            buttons()
                .child(
                    button(
                        "dup-newer",
                        fm_core::t!(app_tools::dup::check_newer),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.check_duplicates(true, cx)))
                    .test_support(),
                )
                .child(
                    button(
                        "dup-none",
                        fm_core::t!(app_tools::dup::check_none),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.check_duplicates(false, cx)))
                    .test_support(),
                )
                .child(div().flex_1())
                .child(self.close_button(fm_core::t!(app_tools::close), false, colors, cx))
                .child(
                    button(
                        "dup-recycle",
                        fm_core::t!(app_tools::dup::recycle),
                        true,
                        colors,
                    )
                    .when(picked == 0 || form.checking, |this| disabled(this, colors))
                    .on_click(cx.listener(|m, _, w, cx| m.recycle_duplicates(w, cx)))
                    .test_support(),
                ),
        )
    }

    fn dup_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::Tool(ToolDialog::Duplicates(form))) = &self.files.dialog else {
            return Vec::new();
        };
        let Load::Ready(view) = &form.state else {
            return Vec::new();
        };
        range
            .filter_map(|at| view.rows.get(at).copied())
            .map(|row| match row {
                DupRow::Group(g) => {
                    let group = &view.report.groups[g];
                    div()
                        .w_full()
                        .h(px(ROW))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .bg(colors.chrome_strong)
                        .text_size(px(SMALL))
                        .child(fm_core::t!(app_tools::dup::group(
                            g + 1,
                            group.files.len(),
                            &size_text(group.size)
                        )))
                        .into_any_element()
                }
                DupRow::File(g, i) => {
                    let file = &view.report.groups[g].files[i];
                    let on = view.checked.contains(&(g, i));
                    let folder = file
                        .path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let time = file.modified.map(local_time_text).unwrap_or_default();
                    check_row(SharedString::from(format!("dup-{g}-{i}")), on, colors)
                        .on_click(cx.listener(move |m, _, _, cx| m.toggle_duplicate(g, i, cx)))
                        .child(line(file_name(&file.path)).w(px(200.)).flex_shrink_0())
                        .child(line(folder).flex_1().min_w_0().text_color(colors.muted))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(SMALL))
                                .text_color(colors.muted)
                                .child(time),
                        )
                        .test_support()
                        .into_any_element()
                }
            })
            .collect()
    }

    // ---- 找最大的檔案 ----

    fn largest_card(
        &self,
        form: &LargestForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let place = match form.roots.as_slice() {
            [one] => one.display().to_string(),
            many => fm_core::t!(app_tools::dup::selected(many.len())),
        };
        let mut body = card(fm_core::t!(app_main::largest::title), colors)
            .w(px(720.))
            .child(line(place));
        let view = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button(
                        fm_core::t!(app_tools::cancel),
                        false,
                        colors,
                        cx,
                    )));
            }
            Load::Failed(why) => {
                return body.child(warning(why.clone(), colors)).child(
                    buttons().child(self.close_button(
                        fm_core::t!(app_tools::close),
                        true,
                        colors,
                        cx,
                    )),
                );
            }
            Load::Ready(view) => view,
        };
        let report = &view.report;
        let summary = fm_core::t!(app_main::largest::found(report.scanned, report.files.len()));
        body = body.child(div().id("largest-summary").child(summary).test_support());
        if !report.skipped.is_empty() {
            body = body.child(warning(
                fm_core::t!(app_main::largest::skipped(report.skipped.len())),
                colors,
            ));
        }
        if !report.files.is_empty() {
            // 位置那一欄大約多寬：卡片扣掉大小、名稱（34%）與開啟鈕。
            let card = (f32::from(window.viewport_size().width) - 80.).min(720.);
            let place_width = card * 0.66 - 190.;
            let list = uniform_list(
                "largest-list",
                report.files.len(),
                cx.processor(move |main, range: Range<usize>, _, cx| {
                    main.largest_rows(range, place_width, colors, cx)
                }),
            )
            .h(list_height(report.files.len(), window, 280.));
            body = body.child(framed(colors).child(list));
        }
        let picked = view.checked.len();
        let chosen = if picked > 0 {
            let bytes = view.checked.iter().map(|&i| report.files[i].size).sum();
            fm_core::t!(app_tools::dup::chosen(picked, &size_text(bytes)))
        } else {
            fm_core::t!(app_tools::dup::nothing).to_owned()
        };
        body = body.child(note(chosen, colors));
        body.child(
            buttons()
                .child(self.close_button(fm_core::t!(app_tools::close), false, colors, cx))
                .child(
                    button(
                        "largest-recycle",
                        fm_core::t!(app_tools::dup::recycle),
                        true,
                        colors,
                    )
                    .when(picked == 0 || form.checking, |this| disabled(this, colors))
                    .on_click(cx.listener(|m, _, w, cx| m.recycle_largest(w, cx)))
                    .test_support(),
                ),
        )
    }

    fn largest_rows(
        &mut self,
        range: Range<usize>,
        place_width: f32,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::Tool(ToolDialog::Largest(form))) = &self.files.dialog else {
            return Vec::new();
        };
        let Load::Ready(view) = &form.state else {
            return Vec::new();
        };
        // 位置寫相對於起點的路徑；選了好幾個資料夾時相對於它們所在的那一層。
        let base = match form.roots.as_slice() {
            [one] => Some(one.as_path()),
            many => many.first().and_then(|p| p.parent()),
        };
        range
            .filter_map(|at| view.report.files.get(at).map(|file| (at, file)))
            .map(|(at, file)| {
                let folder = file
                    .path
                    .parent()
                    .map(|p| {
                        let shown = base.and_then(|base| p.strip_prefix(base).ok());
                        shown.unwrap_or(p).display().to_string()
                    })
                    .unwrap_or_default();
                let folder = super::pane::fit_middle(&folder, place_width);
                let target = file.path.clone();
                let open = icon_button(
                    SharedString::from(format!("largest-open-{at}")),
                    gpui_kit::assets::IconName::FolderSearch,
                    fm_core::t!(app_main::largest::open),
                    true,
                    false,
                    colors,
                )
                .h(px(ROW - 2.))
                .on_click(cx.listener(move |m, _, w, cx| {
                    // 不要順便把這一列勾起來。
                    cx.stop_propagation();
                    m.cancel_dialog(w, cx);
                    m.open_containing(target.clone(), w, cx);
                }))
                .test_support();
                check_row(
                    SharedString::from(format!("largest-{at}")),
                    view.checked.contains(&at),
                    colors,
                )
                .on_click(cx.listener(move |m, _, _, cx| m.toggle_largest(at, cx)))
                .child(
                    div()
                        .w(px(76.))
                        .flex_shrink_0()
                        .text_right()
                        .child(size_text(file.size)),
                )
                .child(
                    line(file_name(&file.path))
                        .w(relative(0.34))
                        .flex_shrink_0(),
                )
                .child(
                    line(folder)
                        .id(("largest-place", at))
                        .flex_1()
                        .min_w_0()
                        .text_color(colors.muted)
                        .test_support(),
                )
                .child(open)
                .test_support()
                .into_any_element()
            })
            .collect()
    }

    // ---- 比較資料夾 ----

    fn compare_card(
        &self,
        form: &CompareForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let side = |label: &str, path: &std::path::Path| {
            line(fm_core::t!(app_tools::compare::side(
                &label,
                &path.display()
            )))
            .flex_shrink_0()
        };
        let mut body = card(fm_core::t!(app_tools::compare::title), colors)
            .w(px(WIDE))
            .child(side(fm_core::t!(app_tools::compare::left), &form.left))
            .child(side(fm_core::t!(app_tools::compare::right), &form.right))
            .child(
                check(
                    "compare-content",
                    fm_core::t!(app_tools::compare::contents),
                    form.by_content,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_compare_content(cx)))
                .test_support(),
            );
        let view = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button(
                        fm_core::t!(app_tools::cancel),
                        false,
                        colors,
                        cx,
                    )));
            }
            Load::Failed(why) => {
                return body.child(warning(why.clone(), colors)).child(
                    buttons().child(self.close_button(
                        fm_core::t!(app_tools::close),
                        true,
                        colors,
                        cx,
                    )),
                );
            }
            Load::Ready(view) => view,
        };
        let report = &view.report;
        let mut filters = segments();
        for (kind, id, label) in [
            (
                CompareKind::LeftOnly,
                "compare-left-only",
                fm_core::t!(app_tools::compare::left_only),
            ),
            (
                CompareKind::RightOnly,
                "compare-right-only",
                fm_core::t!(app_tools::compare::right_only),
            ),
            (
                CompareKind::Different,
                "compare-different",
                fm_core::t!(app_tools::compare::different),
            ),
            (
                CompareKind::Same,
                "compare-same",
                fm_core::t!(app_tools::compare::same),
            ),
        ] {
            filters = filters.child(
                text_button(
                    id,
                    format!("{label} {}", report.count(kind)),
                    form.show[kind_index(kind)],
                    colors,
                )
                .h(px(22.))
                .on_click(cx.listener(move |m, _, _, cx| m.toggle_compare_kind(kind, cx)))
                .test_support(),
            );
        }
        body = body.child(filters);
        if !report.skipped.is_empty() {
            let first: Vec<String> = report
                .skipped
                .iter()
                .take(3)
                .map(|s| fm_core::t!(app_tools::name_why(&file_name(&s.path), &s.why)))
                .collect();
            body = body.child(
                div()
                    .id("compare-skipped")
                    .child(warning(
                        fm_core::t!(app_tools::compare::skipped(
                            report.skipped.len(),
                            &first.join(fm_core::t!(core_tools::list_sep))
                        )),
                        colors,
                    ))
                    .test_support(),
            );
        }
        if view.visible.is_empty() {
            let text = if report.rows.is_empty() {
                fm_core::t!(app_tools::compare::nothing)
            } else {
                fm_core::t!(app_tools::compare::filtered_out)
            };
            body = body.child(div().id("compare-empty").child(text).test_support());
        } else {
            let list = uniform_list(
                "compare-list",
                view.visible.len(),
                cx.processor(move |main, range: Range<usize>, _, cx| {
                    main.compare_rows(range, colors, cx)
                }),
            )
            .h(list_height(view.visible.len(), window, 350.));
            body = body.child(framed(colors).child(list));
        }
        let none = view.checked.is_empty();
        let action = |id: &'static str, label: &'static str, to_right: bool| {
            button(id, label, false, colors)
                .when(none, |this| this.opacity(0.4))
                .on_click(cx.listener(move |m, _, w, cx| m.copy_compared(to_right, w, cx)))
                .test_support()
        };
        let to_left = action(
            "compare-to-left",
            fm_core::t!(app_tools::compare::to_left),
            false,
        );
        let to_right = action(
            "compare-to-right",
            fm_core::t!(app_tools::compare::to_right),
            true,
        );
        body.child(note(
            fm_core::t!(app_tools::compare::checked(view.checked.len())),
            colors,
        ))
        .child(
            buttons()
                .child(
                    button(
                        "compare-all",
                        fm_core::t!(app_tools::compare::all),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.check_compare_rows(true, cx)))
                    .test_support(),
                )
                .child(
                    button(
                        "compare-none",
                        fm_core::t!(app_tools::compare::none),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.check_compare_rows(false, cx)))
                    .test_support(),
                )
                .child(div().flex_1())
                .child(to_left)
                .child(to_right)
                .child(self.close_button(fm_core::t!(app_tools::close), true, colors, cx)),
        )
    }

    fn compare_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::Tool(ToolDialog::Compare(form))) = &self.files.dialog else {
            return Vec::new();
        };
        let Load::Ready(view) = &form.state else {
            return Vec::new();
        };
        let meta = |found: Option<CompareMeta>| {
            let text = found.map_or_else(
                || "—".to_owned(),
                |m| {
                    let size = if m.is_dir {
                        fm_core::t!(app_tools::compare::folder).to_owned()
                    } else {
                        size_text(m.size)
                    };
                    let time = m.modified.map(local_time_text).unwrap_or_default();
                    fm_core::t!(app_tools::compare::size_time(&size, &time))
                },
            );
            line(text)
                .w(px(210.))
                .flex_shrink_0()
                .text_size(px(SMALL))
                .text_color(colors.muted)
        };
        range
            .filter_map(|at| view.visible.get(at).copied())
            .map(|index| {
                let row = &view.report.rows[index];
                let (label, color) = match row.kind {
                    CompareKind::LeftOnly => {
                        (fm_core::t!(app_tools::compare::left_only), colors.accent)
                    }
                    CompareKind::RightOnly => {
                        (fm_core::t!(app_tools::compare::right_only), colors.accent)
                    }
                    CompareKind::Different => {
                        (fm_core::t!(app_tools::compare::differs), colors.warning)
                    }
                    CompareKind::Same => (fm_core::t!(app_tools::compare::same), colors.muted),
                };
                let on = view.checked.contains(&index);
                check_row(SharedString::from(format!("compare-{index}")), on, colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.toggle_compare_row(index, cx)))
                    .child(
                        div()
                            // 英文字比較寬（Right only）；中文版面不變。
                            .w(px(match fm_core::i18n::lang() {
                                fm_core::i18n::Lang::Zh => 52.,
                                fm_core::i18n::Lang::En => 64.,
                            }))
                            .flex_shrink_0()
                            .text_color(color)
                            .child(label),
                    )
                    .child(line(row.path.display().to_string()).flex_1().min_w_0())
                    .child(meta(row.left))
                    .child(meta(row.right))
                    .test_support()
                    .into_any_element()
            })
            .collect()
    }

    // ---- 比對檔案 ----

    fn diff_card(
        &self,
        form: &DiffForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut body = card(
            fm_core::t!(app_tools::diff::title(&pair_title(&form.left, &form.right))),
            colors,
        )
        .w(px(1100.));
        let diff = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button(
                        fm_core::t!(app_tools::cancel),
                        false,
                        colors,
                        cx,
                    )));
            }
            Load::Failed(why) => {
                return body.child(warning(why.clone(), colors)).child(
                    buttons().child(self.close_button(
                        fm_core::t!(app_tools::close),
                        true,
                        colors,
                        cx,
                    )),
                );
            }
            Load::Ready(diff) => diff,
        };
        let same_text = |same: bool| {
            if same {
                fm_core::t!(app_tools::diff::identical)
            } else {
                fm_core::t!(app_tools::diff::not_identical)
            }
        };
        let result = |text: String| div().id("diff-result").child(text).test_support();
        let mut row = buttons();
        match diff.as_ref() {
            Diff::Binary { same } => {
                body = body.child(result(fm_core::t!(app_tools::diff::binary(&same_text(
                    *same
                )))));
            }
            Diff::TooLarge { same, limit } => {
                body = body.child(result(fm_core::t!(app_tools::diff::too_large(
                    &same_text(*same),
                    &limit
                ))));
            }
            Diff::Text {
                rows,
                blocks,
                same_bytes,
                left,
                right,
            } => {
                let summary = if *same_bytes {
                    fm_core::t!(app_tools::diff::identical).to_owned()
                } else if blocks.is_empty() {
                    fm_core::t!(app_tools::diff::same_text).to_owned()
                } else {
                    fm_core::t!(app_tools::diff::differences(blocks.len(), form.at + 1))
                };
                body = body.child(result(summary));
                let head = |path: &std::path::Path, info: (TextEncoding, &str)| {
                    line(fm_core::t!(app_tools::diff::head(
                        &file_name(path),
                        &info.0.label(),
                        &info.1
                    )))
                    .flex_1()
                    .flex_basis(px(0.))
                    .px(px(8.))
                    .text_size(px(SMALL))
                    .text_color(colors.muted)
                };
                let list = uniform_list(
                    "diff-list",
                    rows.len(),
                    cx.processor(move |main, range: Range<usize>, _, _| {
                        main.diff_rows(range, colors)
                    }),
                )
                .track_scroll(&form.scroll)
                .h(list_height(rows.len(), window, 260.));
                body = body.child(
                    framed(colors)
                        .child(
                            div()
                                .flex()
                                .child(head(&form.left, *left))
                                .child(head(&form.right, *right)),
                        )
                        .child(list),
                );
                let step = |id: &'static str, label: &'static str, forward: bool| {
                    button(id, label, false, colors)
                        .when(blocks.is_empty(), |this| this.opacity(0.4))
                        .on_click(cx.listener(move |m, _, _, cx| m.jump_difference(forward, cx)))
                        .test_support()
                };
                let previous = step(
                    "diff-previous",
                    fm_core::t!(app_tools::diff::previous),
                    false,
                );
                let next = step("diff-next", fm_core::t!(app_tools::diff::next), true);
                let pan = |id: &'static str, label: &'static str, to_right: bool| {
                    button(id, label, false, colors)
                        .on_click(cx.listener(move |m, _, _, cx| m.pan_difference(to_right, cx)))
                        .test_support()
                };
                row = row
                    .child(previous)
                    .child(next)
                    .child(pan("diff-pan-left", "◀", false))
                    .child(pan("diff-pan-right", "▶", true))
                    .child(div().flex_1());
            }
        }
        body.child(row.child(self.close_button(fm_core::t!(app_tools::close), true, colors, cx)))
    }

    fn diff_rows(&mut self, range: Range<usize>, colors: Palette) -> Vec<AnyElement> {
        let Some(Dialog::Tool(ToolDialog::Diff(form))) = &self.files.dialog else {
            return Vec::new();
        };
        let Load::Ready(diff) = &form.state else {
            return Vec::new();
        };
        let Diff::Text { rows, blocks, .. } = diff.as_ref() else {
            return Vec::new();
        };
        // 目前停在的那一處：從它開始到下一段相同為止。
        let current = blocks.get(form.at).map(|&start| {
            let end = rows[start..]
                .iter()
                .position(|r| r.kind == DiffKind::Same)
                .map_or(rows.len(), |n| start + n);
            start..end
        });
        let shift = form.shift;
        range
            .filter_map(|at| rows.get(at).map(|row| (at, row)))
            .map(|(at, row)| {
                // 不一樣的地方在很右邊時，兩邊一起往右移到看得到。
                let first = [&row.left, &row.right]
                    .into_iter()
                    .flatten()
                    .filter_map(|s| Some(s.text[..s.marks.first()?.start].chars().count()))
                    .min();
                let skip = shift + first.filter(|&c| c > 40).map_or(0, |c| c - 20);
                let tint = match row.kind {
                    DiffKind::Same => None,
                    DiffKind::Changed => Some(colors.warning.opacity(0.16)),
                    DiffKind::Removed => Some(colors.danger.opacity(0.18)),
                    DiffKind::Added => Some(colors.accent.opacity(0.18)),
                };
                let cell = |side: &Option<DiffSide>| {
                    let mut cell = div()
                        .flex_1()
                        .flex_basis(px(0.))
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(6.))
                        .overflow_hidden();
                    if let Some(side) = side {
                        cell = cell
                            .when_some(tint, |this, tint| this.bg(tint))
                            .child(
                                div()
                                    .w(px(40.))
                                    .flex_shrink_0()
                                    .text_color(colors.muted)
                                    .child(side.number.to_string()),
                            )
                            .child(marked(side, skip, colors));
                    }
                    cell
                };
                let here = current.as_ref().is_some_and(|c| c.contains(&at));
                div()
                    .w_full()
                    .h(px(ROW))
                    .flex()
                    .gap(px(2.))
                    .border_l_2()
                    .border_color(if here {
                        colors.accent
                    } else {
                        transparent_black()
                    })
                    .font_family(MONO_FONT)
                    .text_size(px(SMALL))
                    .child(cell(&row.left))
                    .child(cell(&row.right))
                    .into_any_element()
            })
            .collect()
    }

    // ---- 圖片 ----

    fn image_card(&self, form: &ImageForm, colors: Palette, cx: &mut Context<Self>) -> Div {
        let title = match form.items.as_slice() {
            [one] => fm_core::t!(app_tools::image::title_one(&file_name(one))),
            many => fm_core::t!(app_tools::image::title_many(many.len())),
        };
        let formats = std::iter::once((
            None,
            SharedString::from(fm_core::t!(app_tools::image::same_format)),
        ))
        .chain(
            ImageKind::ALL
                .into_iter()
                .map(|k| (Some(k), SharedString::from(k.label()))),
        );
        let formats = choices(
            "image-format",
            formats,
            form.format,
            colors,
            cx,
            |m, v, cx| m.edit_images(|f| f.format = v, cx),
        );
        let modes = [
            (ResizeMode::Keep, fm_core::t!(app_tools::image::keep_size)),
            (ResizeMode::Percent, fm_core::t!(app_tools::image::percent)),
            (ResizeMode::Fit, fm_core::t!(app_tools::image::fit)),
        ]
        .map(|(v, l)| (v, SharedString::from(l)));
        let modes = choices("image-size", modes, form.mode, colors, cx, |m, v, cx| {
            m.edit_images(|f| f.mode = v, cx)
        });
        let turns = [
            (Turn::None, fm_core::t!(app_tools::image::no_turn)),
            (Turn::Right, fm_core::t!(app_tools::image::turn_right)),
            (Turn::Half, "180°"),
            (Turn::Left, fm_core::t!(app_tools::image::turn_left)),
        ]
        .map(|(v, l)| (v, SharedString::from(l)));
        let turns = choices("image-turn", turns, form.turn, colors, cx, |m, v, cx| {
            m.edit_images(|f| f.turn = v, cx)
        });
        let flips = div()
            .flex()
            .gap(px(16.))
            .child(
                check(
                    "image-flip-h",
                    fm_core::t!(app_tools::image::flip_horizontal),
                    form.flip_horizontal,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| {
                    m.edit_images(|f| f.flip_horizontal = !f.flip_horizontal, cx)
                }))
                .test_support(),
            )
            .child(
                check(
                    "image-flip-v",
                    fm_core::t!(app_tools::image::flip_vertical),
                    form.flip_vertical,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| {
                    m.edit_images(|f| f.flip_vertical = !f.flip_vertical, cx)
                }))
                .test_support(),
            );
        let mut body = card(title, colors)
            .w(px(640.))
            .child(labeled(fm_core::t!(app_tools::image::save_as), formats));
        if form.writes_jpeg() {
            body = body.child(field(fm_core::t!(app_tools::image::quality), &form.quality));
        }
        body = body.child(labeled(fm_core::t!(app_tools::image::size), modes));
        match form.mode {
            ResizeMode::Keep => {}
            ResizeMode::Percent => {
                body = body.child(field(fm_core::t!(app_tools::image::percent), &form.percent))
            }
            ResizeMode::Fit => {
                body = body
                    .child(field(fm_core::t!(app_tools::image::width), &form.width))
                    .child(field(fm_core::t!(app_tools::image::height), &form.height));
            }
        }
        body = body
            .child(labeled(fm_core::t!(app_tools::image::rotate), turns))
            .child(labeled(fm_core::t!(app_tools::image::flip), flips))
            .child(note(fm_core::t!(app_tools::image::note), colors));
        if form.format == Some(ImageKind::Webp) {
            body = body.child(note(fm_core::t!(app_tools::image::webp_note), colors));
        }
        if let Some(why) = form.error {
            body = body.child(
                div()
                    .id("image-error")
                    .child(warning(why, colors))
                    .test_support(),
            );
        }
        body.child(
            buttons()
                .child(self.close_button(fm_core::t!(app_tools::cancel), false, colors, cx))
                .child(
                    button(
                        "image-ok",
                        fm_core::t!(app_tools::image::start),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_images(w, cx)))
                    .test_support(),
                ),
        )
    }

    // ---- 編碼 ----

    fn encode_card(
        &self,
        form: &EncodeForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let detected = form.state.ready().map(|p| p.detected);
        let auto = detected.map_or_else(
            || fm_core::t!(app_tools::encode::auto).to_owned(),
            |d| fm_core::t!(app_tools::encode::auto_detected(&d.label())),
        );
        let from = std::iter::once((None, SharedString::from(auto))).chain(
            TextEncoding::ALL
                .into_iter()
                .map(|e| (Some(e), SharedString::from(e.label()))),
        );
        let from = choices("encode-from", from, form.from, colors, cx, |m, v, cx| {
            m.set_text_options(|from, _, _| *from = v, cx)
        });
        let to = TextEncoding::ALL.map(|e| (e, SharedString::from(e.label())));
        let to = choices("encode-to", to, form.to, colors, cx, |m, v, cx| {
            m.set_text_options(|_, to, _| *to = v, cx)
        });
        let newlines = [Newline::Keep, Newline::CrLf, Newline::Lf, Newline::Cr]
            .map(|n| (n, SharedString::from(n.label())));
        let newlines = choices(
            "encode-newline",
            newlines,
            form.newline,
            colors,
            cx,
            |m, v, cx| m.set_text_options(|_, _, newline| *newline = v, cx),
        );
        let mut body = card(
            fm_core::t!(app_tools::encode::title(&file_name(&form.item))),
            colors,
        )
        .w(px(760.))
        .child(labeled(fm_core::t!(app_tools::encode::from), from))
        .child(labeled(fm_core::t!(app_tools::encode::to), to))
        .child(labeled(fm_core::t!(app_tools::encode::newlines), newlines));
        let mut save = fm_core::t!(app_tools::encode::save);
        let mut ready = false;
        match &form.state {
            Load::Working(progress) => {
                body = body.child(progress_block(progress, colors).test_support());
            }
            Load::Failed(why) => body = body.child(warning(why.clone(), colors)),
            Load::Ready(preview) => {
                ready = true;
                body = body.child(note(
                    fm_core::t!(app_tools::encode::lines(
                        &preview.lines,
                        &preview.newlines.label()
                    )),
                    colors,
                ));
                if preview.unreadable > 0 {
                    save = fm_core::t!(app_tools::encode::save_anyway);
                    body = body.child(
                        div()
                            .id("encode-unreadable")
                            .child(warning(
                                fm_core::t!(app_tools::encode::unreadable(
                                    &preview.from.label(),
                                    preview.unreadable
                                )),
                                colors,
                            ))
                            .test_support(),
                    );
                }
                if preview.unmappable > 0 {
                    save = fm_core::t!(app_tools::encode::save_anyway);
                    let places: Vec<String> = preview
                        .places
                        .iter()
                        .take(5)
                        .map(|p| fm_core::t!(app_tools::encode::place(&p.line, &p.column, &p.ch)))
                        .collect();
                    let more = if preview.unmappable > 5 { "…" } else { "" };
                    body = body.child(
                        div()
                            .id("encode-unmappable")
                            .child(warning(
                                fm_core::t!(app_tools::encode::unmappable(
                                    &preview.to.label(),
                                    preview.unmappable,
                                    &places.join(fm_core::t!(core_tools::list_sep)),
                                    &more
                                )),
                                colors,
                            ))
                            .test_support(),
                    );
                }
                let mut shown: String = preview
                    .text
                    .lines()
                    .take(200)
                    .collect::<Vec<_>>()
                    .join("\n");
                if !preview.whole || preview.text.lines().count() > 200 {
                    shown.push_str(fm_core::t!(app_tools::encode::preview_cut));
                }
                let room = f32::from(window.viewport_size().height) - 460.;
                body = body.child(
                    framed(colors).flex_shrink_1().min_h(px(60.)).child(
                        div()
                            .id("encode-preview")
                            .max_h(px(room.clamp(60., 240.)))
                            .overflow_y_scroll()
                            .px(px(8.))
                            .font_family(MONO_FONT)
                            .text_size(px(SMALL))
                            .child(SharedString::from(shown.replace('\r', "")))
                            .test_support(),
                    ),
                );
            }
        }
        body.child(note(fm_core::t!(app_tools::encode::note), colors))
            .child(
                buttons()
                    .child(self.close_button(fm_core::t!(app_tools::cancel), false, colors, cx))
                    .child(
                        button("encode-ok", save, true, colors)
                            .when(!ready, |this| disabled(this, colors))
                            .on_click(cx.listener(|m, _, w, cx| m.confirm_encode(w, cx)))
                            .test_support(),
                    ),
            )
    }

    // ---- 分割與合併 ----

    fn split_card(&self, form: &SplitForm, colors: Palette, cx: &mut Context<Self>) -> Div {
        let sizes = SPLIT_SIZES
            .iter()
            .enumerate()
            .map(|(i, (label, _))| (Some(i), SharedString::from(split_label(label))))
            .chain(std::iter::once((
                None,
                SharedString::from(fm_core::t!(app_tools::split::custom)),
            )));
        let sizes = choices("split-size", sizes, form.preset, colors, cx, |m, v, cx| {
            m.set_split_size(v, cx)
        });
        let mut body = card(
            fm_core::t!(app_tools::split::title(&file_name(&form.item))),
            colors,
        )
        .child(note(
            fm_core::t!(app_tools::split::file_size(&size_text(form.size))),
            colors,
        ))
        .child(labeled(fm_core::t!(app_tools::split::each), sizes));
        if form.preset.is_none() {
            body = body.child(field(fm_core::t!(app_tools::split::size_mb), &form.custom));
        }
        let typed = form.custom.read(cx).value();
        let (text, ready) = match form.part_size(&typed) {
            None => (fm_core::t!(app_tools::split::need_number).to_owned(), false),
            Some(part) if part >= form.size => {
                (fm_core::t!(app_tools::split::not_needed).to_owned(), false)
            }
            Some(part) => (
                fm_core::t!(app_tools::split::parts(form.size.div_ceil(part))),
                true,
            ),
        };
        body = body.child(div().id("split-summary").child(text).test_support());
        body.child(
            buttons()
                .child(self.close_button(fm_core::t!(app_tools::cancel), false, colors, cx))
                .child(
                    button("split-ok", fm_core::t!(app_tools::split::ok), true, colors)
                        .when(!ready, |this| disabled(this, colors))
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_split(w, cx)))
                        .test_support(),
                ),
        )
    }

    fn join_card(&self, form: &JoinForm, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut body = card(
            fm_core::t!(app_tools::join::title(&file_name(&form.first))),
            colors,
        );
        let mut ready = false;
        match &form.state {
            Load::Working(progress) => {
                body = body.child(progress_block(progress, colors).test_support());
            }
            Load::Failed(why) => body = body.child(warning(why.clone(), colors)),
            Load::Ready(plan) => {
                body = body.child(
                    div()
                        .id("join-summary")
                        .child(fm_core::t!(app_tools::join::summary(
                            &plan.name,
                            plan.parts,
                            &size_text(plan.bytes)
                        )))
                        .test_support(),
                );
                if plan.missing.is_empty() {
                    ready = true;
                    body = body.child(note(
                        if plan.sha256.is_some() {
                            fm_core::t!(app_tools::join::will_verify)
                        } else {
                            fm_core::t!(app_tools::join::cannot_verify)
                        },
                        colors,
                    ));
                } else {
                    let first: Vec<&str> =
                        plan.missing.iter().take(5).map(String::as_str).collect();
                    let more = if plan.missing_total > 5 { "…" } else { "" };
                    body = body.child(
                        div()
                            .id("join-missing")
                            .child(warning(
                                fm_core::t!(app_tools::join::missing(
                                    plan.missing_total,
                                    &first.join(fm_core::t!(core_tools::list_sep)),
                                    &more
                                )),
                                colors,
                            ))
                            .test_support(),
                    );
                }
                body = body.child(note(fm_core::t!(app_tools::join::no_overwrite), colors));
            }
        }
        body.child(
            buttons()
                .child(self.close_button(fm_core::t!(app_tools::cancel), false, colors, cx))
                .child(
                    button("join-ok", fm_core::t!(app_tools::join::ok), true, colors)
                        .when(!ready, |this| disabled(this, colors))
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_join(w, cx)))
                        .test_support(),
                ),
        )
    }
}

/// 清單上可打勾的一列。
fn check_row(id: SharedString, on: bool, colors: Palette) -> Stateful<Div> {
    use gpui_kit::assets::IconName;
    let symbol = if on {
        IconName::SquareCheck
    } else {
        IconName::Square
    };
    let tint = if on { colors.accent } else { colors.muted };
    div()
        .id(id)
        .w_full()
        .h(px(ROW))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .hover(|s| s.bg(colors.hover))
        .child(super::icon(symbol, 15., tint))
}

/// 一行文字，不一樣的地方上底色。`skip` 是左邊省略幾個字。
fn marked(side: &DiffSide, skip: usize, colors: Palette) -> Div {
    let start = side
        .text
        .char_indices()
        .nth(skip)
        .map_or(side.text.len(), |(at, _)| at);
    let rest = &side.text[start..];
    // 太長的行畫不出那麼多，切掉看不到的部分。
    let end = rest
        .char_indices()
        .nth(400)
        .map_or(rest.len(), |(at, _)| at);
    let mut shown = String::new();
    if skip > 0 && !side.text.is_empty() {
        shown.push('…');
    }
    let lead = shown.len();
    shown.push_str(&rest[..end]);
    let highlight = HighlightStyle {
        background_color: Some(colors.warning.opacity(0.45)),
        ..Default::default()
    };
    let marks: Vec<(Range<usize>, HighlightStyle)> = side
        .marks
        .iter()
        .filter_map(|mark| {
            let from = mark.start.max(start) - start;
            let to = mark.end.min(start + end).saturating_sub(start);
            (from < to).then(|| (from + lead..to + lead, highlight))
        })
        .collect();
    // 定位字元照四格顯示會讓標記位置算錯：一對一換成空白。
    let shown = shown.replace('\t', " ");
    div()
        .flex_1()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .child(StyledText::new(SharedString::from(shown)).with_highlights(marks))
}
