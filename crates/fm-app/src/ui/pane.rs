//! 清單欄：詳細與縮圖兩種虛擬清單，以及載入中、空的、失敗的畫面。

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use fm_core::api::{Entry, EntryKind, ErrorKind, IconKey};
use fm_core::drag::DropPlace;
use fm_core::format::{error_text, size_text};
use fm_core::listing::{Listing, SortColumn};
use fm_core::pane::{LoadState, ViewMode};
use fm_core::preview;
use fm_core::settings::Columns;
use fm_core::tools::GitMark;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{self, Input};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod grouped;

use super::activity::see_who;
use super::marks::{NameMarks, shown_name};
use super::{icon, line, text_button};
use crate::art::{self, Art};
use crate::images::ImageKey;
use crate::keys::{EDITING, LIST};
use crate::main_view::drag::OnRelease;
use crate::main_view::spring::{Spring, spring_zone};
use crate::main_view::{Main, Resizing, local_time_text};
use crate::theme::{self, Palette, SMALL, TEXT, UI_FONT};

const HEADER_HEIGHT: f32 = 32.;
/// 名稱欄至少留這麼寬，不夠就先藏類型、再藏日期、最後藏大小。
const NAME_MIN: f32 = 190.;
const CELL_PADDING: f32 = 24.;
pub(crate) const SCROLLBAR: f32 = 12.;
/// 縮圖每一行左邊空多少。
pub(crate) const GRID_PAD: f32 = 2.;
/// 搜尋結果的「位置」欄。
const FOLDER_MIN: f32 = 150.;
const FOLDER_MAX: f32 = 460.;

pub(crate) fn cell_height(thumb: u32) -> f32 {
    thumb as f32 + 52.
}

pub(crate) fn cell_width(thumb: u32) -> f32 {
    thumb as f32 + CELL_PADDING
}

/// 每個檔案圖示不同的類型。
const OWN_ICON: &[&str] = &["exe", "lnk", "ico", "url", "scr", "cpl", "msc"];

/// 取這個檔案自己的圖示。遠端、只在雲端、連結的不取。
fn own_icon_key(entry: &Entry) -> Option<IconKey> {
    let own = entry.kind == EntryKind::File
        && !entry.flags.link
        && !entry.flags.cloud_only
        && entry.remote.is_none()
        && !fm_core::site::is_key(&entry.location)
        && OWN_ICON.contains(&preview::extension(Path::new(&entry.name)).as_str());
    own.then(|| IconKey::File {
        path: entry.location.clone(),
        modified: entry.modified,
    })
}

/// 要跟系統要圖示的項目：程式、不認得的類型、可能自訂了圖示的資料夾。
/// 其他的畫自己的彩色圖示。
fn icon_key(entry: &Entry) -> Option<IconKey> {
    match entry.kind {
        EntryKind::Drive | EntryKind::Share => None,
        EntryKind::Folder => {
            let flags = entry.flags;
            let custom = (flags.read_only || flags.system)
                && !flags.link
                && !flags.cloud_only
                && entry.remote.is_none();
            custom.then(|| IconKey::CustomFolder(entry.location.clone()))
        }
        EntryKind::File => matches!(Art::of(entry), Art::Program | Art::File)
            .then(|| IconKey::Extension(preview::extension(Path::new(&entry.name)))),
    }
}

fn wants_thumbnail(entry: &Entry) -> bool {
    entry.kind == EntryKind::File
        && !entry.flags.cloud_only
        && !fm_core::site::is_key(&entry.location)
        && !matches!(
            preview::extension(Path::new(&entry.name)).as_str(),
            "lnk" | "url"
        )
}

/// 詳細檢視這次顯示哪些欄、各多寬（0＝藏起來）。
#[derive(Clone, Copy)]
struct Widths {
    /// 搜尋結果：`kind` 欄放位置（所在資料夾）。
    results: bool,
    modified: f32,
    kind: f32,
    size: f32,
}

#[derive(Clone, Copy)]
struct Look {
    pane: u64,
    index: usize,
    active: bool,
    colors: Palette,
}

/// 看不見的一層：清單有焦點時向系統登記可以打字。
fn typing_target(focus: FocusHandle, main: Entity<Main>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |area, _, window, cx| {
            window.handle_input(&focus, ElementInputHandler::new(area, main.clone()), cx);
        },
    )
    .absolute()
    .size_full()
}

/// 輸入法正在組的字。
fn composing_note(text: &str, colors: Palette) -> Deferred {
    let note = div()
        .id("composing-note")
        .absolute()
        .left(px(12.))
        .bottom(px(8.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(colors.accent)
        .bg(colors.chrome)
        .text_size(px(SMALL))
        .child(SharedString::from(fm_core::t!(app_list::pane::find_name(
            text
        ))));
    deferred(note.test_support())
}

/// 清單上的 Git 標記。
fn git_badge(mark: GitMark, pane: u64, row: usize, colors: Palette) -> impl IntoElement {
    let tint = match mark {
        GitMark::Added => colors.accent,
        GitMark::Untracked => colors.muted,
        GitMark::Changed | GitMark::Inside => colors.warning,
    };
    div()
        .id(SharedString::from(format!("git-{pane}-{row}")))
        .flex_shrink_0()
        .px(px(4.))
        .text_size(px(SMALL))
        .text_color(tint)
        .child(mark.label())
        .test_support()
}

/// 約略照寬度省略中間（中文算兩個半形字）。
pub(crate) fn fit_middle(text: &str, width: f32) -> String {
    let cost = |c: char| if c.is_ascii() { 1 } else { 2 };
    let budget = (width / 6.6).max(8.) as usize;
    if text.chars().map(cost).sum::<usize>() <= budget {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut used = 0;
    let head: String = chars
        .iter()
        .take_while(|&&c| {
            used += cost(c);
            used <= budget / 4
        })
        .collect();
    let mut used = head.chars().map(cost).sum::<usize>() + 2;
    let tail = chars
        .iter()
        .rev()
        .take_while(|&&c| {
            used += cost(c);
            used <= budget
        })
        .count();
    let tail: String = chars[chars.len() - tail..].iter().collect();
    format!("{head}…{tail}")
}

impl Main {
    pub(super) fn panes_area(
        &mut self,
        colors: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.ws.tab();
        let (dual, active) = (tab.dual, tab.active);
        let shown: Vec<usize> = if dual { vec![0, 1] } else { vec![active] };
        let mut area = div().flex_1().min_w_0().flex();
        for index in shown {
            let pane = self.one_pane(index, colors, window, cx);
            let pane = pane.when(dual && index == 1, |this| {
                this.border_l_1().border_color(colors.border)
            });
            area = area.child(pane.test_support());
        }
        area
    }

    fn one_pane(
        &mut self,
        index: usize,
        colors: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tab = self.ws.tab();
        let (dual, active) = (tab.dual, tab.active == index);
        let pane = &tab.panes[index];
        let id = pane.id;
        self.ensure_pane_ui(id, cx);
        let focus = self.panes[&id].focus.clone();
        // 有搜尋列或「最近」列時，清單也排進 Tab 順序，走到那些按鈕後走得回來。
        let list_stop = active
            && self.files.dialog.is_none()
            && self.files.menu.is_none()
            && (self.finder.results.contains_key(&id) || self.in_recent(id));
        let look = Look {
            pane: id,
            index,
            active,
            colors,
        };

        let renaming = self.files.rename.as_ref().is_some_and(|r| r.pane == id)
            && self.rename_input.focus_handle(cx).is_focused(window);
        // 放在最前面登記：之後的資料夾列蓋在它上面。
        let zone = self
            .dragging()
            .then(|| self.pane_place(index))
            .flatten()
            .map(|place| crate::main_view::drag::zone(&self.drop_zones, place));
        let mut column = div()
            .id(("pane", index))
            .key_context(if renaming { EDITING } else { LIST })
            .track_focus(&focus.clone().tab_stop(list_stop))
            .relative()
            .children(zone)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |m, event: &MouseDownEvent, window, cx| {
                // 點在改名框裡不可以把焦點搶走。
                if m.files.rename.is_some() && m.files.rename_box.get().contains(&event.position) {
                    return;
                }
                m.activate(index, window, cx);
                m.focus_pane(window, cx);
            }));

        if dual {
            let pane = &self.ws.tab().panes[index];
            column = column.child(
                div()
                    .relative()
                    .h(px(30.))
                    .flex_shrink_0()
                    .mx(px(theme::ROW_INSET))
                    .mt(px(6.))
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .rounded(px(theme::ROW_RADIUS))
                    .text_size(px(SMALL))
                    .bg(colors.field)
                    .when(active, |this| {
                        this.bg(colors.selected)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(px(7.))
                                    .bottom(px(7.))
                                    .w(px(3.))
                                    .rounded(px(2.))
                                    .bg(colors.accent),
                            )
                    })
                    .when(!active, |this| this.text_color(colors.muted))
                    .child(line(self.header_of(&pane.location))),
            );
        }

        let pane = &self.ws.tab().panes[index];
        if pane.is_partial()
            && let LoadState::Failed(error) = &pane.state
        {
            let offline = self.is_offline(id);
            let (head, again) = if offline {
                (
                    fm_core::t!(app_list::pane::offline),
                    fm_core::t!(app_list::pane::reconnect),
                )
            } else {
                (
                    fm_core::t!(app_list::pane::incomplete),
                    fm_core::t!(app_list::pane::retry),
                )
            };
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(colors.warning)
                    .text_size(px(SMALL))
                    .child(icon(IconName::TriangleAlert, 14., colors.warning))
                    .child(
                        line(fm_core::t!(app_list::pane::banner(
                            head,
                            &error_text(error)
                        )))
                        .flex_1(),
                    )
                    .child(
                        text_button(("retry-banner", index), again, false, colors)
                            .on_click(cx.listener(move |m, _, _, cx| m.connect(id, cx)))
                            .test_support(),
                    ),
            );
        }

        // 索引的進度只跟整台電腦的搜尋有關。
        if self
            .finder
            .results
            .get(&id)
            .is_some_and(|r| r.under.is_none())
            && let Some(note) = self.index_note()
        {
            column = column.child(
                div()
                    .id(("index-note", index))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(colors.border)
                    .bg(look.colors.chrome)
                    .text_size(px(SMALL))
                    .child(icon(IconName::Info, 14., colors.accent))
                    .child(div().flex_1().min_w_0().child(note))
                    .test_support(),
            );
        }

        column = column.children(self.rename_alert(id, index, look.colors, cx));
        column = column.children(self.search_bar(id, index, look.colors, cx));
        column = column.children(self.recent_bar(id, index, look.colors, cx));
        column = column.children(self.bin_bar(id, index, look.colors, cx));

        // 清單有焦點時可以直接打字（含輸入法）找檔名。
        column = column.child(typing_target(focus, cx.entity()));
        if active && !self.type_ahead.composing.is_empty() {
            column = column.child(composing_note(&self.type_ahead.composing, colors));
        }

        let pane = &self.ws.tab().panes[index];
        // 整組都收合時沒有任何一列，但還是有東西可看。
        if pane.listing.is_empty() && pane.listing.groups().is_empty() {
            return column.child(self.empty_state(look, cx));
        }
        if !pane.listing.groups().is_empty() {
            return column.child(self.grouped(look, window, cx));
        }
        match pane.view {
            ViewMode::Details | ViewMode::Compact => column.child(self.details(look, cx)),
            ViewMode::Thumbnails => column.child(self.grid(look, window, cx)),
            ViewMode::List => column.child(self.columns(look, window, cx)),
        }
    }

    fn empty_state(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look {
            pane: id,
            index,
            colors,
            ..
        } = look;
        let pane = &self.ws.tab().panes[index];
        // 搜尋失敗的重試是重查，資料夾讀不到的重試是重新列出。
        let searching = self.showing_results(id);
        let mut retry = self
            .finder
            .results
            .get(&id)
            .is_some_and(|r| r.error.is_some());
        let recent = self.in_recent(id) && !self.finder.results.contains_key(&id);
        let found = self.finder.results.get(&id).map(|r| match &r.error {
            Some(error) => (
                IconName::TriangleAlert,
                fm_core::t!(app_list::pane::search_failed).to_owned(),
                Some(error.to_string()),
            ),
            None if r.pending => (
                IconName::Loader,
                fm_core::t!(app_list::pane::searching).to_owned(),
                None,
            ),
            None if r.under.as_ref().is_some_and(|u| u.stopped) => (
                IconName::SearchX,
                fm_core::t!(app_list::pane::search_stopped).to_owned(),
                None,
            ),
            None => (
                IconName::SearchX,
                fm_core::t!(app_list::pane::no_match_search(&r.text)),
                None,
            ),
        });
        let offline = self.is_offline(id);
        // 還原的遠端分頁不會自己連。
        let waiting = offline && matches!(pane.state, LoadState::Idle);
        let state = match found {
            Some(found) => found,
            None if recent => (
                IconName::Clock,
                fm_core::t!(app_list::pane::no_recent).into(),
                self.settings
                    .recent_off
                    .then(|| fm_core::t!(app_list::pane::recording_off).to_owned()),
            ),
            None if waiting => (
                IconName::Server,
                fm_core::t!(app_list::pane::not_connected).into(),
                Some(self.header_of(&pane.location)),
            ),
            None => match &pane.state {
                LoadState::Idle | LoadState::Loading => (
                    IconName::Loader,
                    fm_core::t!(app_list::pane::loading).into(),
                    None,
                ),
                LoadState::Slow => (
                    IconName::Hourglass,
                    fm_core::t!(app_list::pane::waiting).into(),
                    Some(self.header_of(&pane.location)),
                ),
                LoadState::Failed(error) => {
                    retry = true;
                    let (symbol, title) = match error.kind {
                        ErrorKind::Unreachable => {
                            (IconName::Unplug, fm_core::t!(app_list::pane::unreachable))
                        }
                        ErrorKind::AccessDenied => {
                            (IconName::Lock, fm_core::t!(app_list::pane::access_denied))
                        }
                        ErrorKind::NotFound => (
                            IconName::FileQuestionMark,
                            fm_core::t!(app_list::pane::not_found),
                        ),
                        ErrorKind::Busy => (
                            IconName::Hourglass,
                            fm_core::t!(app_list::pane::server_busy),
                        ),
                        _ => (
                            IconName::TriangleAlert,
                            fm_core::t!(app_list::pane::unreadable),
                        ),
                    };
                    (symbol, title.to_owned(), Some(error_text(error)))
                }
                LoadState::Done if pane.listing.total() == 0 => (
                    IconName::FolderOpen,
                    fm_core::t!(app_list::pane::folder_empty).into(),
                    None,
                ),
                LoadState::Done => (
                    IconName::SearchX,
                    fm_core::t!(app_list::pane::no_match_filter(pane.listing.filter())),
                    None,
                ),
            },
        };
        let (symbol, title, detail) = state;
        let mut body = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|m, event: &MouseDownEvent, w, cx| {
                    // 不讓清單在這次按下之後把焦點從選單拿回去。
                    w.prevent_default();
                    m.open_menu(event.position, None, w, cx)
                }),
            )
            .gap_2()
            .p_4()
            .child(icon(symbol, 36., colors.muted))
            .child(div().text_size(px(15.)).child(title));
        if let Some(detail) = detail {
            body = body.child(
                div()
                    .max_w_full()
                    .text_center()
                    .text_color(colors.muted)
                    .child(detail),
            );
        }
        if retry || waiting {
            let label = match (waiting, offline) {
                (true, _) => fm_core::t!(app_list::pane::click_connect),
                (false, true) => fm_core::t!(app_list::pane::reconnect),
                (false, false) => fm_core::t!(app_list::pane::retry),
            };
            body = body.child(
                text_button(("retry", index), label, false, colors)
                    .test_support()
                    .on_click(cx.listener(move |m, _, _, cx| {
                        if searching {
                            m.run_query(id, cx);
                        } else {
                            m.connect(id, cx);
                        }
                    })),
            );
        }
        body
    }

    fn widths(&self, pane: u64) -> Widths {
        let columns = self.settings.columns;
        let available = self
            .panes
            .get(&pane)
            .map_or(800., |ui| f32::from(ui.size.width));
        if self.showing_results(pane) {
            return self.result_widths(available);
        }
        let size = if available >= NAME_MIN + columns.size {
            columns.size
        } else {
            0.
        };
        let modified = if available >= NAME_MIN + columns.size + columns.modified {
            columns.modified
        } else {
            0.
        };
        let kind = if available >= NAME_MIN + columns.size + columns.modified + columns.kind {
            columns.kind
        } else {
            0.
        };
        Widths {
            results: false,
            modified,
            kind,
            size,
        }
    }

    /// 搜尋結果裡「在哪裡」比日期重要：先藏日期。
    fn result_widths(&self, available: f32) -> Widths {
        let columns = self.settings.columns;
        let fits = |width: f32| if available >= width { 1. } else { 0. };
        let size = columns.size * fits(NAME_MIN + columns.size);
        let modified =
            columns.modified * fits(NAME_MIN + columns.size + FOLDER_MIN + columns.modified);
        let spare = available - size - modified;
        let kind = (spare * 0.5)
            .clamp(FOLDER_MIN, FOLDER_MAX)
            .min(spare - NAME_MIN);
        Widths {
            results: true,
            modified,
            kind: if kind >= 100. { kind } else { 0. },
            size,
        }
    }

    /// 量清單區的大小：欄要藏哪些、縮圖一列幾格都靠它。
    fn measure(&self, pane: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            move |bounds, _, cx| {
                this.update(cx, |main, cx| {
                    if let Some(ui) = main.panes.get_mut(&pane) {
                        ui.area = bounds;
                    }
                    if let Some(ui) = main.panes.get_mut(&pane)
                        && ui.size != bounds.size
                    {
                        ui.size = bounds.size;
                        let entity = cx.entity_id();
                        cx.defer(move |cx| cx.notify(entity));
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    fn list_frame(&self, look: Look, list: impl IntoElement, cx: &mut Context<Self>) -> Div {
        let scroll = &self.panes[&look.pane].scroll;
        div()
            .relative()
            .flex_1()
            .min_h_0()
            // 點在列以外的空白處：取消選取；按住拉開是框選。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|m, event: &MouseDownEvent, _, cx| m.press_blank(event, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|m, event: &MouseDownEvent, window, cx| {
                    m.clear_selection(cx);
                    window.prevent_default();
                    m.open_menu(event.position, None, window, cx);
                }),
            )
            .child(self.measure(look.pane, cx))
            .child(list)
            .child({
                let bar = div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                let pane = &self.ws.tab().panes[look.index];
                if pane.view == ViewMode::List {
                    let handle = scroll.0.borrow().base_handle.clone();
                    bar.left_0()
                        .h(px(SCROLLBAR))
                        .child(Scrollbar::horizontal(&handle))
                } else if !pane.listing.groups().is_empty() {
                    // 分組不是虛擬清單，捲軸照內容本身的大小。
                    let handle = scroll.0.borrow().base_handle.clone();
                    bar.top_0()
                        .w(px(SCROLLBAR))
                        .child(Scrollbar::vertical(&handle))
                } else {
                    bar.top_0()
                        .w(px(SCROLLBAR))
                        .child(Scrollbar::vertical(scroll))
                }
            })
    }

    fn header(&self, look: Look, widths: Widths, cx: &mut Context<Self>) -> Div {
        let time_label = self.modified_label(look.pane);
        let Look { index, colors, .. } = look;
        let listing = &self.ws.tab().panes[index].listing;
        // 照相關度排的時候沒有箭頭。
        let sort = (!listing.is_ranked()).then(|| listing.sort());
        let mut header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .pl(px(theme::ROW_INSET + 1.))
            .pr(px(SCROLLBAR + 1.))
            .text_size(px(SMALL))
            .text_color(colors.muted);
        let mut columns = [
            (1, SortColumn::Modified, time_label, Some(widths.modified)),
            (
                2,
                SortColumn::Kind,
                fm_core::t!(app_list::pane::kind),
                Some(widths.kind),
            ),
        ];
        if widths.results {
            let place = self.kind_label(look.pane, true);
            columns = [(2, SortColumn::Kind, place, Some(widths.kind)), columns[0]];
        }
        let name = (0, SortColumn::Name, fm_core::t!(app_list::pane::name), None);
        let size = (
            3,
            SortColumn::Size,
            fm_core::t!(app_list::pane::size),
            Some(widths.size),
        );
        let columns = [name, columns[0], columns[1], size];
        for (position, column, label, width) in columns {
            if width == Some(0.) {
                continue;
            }
            // 位置欄的寬度是自動的，沒有把手。
            let resizable = !(widths.results && column == SortColumn::Kind);
            let arrow = sort.filter(|s| s.column == column).map(|sort| {
                let name = if sort.descending {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                };
                icon(name, 12., colors.accent)
            });
            let mut cell = div()
                .id(("sort", index * 10 + position))
                .test_support()
                .relative()
                .h_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .when(position == 0, |this| this.pl(px(9.)))
                .rounded(px(6.))
                .hover(|s| s.bg(colors.hover))
                .on_click(cx.listener(move |m, _, _, cx| m.sort_by(column, cx)))
                .child(line(label))
                .children(arrow);
            cell = match width {
                None => cell.flex_1().min_w_0(),
                Some(width) => cell
                    .w(px(width))
                    .flex_shrink_0()
                    .when(column == SortColumn::Size, |this| this.justify_end())
                    .children(resizable.then(|| {
                        div()
                            .id(("resize", index * 10 + position))
                            .test_support()
                            .absolute()
                            .left(px(-3.))
                            .top_0()
                            .bottom_0()
                            .w(px(6.))
                            .flex()
                            .justify_center()
                            .cursor_col_resize()
                            .occlude()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |m, event: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    if event.click_count == 2 {
                                        m.resizing = None;
                                        return m.fit_column(look.index, position, window, cx);
                                    }
                                    let columns = m.settings.columns;
                                    let start_width = match position {
                                        1 => columns.modified,
                                        2 => columns.kind,
                                        _ => columns.size,
                                    };
                                    m.resizing = Some(Resizing {
                                        column: position,
                                        start_x: event.position.x,
                                        start_width,
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(div().w(px(1.)).h(px(14.)).mt(px(9.)).bg(colors.border))
                    })),
            };
            header = header.child(cell);
        }
        header
    }

    /// 欄寬調成剛好放得下這一欄最寬的內容（仍在可調的範圍內）。
    fn fit_column(
        &mut self,
        index: usize,
        position: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let results = self.widths(self.ws.tab().panes[index].id).results;
        let listing = &self.ws.tab().panes[index].listing;
        let mut texts: Vec<SharedString> = (0..listing.len())
            .filter_map(|row| listing.entry(row))
            .filter_map(|entry| match position {
                1 => entry.modified.map(|at| local_time_text(at).into()),
                2 if !results => Some(SharedString::from(entry.type_name.to_string())),
                3 => entry.size.map(|size| size_text(size).into()),
                _ => None,
            })
            .collect();
        // 量寬度很花時間：只量字最多的那一些。
        texts.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
        texts.dedup();
        let widest = texts
            .iter()
            .take(40)
            .map(|t| text_width(t, SMALL, window))
            .fold(0., f32::max);
        // 欄名與排序箭頭也要放得下。
        let label = match position {
            1 => fm_core::t!(app_list::pane::date_modified),
            2 => fm_core::t!(app_list::pane::kind),
            _ => fm_core::t!(app_list::pane::size),
        };
        let header = text_width(label, SMALL, window) + 16.;
        let width = Columns::clamp(widest.max(header).ceil() + 20.);
        match position {
            1 => self.settings.columns.modified = width,
            2 => self.settings.columns.kind = width,
            _ => self.settings.columns.size = width,
        }
        self.save_soon(cx);
        cx.notify();
    }

    fn details(&mut self, look: Look, cx: &mut Context<Self>) -> Div {
        let widths = self.widths(look.pane);
        let count = self.ws.tab().panes[look.index].listing.len();
        let list = uniform_list(
            ("list", look.index),
            count,
            cx.processor(move |main, range: Range<usize>, window, cx| {
                main.detail_rows(look, widths, range, window, cx)
            }),
        )
        .size_full()
        .track_scroll(&self.panes[&look.pane].scroll);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.header(look, widths, cx))
            .child(self.list_frame(look, list, cx))
    }

    fn icon_image(
        &mut self,
        entry: &Entry,
        pixels: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<RenderImage>> {
        if let Some(key) = own_icon_key(entry)
            && let Some(image) = self.system_icon(key, pixels, window, cx)
        {
            return Some(image);
        }
        // 自己的圖示還沒到（或取不到）先放同類型的通用圖示。
        let key = icon_key(entry)?;
        self.system_icon(key, pixels, window, cx)
    }

    fn system_icon(
        &mut self,
        key: IconKey,
        pixels: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<RenderImage>> {
        let device = (pixels * window.scale_factor()).round() as u32;
        // 正在改名、搬移、刪除的檔案不重讀它自己的圖示。
        if let IconKey::File { path, .. } | IconKey::CustomFolder(path) = &key
            && self.is_held(path)
        {
            return self.images.cached(&ImageKey::Icon(key, device));
        }
        let backend = self.backend.clone();
        self.images.get(
            ImageKey::Icon(key.clone(), device),
            move || backend.icon(&key, device),
            cx,
        )
    }

    /// 程式與不認得的類型用系統的圖示，其他畫自己的彩色圖示。
    fn entry_icon(
        &mut self,
        entry: &Entry,
        pixels: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.icon_image(entry, pixels, window, cx) {
            Some(image) => img(image)
                .size(px(pixels))
                .flex_shrink_0()
                .into_any_element(),
            None => art::element(Art::of(entry), pixels, window),
        }
    }

    /// 列與縮圖格共用的底色與滑鼠行為。
    /// 滑鼠事件帶的是畫出這一列時的項目（完整路徑），清單之後重排也不會按到別的。
    fn item(&self, look: Look, row: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let Look {
            pane,
            index,
            active,
            colors,
        } = look;
        let listing = &self.ws.tab().panes[index].listing;
        let selected = listing.is_selected(row);
        let cursor = active && listing.is_cursor(row);
        let file = listing.entry(row).map(|e| e.location.clone());
        let file = Rc::new(file.unwrap_or_default());
        let (left, right, middle) = (file.clone(), file.clone(), file);
        let dragging = self.dragging();
        // 資料夾（含磁碟、共用）是可以放的地方；搜尋結果裡的不算。
        let zone = dragging
            .then(|| listing.entry(row))
            .flatten()
            .filter(|e| e.kind != EntryKind::File && !self.showing_results(pane))
            .and_then(|e| {
                let place = match &e.remote {
                    Some(target) => {
                        let site = self.remote_pane(pane)?;
                        let name = Some(e.display.to_string());
                        self.remote_place(&site, Some(target.path.clone()), name)
                    }
                    // 遠端讀不出名稱的那幾列不是本機資料夾。
                    None if fm_core::site::is_key(&e.location) => return None,
                    None => DropPlace::Folder {
                        path: e.location.clone(),
                        volume: e.id.map(|id| id.volume),
                        link: e.flags.link,
                    },
                };
                Some(crate::main_view::drag::zone(&self.drop_zones, place))
            });
        // 停在本機資料夾上一下就打開。
        let spring = dragging
            .then(|| listing.entry(row))
            .flatten()
            .filter(|e| e.kind != EntryKind::File && !self.showing_results(pane))
            .filter(|e| e.remote.is_none() && !fm_core::site::is_key(&e.location))
            .map(|e| {
                let spring = Spring {
                    side: Some(index),
                    folder: e.location.clone(),
                };
                spring_zone(&self.springs, spring)
            });
        let place = cursor.then(|| {
            let found = self.cursor_bounds.clone();
            canvas(move |area, _, _| found.set(area), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full()
        });
        div()
            .id(SharedString::from(format!("item-{index}-{row}")))
            .relative()
            .children(zone)
            .children(spring)
            .children(place)
            .border_1()
            .border_color(transparent_black())
            .rounded(px(theme::ROW_RADIUS))
            .when(selected && active, |this| this.bg(colors.selected))
            .when(selected && !active, |this| this.bg(colors.selected_idle))
            .when(!selected && !dragging, |this| {
                this.hover(|s| s.bg(colors.hover))
                    .active(|s| s.bg(colors.pressed))
            })
            .when(cursor, |this| {
                this.border_color(colors.accent.opacity(0.75))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |m, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    m.press_item(pane, &left, event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |m, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(row) = m.row_under_pointer(pane, &right) else {
                        return;
                    };
                    let listing = &mut m.ws.pane_mut().listing;
                    if !listing.is_selected(row) {
                        listing.click(row);
                        m.sync_preview(cx);
                        cx.notify();
                    }
                    let entry = m.ws.pane().listing.entry(row);
                    let clicked = entry.map(|e| (e.location.clone(), e.kind));
                    m.open_menu(event.position, clicked, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |m, _, _, cx| {
                    if let Some(row) = m.row_under_pointer(pane, &middle)
                        && let Some(entry) = m.ws.pane().listing.entry(row).cloned()
                    {
                        m.entry_to_new_tab(&entry, cx);
                    }
                }),
            )
    }

    /// 按到的項目現在在第幾列；已經不在清單裡就是 `None`。
    fn row_under_pointer(&self, pane: u64, file: &Path) -> Option<usize> {
        (self.active_id() == pane)
            .then(|| self.ws.pane().listing.row_of_path(file))
            .flatten()
    }

    fn press_item(
        &mut self,
        pane: u64,
        file: &Path,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.row_under_pointer(pane, file) else {
            return;
        };
        self.stop_typing();
        let same = self
            .last_press
            .as_ref()
            .is_some_and(|(p, last)| *p == pane && last == file);
        self.last_press = Some((pane, file.to_path_buf()));
        let modifiers = event.modifiers;
        let on_body = self.on_body(pane, row, event.position, window);
        let listing = &mut self.ws.pane_mut().listing;
        // 框選加選要以按下之前的選取為底。
        let before = match modifiers.control || modifiers.shift {
            true if !on_body => listing.selected_paths().into_iter().collect(),
            _ => Default::default(),
        };
        let selected = listing.is_selected(row);
        // 按在已選取的上面可能是要拖它們：選取等放開才改。
        let later =
            (selected && (listing.selected_count() > 1 || modifiers.modified())).then_some({
                if modifiers.shift {
                    OnRelease::Extend {
                        keep: modifiers.control,
                    }
                } else if modifiers.control {
                    OnRelease::Toggle
                } else {
                    OnRelease::Select
                }
            });
        if later.is_none() {
            if modifiers.shift {
                listing.extend_to(row, modifiers.control);
            } else if modifiers.control {
                listing.toggle(row);
            } else {
                listing.click(row);
                if event.click_count == 2 && same {
                    self.open_cursor(window, cx);
                    return;
                }
            }
            self.sync_preview(cx);
        } else if !modifiers.modified() && event.click_count == 2 && same {
            listing.click(row);
            self.open_cursor(window, cx);
            return;
        }
        // 沒選取的項目從名稱以外的地方拉是框選；其餘是拖檔案。
        if !selected && !on_body {
            self.drag = None;
            self.press_marquee(event.position, before);
        } else {
            self.marquee = None;
            self.press_drag(pane, file, event.position, selected, row, later);
        }
        cx.notify();
    }

    /// 按在項目本身（圖示、名稱、縮圖），不是它那一列、那一格的空白部分。
    fn on_body(&self, pane: u64, row: usize, at: Point<Pixels>, window: &Window) -> bool {
        let (Some(layout), Some(ui), Some(found)) = (
            self.layout_of(pane),
            self.panes.get(&pane),
            self.ws.pane_by_id(pane),
        ) else {
            return true;
        };
        let Some(rect) = layout.rect(row) else {
            return true;
        };
        // 只看左右：上下已經在這一項裡。
        let scrolled = f32::from(ui.scroll.0.borrow().base_handle.offset().x);
        let x = f32::from(at.x - ui.area.left()) - scrolled;
        match found.view {
            // 名稱欄是項目本身；日期、類型、大小欄是空白處。
            ViewMode::Details | ViewMode::Compact => {
                let widths = self.widths(pane);
                x < rect.right - widths.modified - widths.kind - widths.size
            }
            ViewMode::Thumbnails => {
                let half = found.thumb.pixels() as f32 / 2. + 4.;
                (x - (rect.left + rect.right) / 2.).abs() <= half
            }
            ViewMode::List => {
                let name = found.listing.entry(row).map(|e| e.display.to_string());
                let width = text_width(&name.unwrap_or_default(), TEXT, window);
                // 圖示與左右留白後面是名稱，再多 4px。
                x <= rect.left + LIST_NAME_AT + width + 4.
            }
        }
    }

    /// 比例條的滿格：這份清單裡有資料夾算過大小時，最大的那一項。
    ///
    /// 每次重畫都要用，清單或大小有變才重掃一次。
    fn bar_scale(&mut self, pane: usize) -> Option<u64> {
        if self.sizes.measured.is_empty() {
            return None;
        }
        let state = &self.ws.tab().panes[pane];
        let id = state.id;
        let listing = &state.listing;
        let key = (listing.names_version(), listing.len(), self.sizes.version);
        if let Some((at, scale)) = self.panes.get(&id).and_then(|ui| ui.scale)
            && at == key
        {
            return scale;
        }
        let mut measured = false;
        let mut max = 0;
        for entry in (0..listing.len()).filter_map(|row| listing.entry(row)) {
            let found = self.sizes.measured.get(&entry.location);
            measured |= found.is_some();
            max = max.max(found.map(|m| m.size.bytes).or(entry.size).unwrap_or(0));
        }
        let scale = (measured && max > 0).then_some(max);
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scale = Some((key, scale));
        }
        scale
    }

    fn detail_rows(
        &mut self,
        look: Look,
        widths: Widths,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = look.colors;
        let view = self.ws.tab().panes[look.index].view;
        let row_height = theme::row_height(view);
        let icon_size = if view == ViewMode::Compact { 16. } else { 20. };
        // 算過資料夾大小才畫比例條；以清單裡最大的那一項當滿格。
        let largest = (widths.size > 0.)
            .then(|| self.bar_scale(look.index))
            .flatten();
        let mut rows = Vec::with_capacity(range.len());
        for row in range {
            let Some(entry) = self.ws.tab().panes[look.index].listing.entry(row).cloned() else {
                break;
            };
            let symbol = self.entry_icon(&entry, icon_size, window, cx);
            let dim = entry.flags.hidden || entry.flags.system;
            let cut = self.is_cut(&entry.location);
            let editing = self.rename_editor(look, &entry, window, cx);
            let meta = |width: f32, text: String| {
                line(text)
                    .w(px(width))
                    .flex_shrink_0()
                    .px(px(8.))
                    .text_color(colors.muted)
            };
            let mut name = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(9.))
                .child(symbol);
            let marks = NameMarks::of(&entry.display, entry.kind != EntryKind::File);
            let marks = if editing.is_some() {
                NameMarks::default()
            } else {
                marks
            };
            name = match editing {
                Some(editor) => name.child(div().flex_1().min_w_0().child(editor)),
                // 有符合的那一行要接在後面時，長名稱讓出一些位置。
                None => name.child(line(shown_name(&entry.display)).when(
                    self.content_hit(look.pane, &entry.location).is_some(),
                    |this| this.max_w(relative(0.65)),
                )),
            };
            name = name.children(marks.tags(&format!("{}-{row}", look.pane), colors));
            if entry.flags.cloud_only {
                name = name.child(icon(IconName::Cloud, 12., colors.accent));
            }
            if let Some(mark) = self.git_mark(look.pane, &entry.display) {
                name = name.child(git_badge(mark, look.pane, row, colors));
            }
            // 找檔案內容：符合的那一行接在名稱後面。
            if let Some(hit) = self.content_hit(look.pane, &entry.location) {
                name = name.child(
                    line(crate::main_view::search::hit_text(hit))
                        .flex_1()
                        .flex_basis(px(0.))
                        .min_w_0()
                        .text_size(px(SMALL))
                        .text_color(colors.muted),
                );
            }
            let mut content = self
                .item(look, row, cx)
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .when(dim, |this| this.opacity(0.55))
                .when(cut, |this| this.opacity(0.45))
                .child(name);
            let date = (widths.modified > 0.).then(|| {
                let text = entry.modified.map(local_time_text).unwrap_or_default();
                meta(widths.modified, text)
            });
            let kind = (widths.kind > 0.).then(|| {
                let text = entry.type_name.to_string();
                if widths.results {
                    // 路徑太長時省略中間，最後面的資料夾最能分辨。
                    meta(widths.kind, fit_middle(&text, widths.kind - 16.))
                } else {
                    meta(widths.kind, text)
                }
            });
            content = if widths.results {
                content.children(kind).children(date)
            } else {
                content.children(date).children(kind)
            };
            if widths.size > 0. {
                let measured = self.sizes.measured.get(&entry.location);
                let text = match measured {
                    Some(measured) => measured.text(),
                    None => entry.size.map(size_text).unwrap_or_default(),
                };
                let stale = measured.is_some_and(|m| m.stale);
                let bytes = measured.map(|m| m.size.bytes).or(entry.size);
                let bar = largest.zip(bytes).filter(|&(_, b)| b > 0).map(|(max, b)| {
                    let width = (widths.size - 16.) * (b as f32 / max as f32).min(1.);
                    div()
                        .id(("size-bar", row as u64))
                        .absolute()
                        .right(px(8.))
                        .bottom_0()
                        .h(px(3.))
                        .w(px(width.max(2.)))
                        .rounded(px(1.5))
                        .bg(colors.accent.opacity(0.55))
                        .test_support()
                });
                content = content.child(
                    div()
                        .relative()
                        .h_full()
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .when(stale, |this| this.opacity(0.45))
                        .child(meta(widths.size, text).text_right())
                        .children(bar),
                );
            }
            rows.push(
                div()
                    .w_full()
                    .h(px(row_height))
                    .pl(px(theme::ROW_INSET))
                    .pr(px(SCROLLBAR))
                    .py(px(1.))
                    .child(content.test_support())
                    .into_any_element(),
            );
        }
        rows
    }

    /// 「清單」檢視：由上往下排滿再換下一欄，只畫看得到的那幾欄。
    /// 「清單」檢視的欄寬與一欄幾列；`head` 是每欄上面留給組標題的列數。
    fn measure_list(&mut self, look: Look, head: usize, window: &mut Window) {
        let pane = &self.ws.tab().panes[look.index];
        // 量寬度要走過全部名稱：名稱與縮放沒變就用上次的，捲動與重畫不重算。
        let key = (
            pane.listing.names_version(),
            window.scale_factor().to_bits(),
            pane.listing.group_by(),
        );
        let ui = &self.panes[&look.pane];
        let (width, fresh) = match ui.measured == Some(key) {
            true => (ui.column, false),
            false => {
                let widest = longest_names(&pane.listing)
                    .iter()
                    .map(|(name, marks)| text_width(name, TEXT, window) + marks)
                    .fold(0., f32::max);
                // 只有一欄的那一段，標題也要放得下。
                let heading = pane
                    .listing
                    .groups()
                    .iter()
                    .map(|g| format!("{} ({})", g.title, g.count()))
                    .map(|text| text_width(&text, SMALL, window) + LIST_HEADING_EXTRA)
                    .fold(0., f32::max);
                let width = (widest + LIST_EXTRA)
                    .max(heading)
                    .clamp(LIST_NARROWEST, LIST_WIDEST);
                (width.ceil(), true)
            }
        };
        let row_height = theme::row_height(ViewMode::List);
        // i18n-ok: 程式內部的斷言訊息
        let ui = self.panes.get_mut(&look.pane).expect("這一欄剛建立過");
        let area = if ui.size.width > px(0.) {
            ui.size
        } else {
            window.viewport_size()
        };
        let rows = ((f32::from(area.height) - SCROLLBAR) / row_height) as usize;
        let per = rows.saturating_sub(head).max(1);
        ui.per_row = per;
        ui.column = width;
        ui.measured = Some(key);
        ui.measures += u32::from(fresh);
    }

    fn columns(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.measure_list(look, 0, window);
        let count = self.ws.tab().panes[look.index].listing.len();
        let ui = &self.panes[&look.pane];
        let (per, width) = (ui.per_row, ui.column);
        let area = if ui.size.width > px(0.) {
            ui.size
        } else {
            window.viewport_size()
        };
        let handle = ui.scroll.0.borrow().base_handle.clone();
        let total = count.div_ceil(per);
        let limit = (total as f32 * width - f32::from(area.width)).max(0.);
        let offset = (-f32::from(handle.offset().x)).clamp(0., limit);
        let first = (offset / width) as usize;
        let last = (((offset + f32::from(area.width)) / width) as usize + 1).min(total);
        let mut columns = Vec::new();
        for column in first..last {
            let range = column * per..((column + 1) * per).min(count);
            columns.push(
                self.list_column(look, range, width, window, cx)
                    .top_0()
                    .left(px(column as f32 * width)),
            );
        }
        let list = div()
            .id(("columns", look.index))
            .size_full()
            .overflow_x_scroll()
            .track_scroll(&handle)
            .child(
                div()
                    .relative()
                    .h_full()
                    .w(px(total as f32 * width))
                    .children(columns),
            );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.list_frame(look, list, cx))
    }

    /// 「清單」的一欄。
    fn list_column(
        &mut self,
        look: Look,
        range: Range<usize>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row_height = theme::row_height(ViewMode::List);
        let mut cells = Vec::with_capacity(range.len());
        for row in range {
            let entry = self.ws.tab().panes[look.index].listing.entry(row).cloned();
            let Some(entry) = entry else {
                break;
            };
            cells.push(
                div()
                    .h(px(row_height))
                    .w_full()
                    .pl(px(theme::ROW_INSET))
                    .py(px(1.))
                    .child(
                        self.list_cell(look, row, &entry, width, window, cx)
                            .test_support(),
                    ),
            );
        }
        div().absolute().w(px(width)).children(cells)
    }

    fn list_cell(
        &mut self,
        look: Look,
        row: usize,
        entry: &Entry,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let symbol = self.entry_icon(entry, 16., window, cx);
        let dim = entry.flags.hidden || entry.flags.system;
        let cut = self.is_cut(&entry.location);
        let name = shown_name(&entry.display);
        let editor = self.rename_editor(look, entry, window, cx);
        let marks = match editor {
            Some(_) => NameMarks::default(),
            None => NameMarks::of(&entry.display, entry.kind != EntryKind::File),
        };
        // 放不下的名稱，停上去看全名。
        let clipped = text_width(&name, TEXT, window) + marks.width() + LIST_EXTRA > width;
        self.item(look, row, cx)
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(7.))
            .when(dim, |this| this.opacity(0.55))
            .when(cut, |this| this.opacity(0.45))
            .when(clipped, |this| {
                let full = name.clone();
                this.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            })
            .child(symbol)
            .child(match editor {
                Some(editor) => div().flex_1().min_w_0().child(editor),
                // 有小標時名稱不撐滿，小標才會緊跟在後面。
                None => line(name).when(!marks.any(), |this| this.flex_1()),
            })
            .children(marks.tags(&format!("{}-{row}", look.pane), look.colors))
    }

    fn grid(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pane = &self.ws.tab().panes[look.index];
        let thumb = pane.thumb.pixels();
        let count = pane.listing.len();
        self.measure_grid(look, thumb, window);
        let ui = &self.panes[&look.pane];
        let per_row = ui.per_row;
        let scroll = ui.scroll.clone();
        let list = uniform_list(
            ("grid", look.index),
            count.div_ceil(per_row),
            cx.processor(move |main, range: Range<usize>, window, cx| {
                main.grid_rows(look, per_row, 0..count, range, window, cx)
            }),
        )
        .size_full()
        .track_scroll(&scroll);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.list_frame(look, list, cx))
    }

    /// 一行放得下幾格。
    fn measure_grid(&mut self, look: Look, thumb: u32, window: &Window) {
        // i18n-ok: 程式內部的斷言訊息
        let ui = self.panes.get_mut(&look.pane).expect("這一欄剛建立過");
        let width = if ui.size.width > px(0.) {
            f32::from(ui.size.width)
        } else {
            f32::from(window.viewport_size().width) / 2.
        };
        ui.per_row = (((width - SCROLLBAR) / cell_width(thumb)) as usize).max(1);
    }

    /// `items` 是這一塊的列號範圍（分組時是那一組），`range` 是其中第幾行。
    fn grid_rows(
        &mut self,
        look: Look,
        per_row: usize,
        items: Range<usize>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let thumb = self.ws.tab().panes[look.index].thumb.pixels();
        let mut rows = Vec::with_capacity(range.len());
        for line_index in range {
            let mut cells = Vec::with_capacity(per_row);
            let first = items.start + line_index * per_row;
            for row in first..(first + per_row).min(items.end) {
                let Some(entry) = self.ws.tab().panes[look.index].listing.entry(row).cloned()
                else {
                    break;
                };
                cells.push(
                    self.grid_cell(look, row, &entry, thumb, window, cx)
                        .test_support(),
                );
            }
            rows.push(
                div()
                    .w_full()
                    .h(px(cell_height(thumb)))
                    .flex()
                    .px(px(GRID_PAD))
                    .children(cells)
                    .into_any_element(),
            );
        }
        rows
    }

    fn grid_cell(
        &mut self,
        look: Look,
        row: usize,
        entry: &Entry,
        thumb: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let size = thumb as f32;
        let picture = (wants_thumbnail(entry) && !self.is_held(&entry.location)).then(|| {
            let device = (size * window.scale_factor()).round() as u32;
            let backend = self.backend.clone();
            let file = entry.location.clone();
            let key = ImageKey::Thumb {
                file: file.clone(),
                pixels: device,
                modified: entry.modified,
                size: entry.size,
            };
            self.images
                .get(key, move || backend.thumbnail(&file, device), cx)
        });
        let picture = match picture.flatten() {
            Some(image) => img(image)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(px(6.))
                .into_any_element(),
            None => self.entry_icon(entry, size * 0.7, window, cx),
        };
        let dim = entry.flags.hidden || entry.flags.system;
        let cut = self.is_cut(&entry.location);
        let mark = self.git_mark(look.pane, &entry.display);
        let name = match self.rename_editor(look, entry, window, cx) {
            Some(editor) => div().w_full().px(px(2.)).h(px(36.)).child(editor),
            None => div()
                .w_full()
                .px(px(4.))
                .h(px(36.))
                .overflow_hidden()
                .text_center()
                .text_size(px(SMALL))
                .line_height(px(17.))
                .line_clamp(2)
                .text_ellipsis()
                .child(shown_name(&entry.display)),
        };
        // 縮圖檢視的名稱只有兩行：小標放在圖的下緣，不佔名稱的位置。
        let marks = NameMarks::of(&entry.display, entry.kind != EntryKind::File);
        let marks = marks.any().then(|| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(2.))
                .children(
                    marks
                        .tags(&format!("{}-{row}", look.pane), look.colors)
                        .into_iter()
                        .map(|tag| div().rounded(px(6.)).bg(look.colors.chrome).child(tag)),
                )
        });
        self.item(look, row, cx)
            .w(px(cell_width(thumb)))
            .h(px(cell_height(thumb) - 4.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(4.))
            .gap(px(2.))
            .when(dim, |this| this.opacity(0.55))
            .when(cut, |this| this.opacity(0.45))
            .child(
                div()
                    .size(px(size))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(picture)
                    .children(marks)
                    .children(mark.map(|mark| {
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .rounded(px(3.))
                            .bg(look.colors.chrome)
                            .child(git_badge(mark, look.pane, row, look.colors))
                    })),
            )
            .child(name)
    }

    fn is_cut(&self, file: &Path) -> bool {
        self.files
            .cut
            .as_ref()
            .is_some_and(|(paths, _)| paths.contains(file))
    }

    /// 這一列正在改名時的輸入框；錯誤寫在下面。
    fn rename_editor(
        &self,
        look: Look,
        entry: &Entry,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rename = self.files.rename.as_ref()?;
        if rename.pane != look.pane || rename.target.path != entry.location {
            return None;
        }
        let colors = look.colors;
        let note = match (&rename.error, rename.busy) {
            (Some(error), _) => Some((error.clone(), colors.danger)),
            (None, true) => Some((
                SharedString::from(fm_core::t!(app_list::pane::busy)),
                colors.muted,
            )),
            (None, false) => None,
        };
        let ask = rename
            .error
            .as_ref()
            .and_then(|_| self.busy_file(&rename.target.path));
        let bounds = self.files.rename_box.clone();
        let width = f32::from(window.viewport_size().width).min(320.);
        let editor = div()
            .id("rename-box")
            .relative()
            .w_full()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|m, _: &input::Escape, w, cx| m.cancel_rename(w, cx)))
            .on_action(cx.listener(|m, _: &input::IndentInline, w, cx| m.rename_step(1, w, cx)))
            .on_action(cx.listener(|m, _: &input::OutdentInline, w, cx| m.rename_step(-1, w, cx)))
            .child(
                canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(Input::new(&self.rename_input).xsmall())
            .when_some(note, |this, (text, color)| {
                let box_ = div()
                    .id("rename-note")
                    .mt(px(24.))
                    .max_w(px(width))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(color)
                    .bg(look.colors.chrome)
                    .text_size(px(SMALL))
                    .text_color(color)
                    .child(text)
                    .when_some(ask, |this, file| {
                        let row = div().flex().pt(px(3.)).text_color(look.colors.text);
                        this.child(row.child(see_who("rename-who".into(), &file, look.colors, cx)))
                    });
                this.child(div().absolute().top_0().left_0().child(deferred(
                    anchored().snap_to_window().child(box_.test_support()),
                )))
            });
        Some(editor.test_support().into_any_element())
    }
}

/// 「清單」一格裡名稱以外佔的寬度：邊距、圖示、間隔。
const LIST_EXTRA: f32 = 48.;
/// 分組標題文字以外的寬度：收合鈕、內距、後面那段線。
const LIST_HEADING_EXTRA: f32 = 80.;
/// 「清單」一格裡名稱從左邊多遠開始（留白、圖示、間距）。
const LIST_NAME_AT: f32 = 31.;
const LIST_NARROWEST: f32 = 120.;
const LIST_WIDEST: f32 = 320.;

/// 看起來最長的幾個名稱（中文算兩格）與它們的小標寬；一萬個也只走一遍，量寬度只量這幾個。
fn longest_names(listing: &Listing) -> Vec<(SharedString, f32)> {
    let mut found: Vec<(usize, &Entry, f32)> = Vec::new();
    for entry in (0..listing.len()).filter_map(|row| listing.entry(row)) {
        let marks = NameMarks::of(&entry.display, entry.kind != EntryKind::File).width();
        let mut weight = entry
            .display
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum::<usize>();
        weight += (marks / 6.6) as usize;
        if found.len() < 8 {
            found.push((weight, entry, marks));
        } else if let Some(least) = found.iter_mut().min_by_key(|f| f.0)
            && least.0 < weight
        {
            *least = (weight, entry, marks);
        }
    }
    found
        .into_iter()
        .map(|(_, entry, marks)| (shown_name(&entry.display), marks))
        .collect()
}

/// 一段介面文字畫出來多寬。
fn text_width(text: &str, size: f32, window: &Window) -> f32 {
    let style = TextStyle {
        font_family: UI_FONT.into(),
        ..TextStyle::default()
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(size),
        &[style.to_run(text.len())],
        None,
    );
    f32::from(shaped.width)
}
