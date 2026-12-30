//! 「關於」視窗。

use fm_core::t;
use gpui_kit::*;

use super::chrome::app_icon;
use super::overlay::{button, buttons, card};
use crate::main_view::Main;
use crate::theme::Palette;

impl Main {
    pub(super) fn about_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let lines = self.about_lines().map(|line| {
            div()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .child(SharedString::from(line))
        });
        card(t!(app_settings::about_title), colors)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(14.))
                    .child(img(app_icon()).size(px(32.)).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .children(lines),
                    ),
            )
            .child(
                buttons()
                    .flex_wrap()
                    .child(
                        button(
                            "about-licenses",
                            t!(app_settings::see_licenses),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.open_licenses(w, cx)))
                        .test_support(),
                    )
                    .child(
                        button("about-copy", t!(app_settings::copy_version), false, colors)
                            .on_click(cx.listener(|m, _, _, cx| m.copy_version(cx)))
                            .test_support(),
                    )
                    .child(
                        button("about-close", t!(app_settings::close), true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                            .test_support(),
                    ),
            )
    }
}
