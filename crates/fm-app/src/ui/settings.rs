//! 「設定」視窗與第一次開啟的語言詢問。

use fm_core::i18n::Language;
use fm_core::t;
use gpui_kit::*;

use super::chrome::{segment, segments};
use super::overlay::{button, buttons, card};
use crate::main_view::Main;
use crate::main_view::language::context;
use crate::theme::Palette;

fn choice_id(choice: Language) -> &'static str {
    match choice {
        Language::System => "language-system",
        Language::Zh => "language-zh",
        Language::En => "language-en",
    }
}

fn label(choice: Language) -> &'static str {
    match choice {
        Language::System => t!(app_settings::language_system),
        // 語言名稱兩邊都照原文。
        Language::Zh => t!(app_settings::chinese),
        Language::En => t!(app_settings::english),
    }
}

impl Main {
    pub(super) fn settings_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let shown = context(cx).shown(self.settings.language);
        let mut choices = segments(colors);
        for value in Language::ALL {
            choices = choices.child(
                segment(choice_id(value), label(value), shown == value, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.choose_language(value, w, cx)))
                    .test_support(),
            );
        }
        card(t!(app_settings::title), colors)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!(app_settings::language)),
            )
            .child(div().flex().child(choices))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(colors.muted)
                    .child(t!(app_settings::language_note)),
            )
            .child(self.command_list(colors, cx))
            .child(
                buttons().child(
                    button("settings-close", t!(app_settings::close), true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 第一次開啟問一次；兩種語言並列。
    pub(super) fn ask_language_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().flex_shrink_0().gap(px(8.));
        for value in Language::ALL {
            let (id, text) = match value {
                Language::System => ("ask-language-system", t!(app_settings::system_both)),
                Language::Zh => ("ask-language-zh", t!(app_settings::chinese)),
                Language::En => ("ask-language-en", t!(app_settings::english)),
            };
            list = list.child(
                button(id, text, false, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.choose_language(value, w, cx)))
                    .test_support(),
            );
        }
        card(t!(app_settings::ask_title), colors)
            .child(div().flex_shrink_0().child(t!(app_settings::ask_body)))
            .child(list)
    }
}
