//! 暫存籃的那一條：只有裡面有東西時出現；空的時候拖著檔案才在狀態列上出現放的地方。

use fm_core::drag::DropPlace;
use fm_core::shelf::ShelfItem;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{icon, line, text_button};
use crate::main_view::Main;
use crate::main_view::drag::zone;
use crate::main_view::shelf::ShelfAction;
use crate::theme::{Palette, SMALL};

/// 一條最多畫這麼多個，其餘用數字帶過（動作照樣是整籃）。
const CHIPS: usize = 60;

impl Main {
    pub(super) fn shelf_bar(&self, colors: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.shelf.items.len();
        if count == 0 {
            return None;
        }
        let action = |id: &'static str, label: &'static str, what: ShelfAction| {
            let usable = self.shelf_accepts(what);
            text_button(id, label, false, colors)
                .when(!usable, |this| this.opacity(0.4))
                .on_click(cx.listener(move |m, _, w, cx| m.shelf_run(what, w, cx)))
                .test_support()
        };
        let buttons = [
            action(
                "shelf-copy",
                fm_core::t!(app_main::shelf::copy),
                ShelfAction::Copy,
            ),
            action(
                "shelf-move",
                fm_core::t!(app_main::shelf::move_here),
                ShelfAction::Move,
            ),
            action(
                "shelf-compress",
                fm_core::t!(app_main::shelf::compress),
                ShelfAction::Compress,
            ),
        ];
        let clear = text_button(
            "shelf-clear",
            fm_core::t!(app_main::shelf::clear),
            false,
            colors,
        )
        .on_click(cx.listener(|m, _, _, cx| m.shelf_clear(cx)))
        .test_support();
        let chips: Vec<AnyElement> = self
            .shelf
            .items
            .iter()
            .take(CHIPS)
            .enumerate()
            .map(|(index, item)| self.shelf_chip(index, item, colors, cx))
            .collect();
        Some(
            div()
                .id("shelf")
                .test_support()
                .relative()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_color(colors.border)
                .text_size(px(SMALL))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .mr_auto()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(fm_core::t!(app_main::shelf::count(count))),
                        )
                        .children(buttons)
                        .child(clear),
                )
                .child(
                    div()
                        .id("shelf-items")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .overflow_x_scroll()
                        .children(chips)
                        .when(count > CHIPS, |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(colors.muted)
                                    .child(format!("+{}", count - CHIPS)),
                            )
                        }),
                )
                .when(self.dragging(), |this| {
                    this.child(zone(&self.drop_zones, DropPlace::Shelf))
                })
                .into_any_element(),
        )
    }

    fn shelf_chip(
        &self,
        index: usize,
        item: &ShelfItem,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let missing = self.shelf.missing(item);
        let (name, full, symbol) = match item {
            ShelfItem::Local(path) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let folder = matches!(self.shelf.found.get(path), Some(Some(f)) if f.folder);
                let symbol = match folder {
                    true => IconName::Folder,
                    false => IconName::File,
                };
                (name, path.display().to_string(), symbol)
            }
            ShelfItem::Remote { site, target } => (
                target.path.name().unwrap_or("/").to_owned(),
                format!("{} › {}", self.site_name(site), target.path),
                IconName::Globe,
            ),
        };
        let (name, tip) = match missing {
            true => (
                fm_core::t!(app_main::shelf::missing(&name)),
                fm_core::t!(app_main::shelf::missing(&full)),
            ),
            false => (name, full),
        };
        let tint = if missing { colors.warning } else { colors.text };
        let removed = item.clone();
        div()
            .id(("shelf-item", index))
            .test_support()
            .h(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(6.))
            .pr(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(if missing {
                colors.warning
            } else {
                colors.outline
            })
            .bg(colors.field)
            .text_color(tint)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(icon(symbol, 12., tint))
            .child(line(name).max_w(px(180.)))
            .child(
                div()
                    .id(("shelf-remove", index))
                    .test_support()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(colors.hover))
                    .on_click(cx.listener(move |m, _, _, cx| m.shelf_remove(&removed, cx)))
                    .child(icon(IconName::X, 12., colors.muted)),
            )
            .into_any_element()
    }

    /// 籃子是空的：拖著檔案時，狀態列變成可以放的地方。
    pub(super) fn shelf_hint(&self, colors: Palette) -> Option<Div> {
        (self.dragging() && self.shelf.items.is_empty()).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .bg(colors.card_solid)
                .text_color(colors.accent)
                .child(icon(IconName::Files, 12., colors.accent))
                .child(fm_core::t!(app_main::shelf::hint))
                .child(zone(&self.drop_zones, DropPlace::Shelf))
        })
    }
}
