//! 壓縮、解壓、ISO 的視窗。按得到的東西都能用 Tab 走到、用 Enter 按下。

use fm_core::t;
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
use super::marks::{NameMarks, shown_name};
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
    note(t!(app_archive::from_ai), colors)
        .id("from-ai")
        .test_support()
}

/// 超過上限的說明。
fn too_large(need: &Need) -> String {
    match need {
        Need::HighRatio { unpacked, packed } => t!(app_archive::high_ratio(
            &size_text(*unpacked),
            &size_text(*packed)
        )),
        Need::TooMany { items } => t!(app_archive::too_many(*items)),
        Need::Password { .. } => t!(app_archive::needs_password).to_owned(),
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
        card(t!(app_archive::enter_password), colors)
            .when(form.op.ai.is_some(), |this| this.child(from_ai(colors)))
            .child(line(t!(app_archive::has_password(&form.name))))
            .when(form.wrong, |this| {
                this.child(
                    problem(t!(app_archive::wrong_password), colors)
                        .id("password-wrong")
                        .test_support(),
                )
            })
            .child(Input::new(&form.input).small())
            .child(
                buttons()
                    .child(cancel(t!(app_archive::cancel), colors, cx))
                    .child(
                        button("password-ok", t!(app_archive::ok), true, colors)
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
        card(t!(app_archive::enter_password), colors)
            .child(from_ai(colors))
            .child(line(t!(app_archive::has_password(&form.name))))
            .when(form.wrong, |this| {
                this.child(
                    problem(t!(app_archive::wrong_password), colors)
                        .id("password-wrong")
                        .test_support(),
                )
            })
            .child(Input::new(&form.input).small())
            .child(
                buttons()
                    .child(cancel(t!(app_archive::cancel), colors, cx))
                    .child(
                        button("password-ok", t!(app_archive::ok), true, colors)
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
        card(t!(app_archive::continue_title), colors)
            .when(form.op.ai.is_some(), |this| this.child(from_ai(colors)))
            .child(
                div()
                    .id("large-why")
                    .child(too_large(&form.need))
                    .test_support(),
            )
            .child(
                buttons()
                    .child(cancel(t!(app_archive::cancel), colors, cx))
                    .child(
                        button("dialog-continue", t!(app_archive::proceed), false, colors)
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
        card(t!(app_archive::continue_title), colors)
            .child(div().flex_shrink_0().child(title))
            .child(
                div()
                    .id("large-why")
                    .child(t!(app_archive::over_limit(&too_large(&ask.need))))
                    .test_support(),
            )
            .child(
                buttons()
                    .child(cancel(t!(app_archive::stop), colors, cx))
                    .child(
                        button(
                            "dialog-continue",
                            t!(app_archive::keep_extracting),
                            false,
                            colors,
                        )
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
            .child(field(t!(app_archive::location), input).flex_1().min_w_0())
            .child(
                option("place-browse", t!(app_archive::browse), false, colors)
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
        card(
            t!(app_archive::extract_to(&file_name(&form.archive))),
            colors,
        )
        .w(px(520.))
        .child(self.place_field(&form.place, colors, cx))
        .children(form.error.clone().map(|why| problem(why, colors)))
        .child(
            buttons()
                .child(cancel(t!(app_archive::cancel), colors, cx))
                .child(
                    button("where-ok", t!(app_archive::extract), true, colors)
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
        let title = t!(app_archive::compress_title(form.count()));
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
            (Level::Fast, "level-fast", t!(app_archive::fast)),
            (Level::Normal, "level-normal", t!(app_archive::normal)),
            (Level::Best, "level-best", t!(app_archive::smallest)),
        ]
        .map(|(level, id, label)| {
            option(id, label, form.level == level, colors)
                .on_click(cx.listener(move |m, _, _, cx| m.set_pack_level(level, cx)))
                .test_support()
        });
        let labelled =
            |label: &'static str| segments().child(div().w(px(84.)).flex_shrink_0().child(label));
        let mut content = body("pack-body")
            .child(labelled(t!(app_archive::format)).children(formats))
            .child(field(t!(app_archive::file_name), &form.name))
            .child(self.place_field(&form.place, colors, cx))
            .child(labelled(t!(app_archive::level)).children(levels));
        if form.format.takes_password() {
            let password = form.password.read(cx).value();
            content = content
                .child(field(t!(app_archive::password), &form.password))
                .child(field(t!(app_archive::confirm_password), &form.confirm));
            if !password.is_empty() && form.format == PackFormat::Zip {
                content = content.child(
                    note(t!(app_archive::zip_hint), colors)
                        .id("hint-zip")
                        .test_support(),
                );
            }
            if unusual_password(&password) {
                content = content.child(
                    note(t!(app_archive::unicode_hint), colors)
                        .id("hint-unicode")
                        .test_support(),
                );
            }
        } else {
            content = content.child(note(t!(app_archive::no_password_format), colors));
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
                buttons()
                    .child(cancel(t!(app_archive::cancel), colors, cx))
                    .child(
                        button("pack-ok", t!(app_archive::compress), true, colors)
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
        let title = t!(app_archive::contents_of(&file_name(&form.archive)));
        let shell = card(title, colors).w(px(720.));
        match &form.state {
            BrowseState::Loading => shell
                .child(
                    div()
                        .id("browse-loading")
                        .child(t!(app_archive::loading))
                        .test_support(),
                )
                .child(buttons().child(cancel(t!(app_archive::cancel), colors, cx))),
            BrowseState::Failed(why) => shell
                .child(
                    div()
                        .id("browse-failed")
                        .text_color(colors.warning)
                        .child(t!(app_archive::cannot_read(why)))
                        .test_support(),
                )
                .child(buttons().child(cancel(t!(app_archive::close), colors, cx))),
            BrowseState::Password { wrong } => shell
                .child(
                    div()
                        .flex_shrink_0()
                        .child(t!(app_archive::encrypted_contents)),
                )
                .when(*wrong, |this| {
                    this.child(
                        problem(t!(app_archive::wrong_password), colors)
                            .id("password-wrong")
                            .test_support(),
                    )
                })
                .child(Input::new(&form.secret).small())
                .child(
                    buttons()
                        .child(cancel(t!(app_archive::cancel), colors, cx))
                        .child(
                            button("password-ok", t!(app_archive::ok), true, colors)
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
            t!(app_archive::top_level).to_owned()
        } else {
            here.replace('/', " › ")
        };
        let top = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(
                option("browse-up", t!(app_archive::up), false, colors)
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
                (
                    NameEncoding::Auto,
                    "enc-auto",
                    t!(app_archive::encoding_auto),
                ),
                (NameEncoding::Utf8, "enc-utf8", "UTF-8"),
                (NameEncoding::Big5, "enc-big5", "Big5"),
                (NameEncoding::Gbk, "enc-gbk", "GBK"),
                (NameEncoding::ShiftJis, "enc-sjis", "Shift-JIS"),
                (
                    NameEncoding::Cp437,
                    "enc-cp437",
                    t!(app_archive::encoding_western),
                ),
            ]
            .map(|(encoding, id, label)| {
                option(id, label, form.encoding == encoding, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.browse_encoding(encoding, w, cx)))
                    .test_support()
            });
            content = content.child(
                segments()
                    .child(div().flex_shrink_0().child(t!(app_archive::name_encoding)))
                    .children(choices),
            );
        }
        if form.partial {
            content = content.child(
                segments()
                    .child(note(t!(app_archive::partial_list), colors))
                    .child(
                        option("browse-all", t!(app_archive::list_all), false, colors)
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
            .child(
                div()
                    .flex_1()
                    .pl(px(38.))
                    .child(t!(app_archive::column_name)),
            )
            .child(div().w(px(SIZE_WIDTH)).child(t!(app_archive::column_size)))
            .child(
                div()
                    .w(px(TIME_WIDTH))
                    .child(t!(app_archive::column_modified)),
            );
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
            Some(into) => t!(app_archive::footer_into(
                form.rows.len(),
                chosen,
                &into.to_string_lossy()
            )),
            None => t!(app_archive::footer(form.rows.len())),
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
                buttons()
                    .child(cancel(t!(app_archive::close), colors, cx))
                    .child(
                        button(
                            "browse-extract",
                            t!(app_archive::extract_selected),
                            true,
                            colors,
                        )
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
                let shown = shown_name(&node.name);
                let name: SharedString = match &node.problem {
                    Some(why) => t!(app_archive::not_extractable(&shown, why)).into(),
                    None => shown,
                };
                let marks = NameMarks::of(&node.name, node.folder);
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
                        .child(
                            div()
                                .flex_1()
                                .flex_basis(px(0.))
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(line(name))
                                .children(marks.tags(&format!("arc-{row}"), colors)),
                        )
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
