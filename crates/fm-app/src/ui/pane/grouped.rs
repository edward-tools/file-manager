//! 分組清單的畫法：組標題加上看得到的那幾行；格子本身跟沒分組時一樣。

use fm_core::pane::ViewMode;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Look, SCROLLBAR};
use crate::main_view::Main;
use crate::main_view::groups::{layout_for, offset};
use crate::theme::{self, SMALL};
use crate::ui::icon;

impl Main {
    pub(super) fn grouped(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = self.ws.tab().panes[look.index].view;
        let thumb = self.ws.tab().panes[look.index].thumb.pixels();
        match view {
            ViewMode::Thumbnails => self.measure_grid(look, thumb, window),
            // 組標題佔掉每一欄最上面那一格。
            ViewMode::List => self.measure_list(look, 1, window),
            ViewMode::Details | ViewMode::Compact => {
                if let Some(ui) = self.panes.get_mut(&look.pane) {
                    ui.per_row = 1;
                }
            }
        }
        let widths = self.widths(look.pane);
        let pane = &self.ws.tab().panes[look.index];
        let ui = &self.panes[&look.pane];
        let layout = layout_for(pane, ui);
        let metrics = layout.metrics;
        let sideways = metrics.sideways;
        let size = if ui.size.width > px(0.) {
            ui.size
        } else {
            window.viewport_size()
        };
        let shown = f32::from(if sideways { size.width } else { size.height });
        let at = offset(ui, sideways).clamp(0., (layout.total() - shown).max(0.));
        let heads: Vec<(String, usize, bool)> = pane
            .listing
            .groups()
            .iter()
            .map(|g| (g.title.clone(), g.count(), g.is_collapsed()))
            .collect();
        let handle = ui.scroll.0.borrow().base_handle.clone();

        let mut parts: Vec<AnyElement> = Vec::new();
        for (index, lines) in layout.visible(at, at + shown) {
            let section = layout.sections[index];
            let (title, count, collapsed) = &heads[index];
            let head = self.group_head(look, index, title, *count, *collapsed, cx);
            let wide = section.lines as f32 * metrics.line;
            parts.push(match sideways {
                false => head
                    .top(px(section.start))
                    .left_0()
                    .right(px(SCROLLBAR))
                    .h(px(metrics.header))
                    .into_any_element(),
                true => head
                    .top_0()
                    .left(px(section.start))
                    .w(px(wide))
                    .h(px(metrics.pad))
                    .into_any_element(),
            });
            let per = metrics.per_line;
            let first = section.first + lines.start * per;
            let end = (section.first + lines.end * per).min(section.first + section.count);
            if first >= end {
                continue;
            }
            let start = section.start + metrics.header + lines.start as f32 * metrics.line;
            match view {
                ViewMode::Details | ViewMode::Compact => {
                    let rows = self.detail_rows(look, widths, first..end, window, cx);
                    parts.push(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(start))
                            .children(rows)
                            .into_any_element(),
                    );
                }
                ViewMode::Thumbnails => {
                    let section_end = section.first + section.count;
                    let rows =
                        self.grid_rows(look, per, section.first..section_end, lines, window, cx);
                    parts.push(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(start))
                            .children(rows)
                            .into_any_element(),
                    );
                }
                ViewMode::List => {
                    for column in lines {
                        let first = section.first + column * per;
                        let end = (first + per).min(section.first + section.count);
                        let x = section.start + column as f32 * metrics.line;
                        parts.push(
                            self.list_column(look, first..end, metrics.line, window, cx)
                                .top(px(metrics.pad))
                                .left(px(x))
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        let content = div().relative().children(parts);
        let content = match sideways {
            true => content.h_full().w(px(layout.total())),
            false => content.w_full().h(px(layout.total())),
        };
        let list = div()
            .id(("grouped", look.index))
            .size_full()
            .map(|this| match sideways {
                true => this.overflow_x_scroll(),
                false => this.overflow_y_scroll(),
            })
            .track_scroll(&handle)
            .child(content);
        let headed = matches!(view, ViewMode::Details | ViewMode::Compact);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(headed, |this| this.child(self.header(look, widths, cx)))
            .child(self.list_frame(look, list, cx))
    }

    /// 組標題：箭頭收合、點名稱選整組、連點兩下收合。空白處留給框選。
    fn group_head(
        &self,
        look: Look,
        index: usize,
        title: &str,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let pane = look.pane;
        let arrow = if collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let fold = div()
            .id(SharedString::from(format!("fold-{}-{index}", look.index)))
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::ROW_RADIUS))
            .hover(|this| this.bg(colors.hover))
            .child(icon(arrow, 14., colors.muted))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |m, _, _, cx| {
                    cx.stop_propagation();
                    if m.active_id() == pane {
                        m.set_collapsed(index, !collapsed, cx);
                    }
                }),
            );
        let name = div()
            .id(SharedString::from(format!("group-{}-{index}", look.index)))
            .h(px(22.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(6.))
            .rounded(px(theme::ROW_RADIUS))
            .hover(|this| this.bg(colors.hover))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.accent)
                    .child(title.to_owned()),
            )
            .child(div().text_color(colors.muted).child(format!("({count})")))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |m, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if m.active_id() == pane {
                        m.press_group(index, event, cx);
                    }
                }),
            );
        div()
            .absolute()
            .flex()
            .items_center()
            .gap(px(2.))
            .pl(px(theme::ROW_INSET))
            .text_size(px(SMALL))
            .child(fold.test_support())
            .child(name.test_support())
            .child(div().flex_1().h(px(1.)).ml(px(6.)).bg(colors.border))
    }
}
