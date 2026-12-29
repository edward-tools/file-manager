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
use super::{line, text_button};
use crate::main_view::toolbox::{
    CompareForm, DiffForm, DupForm, DupRow, EncodeForm, ImageForm, JoinForm, Load, ResizeMode,
    SPLIT_SIZES, SplitForm, ToolDialog, kind_index, pair_title,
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
        "準備中…".to_owned()
    } else {
        progress.phase.to_owned()
    };
    if progress.total > 0 {
        text = format!("{text}　{}／{}", progress.done, progress.total);
    } else if progress.done > 0 {
        text = format!("{text}　{}", progress.done);
    }
    if progress.bytes_total > 0 {
        text = format!(
            "{text}（{}／{}）",
            size_text(progress.bytes_done),
            size_text(progress.bytes_total)
        );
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
            many => format!("選取的 {} 個項目", many.len()),
        };
        let mut body = card("找重複檔案", colors).w(px(720.)).child(line(place));
        let view = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button("取消", false, colors, cx)));
            }
            Load::Failed(why) => {
                return body
                    .child(warning(why.clone(), colors))
                    .child(buttons().child(self.close_button("關閉", true, colors, cx)));
            }
            Load::Ready(view) => view,
        };
        let report = &view.report;
        let summary = if report.groups.is_empty() {
            format!("看了 {} 個檔案，沒有內容重複的。", report.scanned)
        } else {
            format!(
                "看了 {} 個檔案，{} 組重複，多佔 {}。預設都不勾。",
                report.scanned,
                report.groups.len(),
                size_text(report.wasted())
            )
        };
        body = body.child(div().id("dup-summary").child(summary).test_support());
        if report.hard_links > 0 {
            body = body.child(note(
                format!(
                    "另有 {} 個硬連結（同一個檔案的其他名字），不算重複。",
                    report.hard_links
                ),
                colors,
            ));
        }
        if !report.skipped.is_empty() {
            let first: Vec<String> = report
                .skipped
                .iter()
                .take(3)
                .map(|s| format!("{}（{}）", file_name(&s.path), s.why))
                .collect();
            let more = if report.skipped.len() > 3 { "…" } else { "" };
            body = body.child(
                div()
                    .id("dup-skipped")
                    .child(warning(
                        format!(
                            "有 {} 個項目沒有比到：{}{more}",
                            report.skipped.len(),
                            first.join("、")
                        ),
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
                        format!(
                            "有 {} 組全部勾了：那些內容一份都不會留下。",
                            view.emptied_groups()
                        ),
                        colors,
                    ))
                    .test_support(),
            );
        }
        let chosen = if picked > 0 {
            format!("勾了 {picked} 個（{}）", size_text(view.picked_bytes()))
        } else {
            "還沒有勾任何檔案".to_owned()
        };
        body = body.child(note(chosen, colors));
        body.child(
            buttons()
                .child(
                    button("dup-newer", "勾選每組較新的", false, colors)
                        .on_click(cx.listener(|m, _, _, cx| m.check_duplicates(true, cx)))
                        .test_support(),
                )
                .child(
                    button("dup-none", "全部不勾", false, colors)
                        .on_click(cx.listener(|m, _, _, cx| m.check_duplicates(false, cx)))
                        .test_support(),
                )
                .child(div().flex_1())
                .child(self.close_button("關閉", false, colors, cx))
                .child(
                    button("dup-recycle", "丟到資源回收筒", true, colors)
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
                        .child(format!(
                            "第 {} 組：{} 個相同的檔案，各 {}",
                            g + 1,
                            group.files.len(),
                            size_text(group.size)
                        ))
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

    // ---- 比較資料夾 ----

    fn compare_card(
        &self,
        form: &CompareForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let side = |label: &str, path: &std::path::Path| {
            line(format!("{label}：{}", path.display())).flex_shrink_0()
        };
        let mut body = card("比較兩邊資料夾", colors)
            .w(px(WIDE))
            .child(side("左", &form.left))
            .child(side("右", &form.right))
            .child(
                check(
                    "compare-content",
                    "比對內容（不打勾只比大小與修改時間）",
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
                    .child(buttons().child(self.close_button("取消", false, colors, cx)));
            }
            Load::Failed(why) => {
                return body
                    .child(warning(why.clone(), colors))
                    .child(buttons().child(self.close_button("關閉", true, colors, cx)));
            }
            Load::Ready(view) => view,
        };
        let report = &view.report;
        let mut filters = segments();
        for (kind, id, label) in [
            (CompareKind::LeftOnly, "compare-left-only", "只在左"),
            (CompareKind::RightOnly, "compare-right-only", "只在右"),
            (CompareKind::Different, "compare-different", "內容不同"),
            (CompareKind::Same, "compare-same", "相同"),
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
                .map(|s| format!("{}（{}）", file_name(&s.path), s.why))
                .collect();
            body = body.child(
                div()
                    .id("compare-skipped")
                    .child(warning(
                        format!(
                            "有 {} 個項目沒有比到：{}",
                            report.skipped.len(),
                            first.join("、")
                        ),
                        colors,
                    ))
                    .test_support(),
            );
        }
        if view.visible.is_empty() {
            let text = if report.rows.is_empty() {
                "兩邊都沒有可以比的項目。"
            } else {
                "勾選的分類裡沒有項目。"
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
        let to_left = action("compare-to-left", "← 複製到左邊", false);
        let to_right = action("compare-to-right", "複製到右邊 →", true);
        body.child(note(format!("勾了 {} 個", view.checked.len()), colors))
            .child(
                buttons()
                    .child(
                        button("compare-all", "全選", false, colors)
                            .on_click(cx.listener(|m, _, _, cx| m.check_compare_rows(true, cx)))
                            .test_support(),
                    )
                    .child(
                        button("compare-none", "全不選", false, colors)
                            .on_click(cx.listener(|m, _, _, cx| m.check_compare_rows(false, cx)))
                            .test_support(),
                    )
                    .child(div().flex_1())
                    .child(to_left)
                    .child(to_right)
                    .child(self.close_button("關閉", true, colors, cx)),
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
                        "資料夾".to_owned()
                    } else {
                        size_text(m.size)
                    };
                    let time = m.modified.map(local_time_text).unwrap_or_default();
                    format!("{size}　{time}")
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
                    CompareKind::LeftOnly => ("只在左", colors.accent),
                    CompareKind::RightOnly => ("只在右", colors.accent),
                    CompareKind::Different => ("不同", colors.warning),
                    CompareKind::Same => ("相同", colors.muted),
                };
                let on = view.checked.contains(&index);
                check_row(SharedString::from(format!("compare-{index}")), on, colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.toggle_compare_row(index, cx)))
                    .child(
                        div()
                            .w(px(52.))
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
            format!("比對檔案：{}", pair_title(&form.left, &form.right)),
            colors,
        )
        .w(px(1100.));
        let diff = match &form.state {
            Load::Working(progress) => {
                return body
                    .child(progress_block(progress, colors).test_support())
                    .child(buttons().child(self.close_button("取消", false, colors, cx)));
            }
            Load::Failed(why) => {
                return body
                    .child(warning(why.clone(), colors))
                    .child(buttons().child(self.close_button("關閉", true, colors, cx)));
            }
            Load::Ready(diff) => diff,
        };
        let same_text = |same: bool| {
            if same {
                "兩個檔案完全相同。"
            } else {
                "兩個檔案內容不同。"
            }
        };
        let result = |text: String| div().id("diff-result").child(text).test_support();
        let mut row = buttons();
        match diff.as_ref() {
            Diff::Binary { same } => {
                body = body.child(result(format!(
                    "{}（不是文字檔，不顯示內容）",
                    same_text(*same)
                )));
            }
            Diff::TooLarge { same, limit } => {
                body = body.child(result(format!(
                    "{}（{limit}，太大不逐行顯示）",
                    same_text(*same)
                )));
            }
            Diff::Text {
                rows,
                blocks,
                same_bytes,
                left,
                right,
            } => {
                let summary = if *same_bytes {
                    "兩個檔案完全相同。".to_owned()
                } else if blocks.is_empty() {
                    "文字相同，但編碼、換行或結尾不同。".to_owned()
                } else {
                    format!("有 {} 處不同，目前第 {} 處。", blocks.len(), form.at + 1)
                };
                body = body.child(result(summary));
                let head = |path: &std::path::Path, info: (TextEncoding, &str)| {
                    line(format!(
                        "{}　{}　{}",
                        file_name(path),
                        info.0.label(),
                        info.1
                    ))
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
                let previous = step("diff-previous", "↑ 上一處", false);
                let next = step("diff-next", "↓ 下一處", true);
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
        body.child(row.child(self.close_button("關閉", true, colors, cx)))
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
            [one] => format!("圖片：{}", file_name(one)),
            many => format!("圖片：{} 張一起處理", many.len()),
        };
        let formats = std::iter::once((None, SharedString::from("跟原本一樣"))).chain(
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
            (ResizeMode::Keep, "原大小"),
            (ResizeMode::Percent, "百分比"),
            (ResizeMode::Fit, "指定長寬（維持比例）"),
        ]
        .map(|(v, l)| (v, SharedString::from(l)));
        let modes = choices("image-size", modes, form.mode, colors, cx, |m, v, cx| {
            m.edit_images(|f| f.mode = v, cx)
        });
        let turns = [
            (Turn::None, "不轉"),
            (Turn::Right, "右轉 90°"),
            (Turn::Half, "180°"),
            (Turn::Left, "左轉 90°"),
        ]
        .map(|(v, l)| (v, SharedString::from(l)));
        let turns = choices("image-turn", turns, form.turn, colors, cx, |m, v, cx| {
            m.edit_images(|f| f.turn = v, cx)
        });
        let flips = div()
            .flex()
            .gap(px(16.))
            .child(
                check("image-flip-h", "左右翻轉", form.flip_horizontal, colors)
                    .on_click(cx.listener(|m, _, _, cx| {
                        m.edit_images(|f| f.flip_horizontal = !f.flip_horizontal, cx)
                    }))
                    .test_support(),
            )
            .child(
                check("image-flip-v", "上下翻轉", form.flip_vertical, colors)
                    .on_click(cx.listener(|m, _, _, cx| {
                        m.edit_images(|f| f.flip_vertical = !f.flip_vertical, cx)
                    }))
                    .test_support(),
            );
        let mut body = card(title, colors)
            .w(px(640.))
            .child(labeled("存成", formats));
        if form.writes_jpeg() {
            body = body.child(field("JPG 品質", &form.quality));
        }
        body = body.child(labeled("大小", modes));
        match form.mode {
            ResizeMode::Keep => {}
            ResizeMode::Percent => body = body.child(field("百分比", &form.percent)),
            ResizeMode::Fit => {
                body = body
                    .child(field("寬（像素）", &form.width))
                    .child(field("高（像素）", &form.height));
            }
        }
        body = body
            .child(labeled("旋轉", turns))
            .child(labeled("翻轉", flips))
            .child(note(
                "另存新檔在原檔旁邊，原檔不變；同名時加編號。手機照片會照拍攝方向擺正。",
                colors,
            ));
        if form.format == Some(ImageKind::Webp) {
            body = body.child(note("WebP 只能存成無損，檔案可能比 JPG 大。", colors));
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
                .child(self.close_button("取消", false, colors, cx))
                .child(
                    button("image-ok", "開始", true, colors)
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
        let auto = detected.map_or_else(|| "自動".to_owned(), |d| format!("自動（{}）", d.label()));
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
        let mut body = card(format!("文字編碼轉換：{}", file_name(&form.item)), colors)
            .w(px(760.))
            .child(labeled("原本是", from))
            .child(labeled("轉成", to))
            .child(labeled("換行", newlines));
        let mut save = "另存新檔";
        let mut ready = false;
        match &form.state {
            Load::Working(progress) => {
                body = body.child(progress_block(progress, colors).test_support());
            }
            Load::Failed(why) => body = body.child(warning(why.clone(), colors)),
            Load::Ready(preview) => {
                ready = true;
                body = body.child(note(
                    format!(
                        "共 {} 行，原本的換行：{}",
                        preview.lines,
                        preview.newlines.label()
                    ),
                    colors,
                ));
                if preview.unreadable > 0 {
                    save = "仍然另存";
                    body = body.child(
                        div()
                            .id("encode-unreadable")
                            .child(warning(
                                format!(
                                    "用 {} 讀，有 {} 處讀不出來（顯示成 �）。請確認原本的編碼。",
                                    preview.from.label(),
                                    preview.unreadable
                                ),
                                colors,
                            ))
                            .test_support(),
                    );
                }
                if preview.unmappable > 0 {
                    save = "仍然另存";
                    let places: Vec<String> = preview
                        .places
                        .iter()
                        .take(5)
                        .map(|p| format!("第 {} 行第 {} 字「{}」", p.line, p.column, p.ch))
                        .collect();
                    let more = if preview.unmappable > 5 { "…" } else { "" };
                    body = body.child(
                        div()
                            .id("encode-unmappable")
                            .child(warning(
                                format!(
                                    "{} 沒有其中 {} 個字，存檔後會變成「?」：{}{more}",
                                    preview.to.label(),
                                    preview.unmappable,
                                    places.join("、")
                                ),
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
                    shown.push_str("\n…（只預覽開頭）");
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
        body.child(note("另存新檔在原檔旁邊，原檔不變。", colors))
            .child(
                buttons()
                    .child(self.close_button("取消", false, colors, cx))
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
            .map(|(i, (label, _))| (Some(i), SharedString::from(*label)))
            .chain(std::iter::once((None, SharedString::from("自訂"))));
        let sizes = choices("split-size", sizes, form.preset, colors, cx, |m, v, cx| {
            m.set_split_size(v, cx)
        });
        let mut body = card(format!("分割：{}", file_name(&form.item)), colors)
            .child(note(format!("檔案大小 {}", size_text(form.size)), colors))
            .child(labeled("每片", sizes));
        if form.preset.is_none() {
            body = body.child(field("大小（MB）", &form.custom));
        }
        let typed = form.custom.read(cx).value();
        let (text, ready) = match form.part_size(&typed) {
            None => ("請填 1 以上的整數（MB）。".to_owned(), false),
            Some(part) if part >= form.size => ("檔案不比一片大，不需要分割。".to_owned(), false),
            Some(part) => (
                format!(
                    "會分成 {} 片（.001、.002…），另存一個 .sha256 供合併時核對。原檔不變。",
                    form.size.div_ceil(part)
                ),
                true,
            ),
        };
        body = body.child(div().id("split-summary").child(text).test_support());
        body.child(
            buttons()
                .child(self.close_button("取消", false, colors, cx))
                .child(
                    button("split-ok", "分割", true, colors)
                        .when(!ready, |this| disabled(this, colors))
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_split(w, cx)))
                        .test_support(),
                ),
        )
    }

    fn join_card(&self, form: &JoinForm, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut body = card(format!("合併：{}", file_name(&form.first)), colors);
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
                        .child(format!(
                            "合併成「{}」：{} 片，共 {}",
                            plan.name,
                            plan.parts,
                            size_text(plan.bytes)
                        ))
                        .test_support(),
                );
                if plan.missing.is_empty() {
                    ready = true;
                    body = body.child(note(
                        if plan.sha256.is_some() {
                            "有 .sha256，合併後會核對；不符就不留下檔案。"
                        } else {
                            "沒有核對：旁邊沒有 .sha256，尾端的分割片有沒有少、內容對不對都無法確認。"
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
                                format!(
                                    "缺 {} 片，不能合併：{}{more}",
                                    plan.missing_total,
                                    first.join("、")
                                ),
                                colors,
                            ))
                            .test_support(),
                    );
                }
                body = body.child(note("同名的檔案不會被蓋掉，會加編號。", colors));
            }
        }
        body.child(
            buttons()
                .child(self.close_button("取消", false, colors, cx))
                .child(
                    button("join-ok", "合併", true, colors)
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
