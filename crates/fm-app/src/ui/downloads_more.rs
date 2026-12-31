//! 下載的小視窗：下載設定、多個網址、換網址、重貼登入資料、全部暫停。

use std::ops::Range;

use fm_core::download::Category;
use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::dialogs::{check, field, note};
use super::overlay::{button, buttons, card, disabled};
use super::{line, text_button};
use crate::main_view::downloads_more::{LoadSettings, Login, More, NewUrl, UrlList};
use crate::main_view::{Dialog, Main};
use crate::theme::{Palette, SMALL};

const URL_ROW: f32 = 24.;

fn error_line(error: Option<SharedString>, colors: Palette) -> Option<Div> {
    error.map(|error| div().flex_shrink_0().text_color(colors.danger).child(error))
}

/// 放得下就整個顯示，矮視窗裡自己捲動。
fn body(id: &'static str, window: &Window, taken: f32) -> Stateful<Div> {
    let room = f32::from(window.viewport_size().height) - taken;
    div()
        .id(id)
        .flex()
        .flex_col()
        .min_h_0()
        .max_h(px(room.max(96.)))
        .overflow_y_scroll()
        .gap(px(8.))
}

impl Main {
    pub(super) fn download_more_card(
        &self,
        more: &More,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        match more {
            More::Settings(form) => self.load_settings_card(form, window, colors, cx),
            More::Urls(form) => self.url_list_card(form, window, colors, cx),
            More::NewUrl(form) => self.new_url_card(form, colors, cx),
            More::Login(form) => self.login_card(form, colors, cx),
            More::PauseAll(lost) => self.pause_all_card(*lost, colors, cx),
        }
    }

    fn load_settings_card(
        &self,
        form: &LoadSettings,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let with_unit = |label: &'static str,
                         input: &Entity<gpui_kit::component::input::InputState>,
                         unit: &'static str| {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(2.))
                .child(field(label, input))
                .child(note(unit, colors))
        };
        let mut content = body("dl-settings-body", window, 220.)
            .child(with_unit(
                fm_core::t!(app_downloads_more::speed),
                &form.speed,
                fm_core::t!(app_downloads_more::speed_unit),
            ))
            .child(with_unit(
                fm_core::t!(app_downloads_more::parallel),
                &form.parallel,
                fm_core::t!(app_downloads_more::parallel_unit),
            ))
            .child(
                check(
                    "dl-clipboard",
                    fm_core::t!(app_downloads_more::clipboard_hint_setting),
                    form.clipboard,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_download_setting(false, cx)))
                .test_support(),
            )
            .child(
                check(
                    "dl-sort",
                    fm_core::t!(app_downloads_more::sort_by_type),
                    form.sort,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_download_setting(true, cx)))
                .test_support(),
            );
        if form.sort {
            let labels = fm_core::t!(app_downloads_more::categories);
            for i in 0..Category::ALL.len() {
                content = content.child(field(labels[i], &form.folders[i]));
            }
        }
        card(fm_core::t!(app_downloads_more::settings), colors)
            .child(content)
            .children(error_line(form.error.clone(), colors))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "dl-save",
                        fm_core::t!(app_downloads_more::save),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.save_download_settings(w, cx)))
                    .test_support(),
                ),
            )
    }

    fn url_list_card(
        &self,
        form: &UrlList,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let card = card(fm_core::t!(app_downloads_more::many_title), colors).w(px(600.));
        let folder = field(fm_core::t!(app_list::dialogs::save_to), &form.folder);
        let Some(urls) = &form.urls else {
            let room = f32::from(window.viewport_size().height) - 320.;
            return card
                .child(note(fm_core::t!(app_downloads_more::urls_note), colors))
                .child(
                    div()
                        .flex_shrink_0()
                        .h(px(room.clamp(72., 200.)))
                        .child(Textarea::new(&form.text).h_full()),
                )
                .child(folder)
                .children(error_line(form.error.clone(), colors))
                .child(
                    buttons().child(self.cancel_button(colors, cx)).child(
                        button(
                            "dl-list-urls",
                            fm_core::t!(app_downloads_more::list_urls),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, _, cx| m.list_urls(cx)))
                        .test_support(),
                    ),
                );
        };
        let room = f32::from(window.viewport_size().height) - 300.;
        let height = (urls.len() as f32 * URL_ROW).min(room.clamp(72., 288.));
        let list = uniform_list(
            "dl-urls",
            urls.len(),
            cx.processor(move |main, range: Range<usize>, _, cx| main.url_rows(range, colors, cx)),
        )
        .h(px(height));
        let chosen = form.chosen();
        let all = |id: &'static str, label: &'static str, on: bool| {
            text_button(id, label, false, colors)
                .on_click(cx.listener(move |m, _, _, cx| m.check_url_row(None, on, cx)))
                .test_support()
        };
        card.child(
            div()
                .flex()
                .flex_shrink_0()
                .gap(px(8.))
                .child(all("dl-all", fm_core::t!(app_downloads_more::all), true))
                .child(all("dl-none", fm_core::t!(app_downloads_more::none), false))
                .when(form.typed(), |this| {
                    this.flex_wrap().child(
                        text_button(
                            "dl-as-typed",
                            fm_core::t!(app_downloads_more::as_typed),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.start_as_typed(w, cx)))
                        .test_support(),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(list))
        .child(folder)
        .children(error_line(form.error.clone(), colors))
        .child(
            buttons().child(self.cancel_button(colors, cx)).child(
                button("dl-start-listed", "", true, colors)
                    .child(fm_core::t!(app_downloads_more::download_count(chosen)))
                    .when(chosen == 0, |this| disabled(this, colors))
                    .on_click(cx.listener(|m, _, w, cx| m.start_listed(w, cx)))
                    .test_support(),
            ),
        )
    }

    fn url_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::DownloadMore(more)) = &self.files.dialog else {
            return Vec::new();
        };
        let More::Urls(form) = more.as_ref() else {
            return Vec::new();
        };
        let urls = form.urls.as_deref().unwrap_or_default();
        range
            .filter_map(|index| {
                let (url, on) = urls.get(index)?;
                let on = *on;
                let symbol = if on {
                    gpui_kit::assets::IconName::SquareCheck
                } else {
                    gpui_kit::assets::IconName::Square
                };
                let tint = if on { colors.accent } else { colors.muted };
                Some(
                    div()
                        .id(("dl-url", index))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .h(px(URL_ROW))
                        .text_size(px(SMALL))
                        .child(super::icon(symbol, 14., tint))
                        .child(line(url.clone()).flex_1())
                        .on_click(cx.listener(move |m, _, _, cx| {
                            m.check_url_row(Some(index), !on, cx);
                        }))
                        .test_support()
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn new_url_card(&self, form: &NewUrl, colors: Palette, cx: &mut Context<Self>) -> Div {
        card(fm_core::t!(app_downloads_more::new_url), colors)
            .child(line(form.name.clone()))
            .child(field(fm_core::t!(app_list::dialogs::url), &form.url))
            .child(note(fm_core::t!(app_downloads_more::new_url_note), colors))
            .children(error_line(form.error.clone(), colors))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "dl-new-url-ok",
                        fm_core::t!(app_list::dialogs::ok),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_new_url(w, cx)))
                    .test_support(),
                ),
            )
    }

    fn login_card(&self, form: &Login, colors: Palette, cx: &mut Context<Self>) -> Div {
        card(fm_core::t!(app_downloads_more::sign_in), colors)
            .child(line(form.name.clone()))
            .child(field("Cookie", &form.cookie))
            .child(note(fm_core::t!(app_downloads_more::headers), colors))
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(72.))
                    .child(Textarea::new(&form.headers).h_full()),
            )
            .child(note(fm_core::t!(app_downloads_more::login_note), colors))
            .children(error_line(form.error.clone(), colors))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "dl-login-ok",
                        fm_core::t!(app_list::dialogs::ok),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_login(w, cx)))
                    .test_support(),
                ),
            )
    }

    fn pause_all_card(&self, lost: usize, colors: Palette, cx: &mut Context<Self>) -> Div {
        let answer = |id: &'static str, label: &'static str, everything: bool| {
            button(id, label, !everything, colors)
                .on_click(cx.listener(move |m, _, w, cx| m.answer_pause_all(everything, w, cx)))
                .test_support()
        };
        let everything = answer(
            "dl-pause-everything",
            fm_core::t!(app_downloads_more::pause_everything),
            true,
        );
        let resumable = answer(
            "dl-pause-resumable",
            fm_core::t!(app_downloads_more::pause_resumable_only),
            false,
        );
        card(fm_core::t!(app_downloads_more::pause_all), colors)
            .child(div().child(fm_core::t!(app_downloads_more::pause_all_body(lost))))
            .child(
                buttons()
                    .flex_wrap()
                    .child(self.cancel_button(colors, cx))
                    .child(everything)
                    .child(resumable),
            )
    }

    /// 清單上方那一行剪貼簿提示。
    pub(super) fn download_hint(&self, colors: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let url = self.loads.hint.clone()?;
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(4.))
                .border_t_1()
                .border_color(colors.border)
                .text_size(px(SMALL))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(fm_core::t!(app_downloads_more::copied_url)),
                )
                // 窄視窗時按鈕換到下一行，網址至少看得到一段。
                .child(line(url).flex_1().min_w(px(200.)).text_color(colors.muted))
                .child(
                    text_button(
                        "dl-hint-take",
                        fm_core::t!(app_downloads_more::download_it),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.take_hint(w, cx)))
                    .test_support(),
                )
                .child(
                    text_button(
                        "dl-hint-no",
                        fm_core::t!(app_downloads_more::dismiss),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.dismiss_hint(cx)))
                    .test_support(),
                ),
        )
    }
}
