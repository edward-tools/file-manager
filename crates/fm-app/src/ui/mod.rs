//! 視窗版面與指令接線。

mod about;
mod activity;
mod ai_ask;
mod archive;
mod chrome;
mod custom;
mod dialogs;
mod downloads;
mod downloads_more;
mod edit;
mod marks;
mod net;
mod overlay;
mod pane;
mod panels;
mod plan;
mod popup;
mod preview;
mod quick;
mod search_bar;
mod settings;
mod shelf;
mod sidebar;
mod toolbox;
mod tools;

use std::time::Instant;

use fm_core::columns::Column;
use fm_core::drag::Action;
use fm_core::settings::Columns;
use gpui_kit::assets::IconName;
use gpui_kit::component::input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconNamed};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::keys::*;
use crate::main_view::drag::DragView;
use crate::main_view::{Main, PREVIEW_EDGE, SIDEBAR_EDGE, SearchScope};
use crate::theme::{self, Palette, SMALL, TEXT, UI_FONT};

/// 檔案清單最少的高度：欄名加三列。
const LIST_MIN: f32 = 104.;

pub use activity::{JobWords, job_status};
pub use downloads::{download_buttons, web_page_help};
pub use net::transfer_status;
pub(crate) use pane::{GRID_PAD, SCROLLBAR, cell_height, cell_width, fit_middle};
pub use panels::Panel;

pub(crate) fn icon(name: impl IconNamed, pixels: f32, color: Hsla) -> Icon {
    Icon::new(name)
        .size(px(pixels))
        .text_color(color)
        .flex_shrink_0()
}

/// 不搶焦點的小圖示按鈕。
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    name: impl IconNamed,
    tip: impl Into<SharedString>,
    enabled: bool,
    pressed: bool,
    colors: Palette,
) -> Stateful<Div> {
    let color = match (enabled, pressed) {
        (false, _) => colors.disabled,
        (true, true) => colors.accent,
        (true, false) => colors.text,
    };
    let tip: SharedString = tip.into();
    div()
        .id(id)
        .size(px(30.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::ITEM_RADIUS))
        .when(enabled, |this| {
            this.hover(|s| s.bg(colors.hover))
                .active(|s| s.bg(colors.pressed))
        })
        .when(pressed, |this| this.bg(colors.selected))
        .when(colors.high_contrast, |this| {
            this.border_1().border_color(if pressed {
                colors.outline_on
            } else {
                colors.outline
            })
        })
        // 空字串＝不要提示框（呼叫端自己掛，或這時不該有）。
        .when(!tip.is_empty(), |this| {
            this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .child(icon(name, 16., color))
}

/// 讓按鈕 Tab 走得到、Enter 或空白鍵按得下。用滑鼠按不把焦點帶走，清單照樣收得到按鍵。
pub(crate) fn tabbable(button: Stateful<Div>, colors: Palette) -> Stateful<Div> {
    button
        .key_context(crate::keys::BUTTON)
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(colors.text))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// 文字按鈕（重試、分段切換）。
pub(crate) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pressed: bool,
    colors: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(10.))
        .h(px(24.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .rounded(px(6.))
        .text_size(px(SMALL))
        .border_1()
        .border_color(if pressed {
            colors.outline_on
        } else {
            colors.outline
        })
        .when(pressed, |this| this.bg(colors.selected))
        .when(!pressed, |this| {
            this.bg(colors.field)
                .hover(|s| s.bg(colors.hover))
                .active(|s| s.bg(colors.pressed))
        })
        .child(label.into())
}

/// 進度條。
pub(crate) fn progress_bar(width: f32, fraction: Option<f32>, colors: Palette) -> Div {
    div()
        .w(px(width))
        .h(px(6.))
        .flex_shrink_0()
        .rounded(px(3.))
        .bg(colors.pressed)
        .when_some(fraction, |this, fraction| {
            this.child(
                div()
                    .h_full()
                    .w(px(width * fraction.clamp(0., 1.)))
                    .rounded(px(3.))
                    .bg(colors.accent),
            )
        })
}

/// 側欄的一列：作用中的是一塊圓角底加左邊 3 px 色條。
pub(crate) fn side_row(id: impl Into<ElementId>, selected: bool, colors: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .h(px(32.))
        .mx(px(10.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(theme::ITEM_RADIUS))
        .when(selected, |this| {
            this.bg(colors.pill)
                .shadow_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(3.))
                        .rounded(px(2.))
                        .bg(colors.accent),
                )
        })
        .when(!selected, |this| {
            this.hover(|s| s.bg(colors.hover))
                .active(|s| s.bg(colors.pressed))
        })
}

/// 側欄的小標題。
pub(crate) fn side_header(title: &'static str, colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(20.))
        .pt(px(12.))
        .pb(px(4.))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.muted)
        .child(title)
}

/// 滑鼠停在上面的說明。
pub(crate) fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

pub(crate) fn line(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.into())
}

/// 整行的提醒，字多會換行，按「知道了」才收掉。
fn warning_bar(text: SharedString, colors: Palette, cx: &mut Context<Main>) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_2()
        .px(px(10.))
        .py(px(4.))
        .border_b_1()
        .border_color(colors.warning)
        .text_size(px(SMALL))
        .child(icon(IconName::TriangleAlert, 14., colors.warning))
        .child(div().flex_1().min_w_0().child(text))
        .child(
            text_button(
                "warning-ok",
                fm_core::t!(app_list::common::got_it),
                false,
                colors,
            )
            .test_support()
            .on_click(cx.listener(|m, _, _, cx| {
                m.warning = None;
                cx.notify();
            })),
        )
}

/// 跟著游標的那句話。
fn drag_label(view: DragView, colors: Palette) -> Deferred {
    let at = view.at + point(px(14.), px(18.));
    let (symbol, tint) = match view.allowed {
        Some(Action::Move) => (IconName::ArrowRight, colors.accent),
        Some(Action::Copy) => (IconName::Plus, colors.accent),
        None => (IconName::Files, colors.muted),
    };
    deferred(
        anchored().position(at).snap_to_window().child(
            div()
                .id("drag-label")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(tint)
                .bg(colors.chrome)
                .text_size(px(SMALL))
                .font_family(UI_FONT)
                .text_color(colors.text)
                .child(icon(symbol, 13., tint))
                .child(view.text)
                .test_support(),
        ),
    )
}

/// 掛上所有指令。
fn actions(root: Div, cx: &mut Context<Main>) -> Div {
    // 右鍵選單開著時按整個視窗的快速鍵：先關選單，不留下沒有焦點的選單。
    root.on_action(cx.listener(|m, _: &NewTab, w, cx| m.new_tab(w, cx)))
        .on_action(cx.listener(|m, _: &CloseTab, w, cx| {
            m.close_tab(m.ws.active_index(), w, cx);
        }))
        .on_action(cx.listener(|m, _: &ReopenTab, w, cx| m.reopen_tab(w, cx)))
        .on_action(cx.listener(|m, _: &QuickGo, w, cx| m.open_quick(w, cx)))
        .on_action(cx.listener(|m, _: &CommandPalette, w, cx| m.open_palette(w, cx)))
        .on_action(cx.listener(|m, _: &NextTab, w, cx| m.cycle_tab(1, w, cx)))
        .on_action(cx.listener(|m, _: &PreviousTab, w, cx| m.cycle_tab(-1, w, cx)))
        // 有對話框時，整個視窗的快速鍵也不作用，焦點不可以跑到後面。
        .on_action(cx.listener(|m, _: &OpenManual, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.open_manual(cx);
            }
        }))
        .on_action(cx.listener(|m, _: &ToggleDual, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.toggle_dual(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &ToggleSync, _, cx| {
            if m.files.dialog.is_none() {
                m.toggle_sync(cx);
            }
        }))
        .on_action(cx.listener(|m, _: &EditAddress, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.edit_address(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &FocusFilter, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.focus_filter(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &FocusSearch, w, cx| {
            m.close_menu(w, cx);
            m.focus_computer_search(w, cx);
        }))
        .on_action(cx.listener(|m, _: &ToggleHidden, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.toggle_hidden(cx);
            }
        }))
        .on_action(cx.listener(|m, to: &GoToTab, w, cx| m.go_to_tab(to.0, w, cx)))
        .on_action(cx.listener(|m, _: &OpenNewWindow, w, cx| {
            if m.files.dialog.is_none() {
                m.close_menu(w, cx);
                m.new_window_here(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &ShowProperties, w, cx| {
            if m.list_focused(w) {
                m.properties_here(cx);
            }
        }))
        .on_action(cx.listener(|m, _: &OpenContextMenu, w, cx| {
            if m.list_focused(w) {
                m.keyboard_menu(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &Refresh, window, cx| m.refresh(window, cx)))
        .on_action(cx.listener(|m, _: &GoBack, w, cx| m.go_back(w, cx)))
        .on_action(cx.listener(|m, _: &FocusSidebar, w, cx| {
            if m.files.dialog.is_some() || m.files.menu.is_some() {
                return;
            }
            let id = m.active_id();
            // 有搜尋列或「最近」列的時候，Shift+Tab 照舊往前走按鈕。
            if m.showing_results(id) || m.in_recent(id) {
                w.focus_prev(cx);
            } else {
                m.focus_sidebar(w, cx);
            }
        }))
        .on_action(cx.listener(|m, _: &GoForward, w, cx| m.go_forward(w, cx)))
        .on_action(cx.listener(|m, _: &LeaveButton, w, cx| m.focus_pane(w, cx)))
        .on_action(cx.listener(|m, _: &GoUp, w, cx| m.go_up(w, cx)))
        .on_action(cx.listener(|m, _: &CopyPath, _, cx| m.copy_path(cx)))
        .on_action(cx.listener(|m, _: &OpenItem, w, cx| m.open_cursor(w, cx)))
        .on_action(cx.listener(|m, _: &OpenInNewTab, _, cx| m.open_cursor_in_new_tab(cx)))
        .on_action(cx.listener(|m, _: &TogglePreview, w, cx| {
            // 打字找檔名打到一半的空白是檔名的一部分。
            if m.list_focused(w) && m.typing(cx) {
                return m.type_to_find(" ", cx);
            }
            let fits = m.sides(w).fits;
            m.toggle_preview_panel(fits, cx);
        }))
        .on_action(cx.listener(|m, _: &CancelList, w, cx| m.cancel_list(w, cx)))
        .on_action(cx.listener(|m, _: &SelectAll, _, cx| m.select_all(cx)))
        .on_action(cx.listener(|m, _: &InvertSelection, _, cx| m.invert_selection(cx)))
        .on_action(cx.listener(|m, _: &SelectSameType, _, cx| m.select_same_type(cx)))
        .on_action(cx.listener(|m, _: &CursorUp, _, cx| m.move_cursor(-m.steps().0, false, cx)))
        .on_action(cx.listener(|m, _: &CursorDown, _, cx| m.move_cursor(m.steps().0, false, cx)))
        .on_action(cx.listener(|m, _: &CursorLeft, _, cx| m.move_sideways(-1, false, cx)))
        .on_action(cx.listener(|m, _: &CursorRight, _, cx| m.move_sideways(1, false, cx)))
        .on_action(cx.listener(|m, _: &CursorHome, _, cx| m.move_cursor(isize::MIN, false, cx)))
        .on_action(cx.listener(|m, _: &CursorEnd, _, cx| m.move_cursor(isize::MAX, false, cx)))
        .on_action(cx.listener(|m, _: &PageUp, _, cx| m.move_cursor(-m.steps().1, false, cx)))
        .on_action(cx.listener(|m, _: &PageDown, _, cx| m.move_cursor(m.steps().1, false, cx)))
        .on_action(cx.listener(|m, _: &ExtendUp, _, cx| m.move_cursor(-m.steps().0, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendDown, _, cx| m.move_cursor(m.steps().0, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendLeft, _, cx| m.move_sideways(-1, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendRight, _, cx| m.move_sideways(1, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendHome, _, cx| m.move_cursor(isize::MIN, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendEnd, _, cx| m.move_cursor(isize::MAX, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendPageUp, _, cx| m.move_cursor(-m.steps().1, true, cx)))
        .on_action(cx.listener(|m, _: &ExtendPageDown, _, cx| m.move_cursor(m.steps().1, true, cx)))
        .map(|root| file_actions(root, cx))
        // 輸入框自己沒吃掉的 Esc：回到清單。
        .on_action(cx.listener(|m, _: &input::Escape, w, cx| {
            if m.address_editing {
                m.address_editing = false;
            } else if m.search_scope(m.active_id()) != SearchScope::Folder {
                m.leave_search(m.active_id(), cx);
                m.sync_filter_input(w, cx);
            } else {
                m.filter.update(cx, |input, cx| input.set_value("", w, cx));
                m.apply_filter("", cx);
            }
            m.focus_pane(w, cx);
        }))
}

/// 改檔案的指令。只在鍵盤焦點就在清單上時作用，輸入框裡的按鍵不算。
fn file_actions(root: Div, cx: &mut Context<Main>) -> Div {
    root.on_action(cx.listener(|m, _: &FileCopy, w, cx| {
        if m.list_focused(w) {
            m.copy_selection(false, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileCut, w, cx| {
        if m.list_focused(w) {
            m.copy_selection(true, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FilePaste, w, cx| {
        if m.list_focused(w) {
            m.paste(w, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileUndo, w, cx| {
        if m.list_focused(w) {
            m.undo_last(w, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileRename, w, cx| {
        if m.list_focused(w) {
            m.rename_selection(w, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileDelete, w, cx| {
        if m.list_focused(w) {
            m.recycle_selection(w, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileDeleteForever, w, cx| {
        if m.list_focused(w) {
            m.refuse_permanent_delete(w, cx);
        }
    }))
    .on_action(cx.listener(|m, _: &FileNewFolder, w, cx| {
        if m.list_focused(w) {
            m.new_folder(w, cx);
        }
    }))
}

impl Main {
    pub fn list_focused(&self, window: &Window) -> bool {
        self.panes
            .get(&self.active_id())
            .is_some_and(|ui| ui.focus.is_focused(window))
    }

    /// 滑鼠：側鍵導覽、拖曳欄寬。
    fn pointer(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|m, _, w, cx| m.go_back(w, cx)),
        )
        .on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|m, _, w, cx| m.go_forward(w, cx)),
        )
        .on_mouse_move(cx.listener(|m, event: &MouseMoveEvent, window, cx| {
            let Some(resizing) = m.resizing else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                m.resizing = None;
                m.save_soon(cx);
                return;
            }
            let moved = f32::from(event.position.x - resizing.start_x);
            if matches!(resizing.column, SIDEBAR_EDGE | PREVIEW_EDGE) {
                m.drag_edge(resizing.column, resizing.start_width, moved, window);
                cx.notify();
                return;
            }
            // 把手在欄的左緣：往右拉欄變窄。
            let width = Columns::clamp(resizing.start_width - moved);
            m.set_column_width(Column::ALL[resizing.column - 1], width);
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|m, _, _, cx| {
                if let Some(done) = m.resizing.take() {
                    if done.column <= Column::ALL.len() {
                        m.remember_view();
                    }
                    m.save_soon(cx);
                }
            }),
        )
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        self.probe.borrow_mut().render_started = Some(started);
        self.leave_folders(cx);
        self.sync_tree(cx);
        self.follow_step(window, cx);
        self.images.next_frame(window, cx);
        self.forget_typing_elsewhere(window);
        self.rename_new_folder(window, cx);
        self.check_rename(window, cx);
        // 改名框這一格有畫到才會再記下位置。
        self.files.rename_box.set(Bounds::default());
        // 對話框或選單跳出來就不拖了。
        if self.files.dialog.is_some() || self.files.menu.is_some() {
            self.drag = None;
            self.marquee = None;
        }
        // 游標旁那句話要在清掉上一格的範圍之前算好（畫的時候會重新登記）。
        let drag_view = self.drag_view(window);
        self.drop_zones.borrow_mut().clear();
        self.tab_bounds.borrow_mut().clear();
        self.springs.borrow_mut().clear();
        // 拖曳沒了而且沒放成：回到原本的資料夾。
        if self.drag.is_none() && self.spring_back.pending() {
            cx.defer_in(window, |m, w, cx| m.spring_return(w, cx));
        }
        self.cursor_bounds.set(Bounds::default());
        let colors = theme::palette(cx);
        let probe = self.probe.clone();
        let this = cx.weak_entity();

        // 下面的下載面板、暫存籃再多，清單也留得到欄名與幾列。
        let mut body = div()
            .flex_1()
            .min_h(px(LIST_MIN))
            .flex()
            .child(self.panes_area(colors, window, cx));
        let sides = self.sides(window);
        self.preview_folds(!sides.fits, cx);
        if self.preview_open && sides.fits {
            // 把手放在最後面，才蓋得住清單的捲軸邊。
            body = body
                .relative()
                .child(self.preview_panel(colors, window, cx))
                .child(self.edge_handle(PREVIEW_EDGE, sides.preview - 4., cx));
        }

        let root = div()
            .key_context(APP)
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI_FONT)
            .text_size(px(TEXT))
            .line_height(px(18.))
            .bg(colors.window)
            .text_color(colors.text)
            .when(self.resizing.is_some(), |this| this.cursor_col_resize())
            // 拖曳中按下或放開 Ctrl、Shift，那句話要立刻跟著換。
            .on_modifiers_changed(cx.listener(|m, _, _, cx| {
                if m.dragging() {
                    cx.notify();
                }
            }));
        let root = self.pointer(actions(root, cx), cx);
        // 窄視窗的工具列橫跨整個視窗。
        let toolbar = self.toolbar(colors, window, cx).into_any_element();
        let (over, inside) = match chrome::stacked(window) {
            true => (Some(toolbar), None),
            false => (None, Some(toolbar)),
        };
        let warning = self
            .warning
            .clone()
            .map(|text| warning_bar(text, colors, cx));
        // 矮視窗放不下時下方面板各收成一行。
        let fold = self.fold_panels(window);
        let activity = self.activity(fold, colors, cx);
        let menu = self.menu_layer(colors, window, cx);
        // 對話框或選單跳出來，浮動清單就收起來。
        if self.files.dialog.is_some() || self.files.menu.is_some() {
            self.popup = None;
        }
        let popup = self.popup_layer(colors, window, cx);
        let dialog = self.dialog_layer(colors, window, cx);
        let downloads = self.download_panel(fold, colors, window, cx);
        let transfers = match fold.closed(panels::Panel::Transfers) {
            true => self
                .has_transfers()
                .then(|| self.panel_line(panels::Panel::Transfers, colors, cx))
                .into_iter()
                .collect(),
            false => self.transfers(fold.cap(panels::Panel::Transfers), colors, cx),
        };
        let shelf = match fold.closed(panels::Panel::Shelf) {
            true => (!self.shelf.items.is_empty())
                .then(|| self.panel_line(panels::Panel::Shelf, colors, cx)),
            false => self.shelf_bar(colors, cx),
        };
        root.relative()
            .child(self.title_bar(colors, window, cx))
            .children(over)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .child(self.sidebar(colors, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .mr(px(theme::CARD_GAP))
                            .mb(px(theme::CARD_GAP))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded(px(theme::CARD_RADIUS))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.card)
                            .children(inside)
                            .children(warning)
                            .child(body)
                            .children(activity)
                            .children(downloads)
                            .children(transfers)
                            .children(shelf)
                            .child(self.status_bar(colors, window, cx)),
                    )
                    .child(self.edge_handle(SIDEBAR_EDGE, sides.sidebar - 3., cx)),
            )
            .children(popup)
            .children(menu)
            .children(dialog)
            .children(drag_view.map(|view| drag_label(view, colors)))
            // 放最後：它畫的時候前面的元素都畫完了。
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
                        let _ = this.update(cx, |main, cx| {
                            main.paint_marquee(colors.accent, window, cx);
                            main.paint_drag(colors.accent, window, cx)
                        });
                        let mut probe = probe.borrow_mut();
                        if probe.enabled {
                            let now = Instant::now();
                            if let Some(start) = probe.render_started {
                                probe.render_ms = (now - start).as_secs_f64() * 1000.0;
                            }
                            probe.painted = Some(now);
                            probe.paint_count += 1;
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}
