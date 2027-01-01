//! 批次改名、AI 連線、下載、下載中關閉的對話框內容。

use std::ops::Range;

use fm_core::remote::AiSwitch;
use fm_core::rename_many::DatePlace;
use gpui_kit::assets::IconName;
use gpui_kit::base::ScrollbarMode;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::overlay::{button, buttons, card, disabled};
use super::{icon, line, text_button};
use crate::main_view::batch::{self, Batch, Mode};
use crate::main_view::downloads::{self, Form};
use crate::main_view::{Dialog, Main, local_time_text};
use crate::theme::{self, Palette, SMALL};

const PREVIEW_ROW: f32 = 24.;
const LABEL_WIDTH: f32 = 84.;

pub(super) fn note(text: impl Into<SharedString>, colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(SMALL))
        .text_color(colors.muted)
        .child(text.into())
}

pub(super) fn field(label: &'static str, input: &Entity<InputState>) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.))
        .child(div().w(px(LABEL_WIDTH)).flex_shrink_0().child(label))
        .child(div().flex_1().min_w_0().child(Input::new(input).small()))
}

/// 打勾的選項。
pub(super) fn check(
    id: &'static str,
    label: &'static str,
    on: bool,
    colors: Palette,
) -> Stateful<Div> {
    let symbol = if on {
        IconName::SquareCheck
    } else {
        IconName::Square
    };
    let tint = if on { colors.accent } else { colors.muted };
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.))
        .h(px(22.))
        .child(icon(symbol, 15., tint))
        .child(label)
}

/// 幾個選一個。
pub(super) fn segments() -> Div {
    div().flex().flex_shrink_0().items_center().gap(px(4.))
}

fn framed(colors: Palette) -> Div {
    div()
        .rounded(px(theme::ITEM_RADIUS))
        .border_1()
        .border_color(colors.border)
        .bg(colors.card_solid)
}

impl Main {
    pub(super) fn batch_card(
        &self,
        batch: &Batch,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let tabs = [
            (
                Mode::Replace,
                "batch-replace",
                fm_core::t!(app_list::dialogs::batch_replace),
            ),
            (
                Mode::Affix,
                "batch-affix",
                fm_core::t!(app_list::dialogs::batch_affix),
            ),
            (
                Mode::Number,
                "batch-number",
                fm_core::t!(app_list::dialogs::batch_number),
            ),
            (
                Mode::Date,
                "batch-date",
                fm_core::t!(app_list::dialogs::batch_date),
            ),
            (
                Mode::Text,
                "batch-text",
                fm_core::t!(app_list::dialogs::batch_text),
            ),
        ];
        let tabs = segments()
            .flex_wrap()
            .children(tabs.map(|(mode, id, label)| {
                let on = !batch.presets_open && batch.mode == mode;
                text_button(id, label, on, colors)
                    .h(px(24.))
                    .on_click(cx.listener(move |m, _, w, cx| m.set_batch_mode(mode, w, cx)))
                    .test_support()
            }))
            .child(div().flex_1())
            .child(
                text_button(
                    "batch-presets",
                    fm_core::t!(app_list::dialogs::batch_presets),
                    batch.presets_open,
                    colors,
                )
                .h(px(24.))
                .on_click(cx.listener(|m, _, w, cx| m.toggle_presets(w, cx)))
                .test_support(),
            );
        if batch.presets_open {
            return self.presets_card(batch, tabs, colors, cx);
        }
        let fields: &[(&'static str, usize)] = match batch.mode {
            Mode::Replace => &[
                (fm_core::t!(app_list::dialogs::find), batch::FIND),
                (fm_core::t!(app_list::dialogs::replace_with), batch::WITH),
            ],
            Mode::Affix => &[
                (fm_core::t!(app_list::dialogs::prefix), batch::PREFIX),
                (fm_core::t!(app_list::dialogs::suffix), batch::SUFFIX),
            ],
            Mode::Number => &[
                (fm_core::t!(app_list::dialogs::new_name), batch::NAME),
                (fm_core::t!(app_list::dialogs::start_number), batch::START),
                (fm_core::t!(app_list::dialogs::digits), batch::DIGITS),
            ],
            Mode::Date => &[
                (fm_core::t!(app_list::dialogs::date_format), batch::FORMAT),
                (fm_core::t!(app_list::dialogs::separator), batch::SEPARATOR),
            ],
            Mode::Text => &[],
        };
        let mut options = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(px(16.))
            .child(
                check(
                    "batch-stem",
                    fm_core::t!(app_list::dialogs::stem_only),
                    batch.stem_only,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.toggle_batch_option(true, w, cx)))
                .test_support(),
            );
        if batch.mode == Mode::Replace {
            options = options.child(
                check(
                    "batch-case",
                    fm_core::t!(app_list::dialogs::ignore_case),
                    batch.ignore_case,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.toggle_batch_option(false, w, cx)))
                .test_support(),
            );
            options = options.child(
                check(
                    "batch-regex",
                    fm_core::t!(app_list::dialogs::regex),
                    batch.regex,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_batch_regex(cx)))
                .test_support(),
            );
        }
        // 日期：用哪一個時間、放哪裡。
        let dates = (batch.mode == Mode::Date).then(|| {
            let (taken, place) = (batch.date_taken, batch.date_place);
            let choice = |id: &'static str, label: &'static str, on: bool, taken, place| {
                text_button(id, label, on, colors)
                    .h(px(24.))
                    .on_click(cx.listener(move |m, _, _, cx| m.set_batch_date(taken, place, cx)))
                    .test_support()
            };
            let row = |label: &'static str| {
                segments()
                    .flex_wrap()
                    .child(div().w(px(LABEL_WIDTH)).flex_shrink_0().child(label))
            };
            let source = row(fm_core::t!(app_list::dialogs::date_source)).children([
                choice(
                    "date-modified",
                    fm_core::t!(app_list::dialogs::date_modified),
                    !taken,
                    false,
                    place,
                ),
                choice(
                    "date-taken",
                    fm_core::t!(app_list::dialogs::date_taken),
                    taken,
                    true,
                    place,
                ),
            ]);
            let places = row(fm_core::t!(app_list::dialogs::date_place)).children(
                [
                    (
                        "date-before",
                        fm_core::t!(app_list::dialogs::date_before),
                        DatePlace::Before,
                    ),
                    (
                        "date-after",
                        fm_core::t!(app_list::dialogs::date_after),
                        DatePlace::After,
                    ),
                    (
                        "date-whole",
                        fm_core::t!(app_list::dialogs::date_whole),
                        DatePlace::Whole,
                    ),
                ]
                .map(|(id, label, at)| choice(id, label, place == at, taken, at)),
            );
            [source, places]
        });
        let editor = (batch.mode == Mode::Text).then(|| {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(4.))
                .child(note(fm_core::t!(app_list::dialogs::text_hint), colors))
                .child(Textarea::new(&batch.text).h(px(120.)))
        });
        let rows = &batch.preview.rows;
        let problems = rows.iter().filter(|r| r.problem.is_some()).count();
        let changed = rows.iter().filter(|r| r.changed).count();
        let summary = if let Some(error) = &batch.preview.error {
            error.clone()
        } else if problems > 0 {
            fm_core::t!(app_list::dialogs::batch_problems(problems))
        } else {
            fm_core::t!(app_list::dialogs::batch_changes(changed))
        };
        let wrong = problems > 0 || (batch.preview.error.is_some() && !batch.reading());
        // 高度跟著視窗走，小視窗也看得到按鈕。
        let taken_by = match batch.mode {
            Mode::Date => 430.,
            Mode::Text => 470.,
            _ => 360.,
        };
        let room = f32::from(window.viewport_size().height) - taken_by;
        let height = (rows.len() as f32 * PREVIEW_ROW).min(room.clamp(72., 264.));
        let list = uniform_list(
            "batch-preview",
            rows.len(),
            cx.processor(move |main, range: Range<usize>, _, _| main.batch_rows(range, colors)),
        )
        .h(px(height));
        card(
            fm_core::t!(app_list::dialogs::batch_title(batch.items.len())),
            colors,
        )
        .w(px(640.))
        .child(tabs)
        .children(dates.into_iter().flatten())
        .children(
            fields
                .iter()
                .map(|&(label, index)| field(label, &batch.inputs[index])),
        )
        .children(editor)
        .child(options)
        .child(framed(colors).flex_shrink_0().py(px(2.)).child(list))
        .child(note(summary, colors).when(wrong, |this| this.text_color(colors.danger)))
        .child(
            buttons().child(self.cancel_button(colors, cx)).child(
                button("batch-ok", fm_core::t!(app_list::dialogs::ok), true, colors)
                    .when(!batch.preview.ready(), |this| disabled(this, colors))
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_batch(w, cx)))
                    .test_support(),
            ),
        )
    }

    /// 常用組合：存現在的設定、挑一個套用、刪掉。
    fn presets_card(
        &self,
        batch: &Batch,
        tabs: Div,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let presets = &self.settings.rename_presets;
        let can_save = batch.saved_rule(cx).is_some();
        let save = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&batch.inputs[batch::PRESET]).small()),
            )
            .child(
                button(
                    "preset-save",
                    fm_core::t!(app_list::dialogs::preset_save),
                    false,
                    colors,
                )
                .when(!can_save, |this| disabled(this, colors))
                .on_click(cx.listener(|m, _, _, cx| m.save_preset(cx)))
                .test_support(),
            );
        let rows = presets.iter().enumerate().map(|(index, preset)| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .id(("preset", index))
                        .flex_1()
                        .min_w_0()
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(theme::ITEM_RADIUS))
                        .hover(|s| s.bg(colors.hover))
                        .child(line(preset.name.clone()))
                        .on_click(cx.listener(move |m, _, w, cx| m.apply_preset(index, w, cx)))
                        .test_support(),
                )
                .child(
                    div()
                        .id(("preset-remove", index))
                        .flex_shrink_0()
                        .p(px(5.))
                        .rounded(px(theme::ITEM_RADIUS))
                        .hover(|s| s.bg(colors.hover))
                        .child(icon(IconName::X, 13., colors.muted))
                        .on_click(cx.listener(move |m, _, _, cx| m.remove_preset(index, cx)))
                        .test_support(),
                )
        });
        let list = div()
            .id("preset-list")
            .min_h_0()
            .max_h(px(260.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(4.))
            .px(px(4.))
            .children(rows)
            .when(presets.is_empty(), |this| {
                this.child(note(fm_core::t!(app_list::dialogs::preset_none), colors).px(px(8.)))
            });
        let hint = match (can_save, batch.presets_full) {
            (false, _) => fm_core::t!(app_list::dialogs::preset_no_text),
            (true, true) => fm_core::t!(app_list::dialogs::preset_full),
            (true, false) => fm_core::t!(app_list::dialogs::preset_hint),
        };
        card(
            fm_core::t!(app_list::dialogs::batch_title(batch.items.len())),
            colors,
        )
        .w(px(640.))
        .child(tabs)
        .child(save)
        .child(note(hint, colors).when(batch.presets_full, |this| this.text_color(colors.danger)))
        .child(framed(colors).min_h_0().child(list))
        .child(buttons().child(self.cancel_button(colors, cx)))
    }

    fn batch_rows(&mut self, range: Range<usize>, colors: Palette) -> Vec<AnyElement> {
        let Some(Dialog::RenameMany(batch)) = &self.files.dialog else {
            return Vec::new();
        };
        range
            .filter_map(|index| {
                let item = batch.items.get(index)?;
                let row = batch.preview.rows.get(index)?;
                let color = match (&row.problem, row.changed) {
                    (Some(_), _) => colors.danger,
                    (None, true) => colors.text,
                    (None, false) => colors.muted,
                };
                let line_box = div()
                    .w_full()
                    .h(px(PREVIEW_ROW))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        line(item.name.to_string_lossy().into_owned())
                            .flex_1()
                            .flex_basis(px(0.))
                            .text_color(colors.muted),
                    )
                    .child(icon(IconName::ArrowRight, 12., colors.muted))
                    .child(
                        line(row.new.to_string_lossy().into_owned())
                            .flex_1()
                            .flex_basis(px(0.))
                            .text_color(color),
                    )
                    .when_some(row.note, |this, why| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(SMALL))
                                .text_color(colors.muted)
                                .child(why),
                        )
                    })
                    .when_some(row.problem.clone(), |this, why| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(SMALL))
                                .text_color(colors.danger)
                                .child(why.message),
                        )
                    });
                Some(line_box.into_any_element())
            })
            .collect()
    }

    pub(super) fn ai_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let enabled = self.settings.remote.enabled;
        let switch = segments()
            .child(fm_core::t!(app_list::dialogs::ai_allow))
            .children(
                [
                    (false, "ai-off", fm_core::t!(app_list::dialogs::ai_off)),
                    (true, "ai-on", fm_core::t!(app_list::dialogs::ai_on)),
                ]
                .map(|(on, id, label)| {
                    text_button(id, label, enabled == on, colors)
                        .h(px(24.))
                        .px(px(14.))
                        .on_click(cx.listener(move |m, _, _, cx| m.set_ai_enabled(on, cx)))
                        .test_support()
                }),
            );
        card(fm_core::t!(app_list::dialogs::ai_title), colors)
            .w(px(600.))
            .child(switch)
            .children(enabled.then(|| self.ai_switches(colors, cx)))
            .child(note(fm_core::t!(app_list::dialogs::ai_local_note), colors))
            .child(note(fm_core::t!(app_list::dialogs::ai_remote_note), colors))
            .when_some(self.ai.error.clone(), |this, error| {
                this.child(
                    note(
                        fm_core::t!(app_list::dialogs::ai_error(error.as_ref())),
                        colors,
                    )
                    .text_color(colors.danger),
                )
            })
            .child(self.allowed_folders(colors, cx))
            .children((!self.ai.discs.is_empty()).then(|| self.ai_discs(colors)))
            .child(self.ai_command(colors, cx))
            .child(self.ai_log(colors, cx))
            .children(self.ai_space_records(colors, cx))
            .child(
                buttons().child(
                    button(
                        "ai-close",
                        fm_core::t!(app_list::dialogs::ai_close),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                    .test_support(),
                ),
            )
    }

    /// AI 查空間留下的紀錄：有才顯示，可以清掉。
    fn ai_space_records(&self, colors: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let dir = self.config_dir.clone()?;
        let (count, bytes) = fm_core::space_history::summary(&dir);
        (count > 0).then(|| {
            let text = fm_core::t!(app_main::space_records::kept(
                count,
                &fm_core::format::size_text(bytes)
            ));
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("space-records")
                        .flex_1()
                        .child(note(text, colors))
                        .test_support(),
                )
                .child(
                    text_button(
                        "space-records-clear",
                        fm_core::t!(app_main::space_records::clear),
                        false,
                        colors,
                    )
                    .h(px(24.))
                    .px(px(10.))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        fm_core::space_history::clear(&dir);
                        cx.notify();
                    }))
                    .test_support(),
                )
        })
    }

    /// 打開之後可以再分別關掉的四類。
    fn ai_switches(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let allow = self.settings.remote.allow;
        let choices = [
            (AiSwitch::Look, "ai-allow-look"),
            (AiSwitch::Create, "ai-allow-create"),
            (AiSwitch::Download, "ai-allow-download"),
            (AiSwitch::Upload, "ai-allow-upload"),
            (AiSwitch::Propose, "ai-allow-propose"),
            (AiSwitch::Fetch, "ai-allow-fetch"),
        ];
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_x(px(14.))
            .child(fm_core::t!(app_list::dialogs::can_do))
            .children(choices.map(|(which, id)| {
                check(id, which.label(), allow.get(which), colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.toggle_ai_switch(which, cx)))
                    .test_support()
            }))
    }

    fn allowed_folders(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("ai-folders")
            .max_h(px(96.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (index, folder) in self.settings.remote.folders.iter().enumerate() {
            list = list.child(
                div()
                    .flex_shrink_0()
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(IconName::Folder, 14., colors.folder))
                    .child(line(folder.to_string_lossy().into_owned()).flex_1())
                    .child(
                        text_button(
                            ("ai-remove", index),
                            fm_core::t!(app_list::dialogs::remove),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, _, cx| m.disallow_folder(index, cx)))
                        .test_support(),
                    ),
            );
        }
        if self.settings.remote.folders.is_empty() {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_color(colors.muted)
                    .child(fm_core::t!(app_list::dialogs::no_folders)),
            );
        }
        let can_add = self.folder_to_allow().is_some();
        let why = if self.current_folder_allowed() {
            fm_core::t!(app_list::dialogs::folder_already)
        } else {
            fm_core::t!(app_list::dialogs::folder_not_allowed)
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(fm_core::t!(app_list::dialogs::allowed_folders)),
                    )
                    .child(
                        text_button(
                            "ai-add",
                            fm_core::t!(app_list::dialogs::add_current),
                            false,
                            colors,
                        )
                        .h(px(24.))
                        .when(!can_add, |this| this.opacity(0.4))
                        .on_click(cx.listener(|m, _, _, cx| m.allow_current_folder(cx)))
                        .test_support(),
                    ),
            )
            .when(!can_add, |this| {
                this.child(
                    div()
                        .id("ai-add-why")
                        .child(note(why, colors))
                        .test_support(),
                )
            })
            .child(framed(colors).child(list))
    }

    /// AI 掛載的光碟在退出前也讓它用。
    fn ai_discs(&self, colors: Palette) -> impl IntoElement {
        let lines = self.ai.discs.iter().map(|(iso, root)| {
            note(
                fm_core::t!(app_list::dialogs::ai_mounted(
                    &root.display().to_string(),
                    &iso.display().to_string()
                )),
                colors,
            )
        });
        div()
            .id("ai-discs")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .max_h(px(60.))
            .overflow_y_scroll()
            .children(lines)
            .test_support()
    }

    fn ai_command(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(fm_core::t!(app_list::dialogs::paste_command)),
                    )
                    .child(
                        text_button(
                            "ai-copy",
                            fm_core::t!(app_list::dialogs::copy),
                            false,
                            colors,
                        )
                        .h(px(24.))
                        .on_click(cx.listener(|m, _, _, cx| m.copy_ai_command(cx)))
                        .test_support(),
                    ),
            )
            .child(
                framed(colors)
                    .id("ai-command")
                    .px(px(8.))
                    .py(px(4.))
                    .font_family(crate::theme::MONO_FONT)
                    .text_size(px(SMALL))
                    // 不限高度：長指令換行後整個看得到。
                    .child(
                        div()
                            .id("ai-command-text")
                            .child(self.ai.command.clone())
                            .test_support(),
                    )
                    .test_support(),
            )
    }

    fn ai_log(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        // 動作紀錄存在設定資料夾；這次不存檔就沒有。
        let file = self.ai_log_file().is_some();
        let mut list = div()
            .id("ai-log")
            .h(px(100.))
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for entry in &self.ai.log {
            let refused = entry.refused.clone();
            list = list.child(
                div()
                    .flex_shrink_0()
                    .h(px(20.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(SMALL))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(colors.muted)
                            .child(local_time_text(entry.at)),
                    )
                    .child(line(entry.what.clone()).flex_1())
                    .when_some(refused, |this, why| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .text_color(colors.warning)
                                .child(fm_core::t!(app_list::dialogs::denied(&why.to_string()))),
                        )
                    }),
            );
        }
        if self.ai.log.is_empty() {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_color(colors.muted)
                    .child(fm_core::t!(app_list::dialogs::no_requests)),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(4.))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .child(fm_core::t!(app_list::dialogs::recent_requests)),
                    )
                    .when(file, |this| {
                        this.child(
                            text_button(
                                "ai-log-open",
                                fm_core::t!(app_list::dialogs::open_log),
                                false,
                                colors,
                            )
                            .h(px(24.))
                            .on_click(cx.listener(|m, _, _, cx| m.open_ai_log(cx)))
                            .test_support(),
                        )
                        .child(
                            text_button(
                                "ai-log-clear",
                                fm_core::t!(app_list::dialogs::clear_log),
                                false,
                                colors,
                            )
                            .h(px(24.))
                            .on_click(cx.listener(|m, _, _, cx| m.clear_ai_log(cx)))
                            .test_support(),
                        )
                    }),
            )
            .child(framed(colors).min_h_0().flex().flex_col().child(list))
    }

    pub(super) fn download_card(
        &self,
        form: &Form,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let pick = |fixed: bool, id: &'static str, label: &'static str| {
            text_button(id, label, form.fixed == fixed, colors)
                .h(px(24.))
                .px(px(12.))
                .on_click(cx.listener(move |m, _, _, cx| m.set_download_fixed(fixed, cx)))
                .test_support()
        };
        let connections = segments()
            .child(
                div()
                    .w(px(LABEL_WIDTH + 4.))
                    .child(fm_core::t!(app_list::dialogs::connections)),
            )
            .child(pick(false, "dl-auto", fm_core::t!(app_list::dialogs::auto)))
            .child(pick(
                true,
                "dl-fixed",
                fm_core::t!(app_list::dialogs::fixed),
            ))
            .when(form.fixed, |this| {
                this.child(
                    div()
                        .w(px(72.))
                        .child(Input::new(&form.inputs[downloads::COUNT]).small()),
                )
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(fm_core::t!(app_list::dialogs::connection_range)),
                )
            });
        card(fm_core::t!(app_list::dialogs::download_title), colors)
            .child(field(
                fm_core::t!(app_list::dialogs::url),
                &form.inputs[downloads::URL],
            ))
            .child(field(
                fm_core::t!(app_list::dialogs::save_to),
                &form.inputs[downloads::FOLDER],
            ))
            .child(connections)
            .child(field("SHA-256", &form.inputs[downloads::SHA]))
            .child(note(fm_core::t!(app_list::dialogs::sha_note), colors))
            .when(self.settings.downloads.sort, |this| {
                this.child(note(fm_core::t!(app_downloads_more::sort_note), colors))
            })
            .child(self.download_extras(form, colors, cx))
            .when(form.advanced, |this| {
                this.child(self.download_advanced(form, window, colors, cx))
            })
            .when_some(form.error.clone(), |this, error| {
                this.child(div().flex_shrink_0().text_color(colors.danger).child(error))
            })
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "dl-start",
                        fm_core::t!(app_list::dialogs::start_download),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_download(w, cx)))
                    .test_support(),
                ),
            )
    }

    /// 「進階」的開關與「多個網址」。
    fn download_extras(&self, form: &Form, colors: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(8.))
            .child(
                text_button(
                    "dl-advanced",
                    fm_core::t!(app_downloads_more::advanced),
                    form.advanced,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_download_advanced(cx)))
                .test_support(),
            )
            .child(
                text_button(
                    "dl-many",
                    fm_core::t!(app_downloads_more::many),
                    false,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.many_downloads(w, cx)))
                .test_support(),
            )
            .child(
                text_button(
                    "dl-settings",
                    fm_core::t!(app_downloads_more::settings),
                    false,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.download_settings(w, cx)))
                .test_support(),
            )
    }

    /// 少用的：解壓、定時、登入資料。矮視窗裡自己捲動。
    fn download_advanced(
        &self,
        form: &Form,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = f32::from(window.viewport_size().height) - 420.;
        let times = |label: &'static str, index: usize| {
            field(label, &form.inputs[index]).flex_1().min_w_0()
        };
        let body = div()
            .id("dl-advanced-body")
            .track_scroll(&form.scroll)
            .flex()
            .flex_col()
            .min_h(px(60.))
            .max_h(px(room.clamp(90., 320.)))
            .overflow_y_scroll()
            // 右邊留給捲軸。
            .pr(px(12.))
            .gap(px(8.))
            .child(
                check(
                    "dl-extract",
                    fm_core::t!(app_downloads_more::extract),
                    form.extract,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_download_extract(cx)))
                .test_support(),
            )
            .child(field(
                fm_core::t!(app_downloads_more::start_at),
                &form.inputs[downloads::START],
            ))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(times(
                        fm_core::t!(app_downloads_more::only_between),
                        downloads::FROM,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_1()
                            .min_w_0()
                            .child(fm_core::t!(app_downloads_more::to))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&form.inputs[downloads::TO]).small()),
                            ),
                    ),
            )
            .child(note(fm_core::t!(app_downloads_more::timer_note), colors))
            .child(field("Cookie", &form.cookie))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(LABEL_WIDTH))
                            .flex_shrink_0()
                            .child(fm_core::t!(app_downloads_more::headers)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(64.))
                            .child(Textarea::new(&form.headers).h_full()),
                    ),
            )
            .child(note(fm_core::t!(app_downloads_more::login_note), colors))
            .test_support();
        // 捲軸一直顯示：矮視窗才看得出下面還有欄位。
        div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .child(body)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(12.))
                    .child(Scrollbar::vertical(&form.scroll).mode(ScrollbarMode::Always)),
            )
            .into_any_element()
    }

    /// 關視窗前要講的話。
    pub fn closing_downloads_text(&self) -> String {
        let count = self.loads.unsaved();
        let single = self.not_resumable().min(count);
        if single == 0 {
            fm_core::t!(app_list::dialogs::downloading_all_resume(count))
        } else if single == count {
            fm_core::t!(app_list::dialogs::downloading_none_resume(count))
        } else {
            fm_core::t!(app_list::dialogs::downloading_some_resume(count, single))
        }
    }

    pub(super) fn closing_downloads_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let text = self.closing_downloads_text();
        card(fm_core::t!(app_list::dialogs::still_downloading), colors)
            .child(text)
            .child(
                buttons()
                    .child(
                        button(
                            "downloads-stay",
                            fm_core::t!(app_list::dialogs::stay),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                    )
                    .child(
                        button(
                            "downloads-close",
                            fm_core::t!(app_list::dialogs::close_app),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.close_downloading(w, cx)))
                        .test_support(),
                    ),
            )
    }
}
