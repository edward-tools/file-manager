//! 右鍵選單與擋在中間的對話框。

use std::rc::Rc;

use fm_core::fileops;
use fm_core::format::{error_text, size_text};
use fm_core::ops::{Choice, Conflict, Plan, Request, Side, Unfinished};
use gpui_kit::assets::IconName;
use gpui_kit::base::{A11yDisabledExt, FocusTrapElement as _, Scrollbar, ScrollbarAxis};
use gpui_kit::component::input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::line;
use crate::keys::{
    DismissOverlay, MENU, MenuDown, MenuEnter, MenuLeft, MenuRight, MenuUp, OVERLAY,
};
use crate::main_view::menu::Groups;
use crate::main_view::recycle::PurgeAsk;
use crate::main_view::{Art, Dialog, Main, Menu, MenuCommand, MenuRow, SubMenu, local_time_text};
use crate::theme::{self, Palette, SMALL};

pub(super) const MENU_WIDTH: f32 = 248.;
const MENU_ROW: f32 = 31.;
const SUB_WIDTH: f32 = 232.;
/// 「新增」的子選單：裝得下常見的長類型名稱（視窗窄才截）。
const NEW_WIDTH: f32 = 312.;
/// 剪下、複製、改名、刪除那一列（含分隔線）。
const QUICK_HEIGHT: f32 = 58.;
const MENU_VISIBLE: f32 = 48.;
/// 組與組之間的分隔線佔的高度。
const MENU_GAP: f32 = 9.;
const CARD_WIDTH: f32 = 520.;
pub(super) const CONFLICT_ROW: f32 = 134.;

/// 同名清單是哪一種動作的。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConflictAt {
    Local,
    /// 解壓：資料夾選「取代」是合併。
    Extract,
    Upload,
    Download,
}

/// 排在最上面那一列圖示的動作。
fn is_quick(row: &MenuRow) -> bool {
    row.sub.is_none()
        && matches!(
            row.command,
            Some(MenuCommand::Cut | MenuCommand::Copy | MenuCommand::Rename | MenuCommand::Recycle)
        )
}

/// 第一層選單最上面那一列；不到兩個就不另外排。
fn quick_rows(groups: &Groups) -> Vec<MenuRow> {
    let rows: Vec<MenuRow> = groups
        .iter()
        .flatten()
        .filter(|row| is_quick(row))
        .cloned()
        .collect();
    if rows.len() < 2 { Vec::new() } else { rows }
}

/// 每一組畫出來之前要不要分隔線、畫哪幾列。搬到最上面那一列的不在這裡畫。
fn shown(groups: &Groups, quick: bool) -> Vec<(bool, usize)> {
    let mut any = false;
    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let count = group.iter().filter(|r| !(quick && is_quick(r))).count();
        out.push((any && count > 0, count));
        any |= count > 0;
    }
    out
}

/// 上下的留白與外框。
fn menu_height(groups: &Groups, quick: bool) -> f32 {
    let body: f32 = shown(groups, quick)
        .into_iter()
        .map(|(gap, count)| count as f32 * MENU_ROW + if gap { MENU_GAP } else { 0. })
        .sum();
    body + 10. + if quick { QUICK_HEIGHT } else { 0. }
}

/// 開這個子選單的那一列離選單頂端多遠。
fn row_top(groups: &Groups, sub: SubMenu, quick: bool) -> f32 {
    let mut top = 5. + if quick { QUICK_HEIGHT } else { 0. };
    for (group, (gap, _)) in groups.iter().zip(shown(groups, quick)) {
        if gap {
            top += MENU_GAP;
        }
        for row in group.iter().filter(|r| !(quick && is_quick(r))) {
            if row.sub == Some(sub) {
                return top;
            }
            top += MENU_ROW;
        }
    }
    top
}

/// 每一項前面的圖示。
fn row_icon(row: &MenuRow) -> IconName {
    if let Some(sub) = row.sub {
        return match sub {
            SubMenu::Extract => IconName::PackageOpen,
            SubMenu::Compress => IconName::Archive,
            SubMenu::Sort => IconName::ArrowUpDown,
            SubMenu::Group => IconName::Layers,
            SubMenu::Select => IconName::ListChecks,
            SubMenu::New => IconName::Plus,
            SubMenu::Tools => IconName::Wrench,
            SubMenu::Custom => IconName::SquareTerminal,
            SubMenu::SendTo => IconName::Send,
            SubMenu::CopyPath => IconName::Link,
            SubMenu::Others | SubMenu::Nested(_) => IconName::Ellipsis,
        };
    }
    match row.command {
        Some(MenuCommand::Manual) => IconName::BookOpen,
        Some(MenuCommand::WhatsNew) => IconName::Sparkles,
        Some(MenuCommand::About) => IconName::Info,
        Some(MenuCommand::Settings) => IconName::Globe,
        // 排序的兩種用勾選的圓點，不會走到這裡。
        Some(MenuCommand::SortBy(_) | MenuCommand::SortDirection(_)) => IconName::ArrowUpDown,
        Some(
            MenuCommand::Group(_)
            | MenuCommand::CollapseGroup(_)
            | MenuCommand::ExpandGroup(_)
            | MenuCommand::CollapseAll
            | MenuCommand::ExpandAll,
        ) => IconName::Layers,
        Some(MenuCommand::ViewEverywhere) => IconName::Layers,
        Some(MenuCommand::ShowColumn(_)) => IconName::Layers,
        Some(MenuCommand::InvertSelection | MenuCommand::SelectSameType) => IconName::ListChecks,
        Some(MenuCommand::ExpandToCurrent) => IconName::FolderSearch,
        Some(MenuCommand::NewFile(_)) => IconName::FilePlus,
        Some(MenuCommand::DuplicateTab) => IconName::CopyPlus,
        Some(MenuCommand::CloseTab) => IconName::X,
        Some(MenuCommand::CloseOtherTabs | MenuCommand::CloseTabsRight) => IconName::X,
        Some(MenuCommand::ReopenTab) => IconName::Undo2,
        Some(MenuCommand::AddToShelf) => IconName::Files,
        Some(MenuCommand::Open) => IconName::FolderOpen,
        Some(MenuCommand::OpenContaining) => IconName::FolderSearch,
        Some(MenuCommand::CalcSize | MenuCommand::CalcAllSizes) => IconName::Calculator,
        Some(MenuCommand::StopSizes) => IconName::CircleStop,
        Some(MenuCommand::Cut) => IconName::Scissors,
        Some(MenuCommand::Copy) => IconName::Copy,
        Some(MenuCommand::Paste) => IconName::ClipboardPaste,
        Some(MenuCommand::CopyToOther) => IconName::CopyPlus,
        Some(MenuCommand::MoveToOther) => IconName::FolderInput,
        Some(MenuCommand::Rename | MenuCommand::EditRemote) => IconName::Pencil,
        Some(MenuCommand::Recycle) => IconName::Trash,
        Some(MenuCommand::Restore) => IconName::Undo2,
        Some(MenuCommand::EmptyBin) => IconName::Trash,
        Some(MenuCommand::NewFolder) => IconName::FolderPlus,
        Some(MenuCommand::CopyPath | MenuCommand::CopyName | MenuCommand::CopyStem) => {
            IconName::Copy
        }
        Some(MenuCommand::Download) => IconName::Download,
        Some(MenuCommand::Disconnect) => IconName::Unplug,
        Some(MenuCommand::NewTab) => IconName::SquarePlus,
        Some(MenuCommand::NewWindow) => IconName::AppWindow,
        Some(MenuCommand::Pin) => IconName::Pin,
        Some(MenuCommand::Terminal) => IconName::SquareTerminal,
        Some(MenuCommand::OpenWith) => IconName::AppWindow,
        Some(MenuCommand::RunAsAdmin) => IconName::Shield,
        Some(MenuCommand::Properties) => IconName::Info,
        Some(MenuCommand::Custom(_)) => IconName::SquareTerminal,
        Some(MenuCommand::CreateShortcut) => IconName::Link,
        Some(MenuCommand::SendTo(_)) => IconName::Send,
        Some(MenuCommand::Wallpaper) => IconName::Image,
        Some(MenuCommand::Hash) => IconName::Hash,
        Some(MenuCommand::Holders) => IconName::Lock,
        Some(MenuCommand::Archive(
            crate::main_view::ArchiveItem::CompressNamed
            | crate::main_view::ArchiveItem::CompressAsk,
        )) => IconName::Archive,
        Some(MenuCommand::Archive(_)) => IconName::PackageOpen,
        Some(MenuCommand::Tool(_)) => IconName::Wrench,
        Some(MenuCommand::RetryOthers) => IconName::RotateCw,
        Some(MenuCommand::Other(_)) | None => IconName::Info,
    }
}

/// 最上面那一列的一格：圖示在上、字在下。
fn quick_button(
    row: MenuRow,
    lit: bool,
    colors: Palette,
    cx: &mut Context<Main>,
) -> impl IntoElement + use<> {
    let enabled = row.enabled;
    let command = row.command;
    let symbol = row_icon(&row);
    // 格子小，回收筒那一項用短的字，完整的字放提示。
    let full = row.label.clone();
    // 回收筒裡同一個指令是「永久刪除」，字照原樣。
    let label: SharedString = if command == Some(MenuCommand::Recycle)
        && full.as_ref() == fm_core::t!(app_menu::menu::recycle)
    {
        fm_core::t!(app_menu::menu::quick_delete).into()
    } else if command == Some(MenuCommand::Recycle)
        && full.as_ref() == fm_core::t!(app_menu::menu::delete_forever)
    {
        fm_core::t!(app_menu::menu::quick_delete_forever).into()
    } else {
        full.clone()
    };
    let tip: SharedString = match row.keys {
        "" => full,
        keys => format!("{full} ({keys})").into(),
    };
    let tint = if enabled {
        colors.text
    } else {
        colors.disabled
    };
    let hovered = row.clone();
    div()
        .id(row.id)
        .flex_1()
        .min_w_0()
        .h(px(48.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(theme::ROW_RADIUS))
        .text_size(px(11.))
        .line_height(px(14.))
        .text_color(tint)
        .when(lit, |this| this.bg(colors.selected))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_mouse_move(cx.listener(move |m, _, w, cx| m.menu_hover(0, &hovered, w, cx)))
        .on_click(cx.listener(move |m, _, w, cx| {
            if let Some(command) = command {
                m.run_menu(command, w, cx);
            }
        }))
        .child(super::icon(symbol, 17., tint))
        .child(label)
        .test_support()
}

/// 回傳挪動後的主選單左緣、子選單左緣與子選單寬度。
fn submenu_position(x: f32, width: f32, main_width: f32, sub: f32) -> (f32, f32, f32) {
    if x + main_width + sub <= width {
        return (x, x + main_width, sub);
    }
    if x >= sub {
        return (x, x - sub, sub);
    }
    if main_width + sub <= width {
        let move_left = width - main_width - sub;
        // 兩側都能靠移動騰出空間，選挪得比較少的一邊。
        return if x - move_left <= sub - x {
            (move_left, move_left + main_width, sub)
        } else {
            (sub, 0., sub)
        };
    }
    let sub_x = (width - sub).max(MENU_VISIBLE).min(width);
    (0., sub_x, width - sub_x)
}

fn menu_row(
    row: MenuRow,
    depth: usize,
    lit: bool,
    colors: Palette,
    cx: &mut Context<Main>,
) -> impl IntoElement {
    let enabled = row.enabled;
    let (command, sub) = (row.command, row.sub);
    let symbol = row_icon(&row);
    let hovered = row.clone();
    let side = if enabled {
        colors.muted
    } else {
        colors.disabled
    };
    div()
        .id(row.id)
        .h(px(MENU_ROW))
        .flex_shrink_0()
        .mx(px(5.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(theme::ROW_RADIUS))
        .when(lit, |this| this.bg(colors.selected))
        .when(!enabled, |this| this.text_color(colors.disabled))
        .on_mouse_move(cx.listener(move |m, _, w, cx| m.menu_hover(depth, &hovered, w, cx)))
        .on_click(cx.listener(move |m, _, w, cx| match (sub, command) {
            (Some(SubMenu::Nested(node)), _) if enabled => m.open_nested(depth, node, false, cx),
            (Some(SubMenu::Nested(_)), _) => {}
            (Some(sub), _) => m.open_submenu(sub, false, cx),
            (None, Some(command)) => m.run_menu(command, w, cx),
            (None, None) => {}
        }))
        // 其他程式的項目用它們自己的圖示與勾選，佔同樣寬的一格。
        .child(match &row.art {
            Some(art) => mark(Some(art), colors),
            None => mark(None, colors).child(super::icon(
                symbol,
                15.,
                if enabled {
                    colors.text
                } else {
                    colors.disabled
                },
            )),
        })
        .map(|this| match row.art.and_then(|art| art.drawn) {
            // 外掛自己畫的整列。
            Some((drawn, width, height)) => {
                let shrink = (MENU_ROW / height).min(1.);
                this.child(
                    div().flex_1().overflow_hidden().child(
                        img(ImageSource::Render(drawn))
                            .w(px(width * shrink))
                            .h(px(height * shrink)),
                    ),
                )
            }
            None => this.child(line(row.label).flex_1()),
        })
        .when(sub.is_some(), |this| {
            this.child(super::icon(IconName::ChevronRight, 14., side))
        })
        .when(sub.is_none(), |this| {
            this.child(div().text_size(px(SMALL)).text_color(side).child(row.keys))
        })
        .test_support()
}

/// 選單的外框。
fn menu_box(
    id: impl Into<ElementId>,
    x: f32,
    y: f32,
    limit: f32,
    colors: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .left(px(x))
        .top(px(y))
        .max_h(px(limit))
        .flex()
        .flex_col()
        .py(px(4.))
        .rounded(px(theme::MENU_RADIUS))
        .border_1()
        .border_color(colors.border)
        .bg(colors.menu)
        .shadow_lg()
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
}

/// 列首的一格：勾選記號蓋過圖示。
fn mark(art: Option<&Art>, colors: Palette) -> Div {
    let cell = div()
        .w(px(16.))
        .h(px(16.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center();
    match art {
        Some(art) if art.checked && art.radio => {
            cell.child(div().size(px(6.)).rounded(px(3.)).bg(colors.text))
        }
        Some(art) if art.checked => cell.child(super::icon(IconName::Check, 14., colors.text)),
        Some(Art {
            icon: Some(icon), ..
        }) => cell.child(img(ImageSource::Render(icon.clone())).size(px(16.))),
        _ => cell,
    }
}

/// 對話框與選單上的按鈕。
pub(crate) fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    colors: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.))
        .min_w(px(76.))
        .px(px(16.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(theme::ITEM_RADIUS))
        .border_1()
        .border_color(if primary {
            colors.accent
        } else {
            colors.border
        })
        // 鍵盤走得到：Tab 移過去、Enter 或空白鍵按下。
        .tab_index(0)
        .focus_visible(|s| s.border_color(colors.text))
        .when(primary, |this| {
            this.bg(colors.accent)
                .text_color(colors.accent_text)
                .hover(|s| s.opacity(0.9))
        })
        .when(!primary, |this| {
            this.bg(colors.field)
                .hover(|s| s.bg(colors.hover))
                .active(|s| s.bg(colors.pressed))
        })
        .child(label)
}

/// 停用的主要按鈕：淡淡的主色底配次要文字，看得清楚但一看就知道不能按。
pub(crate) fn disabled(button: Stateful<Div>, colors: Palette) -> Stateful<Div> {
    button
        .bg(colors.accent.opacity(0.16))
        .border_color(colors.border)
        // 高對比的次要文字就是正文色，停用要另外用停用色才看得出來。
        .text_color(if colors.high_contrast {
            colors.disabled
        } else {
            colors.muted
        })
}

/// 選項用的小按鈕；`enabled` 為假時變淡、按了沒事。
fn choice_button(
    id: impl Into<ElementId>,
    label: &'static str,
    picked: bool,
    enabled: bool,
    colors: Palette,
) -> Stateful<Div> {
    super::text_button(id, label, picked, colors)
        .h(px(22.))
        .when(enabled, |this| {
            this.tab_index(0)
                .focus_visible(|s| s.border_color(colors.text))
        })
        .when(!enabled, |this| this.opacity(0.4))
}

pub(super) fn card(title: impl Into<SharedString>, colors: Palette) -> Div {
    div()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(20.))
        .rounded(px(theme::DIALOG_RADIUS))
        .border_1()
        .border_color(colors.border)
        .bg(colors.menu)
        .shadow_lg()
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
}

pub(super) fn buttons() -> Div {
    div().flex().flex_shrink_0().justify_end().gap(px(8.))
}

/// 長內容自己捲動。
fn scrolling(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .min_h_0()
        .max_h(px(220.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(4.))
}

fn facts(side: &Side) -> String {
    let size = match (side.folder, side.size) {
        (true, _) => fm_core::t!(app_list::overlay::folder).to_owned(),
        (false, Some(size)) => size_text(size),
        (false, None) => fm_core::t!(app_list::overlay::size_unknown).to_owned(),
    };
    let time = side.modified.map(local_time_text).unwrap_or_default();
    fm_core::t!(app_list::overlay::facts(&size, &time))
}

impl Main {
    pub(super) fn menu_layer(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.files.menu.as_ref()?;
        let groups = self.menu_groups(menu);
        let view = window.viewport_size();
        let (width, limit) = (f32::from(view.width), f32::from(view.height) - 8.);
        let unavailable = !self.can_change_files()
            && !menu.results
            && menu.remote.is_none()
            && menu.side.is_none();
        let extra = if unavailable { 40. } else { 0. };
        let quick = quick_rows(&groups);
        let has_quick = !quick.is_empty();
        let height = (menu_height(&groups, has_quick) + extra).min(limit);
        let main_width = MENU_WIDTH.min(width);
        let mut x = f32::from(menu.at.x).min(width - main_width - 4.).max(0.);
        let y = f32::from(menu.at.y)
            .min(f32::from(view.height) - height - 4.)
            .max(0.);

        // 子選單：右邊放不下就往左開；兩邊都擠才挪主選單。
        let mut opened = menu.nav.sub.map(|sub| {
            let rows = self.submenu_groups(menu, sub);
            let height = menu_height(&rows, false).min(limit);
            let wanted = if sub == SubMenu::New {
                NEW_WIDTH
            } else {
                SUB_WIDTH
            };
            let (main_x, left, sub_width) = submenu_position(x, width, main_width, wanted);
            x = main_x;
            let top =
                y + row_top(&groups, sub, has_quick) - 5. + f32::from(menu.nav.scroll.offset().y);
            let top = top.min(f32::from(view.height) - height - 4.).max(0.);
            (rows, left, top, sub_width)
        });

        // 第三層以下：放在上一層的右邊，放不下就往左。
        let mut deeper = Vec::new();
        if let Some((rows, left, top, sub_width)) = &opened {
            let view_height = f32::from(view.height);
            let (mut left, mut top, mut wide) = (*left, *top, *sub_width);
            let (mut rows, mut scrolled) =
                (rows.clone(), f32::from(menu.nav.sub_scroll.offset().y));
            for level in &menu.nav.deeper {
                let inner = self.submenu_groups(menu, SubMenu::Nested(level.node));
                let height = menu_height(&inner, false).min(limit);
                let next_width = SUB_WIDTH.min(width);
                let next_left = if left + wide + next_width <= width {
                    left + wide
                } else if left >= next_width {
                    left - next_width
                } else {
                    (width - next_width).max(0.)
                };
                let next_top = (top + row_top(&rows, SubMenu::Nested(level.node), false) - 5.
                    + scrolled)
                    .min(view_height - height - 4.)
                    .max(0.);
                deeper.push((
                    inner.clone(),
                    next_left,
                    next_top,
                    next_width,
                    level.scroll.clone(),
                ));
                scrolled = f32::from(level.scroll.offset().y);
                (rows, left, top, wide) = (inner, next_left, next_top, next_width);
            }
        }

        // 最上面那一列不跟著捲；下面的清單自己捲。
        let strip = (!quick.is_empty()).then(|| {
            let cursor = menu.nav.cursor.clone();
            div()
                .flex()
                .flex_shrink_0()
                .gap(px(2.))
                .mx(px(5.))
                .pb(px(4.))
                .mb(px(5.))
                .border_b_1()
                .border_color(colors.border)
                .children(quick.into_iter().map(|row| {
                    let lit = row.actionable() && cursor.as_ref() == Some(&row.id);
                    quick_button(row, lit, colors, cx)
                }))
        });
        let mut body = div()
            .id("context-menu-rows")
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&menu.nav.scroll);
        body = self.menu_rows(body, 0, menu, groups, has_quick, colors, cx);
        if unavailable {
            body = body.child(
                div()
                    .px(px(14.))
                    .pt(px(4.))
                    .text_size(px(SMALL))
                    .text_color(colors.warning)
                    .child(crate::main_view::unavailable()),
            );
        }
        let list = menu_box("context-menu", x, y, limit, colors)
            .w(px(main_width))
            .children(strip)
            .child(body);
        let sub = opened.take().map(|(rows, left, top, sub_width)| {
            let list = menu_box("context-submenu", left, top, limit, colors)
                .w(px(sub_width))
                .overflow_y_scroll()
                .track_scroll(&menu.nav.sub_scroll);
            self.menu_rows(list, 1, menu, rows, false, colors, cx)
                .test_support()
        });
        let deeper: Vec<_> = deeper
            .into_iter()
            .enumerate()
            .map(|(at, (rows, left, top, wide, scroll))| {
                let id = ElementId::from(("context-nested", at));
                let list = menu_box(id, left, top, limit, colors)
                    .w(px(wide))
                    .overflow_y_scroll()
                    .track_scroll(&scroll);
                self.menu_rows(list, at + 2, menu, rows, false, colors, cx)
                    .test_support()
            })
            .collect();
        let backdrop = div()
            .id("menu-backdrop")
            .key_context(format!("{OVERLAY} {MENU}").as_str())
            .track_focus(&self.files.menu_focus)
            .absolute()
            .inset_0()
            .occlude()
            .on_action(cx.listener(|m, _: &DismissOverlay, w, cx| m.menu_escape(w, cx)))
            .on_action(cx.listener(|m, _: &MenuUp, _, cx| m.menu_step(-1, cx)))
            .on_action(cx.listener(|m, _: &MenuDown, _, cx| m.menu_step(1, cx)))
            .on_action(cx.listener(|m, _: &MenuLeft, _, cx| {
                if !m.menu_quick_step(-1, cx) {
                    m.menu_left(cx);
                }
            }))
            .on_action(cx.listener(|m, _: &MenuRight, _, cx| {
                if !m.menu_quick_step(1, cx) {
                    m.menu_right(cx);
                }
            }))
            .on_action(cx.listener(|m, _: &MenuEnter, w, cx| m.menu_enter(w, cx)))
            .on_any_mouse_down(cx.listener(|m, _, w, cx| m.close_menu(w, cx)))
            .child(list.test_support())
            .children(sub)
            .children(deeper);
        Some(backdrop.into_any_element())
    }

    /// 第一層最上面那一列裡按得下去的項目。
    fn quick_ids(&self) -> Vec<SharedString> {
        let Some(menu) = &self.files.menu else {
            return Vec::new();
        };
        quick_rows(&self.menu_groups(menu))
            .into_iter()
            .filter(MenuRow::actionable)
            .map(|row| row.id)
            .collect()
    }

    /// 上下鍵：只走下面的清單，跳過最上面那一列。
    fn menu_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let quick = self.quick_ids();
        let inside = |main: &Self| {
            let cursor = main.files.menu.as_ref().and_then(|m| m.nav.cursor.as_ref());
            cursor.is_some_and(|c| quick.contains(c))
        };
        if inside(self)
            && let Some(menu) = &mut self.files.menu
        {
            menu.nav.cursor = None;
        }
        for _ in 0..=quick.len() {
            self.menu_move(step, cx);
            if !inside(self) {
                break;
            }
        }
    }

    /// 左右鍵走最上面那一列。停在有子選單的項目上、或子選單開著時不歸這裡。
    fn menu_quick_step(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        let quick = self.quick_ids();
        let Some(menu) = &self.files.menu else {
            return false;
        };
        if quick.is_empty() || menu.nav.sub.is_some() {
            return false;
        }
        let groups = self.menu_groups(menu);
        let cursor = menu.nav.cursor.as_ref();
        let on_sub = cursor.is_some_and(|c| {
            groups
                .iter()
                .flatten()
                .any(|row| &row.id == c && row.sub.is_some())
        });
        if on_sub {
            return false;
        }
        let length = quick.len() as isize;
        let next = match cursor.and_then(|c| quick.iter().position(|id| id == c)) {
            Some(at) => (at as isize + step).rem_euclid(length),
            None if step > 0 => 0,
            None => length - 1,
        } as usize;
        if let Some(menu) = &mut self.files.menu {
            menu.nav.hover = None;
            menu.nav.cursor = Some(quick[next].clone());
            cx.notify();
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_rows(
        &self,
        mut list: Stateful<Div>,
        depth: usize,
        menu: &Menu,
        groups: Groups,
        quick: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cursor = match depth {
            0 => menu.nav.cursor.as_ref(),
            1 => menu.nav.sub_cursor.as_ref(),
            _ => menu
                .nav
                .deeper
                .get(depth - 2)
                .and_then(|l| l.cursor.as_ref()),
        };
        let gaps: Vec<bool> = shown(&groups, quick)
            .into_iter()
            .map(|(gap, _)| gap)
            .collect();
        // 子元素的順序要跟 `scroll_to_cursor` 算的一樣，不畫的也佔一個零高度的位置。
        for (index, group) in groups.into_iter().enumerate() {
            if index > 0 {
                list = list.child(match gaps[index] {
                    true => div().flex_shrink_0().my(px(4.)).h(px(1.)).bg(colors.border),
                    false => div().flex_shrink_0(),
                });
            }
            for row in group {
                if quick && is_quick(&row) {
                    list = list.child(div().flex_shrink_0());
                    continue;
                }
                let lit = row.actionable() && cursor == Some(&row.id);
                list = list.child(menu_row(row, depth, lit, colors, cx));
            }
        }
        list
    }

    pub(super) fn dialog_layer(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // AI 要改遠端東西的確認視窗。
        let asks_for_ai = matches!(
            self.files.dialog,
            Some(Dialog::AiConfirm(_) | Dialog::AiAsk(_))
        );
        let purging = matches!(self.files.dialog, Some(Dialog::Purge(_)));
        let content = match self.files.dialog.as_ref()? {
            Dialog::Confirm { plan, .. } => self.confirm_card(plan, colors, cx),
            Dialog::Conflicts {
                plan,
                choices,
                scroll,
                ..
            } => {
                let extract = matches!(plan.request, Request::Extract(_));
                self.conflict_card(&plan.conflicts, choices, scroll, extract, colors, cx)
            }
            Dialog::Extension => self.extension_card(colors, cx),
            Dialog::Closing => self.closing_card(colors, cx),
            Dialog::Unfinished(list) => self.unfinished_card(list, colors, cx),
            Dialog::RenameMany(batch) => self.batch_card(batch, window, colors, cx),
            Dialog::Ai => self.ai_card(colors, cx),
            Dialog::About => self.about_card(colors, cx),
            Dialog::Settings => self.settings_card(colors, cx),
            Dialog::Command(form) => self.command_card(form, colors, cx),
            Dialog::AskLanguage => self.ask_language_card(colors, cx),
            Dialog::Download(form) => self.download_card(form, window, colors, cx),
            Dialog::DownloadMore(more) => self.download_more_card(more, window, colors, cx),
            Dialog::ClosingDownloads => self.closing_downloads_card(colors, cx),
            Dialog::Site(form) => self.site_card(form, colors, cx),
            Dialog::RemoveSite(id) => self.remove_site_card(id, colors, cx),
            Dialog::ClearRecent => self.clear_recent_card(colors, cx),
            Dialog::Purge(question) => self.purge_card(question, colors, cx),
            Dialog::Disconnect(ask) => self.disconnect_card(ask, colors, cx),
            Dialog::Ask(form) => self.ask_card(form, colors, cx),
            Dialog::Identity { site, message } => self.identity_card(site, message, colors, cx),
            Dialog::ClosingRemote => self.closing_remote_card(colors, cx),
            Dialog::Net(dialog) => self.net_card(dialog, colors, cx),
            Dialog::RemoteName(form) => self.name_card(form, colors, cx),
            Dialog::Fetch(fetch) => self.fetch_card(fetch, colors, cx),
            Dialog::Hash(form) => self.hash_card(form, colors, cx),
            Dialog::Tool(tool) => self.tool_card(tool, window, colors, cx),
            Dialog::Holders(form) => self.holders_card(form, colors, cx),
            Dialog::Password(form) => self.password_card(form, colors, cx),
            Dialog::AiPassword(form) => self.ai_password_card(form, colors, cx),
            Dialog::Large(form) => self.large_card(form, colors, cx),
            Dialog::JobAsk(ask) => self.job_ask_card(ask, colors, cx),
            Dialog::AiConfirm(card) => self.ai_confirm_card(card, colors, cx),
            Dialog::AiAsk(ask) => self.ai_ask_card(ask, colors, cx),
            Dialog::AiPlan(ask) => self.plan_card(ask, colors, cx),
            Dialog::Where(form) => self.where_card(form, colors, cx),
            Dialog::Pack(form) => self.pack_card(form, colors, cx),
            Dialog::Browse(form) => self.browse_card(form, window, colors, cx),
            Dialog::Quick(form) => self.quick_card(form, window, colors, cx),
        };
        Some(
            div()
                .key_context(OVERLAY)
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .bg(black().opacity(0.4))
                .on_action(cx.listener(|m, _: &DismissOverlay, w, cx| m.cancel_dialog(w, cx)))
                // 永久刪除：剛跳出來時按 Enter 等於「取消」，跟下面 AI 的確認一樣。
                .when(purging, |this| {
                    this.on_key_down(cx.listener(|m, event: &KeyDownEvent, w, cx| {
                        if event.keystroke.key == "enter" && m.files.dialog_focus.is_focused(w) {
                            cx.stop_propagation();
                            m.cancel_dialog(w, cx);
                        }
                    }))
                })
                // AI 的確認視窗剛跳出來的那一下，點什麼都不算（按鍵在 `Main::new` 攔）。
                .capture_any_mouse_down(cx.listener(|m, _, w, cx| {
                    if m.ai_unarmed(cx) {
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                // 打字框裡的 Esc 也是取消。
                .on_action(cx.listener(|m, _: &input::Escape, w, cx| m.cancel_dialog(w, cx)))
                .child(content.id("dialog").test_support())
                // AI 要改遠端東西的確認：剛跳出來時按 Enter 等於「取消」。
                // Tab 移到某個按鈕上之後，Enter 按的是那個按鈕。
                .when(asks_for_ai, |this| {
                    this.on_key_down(cx.listener(|m, event: &KeyDownEvent, w, cx| {
                        if event.keystroke.key == "enter" && m.files.dialog_focus.is_focused(w) {
                            cx.stop_propagation();
                            m.cancel_dialog(w, cx);
                        }
                    }))
                })
                // Tab 只在視窗裡面走，不會跑到後面的畫面。
                .focus_trap("dialog-backdrop", &self.files.dialog_focus)
                .into_any_element(),
        )
    }

    /// 永久刪除、清空之前：幾個、多大、救不回來。主要按鈕是「取消」。
    fn purge_card(&self, ask: &PurgeAsk, colors: Palette, cx: &mut Context<Self>) -> Div {
        let count = ask.items.len();
        let (title, ok) = match ask.all {
            true => (
                fm_core::t!(app_list::overlay::empty_bin_title),
                fm_core::t!(app_list::overlay::empty_ok),
            ),
            false => (
                fm_core::t!(app_list::overlay::purge_title),
                fm_core::t!(app_list::overlay::purge_ok),
            ),
        };
        let what = match &ask.only {
            Some(name) => fm_core::t!(app_list::overlay::purge_one(name, &size_text(ask.bytes))),
            None => fm_core::t!(app_list::overlay::purge_many(count, &size_text(ask.bytes))),
        };
        card(title, colors)
            .child(div().id("purge-what").child(what).test_support())
            .child(fm_core::t!(app_list::overlay::no_way_back))
            .when_some(ask.missing.clone(), |this, why| {
                this.child(
                    div()
                        .id("purge-missing")
                        .text_color(colors.warning)
                        .child(fm_core::t!(app_list::overlay::missing_not_included(
                            &why.to_string()
                        )))
                        .test_support(),
                )
            })
            .child(
                buttons()
                    .child(
                        button("purge-ok", ok, false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.confirm_purge(w, cx)))
                            .test_support(),
                    )
                    .child(
                        button(
                            "dialog-cancel",
                            fm_core::t!(app_list::overlay::cancel),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                    ),
            )
    }

    fn confirm_card(&self, plan: &Plan, colors: Palette, cx: &mut Context<Self>) -> Div {
        let title = if plan.blocked.is_empty() {
            fm_core::t!(app_list::overlay::look_first)
        } else {
            fm_core::t!(app_list::overlay::some_blocked)
        };
        let mut body = scrolling("confirm-list");
        for blocked in &plan.blocked {
            let why = error_text(&blocked.error);
            let found = fileops::report_line(&plan.request, &blocked.path, why, false);
            let name = fileops::file_name(&found.path);
            let text = if name.is_empty() {
                found.text
            } else {
                fm_core::t!(app_list::overlay::found(&name, &found.text))
            };
            body = body.child(div().flex_shrink_0().child(text));
        }
        for warning in &plan.warnings {
            body = body.child(
                div()
                    .flex_shrink_0()
                    .text_color(colors.warning)
                    .child(warning.clone()),
            );
        }
        // 解壓的 `ready` 是最上層的數目，說出來會讓人以為只解那幾個檔。
        let extract = matches!(plan.request, Request::Extract(_));
        let question = if plan.blocked.is_empty() {
            fm_core::t!(app_list::overlay::continue_question).to_owned()
        } else if extract {
            fm_core::t!(app_list::overlay::extract_rest_question).to_owned()
        } else {
            fm_core::t!(app_list::overlay::rest_question(plan.ready))
        };
        card(title, colors)
            .child(body)
            .child(div().flex_shrink_0().child(question))
            .child(
                buttons()
                    .child(self.cancel_button(colors, cx))
                    .child(self.continue_button(colors, cx)),
            )
    }

    pub(super) fn cancel_button(
        &self,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        button(
            "dialog-cancel",
            fm_core::t!(app_list::overlay::cancel),
            false,
            colors,
        )
        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
        .test_support()
    }

    fn continue_button(&self, colors: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        button(
            "dialog-continue",
            fm_core::t!(app_list::overlay::continue_button),
            true,
            colors,
        )
        .on_click(cx.listener(|m, _, w, cx| m.confirm_dialog(w, cx)))
        .test_support()
    }

    fn conflict_card(
        &self,
        conflicts: &[Conflict],
        choices: &[Choice],
        scroll: &ScrollHandle,
        extract: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = conflicts.len();
        let all = [
            (
                "all-skip",
                fm_core::t!(app_list::overlay::skip),
                Choice::Skip,
            ),
            (
                "all-keep",
                fm_core::t!(app_list::overlay::keep_both),
                Choice::KeepBoth,
            ),
            (
                "all-replace",
                fm_core::t!(app_list::overlay::replace),
                Choice::Replace,
            ),
        ];
        let apply_all = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .text_size(px(SMALL))
            .child(fm_core::t!(app_list::overlay::apply_all))
            .children(all.map(|(id, label, choice)| {
                choice_button(id, label, false, true, colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.choose_conflict(None, choice, cx)))
                    .test_support()
            }));
        let at = if extract {
            ConflictAt::Extract
        } else {
            ConflictAt::Local
        };
        let list = scrolling("conflicts")
            .gap_0()
            .max_h(px(CONFLICT_ROW * 3.))
            .track_scroll(scroll)
            .children(conflicts.iter().enumerate().map(|(index, conflict)| {
                let picked = choices.get(index).copied().unwrap_or_default();
                conflict_row(index, conflict, picked, at, colors, cx)
            }));
        let list =
            Scrollbar::bind_scroll_parent(list, Rc::new(scroll.clone()), ScrollbarAxis::Vertical);
        card(
            fm_core::t!(app_list::overlay::conflicts_title(count)),
            colors,
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(SMALL))
                .text_color(colors.muted)
                .child(if extract {
                    fm_core::t!(app_list::overlay::replace_note_extract)
                } else {
                    fm_core::t!(app_list::overlay::replace_note)
                }),
        )
        .child(apply_all)
        .child(list)
        .child(
            buttons()
                .child(self.cancel_button(colors, cx))
                .child(self.continue_button(colors, cx)),
        )
    }

    fn extension_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        card(fm_core::t!(app_list::overlay::extension_title), colors)
            .child(fm_core::t!(app_list::overlay::extension_warning))
            .child(
                buttons()
                    .child(
                        button(
                            "extension-no",
                            fm_core::t!(app_list::overlay::extension_back),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.answer_extension(false, w, cx)))
                        .test_support(),
                    )
                    .child(
                        button(
                            "extension-yes",
                            fm_core::t!(app_list::overlay::extension_confirm),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.answer_extension(true, w, cx)))
                        .test_support(),
                    ),
            )
    }

    /// 「還有動作沒做完」那張卡的那一句，與主按鈕上的字。
    pub fn closing_words(&self) -> (String, &'static str) {
        // 只剩等你回答的問題時，沒有正在跑的工作，也算一個。
        let count = self.files.running.len().max(1);
        let (paused, queued) = self.waiting_jobs();
        // 沒有一件真的在跑：講清楚是停在哪裡。
        let message = match paused + queued {
            n if n > 0 && n == self.files.running.len() => {
                fm_core::t!(app_list::overlay::closing_unfinished(n, paused, queued))
            }
            _ => fm_core::t!(app_list::overlay::closing_count(count)),
        };
        // 按下去會繼續暫停的那幾件，字要說出來。
        let wait = match paused {
            0 => fm_core::t!(app_list::overlay::wait_close),
            _ => fm_core::t!(app_list::overlay::resume_close),
        };
        (message, wait)
    }

    fn closing_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        // 只剩等你回答的問題時，沒有正在跑的工作，也算一個。
        let stalled = self.has_stalled_job();
        let (message, wait) = self.closing_words();
        card(fm_core::t!(app_list::overlay::closing_title), colors)
            .child(message)
            .when(stalled, |this| {
                this.child(
                    div()
                        .text_color(colors.warning)
                        .child(fm_core::t!(app_list::overlay::stalled)),
                )
            })
            .child(
                buttons()
                    .when(stalled, |this| {
                        this.child(
                            button(
                                "close-now",
                                fm_core::t!(app_list::overlay::close_now),
                                false,
                                colors,
                            )
                            .on_click(cx.listener(|m, _, w, cx| m.close_now(w, cx)))
                            .test_support(),
                        )
                    })
                    .child(
                        button(
                            "close-cancel",
                            fm_core::t!(app_list::overlay::stay),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                    )
                    .child(
                        button(
                            "close-stop",
                            fm_core::t!(app_list::overlay::stop_close),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.close_when_done(true, w, cx)))
                        .test_support(),
                    )
                    .child(
                        button("close-wait", wait, true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.close_when_done(false, w, cx)))
                            .test_support(),
                    ),
            )
    }

    fn unfinished_card(&self, list: &[Unfinished], colors: Palette, cx: &mut Context<Self>) -> Div {
        const SHOWN: usize = 5;
        let mut body = scrolling("unfinished-list");
        for item in list {
            body = body.child(div().flex_shrink_0().child(fm_core::t!(
                app_list::overlay::unfinished_line(&local_time_text(item.started), &item.label)
            )));
            for (source, target) in item.items.iter().take(SHOWN) {
                let mut text = source.to_string_lossy().into_owned();
                if let Some(target) = target {
                    text = format!("{text} → {}", target.to_string_lossy());
                }
                body = body.child(
                    div()
                        .flex_shrink_0()
                        .pl(px(12.))
                        .text_size(px(SMALL))
                        .text_color(colors.muted)
                        .child(text),
                );
            }
            if item.items.len() > SHOWN {
                let more = fm_core::t!(app_list::overlay::more(item.items.len() - SHOWN));
                body = body.child(div().flex_shrink_0().pl(px(12.)).child(more));
            }
            for note in &item.notes {
                body = body.child(
                    div()
                        .flex_shrink_0()
                        .pl(px(12.))
                        .text_size(px(SMALL))
                        .text_color(colors.warning)
                        .child(note.clone()),
                );
            }
        }
        card(fm_core::t!(app_list::overlay::unfinished_title), colors)
            .child(fm_core::t!(app_list::overlay::unfinished_note))
            .child(body)
            .child(
                buttons().child(
                    button(
                        "unfinished-ok",
                        fm_core::t!(app_list::overlay::got_it),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.dismiss_unfinished(w, cx)))
                    .test_support(),
                ),
            )
    }
}

/// 衝突列上「這一個在哪個資料夾」。
fn from_line(
    name: &str,
    index: usize,
    label: &str,
    side: &Side,
    colors: Palette,
) -> impl IntoElement {
    let text = fm_core::t!(app_list::overlay::side_folder(
        label,
        &fileops::short_folder(&side.path)
    ));
    line(text)
        .id(SharedString::from(format!("{name}-folder-{index}")))
        .text_size(px(SMALL))
        .text_color(colors.muted)
        .test_support()
}

pub(super) fn conflict_row(
    index: usize,
    conflict: &Conflict,
    picked: Choice,
    at: ConflictAt,
    colors: Palette,
    cx: &mut Context<Main>,
) -> AnyElement {
    let folder = if conflict.existing.folder {
        fm_core::t!(app_list::overlay::folder_mark)
    } else {
        ""
    };
    let options = [
        ("skip", fm_core::t!(app_list::overlay::skip), Choice::Skip),
        (
            "keep",
            fm_core::t!(app_list::overlay::keep_both),
            Choice::KeepBoth,
        ),
        (
            "replace",
            fm_core::t!(app_list::overlay::replace),
            Choice::Replace,
        ),
    ];
    let note = match (&conflict.cannot_replace, picked) {
        (Some(why), _) => why.clone(),
        (None, Choice::Replace) if at == ConflictAt::Upload => {
            fm_core::t!(app_list::overlay::remote_old_gone).into()
        }
        (None, Choice::Replace) if conflict.existing.folder && at == ConflictAt::Extract => {
            fm_core::t!(app_list::overlay::same_names_replaced).into()
        }
        (None, Choice::Replace) if conflict.existing.folder => {
            fm_core::t!(app_list::overlay::folder_swapped).into()
        }
        (None, Choice::Replace) => fm_core::t!(app_list::overlay::old_to_bin).into(),
        _ => String::new(),
    };
    let small = |text: String| line(text).text_size(px(SMALL)).text_color(colors.muted);
    div()
        .w_full()
        .h(px(CONFLICT_ROW))
        .flex_shrink_0()
        .py(px(5.))
        .border_t_1()
        .border_color(colors.border)
        .child(line(format!(
            "{}{folder}",
            fileops::file_name(&conflict.existing.path)
        )))
        .child(small(fm_core::t!(app_list::overlay::incoming(&facts(
            &conflict.incoming
        )))))
        .child(from_line(
            "from",
            index,
            fm_core::t!(app_list::overlay::from),
            &conflict.incoming,
            colors,
        ))
        .child(small(fm_core::t!(app_list::overlay::existing(&facts(
            &conflict.existing
        )))))
        .child(from_line(
            "at",
            index,
            fm_core::t!(app_list::overlay::at),
            &conflict.existing,
            colors,
        ))
        .child(
            div()
                .pt(px(3.))
                .flex()
                .items_center()
                .gap(px(6.))
                .children(options.map(|(name, label, choice)| {
                    let enabled = choice != Choice::Replace || conflict.cannot_replace.is_none();
                    let id = SharedString::from(format!("{name}-{index}"));
                    choice_button(id, label, picked == choice, enabled, colors)
                        .on_click(cx.listener(move |m, _, _, cx| {
                            if matches!(at, ConflictAt::Local | ConflictAt::Extract) {
                                m.choose_conflict(Some(index), choice, cx)
                            } else {
                                m.choose_net_conflict(Some(index), choice, cx)
                            }
                        }))
                        .a11y_disabled(!enabled)
                        .test_support()
                }))
                .child(small(note).flex_1().text_color(colors.warning)),
        )
        .into_any_element()
}
