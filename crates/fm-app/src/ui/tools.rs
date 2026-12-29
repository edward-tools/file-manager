//! SHA-256 與「誰占用這個檔案」兩個視窗。

use fm_core::fileops::file_name;
use fm_core::format::size_text;
use gpui_kit::component::input::Input;
use gpui_kit::*;

use super::line;
use super::overlay::{button, buttons, card};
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
                    "計算中…".to_owned()
                } else {
                    let percent = (*done as f64 / *total as f64 * 100.).min(100.);
                    format!(
                        "計算中… {percent:.0}%（{}／{}）",
                        size_text(*done),
                        size_text(*total)
                    )
                };
                body = body.child(div().id("hash-progress").child(text).test_support());
                "取消"
            }
            HashState::Done(digest) => {
                body = body.child(
                    div()
                        .id("hash-value")
                        .font_family("Consolas")
                        .child(digest.clone())
                        .test_support(),
                );
                "關閉"
            }
            HashState::Failed(why) => {
                body = body.child(
                    div()
                        .text_color(colors.warning)
                        .child(format!("算不出來：{why}")),
                );
                "關閉"
            }
        };
        let typed = form.expected.read(cx).value();
        let verdict = form.compared(&typed).map(|found| match found {
            Compared::Same => ("verdict-same", "相符", colors.accent),
            Compared::Different => ("verdict-different", "不相符", colors.warning),
            Compared::Unreadable => ("verdict-unreadable", "貼上的不是 SHA-256", colors.warning),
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
                button("hash-copy", "複製", false, colors)
                    .on_click(cx.listener(|m, _, _, cx| m.copy_hash(cx)))
                    .test_support(),
            );
        }
        body.child(
            row.child(
                button("dialog-cancel", close, !matches!(close, "取消"), colors)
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
        let mut body = card("誰占用這個檔案", colors).child(line(file_name(&form.file)));
        let result = div()
            .id("holders-result")
            .min_h_0()
            .max_h(px(220.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.));
        let result = match &form.state {
            HolderState::Looking => result.child("查詢中…"),
            HolderState::Found(found) if found.is_empty() => result.child("沒有程式占用這個檔案。"),
            HolderState::Found(found) => result.children(found.iter().map(|holder| {
                div()
                    .flex_shrink_0()
                    .child(format!("{}（PID {}）", holder.name, holder.pid))
            })),
            HolderState::Failed(why) => result.child(
                div()
                    .text_color(colors.warning)
                    .child(format!("查不到：{why}")),
            ),
        };
        body = body.child(result.test_support()).child(muted(
            "只列出來，不會結束任何程式。別的使用者或系統的程式可能看不到。",
            colors,
        ));
        body.child(
            buttons()
                .child(
                    button("holders-again", "重新查詢", false, colors)
                        .on_click(cx.listener(|m, _, _, cx| m.look_again(cx)))
                        .test_support(),
                )
                .child(
                    button("dialog-cancel", "關閉", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                ),
        )
    }
}
