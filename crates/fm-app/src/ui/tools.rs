//! SHA-256 與「誰占用這個檔案」兩個視窗。

use fm_core::fileops::file_name;
use fm_core::format::size_text;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::overlay::{button, buttons, card};
use super::{line, text_button};
use crate::main_view::Main;
use crate::main_view::tools::{Compared, HashForm, HashState, HolderState, HoldersForm};
use crate::theme::{Palette, SMALL};

fn muted(text: impl Into<SharedString>, colors: Palette) -> Div {
    div()
        .text_size(px(SMALL))
        .text_color(colors.muted)
        .child(text.into())
}

impl Main {
    pub(super) fn hash_card(
        &self,
        form: &HashForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = file_name(&form.file);
        let mut body = card("SHA-256", colors).child(line(name));
        let close = match &form.state {
            HashState::Running { done, total } => {
                let text = if *total == 0 {
                    fm_core::t!(app_tools::hash::computing).to_owned()
                } else {
                    let percent = (*done as f64 / *total as f64 * 100.).min(100.);
                    fm_core::t!(app_tools::hash::progress(
                        percent,
                        &size_text(*done),
                        &size_text(*total)
                    ))
                };
                body = body.child(div().id("hash-progress").child(text).test_support());
                fm_core::t!(app_tools::cancel)
            }
            HashState::Done(digest) => {
                body = body.child(
                    div()
                        .id("hash-value")
                        .font_family("Consolas")
                        .child(digest.clone())
                        .test_support(),
                );
                fm_core::t!(app_tools::close)
            }
            HashState::Failed(why) => {
                body = body.child(
                    div()
                        .text_color(colors.warning)
                        .child(fm_core::t!(app_tools::hash::failed(&why))),
                );
                fm_core::t!(app_tools::close)
            }
        };
        let typed = form.expected.read(cx).value();
        let verdict = form.compared(&typed).map(|found| match found {
            Compared::Same => (
                "verdict-same",
                fm_core::t!(app_tools::hash::matches),
                colors.accent,
            ),
            Compared::Different => (
                "verdict-different",
                fm_core::t!(app_tools::hash::differs),
                colors.warning,
            ),
            Compared::Unreadable => (
                "verdict-unreadable",
                fm_core::t!(app_tools::hash::not_sha),
                colors.warning,
            ),
        });
        let done = matches!(form.state, HashState::Done(_));
        body = body.child(Input::new(&form.expected)).child(
            div()
                .id("hash-verdict")
                .min_h(px(18.))
                .children(verdict.map(|(id, text, color)| {
                    div().id(id).text_color(color).child(text).test_support()
                }))
                .test_support(),
        );
        let mut row = buttons();
        if done {
            row = row.child(
                button(
                    "hash-copy",
                    fm_core::t!(app_tools::hash::copy),
                    false,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.copy_hash(cx)))
                .test_support(),
            );
        }
        body.child(
            row.child(
                button(
                    "dialog-cancel",
                    close,
                    close != fm_core::t!(app_tools::cancel),
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                .test_support(),
            ),
        )
    }

    pub(super) fn holders_card(
        &self,
        form: &HoldersForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut body =
            card(fm_core::t!(app_tools::holders::title), colors).child(line(file_name(&form.file)));
        let result = div()
            .id("holders-result")
            .min_h_0()
            .max_h(px(220.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.));
        let result = match &form.state {
            HolderState::Looking => result.child(fm_core::t!(app_tools::holders::looking)),
            HolderState::Found(found) if found.is_empty() => {
                result.child(fm_core::t!(app_tools::holders::none))
            }
            HolderState::Found(found) => {
                let ask = self.has_task_manager();
                result.children(found.iter().enumerate().map(|(index, holder)| {
                    let name = fm_core::t!(app_tools::holders::holder(&holder.name, &holder.pid));
                    let (pid, created) = (holder.pid, holder.created);
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(name)
                        .when(ask, |row| {
                            row.child(
                                text_button(
                                    ("holder-task-manager", index),
                                    fm_core::t!(app_tools::holders::see_in_task_manager),
                                    false,
                                    colors,
                                )
                                .on_click(cx.listener(move |m, _, _, cx| {
                                    m.show_in_task_manager(pid, created, cx)
                                }))
                                .test_support(),
                            )
                        })
                }))
            }
            HolderState::Failed(why) => result.child(
                div()
                    .text_color(colors.warning)
                    .child(fm_core::t!(app_tools::holders::failed(&why))),
            ),
        };
        body = body
            .child(result.test_support())
            .child(muted(fm_core::t!(app_tools::holders::note), colors));
        body.child(
            buttons()
                .child(
                    button(
                        "holders-again",
                        fm_core::t!(app_tools::holders::again),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.look_again(cx)))
                    .test_support(),
                )
                .child(
                    button("dialog-cancel", fm_core::t!(app_tools::close), true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                ),
        )
    }
}
