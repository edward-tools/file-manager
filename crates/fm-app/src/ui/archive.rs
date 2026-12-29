//! 壓縮、解壓、ISO 的視窗。按得到的東西都能用 Tab 走到、用 Enter 按下。

use std::ops::Range;

use fm_core::archive::{Level, NameEncoding, Need, PackFormat};
use fm_core::fileops::file_name;
use fm_core::format::size_text;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::dialogs::{field, note, segments};
use super::overlay::{button, buttons, card, disabled};
use super::{icon, line, text_button};
use crate::keys::{self, *};
use crate::main_view::archive::{
    BrowseForm, BrowseState, JobAsk, LargeForm, PackForm, PasswordForm, Pick, WhereForm,
    unusual_password,
};
use crate::main_view::{AiPasswordForm, Dialog, Main, local_time_text};
use crate::theme::{self, Palette, SMALL};

const ROW: f32 = 24.;
const SIZE_WIDTH: f32 = 88.;
const TIME_WIDTH: f32 = 130.;

/// 幾個選一個裡的一個。
fn option(id: &'static str, label: &'static str, on: bool, colors: Palette) -> Stateful<Div> {
    text_button(id, label, on, colors)
        .h(px(24.))
        .tab_index(0)
        .focus_visible(|s| s.border_color(colors.text))
}

fn cancel(label: &'static str, colors: Palette, cx: &mut Context<Main>) -> impl IntoElement {
    button("dialog-cancel", label, false, colors)
        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
        .test_support()
}

/// 這個問題是 AI 的要求引起的。
fn from_ai(colors: Palette) -> impl IntoElement {
    note("AI 要求。密碼只在這裡使用，不會交給 AI。", colors)
        .id("from-ai")
        .test_support()
}

/// 超過上限的說明。
fn too_large(need: &Need) -> String {
    match need {
        Need::HighRatio { unpacked, packed } => format!(
            "解開後有 {} 以上，壓縮檔本身只有 {}。壓縮率高得不尋常。",
            size_text(*unpacked),
            size_text(*packed)
        ),
        Need::TooMany { items } => format!("裡面有超過 {items} 個項目。"),
        Need::Password { .. } => "需要密碼。".to_owned(),
    }
}

fn problem(text: impl Into<SharedString>, colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .text_color(colors.danger)
        .child(text.into())
}

/// 長內容自己捲動，下面的按鈕一直看得到。
fn body(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(10.))
}

impl Main {
    pub(super) fn password_card(
        &self,
        form: &PasswordForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card("輸入密碼", colors)
            .when(form.op.ai.is_some(), |this| this.child(from_ai(colors)))
            .child(line(format!("「{}」有密碼。", form.name)))
            .when(form.wrong, |this| {
                this.child(
                    problem("密碼不對，請再試一次。", colors)
                        .id("password-wrong")
                        .test_support(),
                )
            })
            .child(Input::new(&form.input).small())
            .child(
                buttons().child(cancel("取消", colors, cx)).child(
                    button("password-ok", "確定", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_password(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn ai_password_card(
        &self,
        form: &AiPasswordForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card("輸入密碼", colors)
            .child(from_ai(colors))
            .child(line(format!("「{}」有密碼。", form.name)))
            .when(form.wrong, |this| {
                this.child(
                    problem("密碼不對，請再試一次。", colors)
                        .id("password-wrong")
                        .test_support(),
                )
            })
            .child(Input::new(&form.input).small())
            .child(
                buttons().child(cancel("取消", colors, cx)).child(
                    button("password-ok", "確定", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_ai_password(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn large_card(
        &self,
        form: &LargeForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card("要繼續解壓縮嗎？", colors)
            .when(form.op.ai.is_some(), |this| this.child(from_ai(colors)))
            .child(
                div()
                    .id("large-why")
                    .child(too_large(&form.need))
                    .test_support(),
            )
            .child(
                buttons().child(cancel("取消", colors, cx)).child(
                    button("dialog-continue", "繼續", false, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_large(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn job_ask_card(
        &self,
        ask: &JobAsk,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = self
            .files
            .running
            .iter()
            .find(|r| r.key == ask.key)
            .map(|r| r.title.clone())
            .unwrap_or_default();
        card("要繼續解壓縮嗎？", colors)
            .child(div().flex_shrink_0().child(title))
            .child(
                div()
                    .id("large-why")
                    .child(format!("解到一半超過上限。{}", too_large(&ask.need)))
                    .test_support(),
            )
            .child(
                buttons().child(cancel("停下來", colors, cx)).child(
                    button("dialog-continue", "繼續解", false, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.answer_job(true, w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 位置欄與「瀏覽…」。
    fn place_field(
        &self,
        input: &Entity<InputState>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let picked = input.clone();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .child(field("位置", input).flex_1().min_w_0())
            .child(
                option("place-browse", "瀏覽…", false, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.pick_folder(picked.clone(), w, cx)))
                    .test_support(),
            )
    }

    pub(super) fn where_card(
        &self,
        form: &WhereForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card(format!("「{}」解壓縮到", file_name(&form.archive)), colors)
            .w(px(520.))
            .child(self.place_field(&form.place, colors, cx))
            .children(form.error.clone().map(|why| problem(why, colors)))
            .child(
                buttons().child(cancel("取消", colors, cx)).child(
                    button("where-ok", "解壓縮", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_where(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn pack_card(
        &self,
        form: &PackForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = match form.count() {
            1 => "壓縮 1 個項目".to_owned(),
            n => format!("壓縮 {n} 個項目"),
        };
        let formats = [
            (PackFormat::Zip, "format-zip", "ZIP"),
            (PackFormat::SevenZ, "format-7z", "7z"),
            (PackFormat::TarGz, "format-targz", "TAR.GZ"),
            (PackFormat::Rar, "format-rar", "RAR"),
        ];
        let formats = formats
            .into_iter()
            .filter(|(format, ..)| *format != PackFormat::Rar || form.rar)
            .map(|(format, id, label)| {
                option(id, label, form.format == format, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.set_pack_format(format, w, cx)))
                    .test_support()
            })
            .collect::<Vec<_>>();
        let levels = [
            (Level::Fast, "level-fast", "快"),
            (Level::Normal, "level-normal", "標準"),
            (Level::Best, "level-best", "最小"),
        ]
        .map(|(level, id, label)| {
            option(id, label, form.level == level, colors)
                .on_click(cx.listener(move |m, _, _, cx| m.set_pack_level(level, cx)))
                .test_support()
        });
        let labelled =
            |label: &'static str| segments().child(div().w(px(84.)).flex_shrink_0().child(label));
        let mut content = body("pack-body")
            .child(labelled("格式").children(formats))
            .child(field("檔名", &form.name))
            .child(self.place_field(&form.place, colors, cx))
            .child(labelled("壓縮程度").children(levels));
        if form.format.takes_password() {
            let password = form.password.read(cx).value();
            content = content
                .child(field("密碼", &form.password))
                .child(field("確認密碼", &form.confirm));
            if !password.is_empty() && form.format == PackFormat::Zip {
                content = content.child(
                    note("有密碼的 ZIP，Windows 內建的可能打不開。", colors)
                        .id("hint-zip")
                        .test_support(),
                );
            }
            if unusual_password(&password) {
                content = content.child(
                    note("密碼有中文等非英數的字，別的程式可能打不開。", colors)
                        .id("hint-unicode")
                        .test_support(),
                );
            }
        } else {
            content = content.child(note("這個格式不能設密碼。", colors));
        }
        card(title, colors)
            .w(px(520.))
            .child(content)
            .children(
                form.error
                    .clone()
                    .map(|why| problem(why, colors).id("pack-error").test_support()),
            )
            .child(
                buttons().child(cancel("取消", colors, cx)).child(
                    button("pack-ok", "壓縮", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_pack(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn browse_card(
        &self,
        form: &BrowseForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = format!("「{}」的內容", file_name(&form.archive));
        let shell = card(title, colors).w(px(720.));
        match &form.state {
            BrowseState::Loading => shell
                .child(div().id("browse-loading").child("讀取中…").test_support())
                .child(buttons().child(cancel("取消", colors, cx))),
            BrowseState::Failed(why) => shell
                .child(
                    div()
                        .id("browse-failed")
                        .text_color(colors.warning)
                        .child(format!("讀不出內容：{why}"))
                        .test_support(),
                )
                .child(buttons().child(cancel("關閉", colors, cx))),
            BrowseState::Password { wrong } => shell
                .child(div().flex_shrink_0().child("內容有加密，請輸入密碼。"))
                .when(*wrong, |this| {
                    this.child(
                        problem("密碼不對，請再試一次。", colors)
                            .id("password-wrong")
                            .test_support(),
                    )
                })
                .child(Input::new(&form.secret).small())
                .child(
                    buttons().child(cancel("取消", colors, cx)).child(
                        button("password-ok", "確定", true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.browse_password(w, cx)))
                            .test_support(),
                    ),
                ),
            BrowseState::Ready => self.browse_ready(shell, form, window, colors, cx),
        }
    }

    fn browse_ready(
        &self,
        shell: Div,
        form: &BrowseForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let here = &form.tree.nodes[form.folder].path;
        let shown = if here.is_empty() {
            "最上層".to_owned()
        } else {
            here.replace('/', " › ")
        };
        let top = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(
                option("browse-up", "上一層", false, colors)
                    .when(form.folder == 0, |this| this.opacity(0.4))
                    .on_click(cx.listener(|m, _, w, cx| m.browse_up(w, cx)))
                    .test_support(),
            )
            .child(
                div()
                    .id("browse-folder")
                    .flex_1()
                    .min_w_0()
                    .child(line(shown))
                    .test_support(),
            )
            .child(div().w(px(200.)).child(Input::new(&form.filter).small()));
        let mut content = shell.child(top);
        if form.legacy_names {
            let choices = [
                (NameEncoding::Auto, "enc-auto", "自動"),
                (NameEncoding::Utf8, "enc-utf8", "UTF-8"),
                (NameEncoding::Big5, "enc-big5", "Big5"),
                (NameEncoding::Gbk, "enc-gbk", "GBK"),
                (NameEncoding::ShiftJis, "enc-sjis", "Shift-JIS"),
                (NameEncoding::Cp437, "enc-cp437", "西歐"),
            ]
            .map(|(encoding, id, label)| {
                option(id, label, form.encoding == encoding, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.browse_encoding(encoding, w, cx)))
                    .test_support()
            });
            content = content.child(
                segments()
                    .child(div().flex_shrink_0().child("檔名編碼"))
                    .children(choices),
            );
        }
        if form.partial {
            content = content.child(
                segments()
                    .child(note("項目太多或太大，只列出一部分。", colors))
                    .child(
                        option("browse-all", "全部列出", false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.browse_all(w, cx)))
                            .test_support(),
                    ),
            );
        }
        let header = div()
            .flex()
            .flex_shrink_0()
            .gap(px(8.))
            .px(px(8.))
            .text_size(px(SMALL))
            .text_color(colors.muted)
            .child(div().flex_1().pl(px(38.)).child("名稱"))
            .child(div().w(px(SIZE_WIDTH)).child("大小"))
            .child(div().w(px(TIME_WIDTH)).child("修改時間"));
        // 高度跟著視窗走，小視窗也看得到按鈕。
        let room = f32::from(window.viewport_size().height) - 340.;
        let height = room.clamp(72., 360.);
        let list = uniform_list(
            "browse-rows",
            form.rows.len(),
            cx.processor(move |main, range: Range<usize>, _, cx| {
                main.browse_rows(range, colors, cx)
            }),
        )
        .track_scroll(&form.scroll)
        .size_full();
        let list = div()
            .id("browse-list")
            .key_context(keys::ARCHIVE_LIST)
            .track_focus(&form.list)
            .flex_shrink_0()
            .h(px(height))
            .rounded(px(theme::ITEM_RADIUS))
            .border_1()
            .border_color(colors.border)
            .bg(colors.card_solid)
            .focus_visible(|s| s.border_color(colors.accent))
            .on_action(cx.listener(|m, _: &CursorUp, _, cx| m.browse_move(-1, false, cx)))
            .on_action(cx.listener(|m, _: &CursorDown, _, cx| m.browse_move(1, false, cx)))
            .on_action(cx.listener(|m, _: &ExtendUp, _, cx| m.browse_move(-1, true, cx)))
            .on_action(cx.listener(|m, _: &ExtendDown, _, cx| m.browse_move(1, true, cx)))
            .on_action(cx.listener(|m, _: &PageUp, _, cx| m.browse_move(-10, false, cx)))
            .on_action(cx.listener(|m, _: &PageDown, _, cx| m.browse_move(10, false, cx)))
            .on_action(cx.listener(|m, _: &CursorHome, _, cx| m.browse_move(isize::MIN, false, cx)))
            .on_action(cx.listener(|m, _: &CursorEnd, _, cx| m.browse_move(isize::MAX, false, cx)))
            .on_action(cx.listener(|m, _: &TogglePreview, _, cx| m.browse_toggle(cx)))
            .on_action(cx.listener(|m, _: &SelectAll, _, cx| m.browse_select_all(cx)))
            .on_action(cx.listener(|m, _: &OpenItem, w, cx| m.browse_open(w, cx)))
            .on_action(cx.listener(|m, _: &GoUp, w, cx| m.browse_up(w, cx)))
            .child(list)
            .test_support();
        let chosen = form.selected.len();
        let footer = match &form.into {
            Some(into) => format!(
                "共 {} 項，選了 {chosen} 項。解到 {}",
                form.rows.len(),
                into.to_string_lossy()
            ),
            None => format!("共 {} 項", form.rows.len()),
        };
        let ready = chosen > 0 && form.into.is_some();
        content
            .child(header)
            .child(list)
            .child(
                div()
                    .id("browse-status")
                    .child(line(footer).text_size(px(SMALL)).text_color(colors.muted))
                    .test_support(),
            )
            .child(
                buttons().child(cancel("關閉", colors, cx)).child(
                    button("browse-extract", "解壓縮選取的項目", true, colors)
                        .when(!ready, |this| disabled(this, colors))
                        .on_click(cx.listener(|m, _, w, cx| m.browse_extract(w, cx)))
                        .test_support(),
                ),
            )
    }

    fn browse_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::Browse(form)) = &self.files.dialog else {
            return Vec::new();
        };
        range
            .filter_map(|row| {
                let at = *form.rows.get(row)?;
                let node = &form.tree.nodes[at];
                let selected = form.selected.contains(&at);
                let symbol = if selected {
                    IconName::SquareCheck
                } else {
                    IconName::Square
                };
                let kind = if node.folder {
                    IconName::Folder
                } else {
                    IconName::File
                };
                let tint = if selected {
                    colors.accent
                } else {
                    colors.muted
                };
                let name = match &node.problem {
                    Some(why) => format!("{}（不會解：{why}）", node.name),
                    None => node.name.clone(),
                };
                let id = SharedString::from(format!("arc-{row}"));
                let enter = node.folder;
                Some(
                    div()
                        .id(id)
                        .w_full()
                        .h(px(ROW))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(selected, |this| this.bg(colors.selected))
                        .when(row == form.cursor, |this| {
                            this.border_1().border_color(colors.accent)
                        })
                        .when(node.problem.is_some(), |this| this.text_color(colors.muted))
                        .hover(|s| s.bg(colors.hover))
                        .child(icon(symbol, 14., tint))
                        .child(icon(kind, 14., colors.muted))
                        .child(line(name).flex_1().flex_basis(px(0.)))
                        .when(node.encrypted, |this| {
                            this.child(icon(IconName::Lock, 12., colors.muted))
                        })
                        .child(
                            div()
                                .w(px(SIZE_WIDTH))
                                .flex_shrink_0()
                                .text_color(colors.muted)
                                .child(node.size.map(size_text).unwrap_or_default()),
                        )
                        .child(
                            div()
                                .w(px(TIME_WIDTH))
                                .flex_shrink_0()
                                .text_color(colors.muted)
                                .child(node.modified.map(local_time_text).unwrap_or_default()),
                        )
                        .on_click(cx.listener(move |m, event: &ClickEvent, w, cx| {
                            let keys = event.modifiers();
                            let pick = if keys.shift {
                                Pick::Range
                            } else if keys.control {
                                Pick::Toggle
                            } else {
                                Pick::Only
                            };
                            m.browse_pick(row, pick, cx);
                            if enter && event.click_count() >= 2 {
                                m.browse_enter(at, w, cx);
                            }
                        }))
                        .test_support()
                        .into_any_element(),
                )
            })
            .collect()
    }
}
