//! 浮動清單的畫面（自動完成、麵包屑、篩選下拉）。

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{icon, line};
use crate::main_view::popup::VISIBLE;
use crate::main_view::{Main, PopupKind};
use crate::theme::{self, Palette, SMALL};

const ROW: f32 = 28.;

impl Main {
    pub(super) fn popup_layer(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.popup.as_ref()?;
        let count = popup.items.len();
        if count == 0 && popup.note.is_none() {
            return None;
        }
        let view = window.viewport_size();
        let width = f32::from(popup.width).min(f32::from(view.width) - 8.);
        let x = f32::from(popup.at.x)
            .min(f32::from(view.width) - width - 4.)
            .max(0.);
        let y = f32::from(popup.at.y);
        let room = (f32::from(view.height) - y - 40.).max(ROW);
        let height = (count.min(VISIBLE) as f32 * ROW).min(room);

        let rows = uniform_list(
            "popup-rows",
            count,
            cx.processor(move |main, range: Range<usize>, _, cx| {
                main.popup_rows(range, colors, cx)
            }),
        )
        .track_scroll(&popup.scroll)
        .h(px(height));
        let panel = div()
            .id("popup")
            .test_support()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .flex()
            .flex_col()
            .py(px(4.))
            .rounded(px(theme::ITEM_RADIUS))
            .border_1()
            .border_color(colors.border)
            .bg(colors.menu)
            .shadow_lg()
            .occlude()
            // 點清單不可以把焦點帶走：網址列失焦就收起來了。
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when(count > 0, |this| this.child(rows))
            .when_some(popup.note.clone(), |this, note| {
                this.child(
                    div()
                        .id("popup-note")
                        .test_support()
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(px(SMALL))
                        .text_color(colors.muted)
                        .child(note),
                )
            });
        if popup.kind == PopupKind::Address {
            return Some(panel.into_any_element());
        }
        // 下拉清單：點旁邊就收起來。
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("popup-backdrop")
                        .test_support()
                        .absolute()
                        .size_full()
                        .occlude()
                        // 左右鍵點旁邊都收起來。
                        .on_any_mouse_down(cx.listener(|m, _, _, cx| {
                            m.close_popup(cx);
                        })),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn popup_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(popup) = self.popup.as_ref() else {
            return Vec::new();
        };
        let folders = matches!(popup.kind, PopupKind::Address | PopupKind::Crumb(_));
        range
            .filter_map(|index| popup.items.get(index).map(|item| (index, item)))
            .map(|(index, item)| {
                let lit = popup.highlight == Some(index);
                div()
                    .id(("popup-row", index))
                    .test_support()
                    .h(px(ROW))
                    .mx(px(4.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(4.))
                    .when(lit, |this| this.bg(colors.selected))
                    .when(!lit, |this| this.hover(|s| s.bg(colors.hover)))
                    .when(item.current, |this| this.font_weight(FontWeight::BOLD))
                    .when(folders, |this| {
                        this.child(icon(IconName::Folder, 14., colors.muted))
                    })
                    .child(line(item.label.clone()).flex_1())
                    .when(!folders && item.current, |this| {
                        this.child(icon(IconName::Check, 14., colors.accent))
                    })
                    .on_click(cx.listener(move |m, _, w, cx| m.popup_pick(index, w, cx)))
                    .into_any_element()
            })
            .collect()
    }
}
