//! 「設定」視窗裡的自訂指令清單，與新增／編輯視窗。

use fm_core::t;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::*;

use super::dialogs::{field, note};
use super::overlay::{button, buttons, card};
use super::text_button;
use crate::main_view::Main;
use crate::main_view::custom::CommandForm;
use crate::theme::Palette;

impl Main {
    /// 設定視窗的「自訂右鍵指令」那一段。
    pub(super) fn command_list(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("command-list")
            .max_h(px(180.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.));
        for (at, command) in self.settings.custom_commands.iter().enumerate() {
            let id = command.id;
            list = list.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(command.name.clone()),
                    )
                    .child(
                        text_button(
                            ("command-edit", at),
                            t!(app_settings::command_edit),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, w, cx| m.edit_command(id, w, cx)))
                        .test_support(),
                    )
                    .child(
                        text_button(
                            ("command-remove", at),
                            t!(app_settings::command_remove),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |m, _, _, cx| m.remove_command(id, cx)))
                        .test_support(),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(8.))
            // 跟上面「語言」那一段分開。
            .mt(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!(app_settings::commands)),
            )
            .children((!self.settings.custom_commands.is_empty()).then_some(list))
            .child(
                div().flex().child(
                    text_button("command-add", t!(app_settings::command_add), false, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.edit_command(0, w, cx)))
                        .test_support(),
                ),
            )
            .child(note(t!(app_settings::commands_note), colors))
    }

    pub(super) fn command_card(
        &self,
        form: &CommandForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = match form.id {
            0 => t!(app_settings::command_new_title),
            _ => t!(app_settings::command_edit_title),
        };
        card(title, colors)
            .child(field(t!(app_settings::command_name), &form.name))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field(t!(app_settings::command_program), &form.program)),
                    )
                    .child(
                        text_button("command-browse", t!(app_settings::browse), false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.pick_program(w, cx)))
                            .test_support(),
                    ),
            )
            .child(div().flex_shrink_0().child(t!(app_settings::command_args)))
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(96.))
                    .child(Textarea::new(&form.args).h_full()),
            )
            .child(note(t!(app_settings::command_args_note), colors))
            .child(
                div()
                    .flex_shrink_0()
                    .child(t!(app_settings::command_extensions)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(Input::new(&form.extensions).small()),
            )
            .children(
                form.error
                    .clone()
                    .map(|error| div().flex_shrink_0().text_color(colors.danger).child(error)),
            )
            .child(
                buttons()
                    .child(
                        button("command-cancel", t!(app_settings::cancel), false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.back_to_settings(w, cx)))
                            .test_support(),
                    )
                    .child(
                        button("command-save", t!(app_settings::save), true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.save_command(w, cx)))
                            .test_support(),
                    ),
            )
    }
}
