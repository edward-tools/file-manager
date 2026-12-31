//! 下方的「已修改，上傳回去？」。

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::activity::{band, row};
use super::text_button;
use crate::main_view::Main;
use crate::theme::Palette;

impl Main {
    pub(super) fn edit_bands(&self, colors: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        for (index, item) in self.edits.items.iter().enumerate() {
            if !item.asks() {
                continue;
            }
            let name = item.edit.remote.name().unwrap_or_default().to_owned();
            // 連線刪掉了就傳不回去：只能另存或丟掉。
            let gone = self.site(&item.edit.site).is_none();
            let text = if item.carried {
                fm_core::t!(app_remote::edit_carried(
                    &name,
                    &item.edit.site_name,
                    &item.edit.remote
                ))
            } else if gone {
                fm_core::t!(app_remote::edit_no_site(&name))
            } else {
                fm_core::t!(app_remote::edit_ask(&name))
            };
            let button = |id: &'static str, label: &'static str| {
                text_button((id, index), label, false, colors)
            };
            let local = item.edit.local.clone();
            let mut buttons = div().flex().gap(px(8.)).when(!gone, |this| {
                this.child(
                    button("edit-upload", fm_core::t!(app_remote::edit_upload))
                        .on_click(cx.listener(move |m, _, _, cx| m.upload_edit(&local, cx)))
                        .test_support(),
                )
            });
            let local = item.edit.local.clone();
            if item.carried || gone {
                let other = local.clone();
                buttons = buttons
                    .child(
                        button("edit-keep", fm_core::t!(app_remote::edit_keep))
                            .on_click(cx.listener(move |m, _, _, cx| m.keep_edit(&local, cx)))
                            .test_support(),
                    )
                    .child(
                        button("edit-discard", fm_core::t!(app_remote::edit_discard))
                            .on_click(cx.listener(move |m, _, _, cx| m.discard_edit(&other, cx)))
                            .test_support(),
                    );
            }
            let local = item.edit.local.clone();
            buttons = buttons.child(
                button("edit-later", fm_core::t!(app_remote::edit_not_now))
                    .on_click(cx.listener(move |m, _, _, cx| m.dismiss_edit(&local, cx)))
                    .test_support(),
            );
            parts.push(
                band(colors)
                    .id(("edit-band", index))
                    // 字與按鈕同一行；放不下時按鈕換到下一行。長的名稱與路徑換行，不截掉。
                    .child(
                        row()
                            .flex_wrap()
                            .justify_end()
                            .child(div().flex_auto().min_w_0().child(text))
                            .child(buttons),
                    )
                    .test_support()
                    .into_any_element(),
            );
        }
        parts
    }
}
