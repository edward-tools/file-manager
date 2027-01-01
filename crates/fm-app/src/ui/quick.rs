//! 「快速前往」與功能搜尋框的視窗。

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::overlay::card;
use super::{icon, line};
use crate::main_view::Main;
use crate::main_view::quick::{QuickForm, QuickKind, QuickTo};
use crate::theme::{self, Palette, SMALL};

const ROW: f32 = 34.;

fn label(kind: QuickKind) -> (IconName, &'static str) {
    match kind {
        QuickKind::Tab => (IconName::AppWindow, fm_core::t!(app_main::quick::tab)),
        QuickKind::Pinned => (IconName::Pin, fm_core::t!(app_main::quick::pinned)),
        QuickKind::Known => (
            IconName::Folder,
            fm_core::t!(app_list::chrome::quick_access),
        ),
        QuickKind::Recent => (IconName::Clock, fm_core::t!(app_main::quick::recent)),
        QuickKind::Remote => (IconName::Server, fm_core::t!(app_main::quick::remote)),
        QuickKind::Network => (
            IconName::Server,
            fm_core::t!(app_list::chrome::network_places),
        ),
        QuickKind::Drive => (IconName::HardDrive, fm_core::t!(app_main::quick::drive)),
        QuickKind::Command => (
            IconName::SquareTerminal,
            fm_core::t!(app_main::palette::kind),
        ),
    }
}

impl Main {
    pub(super) fn quick_card(
        &self,
        form: &QuickForm,
        window: &Window,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self.quick_items(cx).len();
        // 清單高度固定到視窗放得下為止，打字時視窗不跳動。
        let room = f32::from(window.viewport_size().height) - 220.;
        let height = (ROW * 9.).min(room.max(ROW * 3.));
        let list = match count {
            0 => div()
                .id("quick-none")
                .h(px(height))
                .px(px(8.))
                .py(px(6.))
                .text_color(colors.muted)
                .child(fm_core::t!(app_main::quick::none))
                .test_support()
                .into_any_element(),
            _ => uniform_list(
                "quick-list",
                count,
                cx.processor(move |main, range: Range<usize>, _, cx| {
                    main.quick_rows(range, colors, cx)
                }),
            )
            .track_scroll(&form.scroll)
            .h(px(height))
            .into_any_element(),
        };
        let (title, keys) = match form.commands {
            Some(_) => (
                fm_core::t!(app_main::palette::title),
                fm_core::t!(app_main::palette::keys),
            ),
            None => (
                fm_core::t!(app_main::quick::title),
                fm_core::t!(app_main::quick::keys),
            ),
        };
        card(title, colors)
            .w(px(600.))
            .child(Input::new(&form.input))
            .child(list)
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(SMALL))
                    .text_color(colors.muted)
                    .child(keys),
            )
    }

    fn quick_rows(
        &mut self,
        range: Range<usize>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let items = self.quick_items(cx);
        let picked = self.quick_picked(&items);
        items
            .into_iter()
            .enumerate()
            .skip(range.start)
            .take(range.len())
            .map(|(index, item)| {
                let (symbol, kind) = label(item.kind);
                // 功能那幾列右邊寫快速鍵。
                let kind = match &item.to {
                    QuickTo::Run(command) => command.keys,
                    _ => kind,
                };
                div()
                    .id(("quick-item", index))
                    .test_support()
                    .h(px(ROW))
                    .w_full()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(theme::ITEM_RADIUS))
                    .when(index == picked, |this| this.bg(colors.selected))
                    .when(index != picked, |this| this.hover(|s| s.bg(colors.hover)))
                    .on_click(cx.listener(move |m, event: &ClickEvent, w, cx| {
                        m.quick_go(index, event.modifiers().control, w, cx);
                    }))
                    .child(icon(symbol, 16., colors.muted))
                    .child(line(item.name).max_w(relative(match item.kind {
                        QuickKind::Command => 0.75,
                        _ => 0.5,
                    })))
                    .child(
                        line(item.detail)
                            .flex_1()
                            .min_w_0()
                            .text_size(px(SMALL))
                            .text_color(colors.muted),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(SMALL))
                            .text_color(colors.muted)
                            .child(kind),
                    )
                    .into_any_element()
            })
            .collect()
    }
}
