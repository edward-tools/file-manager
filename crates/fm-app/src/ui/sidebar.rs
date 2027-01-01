//! 左側欄：快速存取（含釘選與樹）、常用位置、本機、網路位置、伺服器。

use std::ops::Range;
use std::path::Path;

use fm_core::api::{Location, PlaceKind};
use fm_core::drag::DropPlace;
use fm_core::path;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::chrome::{cut_off, location_icon};
use super::{icon, icon_button, line, side_header, side_row, tabbable, text_button};
use crate::keys::{
    CancelList, CursorDown, CursorEnd, CursorHome, CursorLeft, CursorRight, CursorUp, LeaveSidebar,
    OpenContextMenu, OpenInNewTab, OpenItem,
};
use crate::main_view::drag::zone;
use crate::main_view::spring::{Spring, spring_zone};
use crate::main_view::tree::{SideRow, TreeContent, TreeKey, TreeRow, expandable, root_path};
use crate::main_view::{Main, Side};
use crate::theme::{self, Palette, SMALL};

/// 側欄一列裡名稱以外佔掉的：外距與內距各兩邊、圖示、間隔。
const SIDE_ROW_REST: f32 = 66.;
/// 側欄一列的高度。
const SIDE_ROW_HEIGHT: f32 = 32.;
/// 樹每往下一層往右縮多少。
const LEVEL: f32 = 14.;
/// 看得到的範圍上下再多畫這麼多（標題的高度是估的）。
const NEAR: f32 = 600.;

/// 側欄畫到哪裡了。
#[derive(Default)]
struct Track {
    /// 大約的垂直位置。
    y: f32,
    /// 已經放進去幾個子元素。
    children: usize,
    /// 游標那一列是第幾個。
    cursor: Option<usize>,
}

impl Track {
    fn header(&mut self) {
        self.y += 33.;
        self.children += 1;
    }

    fn row(&mut self, height: f32) {
        self.y += height + 1.;
        self.children += 1;
    }
}

/// 畫這一次側欄時，每一列都要知道的事。
struct SideView<'a> {
    colors: Palette,
    window: &'a Window,
    /// 目前這一欄在哪裡。
    current: Location,
    width: f32,
    /// 只畫捲得到附近的列。
    shown: Range<f32>,
    /// 鍵盤焦點在側欄上。
    focused: bool,
    show_hidden: bool,
}

/// 側欄的名稱；放不下就讓整列停上去時顯示完整名稱。`more` 是停上去一定要顯示的一行
/// （磁碟的剩餘空間）。
pub(super) fn side_label(
    row: Stateful<Div>,
    label: SharedString,
    room: f32,
    selected: bool,
    id: SharedString,
    window: &Window,
    more: Option<SharedString>,
) -> (Stateful<Div>, AnyElement) {
    let cut = cut_off(&label, room, selected, window);
    let lines: Vec<SharedString> = cut.then(|| label.clone()).into_iter().chain(more).collect();
    if lines.is_empty() {
        return (row, line(label).flex_1().into_any_element());
    }
    let row = row.tooltip(move |window, cx| {
        let lines = lines.clone();
        Tooltip::element(move |_, _| {
            div()
                .id("side-tip")
                .aria_label(SharedString::from(lines.join("\n")))
                .children(lines.iter().map(|l| div().child(l.clone())))
                .test_support()
        })
        .build(window, cx)
    });
    if !cut {
        return (row, line(label).flex_1().into_any_element());
    }
    let name = line(label)
        .flex_1()
        .id(SharedString::from(format!("cut-{id}")))
        .test_support()
        .into_any_element();
    (row, name)
}

fn known_icon(path: &Path) -> IconName {
    match path.file_name().and_then(|n| n.to_str()) {
        Some("Desktop") => IconName::Monitor,
        Some("Downloads") => IconName::Download,
        Some("Documents") => IconName::FileText,
        Some("Pictures") => IconName::Image,
        Some("Music") => IconName::Music,
        Some("Videos") => IconName::Film,
        _ => IconName::Folder,
    }
}

impl Main {
    pub(super) fn sidebar(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = self.sides(window).sidebar;
        // 只畫捲得到附近的列：展開幾千個資料夾也不卡。
        let scrolled = -f32::from(self.tree.scroll.offset().y);
        let view = SideView {
            colors,
            window,
            current: self.ws.pane().location.clone(),
            width,
            shown: scrolled - NEAR..scrolled + f32::from(window.viewport_size().height) + NEAR,
            focused: self.sidebar_focused(window),
            show_hidden: self.ws.show_hidden(),
        };
        let header = |title: &'static str| side_header(title, colors);
        let mut track = Track::default();
        let mut list = self
            .side_frame(width, cx)
            .child(header(fm_core::t!(app_list::chrome::quick_access)));
        track.header();
        let recent = self.side_item(
            &view,
            "recent".into(),
            IconName::Clock,
            path::recent().into(),
            Location::Recent,
            0.,
            cx,
        );
        list = list.child(
            self.with_cursor(&view, recent, &SideRow::Place(Location::Recent), &mut track)
                .test_support(),
        );
        track.row(SIDE_ROW_HEIGHT);
        list = self.pinned_rows(list, &view, &mut track, cx);

        let sections = [
            (PlaceKind::Known, ""),
            (PlaceKind::Drive, fm_core::t!(app_list::chrome::local_disks)),
            (
                PlaceKind::Network,
                fm_core::t!(app_list::chrome::network_places),
            ),
        ];
        for (kind, title) in sections {
            list = self.place_section(list, kind, title, &view, &mut track, cx);
        }
        for (this, row) in self.site_rows(width - SIDE_ROW_REST, colors, window, cx) {
            list = match this {
                Some(this) => list.child(
                    self.with_cursor(&view, row, &this, &mut track)
                        .test_support(),
                ),
                None => list.child(row.test_support()),
            };
            track.children += 1;
        }
        if let Some(index) = track.cursor
            && self.tree.follow.take()
        {
            self.tree.scroll.scroll_to_item(index);
            // 捲到哪裡是排版時才定的，這一次畫的還是照舊位置挑的列：再畫一次。
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |_, cx| cx.notify()));
        }
        list
    }

    /// 側欄的外框：捲動、鍵盤操作、空白處的右鍵。
    fn side_frame(&self, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("sidebar")
            .key_context(crate::keys::SIDE)
            .track_focus(&self.tree.focus)
            .track_scroll(&self.tree.scroll)
            .on_action(cx.listener(|m, _: &CursorUp, _, cx| m.side_step(-1, cx)))
            .on_action(cx.listener(|m, _: &CursorDown, _, cx| m.side_step(1, cx)))
            .on_action(cx.listener(|m, _: &CursorHome, _, cx| m.side_step(isize::MIN, cx)))
            .on_action(cx.listener(|m, _: &CursorEnd, _, cx| m.side_step(isize::MAX, cx)))
            .on_action(cx.listener(|m, _: &CursorLeft, _, cx| m.side_left(cx)))
            .on_action(cx.listener(|m, _: &CursorRight, _, cx| m.side_right(cx)))
            .on_action(cx.listener(|m, _: &OpenItem, w, cx| m.side_open(false, w, cx)))
            .on_action(cx.listener(|m, _: &OpenInNewTab, w, cx| m.side_open(true, w, cx)))
            .on_action(cx.listener(|m, _: &OpenContextMenu, w, cx| m.side_menu_at_cursor(w, cx)))
            .on_action(cx.listener(|m, _: &CancelList, w, cx| m.focus_pane(w, cx)))
            .on_action(cx.listener(|m, _: &LeaveSidebar, w, cx| {
                // 側欄裡的按鈕上照一般的 Tab 走。
                if m.sidebar_focused(w) {
                    m.focus_pane(w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|m, event: &MouseDownEvent, w, cx| {
                    // 按在項目上的已經開了那一個的選單。
                    if m.files.menu.is_none() {
                        w.prevent_default();
                        m.open_side_menu(event.position, Side::Sidebar, w, cx);
                    }
                }),
            )
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .pb_2()
    }

    /// 一列：圖示、名稱（磁碟多一條用量），按、中鍵、右鍵與拖放。
    #[allow(clippy::too_many_arguments)]
    fn side_item(
        &self,
        view: &SideView,
        id: SharedString,
        symbol: IconName,
        label: SharedString,
        location: Location,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = view.colors;
        let selected = location == view.current;
        let tint = if selected { colors.accent } else { colors.text };
        let new_tab = location.clone();
        let drop = match &location {
            Location::Folder(path) if self.dragging() => Some(DropPlace::Folder {
                path: path.clone(),
                volume: None,
                link: false,
            }),
            Location::Site { id, path } if self.dragging() => {
                Some(self.remote_place(id, path.clone(), None))
            }
            Location::RecycleBin if self.dragging() => Some(DropPlace::RecycleBin),
            _ => None,
        };
        let spring = match &location {
            Location::Folder(path) if self.dragging() => Some(Spring {
                side: None,
                folder: path.clone(),
            }),
            _ => None,
        };
        let disk = match &location {
            Location::Folder(path) if path.parent().is_none() => self.disk_of(path),
            _ => None,
        };
        let used = disk.map(|d| 1. - (d.free.min(d.total) as f32 / d.total as f32));
        let row = side_row(id.clone(), selected, colors);
        // 磁碟那一列右邊還有用量百分比。
        let room = view.width - SIDE_ROW_REST - indent - if used.is_some() { 34. } else { 0. };
        let free = disk.map(|d| {
            let text = fm_core::t!(app_list::drive::free_of(
                &fm_core::format::size_text(d.free),
                &fm_core::format::size_text(d.total)
            ));
            SharedString::from(text)
        });
        let (row, name) = side_label(row, label, room, selected, id.clone(), view.window, free);
        let side = location.clone();
        row
            // 按一下不把鍵盤焦點帶到側欄。
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .when(indent > 0., |this| this.pl(px(10. + indent)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |m, event: &MouseDownEvent, w, cx| {
                    // 不讓別人在這次按下之後把焦點從選單拿回去。
                    w.prevent_default();
                    let side = Side::Place(side.clone());
                    m.open_side_menu(event.position, side, w, cx);
                }),
            )
            .group(id)
            .children(drop.map(|place| zone(&self.drop_zones, place)))
            .children(spring.map(|s| spring_zone(&self.springs, s)))
            .on_click(cx.listener(move |m, _, w, cx| {
                m.go(location.clone(), w, cx);
                m.focus_pane(w, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |m, _, _, cx| m.open_in_new_tab(new_tab.clone(), cx)),
            )
            .when(used.is_some(), |this| this.h(px(42.)))
            .child(icon(symbol, 16., tint))
            .child(match used {
                None => name,
                Some(used) => disk_bar(name, used, view.colors),
            })
    }

    /// 游標那一列加框、記下位置。
    fn with_cursor(
        &self,
        view: &SideView,
        row: Stateful<Div>,
        this: &SideRow,
        track: &mut Track,
    ) -> Stateful<Div> {
        let colors = view.colors;
        if self.tree.cursor.as_ref() != Some(this) {
            return row;
        }
        track.cursor = Some(track.children);
        let at = self.tree.cursor_bounds.clone();
        row.child(
            canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .when(view.focused, |row| {
            row.child(
                div()
                    .id("side-cursor")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(px(theme::ITEM_RADIUS))
                    .border_1()
                    .border_color(colors.text),
            )
        })
    }

    /// 釘選的位置與它們展開的樹。
    fn pinned_rows(
        &self,
        mut list: Stateful<Div>,
        view: &SideView,
        track: &mut Track,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pins = self.settings.pins.len();
        for (index, saved) in self.settings.pins.iter().enumerate() {
            let location = Location::from(saved);
            let group: SharedString = format!("pin-{index}").into();
            let tools = pin_tools(index, pins, &location, group.clone(), view.colors, cx);
            let label = self.title_of(&location).into();
            let symbol = location_icon(&location);
            let row = self
                .side_item(view, group.clone(), symbol, label, location.clone(), 0., cx)
                .child(tools);
            let Some(top) = root_path(&location) else {
                list = list.child(
                    self.with_cursor(view, row, &SideRow::Place(location), track)
                        .test_support(),
                );
                track.row(SIDE_ROW_HEIGHT);
                continue;
            };
            let key = TreeKey::new(true, &location, &top);
            let open = self.tree.arrow(&key, view.show_hidden);
            let row = row.when_some(open, |row, open| {
                row.child(side_arrow(group, key.clone(), open, 0., view.colors, cx).test_support())
            });
            list = list.child(
                self.with_cursor(view, row, &SideRow::Tree(key.clone()), track)
                    .test_support(),
            );
            track.row(SIDE_ROW_HEIGHT);
            if open == Some(true) {
                let rows = self.tree.rows(&key, view.show_hidden);
                list = self.tree_block(list, rows, true, view, track, cx);
            }
        }
        list
    }

    /// 「常用位置」「本機」「網路位置」其中一段。
    fn place_section(
        &self,
        mut list: Stateful<Div>,
        kind: PlaceKind,
        title: &'static str,
        view: &SideView,
        track: &mut Track,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = view.colors;
        let header = |title: &'static str| side_header(title, colors);
        if kind == PlaceKind::Network {
            list = list.child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .pr(px(12.))
                    .child(header(title))
                    .child(
                        tabbable(
                            icon_button(
                                "connect-drive",
                                IconName::Plus,
                                fm_core::t!(app_list::chrome::map_drive),
                                true,
                                false,
                                colors,
                            ),
                            colors,
                        )
                        .size(px(20.))
                        .test_support()
                        .on_click(cx.listener(|m, _, _, cx| m.connect_drive(cx))),
                    ),
            );
            track.header();
        } else if !title.is_empty() {
            list = list.child(header(title));
            track.header();
        }
        if kind == PlaceKind::Drive {
            let row = self.side_item(
                view,
                "this-pc".into(),
                IconName::Monitor,
                path::this_pc().into(),
                Location::ThisPc,
                0.,
                cx,
            );
            list = list.child(
                self.with_cursor(view, row, &SideRow::Place(Location::ThisPc), track)
                    .test_support(),
            );
            track.row(SIDE_ROW_HEIGHT);
        }
        list = self.place_rows(list, kind, view, track, cx);
        // 資源回收筒排在本機那一段的最後。
        if kind == PlaceKind::Drive {
            let row = self.side_item(
                view,
                "recycle-bin".into(),
                IconName::Trash,
                path::recycle_bin().into(),
                Location::RecycleBin,
                0.,
                cx,
            );
            let this = SideRow::Place(Location::RecycleBin);
            list = list.child(self.with_cursor(view, row, &this, track).test_support());
            track.row(SIDE_ROW_HEIGHT);
        }
        // 常用位置還沒讀到之前不顯示，免得閃一下。
        let none = !self.places.iter().any(|p| p.kind == PlaceKind::Network);
        if kind == PlaceKind::Network && none && !self.places.is_empty() {
            list = list.child(
                div()
                    .id("network-hint")
                    .test_support()
                    .px(px(20.))
                    .py(px(2.))
                    .text_size(px(SMALL))
                    .text_color(colors.muted)
                    .child(fm_core::t!(app_list::chrome::server_hint)),
            );
            track.children += 1;
        }
        list
    }

    /// 這一段裡 Windows 給的位置（含展開的樹）。
    fn place_rows(
        &self,
        mut list: Stateful<Div>,
        kind: PlaceKind,
        view: &SideView,
        track: &mut Track,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        for (index, place) in self.places.iter().enumerate() {
            // 光碟機排在本機磁碟那一段。
            let section = match place.kind {
                PlaceKind::Disc | PlaceKind::Removable => PlaceKind::Drive,
                other => other,
            };
            if section != kind {
                continue;
            }
            let symbol = match (&place.location, kind) {
                (Location::Folder(path), PlaceKind::Known) => known_icon(path),
                (Location::Server(_), _) => IconName::Server,
                (_, PlaceKind::Drive) => IconName::HardDrive,
                _ => IconName::Network,
            };
            let id: SharedString = format!("place-{index}").into();
            let tall = matches!(&place.location, Location::Folder(path)
                if path.parent().is_none() && self.disk_of(path).is_some());
            let height = if tall { 42. } else { SIDE_ROW_HEIGHT };
            let row = self.side_item(
                view,
                id.clone(),
                symbol,
                place.display.to_string().into(),
                place.location.clone(),
                0.,
                cx,
            );
            let top = root_path(&place.location).filter(|_| expandable(place.kind));
            let Some(top) = top else {
                let this = SideRow::Place(place.location.clone());
                list = list.child(self.with_cursor(view, row, &this, track).test_support());
                track.row(height);
                continue;
            };
            let key = TreeKey::new(false, &place.location, &top);
            let open = self.tree.arrow(&key, view.show_hidden);
            let row = row.when_some(open, |row, open| {
                row.child(side_arrow(id, key.clone(), open, 0., view.colors, cx).test_support())
            });
            list = list.child(
                self.with_cursor(view, row, &SideRow::Tree(key.clone()), track)
                    .test_support(),
            );
            track.row(height);
            if open == Some(true) {
                let rows = self.tree.rows(&key, view.show_hidden);
                list = self.tree_block(list, rows, false, view, track, cx);
            }
        }
        list
    }

    /// 展開的資料夾底下那幾列。離看得到的範圍很遠的只留一段空白。
    fn tree_block(
        &self,
        mut list: Stateful<Div>,
        rows: Vec<TreeRow>,
        pin: bool,
        view: &SideView,
        track: &mut Track,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = view.colors;
        let cursor = self.tree.cursor.as_ref();
        let mut skipped = 0usize;
        let space = |list: Stateful<Div>, skipped: &mut usize, track: &mut Track| {
            let count = std::mem::take(skipped);
            if count == 0 {
                return list;
            }
            track.children += 1;
            let height = count as f32 * (SIDE_ROW_HEIGHT + 1.) - 1.;
            list.child(div().flex_shrink_0().h(px(height)))
        };
        for TreeRow { depth, row } in rows {
            let indent = depth as f32 * LEVEL;
            let this = match &row {
                TreeContent::Folder { key, .. } => Some(SideRow::Tree(key.clone())),
                TreeContent::Failed { key, .. } => Some(SideRow::Retry(key.clone())),
                TreeContent::Loading { .. } => None,
            };
            let at_cursor = this.is_some() && this.as_ref() == cursor;
            if !at_cursor && !view.shown.contains(&track.y) {
                skipped += 1;
                track.y += SIDE_ROW_HEIGHT + 1.;
                continue;
            }
            list = space(list, &mut skipped, track);
            let note = |id: SharedString, text: SharedString| {
                side_row(id, false, colors)
                    .pl(px(10. + indent))
                    .text_size(px(SMALL))
                    .text_color(colors.muted)
                    .child(line(text).flex_1())
            };
            let element = match row {
                TreeContent::Folder {
                    key,
                    name,
                    path,
                    arrow: open,
                } => {
                    let mark_pin = if pin { "p-" } else { "" };
                    // 帶著樹根：父、子資料夾都釘選又都展開時，同一個路徑會畫兩次。
                    let root = root_path(&key.root).unwrap_or_default();
                    let id: SharedString = format!(
                        "node-{mark_pin}{}>{}",
                        root.to_string_lossy(),
                        path.to_string_lossy()
                    )
                    .into();
                    let label: SharedString = name.to_string().into();
                    let location = Location::Folder(path);
                    let row = self.side_item(
                        view,
                        id.clone(),
                        IconName::Folder,
                        label,
                        location,
                        indent,
                        cx,
                    );
                    row.when_some(open, |row, open| {
                        row.child(side_arrow(id, key, open, indent, colors, cx).test_support())
                    })
                }
                TreeContent::Loading { slow } => {
                    let text = if slow {
                        fm_core::t!(app_list::chrome::waiting)
                    } else {
                        fm_core::t!(app_list::chrome::reading)
                    };
                    note(
                        format!("tree-loading-{}", track.children).into(),
                        text.into(),
                    )
                }
                TreeContent::Failed { key, message } => {
                    let text: SharedString =
                        fm_core::t!(app_list::chrome::unreadable(message.as_ref())).into();
                    let id: SharedString = format!("tree-failed-{}", track.children).into();
                    let tip = text.clone();
                    note(id, text)
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .child(
                            text_button(
                                ("tree-retry", track.children),
                                fm_core::t!(app_list::chrome::retry),
                                false,
                                colors,
                            )
                            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                            .on_click(cx.listener(move |m, _, _, cx| m.retry_node(&key, cx)))
                            .test_support(),
                        )
                }
            };
            list = match &this {
                Some(this) => {
                    list.child(self.with_cursor(view, element, this, track).test_support())
                }
                None => list.child(element.test_support()),
            };
            track.row(SIDE_ROW_HEIGHT);
        }
        space(list, &mut skipped, track)
    }
}

/// 用量長條的顏色：快滿了換色。
pub(super) fn usage_color(used: f32, colors: Palette) -> Hsla {
    if used >= 0.9 {
        colors.full
    } else {
        colors.accent
    }
}

/// 磁碟那一列：名稱、用了多少。
fn disk_bar(name: AnyElement, used: f32, colors: Palette) -> AnyElement {
    let fill = usage_color(used, colors);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div().flex().items_center().gap(px(6.)).child(name).child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted)
                    .child(format!("{:.0}%", used * 100.)),
            ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(colors.border)
                .child(div().h_full().w(relative(used)).rounded(px(2.)).bg(fill)),
        )
        .into_any_element()
}

/// 可以展開的項目前面的箭頭，放在左邊空白的地方。
fn side_arrow(
    id: SharedString,
    key: TreeKey,
    open: bool,
    indent: f32,
    colors: Palette,
    cx: &mut Context<Main>,
) -> Stateful<Div> {
    let name = match open {
        true => IconName::ChevronDown,
        false => IconName::ChevronRight,
    };
    div()
        .id(SharedString::from(format!("arrow-{id}")))
        .absolute()
        .left(px(indent - 13.))
        .top_0()
        .bottom_0()
        // 箭頭小，按得到的範圍放寬到圖示前面。
        .w(px(18.))
        .pl(px(1.))
        .flex()
        .items_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            }),
        )
        .on_click(cx.listener(move |m, _, w, cx| {
            cx.stop_propagation();
            m.tree.cursor = Some(SideRow::Tree(key.clone()));
            m.tree.focus.clone().focus(w, cx);
            m.toggle_node(&key, cx);
        }))
        .child(icon(name, 11., colors.muted))
}

/// 釘選那一列停上去時右邊的三個小鈕。
fn pin_tools(
    index: usize,
    pins: usize,
    location: &Location,
    group: SharedString,
    colors: Palette,
    cx: &mut Context<Main>,
) -> Div {
    let small = |id: &'static str, name: IconName, tip, enabled: bool| {
        icon_button((id, index), name, tip, enabled, false, colors)
            .size(px(18.))
            .test_support()
    };
    div()
        .flex()
        .absolute()
        .right(px(4.))
        .top(px(7.))
        .rounded(px(4.))
        .bg(colors.card_solid)
        .invisible()
        .group_hover(group.clone(), |s| s.visible())
        .child(
            small(
                "pin-up",
                IconName::ChevronUp,
                fm_core::t!(app_list::chrome::move_up),
                index > 0,
            )
            .on_click(cx.listener(move |m, _, _, cx| {
                cx.stop_propagation();
                m.settings.move_pin(index, -1);
                m.save_soon(cx);
                cx.notify();
            })),
        )
        .child(
            small(
                "pin-down",
                IconName::ChevronDown,
                fm_core::t!(app_list::chrome::move_down),
                index + 1 < pins,
            )
            .on_click(cx.listener(move |m, _, _, cx| {
                cx.stop_propagation();
                m.settings.move_pin(index, 1);
                m.save_soon(cx);
                cx.notify();
            })),
        )
        .child(
            small(
                "unpin",
                IconName::PinOff,
                fm_core::t!(app_list::chrome::unpin),
                true,
            )
            .on_click(cx.listener({
                let location = location.clone();
                move |m, _, _, cx| {
                    cx.stop_propagation();
                    m.settings.toggle_pin(&location);
                    m.save_soon(cx);
                    cx.notify();
                }
            })),
        )
}
