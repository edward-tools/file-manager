//! 批次改名、AI 連線、下載、下載中關閉的對話框內容。

use std::ops::Range;

use fm_core::remote::AiSwitch;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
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
            (Mode::Replace, "batch-replace", "取代文字"),
            (Mode::Affix, "batch-affix", "加在前面或後面"),
            (Mode::Number, "batch-number", "編號"),
        ];
        let tabs = segments().children(tabs.map(|(mode, id, label)| {
            text_button(id, label, batch.mode == mode, colors)
                .h(px(24.))
                .on_click(cx.listener(move |m, _, w, cx| m.set_batch_mode(mode, w, cx)))
                .test_support()
        }));
        let fields: &[(&'static str, usize)] = match batch.mode {
            Mode::Replace => &[("要找的字", batch::FIND), ("換成", batch::WITH)],
            Mode::Affix => &[("前面加", batch::PREFIX), ("後面加", batch::SUFFIX)],
            Mode::Number => &[
                ("新名稱", batch::NAME),
                ("起始號碼", batch::START),
                ("位數", batch::DIGITS),
            ],
        };
        let mut options = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(16.))
            .child(
                check(
                    "batch-stem",
                    "只改主檔名（副檔名不動）",
                    batch.stem_only,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_batch_option(true, cx)))
                .test_support(),
            );
        if batch.mode == Mode::Replace {
            options = options.child(
                check("batch-case", "不分大小寫", batch.ignore_case, colors)
                    .on_click(cx.listener(|m, _, _, cx| m.toggle_batch_option(false, cx)))
                    .test_support(),
            );
        }
        let rows = &batch.preview.rows;
        let problems = rows.iter().filter(|r| r.problem.is_some()).count();
        let changed = rows.iter().filter(|r| r.changed).count();
        let summary = if problems > 0 {
            format!("有 {problems} 個有問題，改好才能按確定")
        } else {
            format!("會改 {changed} 個，沒變的略過")
        };
        // 高度跟著視窗走，小視窗也看得到按鈕。
        let room = f32::from(window.viewport_size().height) - 360.;
        let height = (rows.len() as f32 * PREVIEW_ROW).min(room.clamp(72., 264.));
        let list = uniform_list(
            "batch-preview",
            rows.len(),
            cx.processor(move |main, range: Range<usize>, _, _| main.batch_rows(range, colors)),
        )
        .h(px(height));
        card(format!("批次改名 {} 個項目", batch.items.len()), colors)
            .w(px(640.))
            .child(tabs)
            .children(
                fields
                    .iter()
                    .map(|&(label, index)| field(label, &batch.inputs[index])),
            )
            .child(options)
            .child(framed(colors).flex_shrink_0().py(px(2.)).child(list))
            .child(note(summary, colors).when(problems > 0, |this| this.text_color(colors.danger)))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("batch-ok", "確定", true, colors)
                        .when(!batch.preview.ready(), |this| disabled(this, colors))
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_batch(w, cx)))
                        .test_support(),
                ),
            )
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
        let switch = segments().child("讓 AI 連線：").children(
            [(false, "ai-off", "關閉"), (true, "ai-on", "開啟")].map(|(on, id, label)| {
                text_button(id, label, enabled == on, colors)
                    .h(px(24.))
                    .px(px(14.))
                    .on_click(cx.listener(move |m, _, _, cx| m.set_ai_enabled(on, cx)))
                    .test_support()
            }),
        );
        card("AI 連線", colors)
            .w(px(600.))
            .child(switch)
            .children(enabled.then(|| self.ai_switches(colors, cx)))
            .child(note(
                "勾選的才可以做。本機檔案：AI 只能用這些資料夾裡的檔案：看名稱與內容、解壓縮、壓縮、掛載 ISO。它做的事會列在工作列，可以取消；不能刪除、改名、搬移。",
                colors,
            ))
            .child(note(
                "遠端伺服器：AI 可以列出、下載、上傳；要改名、刪除、搬移或覆蓋時會跳視窗，你按確定才做。",
                colors,
            ))
            .when_some(self.ai.error.clone(), |this, error| {
                this.child(note(format!("開不起來：{error}"), colors).text_color(colors.danger))
            })
            .child(self.allowed_folders(colors, cx))
            .children((!self.ai.discs.is_empty()).then(|| self.ai_discs(colors)))
            .child(self.ai_command(colors, cx))
            .child(self.ai_log(colors))
            .child(
                buttons().child(
                    button("ai-close", "關閉視窗", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 打開之後可以再分別關掉的四類。
    fn ai_switches(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let allow = self.settings.remote.allow;
        let choices = [
            (AiSwitch::Look, "ai-allow-look"),
            (AiSwitch::Create, "ai-allow-create"),
            (AiSwitch::Download, "ai-allow-download"),
            (AiSwitch::Upload, "ai-allow-upload"),
        ];
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_x(px(14.))
            .child("可以做：")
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
                        text_button(("ai-remove", index), "移除", false, colors)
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
                    .child("還沒有允許的資料夾，AI 看不到這台電腦的檔案。"),
            );
        }
        let can_add = self.folder_to_allow().is_some();
        let why = if self.current_folder_allowed() {
            "目前的資料夾已經在清單裡。"
        } else {
            "目前這一頁不能加入（例如「本機」）。先關掉這個視窗，切到要開放的資料夾再來。"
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
                    .child(div().flex_1().child("允許的資料夾"))
                    .child(
                        text_button("ai-add", "加入目前資料夾", false, colors)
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
                format!(
                    "AI 掛載中（退出前也可以用）：{}　{}",
                    root.display(),
                    iso.display()
                ),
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
                    .child(div().flex_1().child("在 Claude Code 貼上這個指令"))
                    .child(
                        text_button("ai-copy", "複製", false, colors)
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

    fn ai_log(&self, colors: Palette) -> Div {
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
                                .child(format!("沒給：{why}")),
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
                    .child("還沒有任何要求。"),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(4.))
            .child(div().flex_shrink_0().child("最近的要求"))
            .child(framed(colors).min_h_0().flex().flex_col().child(list))
    }

    pub(super) fn download_card(
        &self,
        form: &Form,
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
            .child(div().w(px(LABEL_WIDTH + 4.)).child("連線數"))
            .child(pick(false, "dl-auto", "自動"))
            .child(pick(true, "dl-fixed", "指定"))
            .when(form.fixed, |this| {
                this.child(
                    div()
                        .w(px(72.))
                        .child(Input::new(&form.inputs[downloads::COUNT]).small()),
                )
                .child(div().text_color(colors.muted).child("1～32 條"))
            });
        card("下載檔案", colors)
            .child(field("網址", &form.inputs[downloads::URL]))
            .child(field("存到哪", &form.inputs[downloads::FOLDER]))
            .child(connections)
            .child(field("SHA-256", &form.inputs[downloads::SHA]))
            .child(note(
                "SHA-256 是檔案的核對碼，網站有提供才需要填。下載好的檔案不會自動開啟。",
                colors,
            ))
            .when_some(form.error.clone(), |this, error| {
                this.child(div().flex_shrink_0().text_color(colors.danger).child(error))
            })
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("dl-start", "開始下載", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_download(w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 關視窗前要講的話。
    pub fn closing_downloads_text(&self) -> String {
        let count = self.loads.unsaved();
        let single = self.not_resumable().min(count);
        if single == 0 {
            format!("還有 {count} 個在下載。關閉後進度會保留，下次打開按「繼續」就能接著下載。")
        } else if single == count {
            format!("還有 {count} 個在下載，不能續傳。下次打開按「繼續」會從頭下載。")
        } else {
            format!(
                "還有 {count} 個在下載。下次打開按「繼續」就能接著下載；\
                 其中 {single} 個不能續傳，會從頭下載。"
            )
        }
    }

    pub(super) fn closing_downloads_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let text = self.closing_downloads_text();
        card("還有檔案在下載", colors).child(text).child(
            buttons()
                .child(
                    button("downloads-stay", "不關了", false, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                )
                .child(
                    button("downloads-close", "關閉程式", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.close_downloading(w, cx)))
                        .test_support(),
                ),
        )
    }
}
