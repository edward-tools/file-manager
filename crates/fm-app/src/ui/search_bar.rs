//! 「含子資料夾」結果上方的那一列：篩選、停止。

use fm_core::pane::LoadState;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::overlay::{button, buttons, card};
use super::{icon, tabbable, text_button};
use crate::main_view::{Main, PopupKind};
use crate::theme::{Palette, SMALL};

impl Main {
    /// 只有「含子資料夾」的結果有這一列；`background` 跟清單上方其他提示一樣。
    pub(super) fn search_bar(
        &self,
        id: u64,
        index: usize,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let under = self.finder.results.get(&id)?.under.as_ref()?;
        let running = under.running;
        let filters = self.finder.filters(id);
        let drop = |name: &'static str, label: &'static str, set: bool, kind: PopupKind, tip| {
            tabbable(text_button((name, index), label, set, colors), colors)
                .gap(px(4.))
                .child(icon(IconName::ChevronDown, 12., colors.muted))
                // 清單開著的時候不浮提示，免得蓋住清單。
                .when(self.popup.is_none(), |this| this.tooltip(super::tip(tip)))
                .on_click(cx.listener(move |m, event: &ClickEvent, w, cx| {
                    m.activate(index, w, cx);
                    let at = event.position() + point(px(-20.), px(14.));
                    m.open_filter_list(kind.clone(), at, cx);
                }))
                .test_support()
        };
        let bar = div()
            .id(("search-bar", index))
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(SMALL))
            .child(drop(
                "filter-kind",
                filters.kind.label(),
                filters.kind != Default::default(),
                PopupKind::Kind,
                "類型",
            ))
            .child(drop(
                "filter-date",
                filters.date.label(),
                filters.date != Default::default(),
                PopupKind::Date,
                "修改日期",
            ))
            .child(drop(
                "filter-size",
                filters.size.label(),
                filters.size != Default::default(),
                PopupKind::Size,
                "大小",
            ))
            .child(div().flex_1())
            .when(running, |this| {
                this.child(
                    tabbable(
                        text_button(("stop-search", index), "停止", false, colors),
                        colors,
                    )
                    .tooltip(super::tip("停止搜尋，找到的留著"))
                    .on_click(cx.listener(move |m, _, _, cx| m.stop_search(id, cx)))
                    .test_support(),
                )
            })
            .test_support();
        Some(bar.into_any_element())
    }

    pub(super) fn clear_recent_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        card("清除「最近」？", colors)
            .child("清掉最近開過的檔案與去過的資料夾紀錄。檔案本身不會動。")
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("recent-clear-ok", "清除", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_clear_recent(w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 資源回收筒清單上方：還原、永久刪除、清空。
    pub(super) fn bin_bar(
        &self,
        id: u64,
        index: usize,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.in_bin(id) {
            return None;
        }
        let pane = self.ws.pane_by_id(id)?;
        let change = self.can_change_files();
        let some = change && pane.listing.selected_count() > 0;
        let any = self.can_empty_bin(id);
        let count = pane.listing.total();
        let hint = if matches!(pane.state, LoadState::Done) && count == 0 {
            "資源回收筒是空的"
        } else {
            "刪掉的檔案在這裡，可以放回原位置"
        };
        type Act = fn(&mut Main, &mut Window, &mut Context<Main>);
        let act = |name: &'static str, label: &'static str, on: bool, run: Act| {
            text_button((name, index), label, false, colors)
                .map(|this| match on {
                    true => tabbable(this, colors).on_click(cx.listener(move |m, _, w, cx| {
                        m.activate(index, w, cx);
                        run(m, w, cx);
                    })),
                    // 不能按的變淡、Tab 也跳過。
                    false => this.opacity(0.4),
                })
                .test_support()
        };
        let bar = div()
            .id(("bin-bar", index))
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(SMALL))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(colors.muted)
                    .child(hint),
            )
            .child(act("bin-restore", "還原", some, Main::restore_selection))
            .child(act("bin-purge", "永久刪除", some, Main::ask_purge))
            .child(act("bin-empty", "清空資源回收筒", any, Main::ask_empty_bin))
            .test_support();
        Some(bar.into_any_element())
    }

    /// 「最近」清單上方：清除、要不要記錄。
    pub(super) fn recent_bar(
        &self,
        id: u64,
        index: usize,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.in_recent(id) || self.finder.results.contains_key(&id) {
            return None;
        }
        let on = !self.settings.recent_off;
        let empty = self.recent.list.items.is_empty();
        let bar = div()
            .id(("recent-bar", index))
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(SMALL))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(colors.muted)
                    .child("最近開過的檔案與去過的資料夾，只存在這台電腦"),
            )
            .child(
                tabbable(
                    text_button(("recent-record", index), "記錄", on, colors),
                    colors,
                )
                .gap(px(4.))
                .when(on, |this| {
                    this.child(icon(IconName::Check, 12., colors.accent))
                })
                .tooltip(super::tip("要不要繼續記錄"))
                .on_click(cx.listener(|m, _, _, cx| m.toggle_recording(cx)))
                .test_support(),
            )
            // 沒有東西可清：按不下去、Tab 也跳過。
            .child(
                text_button(("recent-clear", index), "清除", false, colors)
                    .map(|this| match empty {
                        true => this.opacity(0.4),
                        false => tabbable(this, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.ask_clear_recent(w, cx))),
                    })
                    .tooltip(super::tip("整個清除"))
                    .test_support(),
            )
            .test_support();
        Some(bar.into_any_element())
    }
}
