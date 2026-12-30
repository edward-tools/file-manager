//! 清單以外的部分：分頁列、工具列與網址列、側欄、狀態列。

use std::ops::Range;
use std::path::Path;

use fm_core::api::{Location, PlaceKind};
use fm_core::drag::DropPlace;
use fm_core::format::size_text;
use fm_core::pane::{LoadState, ThumbSize, ViewMode};
use fm_core::path;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::overlay::MENU_WIDTH;
use super::{icon, icon_button, line, side_header, side_row, tabbable, text_button};
use crate::art::{self, Art};
use crate::main_view::drag::zone;
use crate::main_view::search::{UNDER_NOWHERE, UNDER_REMOTE};
use crate::main_view::{Main, PopupKind, Resizing, SIDEBAR_EDGE, SearchScope, Side, UNAVAILABLE};
use crate::theme::{self, Palette, SMALL, TEXT, UI_FONT};

const SIDEBAR_WIDTH: f32 = 220.;
/// 視窗窄於這個寬度，工具列橫跨整個視窗放在卡片外，不然擠不下。
const STACKED: f32 = 700.;
/// 視窗窄的時候側欄收窄一點。
const SIDEBAR_NARROW: f32 = 180.;
const FILTER_WIDTH: f32 = 190.;
/// 內容卡片窄於這個寬度，三顆範圍鈕收成一顆下拉，省下的寬度給網址列。
const SCOPE_ROW: f32 = 1200.;
/// 內容卡片窄於這個寬度，搜尋框與範圍下拉用短的。
const NARROW: f32 = 1000.;
/// 內容卡片窄於這個寬度，工具列一排放不下路徑列，讓它自己一排。
const TWO_ROWS: f32 = 820.;
/// 內容卡片窄於這個寬度，按鈕放不下一排，自動換行。
const WRAP: f32 = 600.;
/// 麵包屑的字左右各留的空白、層與層之間的箭頭。
const CRUMB_PAD: f32 = 12.;
const CHEVRON: f32 = 12.;
/// 內容卡片窄於這個寬度，狀態列的間距與切換鈕收緊、AI 按鈕用短字。
const TIGHT_STATUS: f32 = 480.;
/// 分頁的最寬與最窄（還看得到一點名稱，再多就用捲的）、彼此的間距。
const TAB_MAX: f32 = 200.;
const TAB_MIN: f32 = 110.;
const TAB_GAP: f32 = 4.;
/// 分頁捲動區左右多留的空間，作用中分頁的陰影才不會被切掉。
const TAB_SHADOW: f32 = 3.;
/// 開著預覽時，清單每一欄至少要這麼寬才看得到檔名。
const PANE_WITH_PREVIEW: f32 = 150.;
/// 左側欄、預覽窗格拖得到的範圍。
const SIDEBAR_MIN: f32 = 140.;
const SIDEBAR_MAX: f32 = 480.;
const PREVIEW_MIN: f32 = 240.;
const PREVIEW_MAX: f32 = 900.;
/// 拉寬的左側欄與預覽，要留這麼多給清單。
const LIST_ROOM: f32 = 360.;
/// 側欄一列裡名稱以外佔掉的：外距與內距各兩邊、圖示、間隔。
const SIDE_ROW_REST: f32 = 66.;

/// 左側欄、預覽窗格現在畫多寬。
#[derive(Clone, Copy)]
pub(super) struct Sides {
    pub sidebar: f32,
    pub preview: f32,
    /// 清單加預覽擠不下時先不畫預覽；視窗變寬自己回來。
    pub fits: bool,
    /// 這個視窗大小下拖得到的最寬。
    sidebar_max: f32,
    preview_max: f32,
}

impl Main {
    /// 沒拖過就是原本的寬度。拖過的寬度只在清單還放得下時照給，視窗放大就回來。
    pub(super) fn sides(&self, window: &Window) -> Sides {
        let width = f32::from(window.viewport_size().width);
        let side_default = if width < 1000. {
            SIDEBAR_NARROW
        } else {
            SIDEBAR_WIDTH
        };
        let preview_default = crate::main_view::preview_width(width);
        let side = self
            .settings
            .sidebar_width
            .map_or(side_default, |w| w.clamp(SIDEBAR_MIN, SIDEBAR_MAX));
        let preview = self
            .settings
            .preview_width
            .map_or(preview_default, |w| w.clamp(PREVIEW_MIN, PREVIEW_MAX));
        let room = width - theme::CARD_GAP - LIST_ROOM;
        let smallest = side.min(side_default) + theme::CARD_GAP + preview.min(preview_default);
        // 單欄也一樣：清單那張卡片至少留兩欄的寬度。
        let fits = width - smallest >= PANE_WITH_PREVIEW * 2.;
        let shown = if self.preview_open && fits {
            preview.min(preview_default)
        } else {
            0.
        };
        let sidebar_max = (room - shown).max(side_default).min(SIDEBAR_MAX);
        let sidebar = side.min(sidebar_max);
        let preview_max = (room - sidebar).max(preview_default).min(PREVIEW_MAX);
        Sides {
            sidebar,
            preview: preview.min(preview_max),
            fits,
            sidebar_max,
            preview_max,
        }
    }

    /// 拖曳分隔處：`moved` 是往右移了多少。
    pub(super) fn drag_edge(&mut self, edge: usize, start_width: f32, moved: f32, window: &Window) {
        let sides = self.sides(window);
        if edge == SIDEBAR_EDGE {
            let width = (start_width + moved).clamp(SIDEBAR_MIN, sides.sidebar_max);
            self.settings.sidebar_width = Some(width);
        } else {
            let width = (start_width - moved).clamp(PREVIEW_MIN, sides.preview_max);
            self.settings.preview_width = Some(width);
        }
    }

    /// 左側欄右邊、預覽窗格左邊的把手；雙按回預設寬度。
    pub(super) fn edge_handle(
        &self,
        edge: usize,
        at: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = if edge == SIDEBAR_EDGE {
            "sidebar-edge"
        } else {
            "preview-edge"
        };
        let dragging = self.resizing.is_some();
        div()
            .id(id)
            .map(|this| match edge == SIDEBAR_EDGE {
                true => this.left(px(at)),
                false => this.right(px(at)),
            })
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor_col_resize()
            // 拖的時候不擋：放開與移動要傳得到整個視窗。
            .when(!dragging, |this| this.occlude())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |m, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    let sides = m.sides(window);
                    if event.click_count == 2 {
                        m.resizing = None;
                        if edge == SIDEBAR_EDGE {
                            m.settings.sidebar_width = None;
                        } else {
                            m.settings.preview_width = None;
                        }
                        m.save_soon(cx);
                    } else {
                        m.resizing = Some(Resizing {
                            column: edge,
                            start_x: event.position.x,
                            start_width: if edge == SIDEBAR_EDGE {
                                sides.sidebar
                            } else {
                                sides.preview
                            },
                        });
                    }
                    cx.notify();
                }),
            )
            .test_support()
    }
}

/// 名稱在這麼寬的地方放不下（會被截掉）。
pub(super) fn cut_off(label: &str, room: f32, selected: bool, window: &Window) -> bool {
    let mut style = TextStyle {
        font_family: UI_FONT.into(),
        ..TextStyle::default()
    };
    if selected {
        style.font_weight = FontWeight::SEMIBOLD;
    }
    let shaped = window.text_system().shape_line(
        SharedString::from(label.to_owned()),
        px(TEXT),
        &[style.to_run(label.len())],
        None,
    );
    f32::from(shaped.width) > room
}

/// 側欄的名稱；放不下就讓整列停上去時顯示完整名稱。
pub(super) fn side_label(
    row: Stateful<Div>,
    label: SharedString,
    room: f32,
    selected: bool,
    id: SharedString,
    window: &Window,
) -> (Stateful<Div>, AnyElement) {
    if !cut_off(&label, room, selected, window) {
        return (row, line(label).flex_1().into_any_element());
    }
    let tip = label.clone();
    let row = row.tooltip(move |window, cx| {
        let tip = tip.clone();
        Tooltip::element(move |_, _| {
            div()
                .id("side-tip")
                .aria_label(tip.clone())
                .child(tip.clone())
                .test_support()
        })
        .build(window, cx)
    });
    let name = line(label)
        .flex_1()
        .id(SharedString::from(format!("cut-{id}")))
        .test_support()
        .into_any_element();
    (row, name)
}

pub(super) fn stacked(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < STACKED
}

fn location_icon(location: &Location) -> IconName {
    match location {
        Location::ThisPc => IconName::Monitor,
        Location::Recent => IconName::Clock,
        Location::Server(_) => IconName::Server,
        Location::Folder(path) if path.parent().is_none() => IconName::HardDrive,
        Location::Folder(_) => IconName::Folder,
        Location::Site { .. } => IconName::Server,
    }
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

/// 麵包屑放不下時要收起的層級，以及要不要畫「…」。`widths` 是每一層實際佔的寬度。
///
/// 目前資料夾最優先：先留最上層和放得下的最後幾層；不行就連最上層一起收；
/// 再不行只剩目前資料夾（由它自己截尾）。
fn elided(widths: &[f32], ellipsis: f32, budget: f32) -> (Range<usize>, bool) {
    let count = widths.len();
    if count <= 1 || widths.iter().sum::<f32>() <= budget {
        return (0..0, false);
    }
    let last = count - 1;
    // 從 `from` 往前多收幾層，最多收到 `first`。
    let keep = |first: usize, mut used: f32| {
        let mut from = last;
        while from > first && used + widths[from - 1] <= budget {
            from -= 1;
            used += widths[from];
        }
        from
    };
    let both_ends = widths[0] + ellipsis + widths[last];
    if count > 2 && both_ends <= budget {
        return (1..keep(1, both_ends), true);
    }
    let tail = ellipsis + widths[last];
    (0..keep(0, tail), tail <= budget)
}

/// 標題列左上的程式圖示：編進執行檔的固定圖片，不讀任何檔案。
pub(super) fn app_icon() -> std::sync::Arc<Image> {
    static ICON: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../../../../assets/fm-title.png");
        std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    })
    .clone()
}

/// 分段切換鈕的外框與其中一格。
fn segments(colors: Palette) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(theme::ITEM_RADIUS))
        .bg(colors.field)
        .when(colors.high_contrast, |this| {
            this.border_1().border_color(colors.outline)
        })
}

fn segment(id: &'static str, label: &'static str, on: bool, colors: Palette) -> Stateful<Div> {
    text_button(id, label, on, colors)
        .h(px(22.))
        .px(px(8.))
        .text_color(if on { colors.text } else { colors.muted })
        .when(on, |this| this.bg(colors.pill).shadow_sm())
        // 高對比：白底上的白色藥丸看不出來，改用選取色。
        .when(on && colors.high_contrast, |this| this.bg(colors.selected))
        // 沒按的那幾格不各自畫框（整組有框），作用中的才分得出來。
        .when(!on, |this| {
            this.bg(transparent_black())
                .border_color(transparent_black())
        })
}

impl Main {
    pub(super) fn title_bar(
        &mut self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.ws.active_index();
        let count = self.ws.tabs().len();
        // 切分頁、開關分頁、改視窗大小之後，作用中的分頁要在畫面上。
        let shown = (active, count, window.viewport_size().width);
        if self.tabs_shown != shown {
            self.tabs_shown = shown;
            self.tab_scroll.scroll_to_item(active);
        }
        let dragging = self.dragging();
        let tabs = self.ws.tabs().iter().enumerate().map(|(index, tab)| {
            let location = &tab.pane().location;
            let selected = index == active;
            div()
                .id(("tab", index))
                .test_support()
                // 擋住後面的拖動區，但滾輪要傳給分頁列。
                .block_mouse_except_scroll()
                .relative()
                .children(dragging.then(|| zone(&self.drop_zones, DropPlace::Tab(index))))
                .h(px(32.))
                .min_w(px(TAB_MIN))
                .max_w(px(TAB_MAX))
                .flex_1()
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(12.))
                .pr(px(6.))
                .rounded(px(theme::ITEM_RADIUS))
                .when(selected, |this| this.bg(colors.pill).shadow_sm())
                .when(!selected, |this| {
                    this.text_color(colors.muted).hover(|s| s.bg(colors.hover))
                })
                .child(crate::main_view::tabs::measure(&self.tab_bounds, index))
                .on_click(cx.listener(move |m, _, w, cx| m.select_tab(index, w, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |m, event: &MouseDownEvent, _, cx| {
                        m.press_tab(index, event.position, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |m, event: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        let at = event.position;
                        m.open_side_menu(at, Side::Tab(index), w, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |m, _, w, cx| m.close_tab(index, w, cx)),
                )
                .child(match location {
                    Location::Folder(path) if path.parent().is_some() => {
                        art::element(Art::Folder, 16., window)
                    }
                    _ => icon(
                        location_icon(location),
                        15.,
                        if selected { colors.text } else { colors.muted },
                    )
                    .into_any_element(),
                })
                .child(line(self.title_of(location)).flex_1())
                .child(
                    div()
                        .id(("close-tab", index))
                        .test_support()
                        .size(px(18.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|s| s.bg(colors.selected_idle))
                        .on_click(cx.listener(move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.close_tab(index, w, cx);
                        }))
                        .child(icon(IconName::X, 12., colors.muted)),
                )
        });
        // 放得下時跟原本一樣寬；放不下就在這一區裡橫向捲（滾輪也可以）。
        let widest = count as f32 * (TAB_MAX + TAB_GAP) - TAB_GAP + TAB_SHADOW * 2.;
        let tabs = div()
            .id("tabs")
            .h_full()
            .flex_1()
            .min_w_0()
            .max_w(px(widest))
            .flex()
            .items_center()
            .gap(px(TAB_GAP))
            .px(px(TAB_SHADOW))
            .mx(px(-TAB_SHADOW))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .children(tabs)
            .test_support();
        TitleBar::new()
            .h(px(theme::TITLE_HEIGHT))
            .bg(transparent_black())
            .border_color(transparent_black())
            .child(
                div()
                    .h_full()
                    // 寬度不由內容撐開，視窗按鈕才不會被分頁推出去。
                    .w_0()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(TAB_GAP))
                    .pr(px(40.))
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .pr(px(6.))
                            .child(img(app_icon()).size(px(16.))),
                    )
                    .child(tabs)
                    .child(
                        icon_button(
                            "new-tab",
                            IconName::Plus,
                            "新分頁 (Ctrl+T)",
                            true,
                            false,
                            colors,
                        )
                        .occlude()
                        .test_support()
                        .on_click(cx.listener(|m, _, w, cx| m.new_tab(w, cx))),
                    ),
            )
    }

    pub(super) fn toolbar(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pane = self.ws.pane();
        let pinned = self.settings.is_pinned(&pane.location);
        let button = |id, name, tip, enabled| {
            icon_button(id, name, tip, enabled, false, colors).test_support()
        };
        let beside = match stacked(window) {
            true => 0.,
            false => self.sides(window).sidebar + theme::CARD_GAP,
        };
        let width = f32::from(window.viewport_size().width) - beside;
        let narrow = width < NARROW;
        let two_rows = width < TWO_ROWS;
        let wrap = width < WRAP;
        let filter_width = if narrow { 150. } else { FILTER_WIDTH };
        let row = || {
            div()
                .h(px(match (wrap, two_rows) {
                    (true, _) => 34.,
                    (false, true) => 42.,
                    (false, false) => theme::TOOLBAR_HEIGHT,
                }))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .px(px(10.))
                .when(wrap, |this| this.flex_wrap().h_auto().px(px(4.)))
        };
        let buttons = row()
            .child(
                button(
                    "back",
                    IconName::ArrowLeft,
                    "上一頁 (Alt+←)",
                    pane.history.can_go_back(),
                )
                .on_click(cx.listener(|m, _, w, cx| m.go_back(w, cx))),
            )
            .child(
                button(
                    "forward",
                    IconName::ArrowRight,
                    "下一頁 (Alt+→)",
                    pane.history.can_go_forward(),
                )
                .on_click(cx.listener(|m, _, w, cx| m.go_forward(w, cx))),
            )
            .child(
                button(
                    "up",
                    IconName::ArrowUp,
                    "上一層 (Alt+↑)",
                    !matches!(pane.location, Location::ThisPc | Location::Recent),
                )
                .on_click(cx.listener(|m, _, w, cx| m.go_up(w, cx))),
            )
            .child(
                button("refresh", IconName::RotateCw, "重新整理 (F5)", true)
                    .on_click(cx.listener(|m, _, _, cx| m.refresh(cx))),
            )
            .child(self.new_folder_button(colors, cx))
            .child(self.undo_button(colors, cx))
            .map(|this| match two_rows {
                true => this.child(div().flex_1()),
                false => this.child(self.address_bar(colors, window, cx)),
            })
            .child(
                icon_button(
                    "pin",
                    if pinned {
                        IconName::PinOff
                    } else {
                        IconName::Pin
                    },
                    if pinned {
                        "取消釘選目前資料夾"
                    } else {
                        "把目前資料夾釘選到常用位置"
                    },
                    !matches!(pane.location, Location::ThisPc | Location::Recent),
                    pinned,
                    colors,
                )
                .test_support()
                .on_click(cx.listener(|m, _, _, cx| m.toggle_pin(cx))),
            )
            .child(if width < SCOPE_ROW {
                self.scope_menu(narrow, colors, cx).into_any_element()
            } else {
                self.scope_buttons(colors, cx).into_any_element()
            })
            .child(
                div()
                    .w(px(filter_width))
                    .h(px(34.))
                    .mx(px(4.))
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(
                        match self.filter.focus_handle(cx).contains_focused(window, cx) {
                            true => colors.accent,
                            false => colors.outline,
                        },
                    )
                    .bg(colors.field)
                    .map(|this| match two_rows {
                        true => this.min_w(px(80.)),
                        false => this.flex_shrink_0(),
                    })
                    .child(
                        Input::new(&self.filter)
                            .small()
                            .appearance(false)
                            .prefix(icon(IconName::Search, 14., colors.muted))
                            .cleanable(true),
                    ),
            )
            .child(
                icon_button(
                    "dual",
                    IconName::Columns2,
                    "雙欄 (F9)",
                    true,
                    self.ws.tab().dual,
                    colors,
                )
                .test_support()
                .on_click(cx.listener(|m, _, w, cx| m.toggle_dual(w, cx))),
            )
            .when(self.can_download(), |this| {
                this.child(
                    icon_button(
                        "downloads-button",
                        IconName::Download,
                        "下載",
                        true,
                        self.loads.open && !self.loads.items.is_empty(),
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(|m, _, _, cx| m.download_button(cx))),
                )
            })
            .when(self.can_connect_ai(), |this| {
                this.child(
                    icon_button(
                        "ai-button",
                        IconName::Bot,
                        "AI 連線",
                        true,
                        self.settings.remote.enabled,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(|m, _, w, cx| m.show_ai_settings(w, cx))),
                )
            })
            // 放在最右邊。
            .child(
                icon_button(
                    "help-button",
                    IconName::CircleQuestionMark,
                    // 提示框另外掛在下面。
                    "",
                    true,
                    false,
                    colors,
                )
                // 選單開著時不要提示框，它會蓋住第一項右邊的「F1」。
                .when(self.files.menu.is_none(), |this| {
                    this.tooltip(|window, cx| {
                        Tooltip::element(|_, _| {
                            div().id("help-tip").test_support().child("說明（F1）")
                        })
                        .build(window, cx)
                    })
                })
                .test_support()
                // 量按鈕的位置。
                .child({
                    let area = self.help_box.clone();
                    canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                })
                // 選單開在按鈕下面、右邊對齊；左邊放不下才改成左邊對齊。
                .on_click(cx.listener(|m, _, w, cx| {
                    let button = m.help_box.get();
                    let right = button.right() - px(MENU_WIDTH);
                    let left = if right < px(0.) { button.left() } else { right };
                    let at = point(left, button.bottom() + px(2.));
                    m.open_side_menu(at, Side::Help, w, cx)
                })),
            );
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(colors.border)
            .child(buttons)
            .when(two_rows, |this| {
                this.child(row().child(self.address_bar(colors, window, cx)))
            })
    }

    /// 量路徑列實際有多寬；按鈕多寡、字型都不用猜。
    fn measure_address(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            move |bounds, _, cx| {
                this.update(cx, |main, cx| {
                    let width = f32::from(bounds.size.width);
                    main.address_box.set(bounds);
                    if main.address_width != width {
                        main.address_width = width;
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

    /// 寬度不夠時的範圍鈕：寫目前的範圍，點開三選一。
    fn scope_menu(
        &self,
        narrow: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = match self.search_scope(self.active_id()) {
            SearchScope::Folder => "資料夾",
            SearchScope::Under => "子資料夾",
            SearchScope::Computer => "整台",
        };
        tabbable(text_button("scope-menu", label, false, colors), colors)
            .flex_shrink_0()
            .px(px(if narrow { 6. } else { 8. }))
            .gap(px(4.))
            .child(icon(IconName::ChevronDown, 12., colors.muted))
            // 清單開著的時候不浮提示，免得蓋住清單。
            .when(self.popup.is_none(), |this| {
                this.tooltip(super::tip("搜尋範圍"))
            })
            .on_click(cx.listener(|m, event: &ClickEvent, _, cx| {
                let at = event.position() + point(px(-40.), px(16.));
                m.open_filter_list(PopupKind::Scope, at, cx);
            }))
            .test_support()
    }

    fn scope_buttons(&self, colors: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.active_id();
        let scope = self.search_scope(id);
        let remote = self.active_remote().is_some();
        // 「本機」、伺服器清單這類地方沒有「子資料夾」可以搜。
        let folder = !remote && path::folder(&self.ws.pane().location).is_some();
        let tip = match (remote, folder) {
            (true, _) => UNDER_REMOTE,
            (false, false) => UNDER_NOWHERE,
            (false, true) => "搜尋這個資料夾和子資料夾",
        };
        let pick = |id: &'static str, label: &'static str, value: SearchScope| {
            tabbable(text_button(id, label, scope == value, colors), colors)
                .h(px(28.))
                .px(px(8.))
                .when(scope != value, |this| {
                    this.bg(transparent_black())
                        .border_color(transparent_black())
                })
                .when(scope == value, |this| this.bg(colors.selected))
                // 遠端資料夾只能過濾目前這一層。
                .when(remote && value != SearchScope::Folder, |this| {
                    this.opacity(0.4)
                })
                .when(!folder && value == SearchScope::Under, |this| {
                    this.opacity(0.4)
                })
                .when(value == SearchScope::Under, |this| {
                    this.tooltip(super::tip(tip))
                })
                .on_click(cx.listener(move |m, _, w, cx| {
                    m.set_scope(value, w, cx);
                    m.focus_filter_box(w, cx);
                }))
                .test_support()
        };
        div()
            .flex()
            .flex_shrink_0()
            .gap(px(2.))
            .p(px(3.))
            .rounded(px(9.))
            .bg(colors.field)
            .when(colors.high_contrast, |this| {
                this.border_1().border_color(colors.outline)
            })
            .child(pick("scope-folder", "這個資料夾", SearchScope::Folder))
            .child(pick("scope-under", "含子資料夾", SearchScope::Under))
            .when(self.can_search(), |this| {
                this.child(pick("scope-computer", "整台電腦", SearchScope::Computer))
            })
    }

    fn new_folder_button(&self, colors: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let remote = self.remote_folder(self.active_id()).is_some();
        let folder = path::folder(&self.ws.pane().location).is_some();
        let tip = if self.can_change_files() || remote {
            "新增資料夾 (Ctrl+Shift+N)"
        } else {
            UNAVAILABLE
        };
        let enabled = self.can_change_files() && folder || remote;
        icon_button(
            "new-folder",
            IconName::FolderPlus,
            tip,
            enabled,
            false,
            colors,
        )
        .test_support()
        .on_click(cx.listener(|m, _, w, cx| {
            m.focus_pane(w, cx);
            m.new_folder(w, cx);
        }))
    }

    fn undo_button(&self, colors: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let next = self.next_undo();
        let tip: SharedString = match (self.can_change_files(), next) {
            (false, _) => UNAVAILABLE.into(),
            (true, Some(token)) => format!("復原：{} (Ctrl+Z)", token.label).into(),
            (true, None) => "沒有可以復原的動作".into(),
        };
        let enabled = self.can_change_files() && next.is_some();
        icon_button("undo", IconName::Undo2, tip, enabled, false, colors)
            .test_support()
            .on_click(cx.listener(|m, _, w, cx| {
                m.focus_pane(w, cx);
                m.undo_last(w, cx);
            }))
    }

    fn address_bar(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let frame = div()
            .id("address-bar")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(34.))
            .mx(px(6.))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(9.))
            .border_1()
            .border_color(colors.outline)
            .bg(colors.field);
        if self.address_editing {
            return frame
                .border_color(colors.accent)
                .child(self.measure_address(cx))
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.address).small().appearance(false)),
                )
                .into_any_element();
        }
        let crumbs = self.crumbs_of(&self.ws.pane().location);
        let mut style = TextStyle {
            font_family: UI_FONT.into(),
            ..TextStyle::default()
        };
        style.color = colors.text;
        let mut bold = style.clone();
        bold.font_weight = FontWeight::BOLD;
        let text_width = |label: &str, style: &TextStyle| {
            let run = style.to_run(label.len());
            let shaped = window.text_system().shape_line(
                SharedString::from(label.to_owned()),
                px(TEXT),
                &[run],
                None,
            );
            f32::from(shaped.width).ceil()
        };
        let widths: Vec<f32> = crumbs
            .iter()
            .enumerate()
            .map(|(index, (label, _))| {
                let chevron = if index + 1 < crumbs.len() {
                    CHEVRON
                } else {
                    0.
                };
                let style = if index + 1 < crumbs.len() {
                    &style
                } else {
                    &bold
                };
                text_width(label, style) + CRUMB_PAD + chevron
            })
            .collect();
        let ellipsis = text_width("…", &style) + 8. + CHEVRON;
        // 扣掉框線、內距和留給「點空白處打路徑」的那一段。第一格還沒量到就全畫。
        let budget = match self.address_width {
            0. => f32::MAX,
            width => width - 2. - 6. - 24.,
        };
        let (skipped, dots) = elided(&widths, ellipsis, budget);
        let last = crumbs.len() - 1;
        let remote = self.active_remote().is_some();
        let mut shown = Vec::new();
        for (index, (label, location)) in crumbs.into_iter().enumerate() {
            if skipped.contains(&index) {
                if dots && index == skipped.start {
                    shown.push(
                        div()
                            .px_1()
                            .text_color(colors.muted)
                            .child("…")
                            .into_any_element(),
                    );
                    // 「…」後面的箭頭列出下一格（看得到的第一格）的同層資料夾。
                    shown.push(if remote {
                        icon(IconName::ChevronRight, 12., colors.muted).into_any_element()
                    } else {
                        crumb_chevron(skipped.end - 1, colors, cx)
                    });
                }
                continue;
            }
            shown.push(
                div()
                    .id(("crumb", index))
                    .test_support()
                    .h(px(26.))
                    .px(px(6.))
                    .when(index == last, |this| this.font_weight(FontWeight::BOLD))
                    .when(index != last, |this| this.text_color(colors.muted))
                    .flex()
                    .items_center()
                    // 只有目前資料夾可以截尾，其他層要嘛完整要嘛收起。
                    .map(|this| match index == last {
                        true => this.min_w_0(),
                        false => this.flex_shrink_0(),
                    })
                    .rounded(px(4.))
                    .hover(|s| s.bg(colors.hover))
                    .on_click(cx.listener(move |m, _, w, cx| {
                        m.go(location.clone(), w, cx);
                        m.focus_pane(w, cx);
                    }))
                    .child(line(label))
                    .into_any_element(),
            );
            if index != last {
                shown.push(if remote {
                    icon(IconName::ChevronRight, 12., colors.muted).into_any_element()
                } else {
                    crumb_chevron(index, colors, cx)
                });
            }
        }
        frame
            .px(px(3.))
            .child(self.measure_address(cx))
            .children(shown)
            .child(
                div()
                    .id("address-blank")
                    .test_support()
                    .flex_1()
                    .min_w(px(24.))
                    .h_full()
                    .cursor_text()
                    .on_click(cx.listener(|m, _, w, cx| m.edit_address(w, cx))),
            )
            .into_any_element()
    }

    pub(super) fn sidebar(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current = self.ws.pane().location.clone();
        let header = |title: &'static str| side_header(title, colors);
        let width = self.sides(window).sidebar;
        let item = |id: SharedString,
                    symbol: IconName,
                    label: SharedString,
                    location: Location,
                    cx: &mut Context<Self>| {
            let selected = location == current;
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
                _ => None,
            };
            let disk = match &location {
                Location::Folder(path) if path.parent().is_none() => self.disk_of(path),
                _ => None,
            };
            let used = disk.map(|d| 1. - (d.free.min(d.total) as f32 / d.total as f32));
            let row = side_row(id.clone(), selected, colors);
            // 磁碟那一列右邊還有用量百分比。
            let room = width - SIDE_ROW_REST - if used.is_some() { 34. } else { 0. };
            let (row, name) = side_label(row, label, room, selected, id.clone(), window);
            let side = location.clone();
            row.test_support()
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
                    Some(used) => {
                        let fill = if used >= 0.9 {
                            colors.full
                        } else {
                            colors.accent
                        };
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
                                    .child(
                                        div().h_full().w(relative(used)).rounded(px(2.)).bg(fill),
                                    ),
                            )
                            .into_any_element()
                    }
                })
        };

        let mut list = div()
            .id("sidebar")
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .pb_2()
            .child(header("常用位置"));
        list = list.child(item(
            "recent".into(),
            IconName::Clock,
            path::RECENT.into(),
            Location::Recent,
            cx,
        ));

        let pins = self.settings.pins.len();
        for (index, saved) in self.settings.pins.iter().enumerate() {
            let location = Location::from(saved);
            let group: SharedString = format!("pin-{index}").into();
            let small = |id: &'static str, name: IconName, tip, enabled: bool| {
                icon_button((id, index), name, tip, enabled, false, colors)
                    .size(px(18.))
                    .test_support()
            };
            let tools = div()
                .flex()
                .absolute()
                .right(px(4.))
                .top(px(7.))
                .rounded(px(4.))
                .bg(colors.card_solid)
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .child(
                    small("pin-up", IconName::ChevronUp, "往上移", index > 0).on_click(
                        cx.listener(move |m, _, _, cx| {
                            cx.stop_propagation();
                            m.settings.move_pin(index, -1);
                            m.save_soon(cx);
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    small(
                        "pin-down",
                        IconName::ChevronDown,
                        "往下移",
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
                    small("unpin", IconName::PinOff, "取消釘選", true).on_click(cx.listener({
                        let location = location.clone();
                        move |m, _, _, cx| {
                            cx.stop_propagation();
                            m.settings.toggle_pin(&location);
                            m.save_soon(cx);
                            cx.notify();
                        }
                    })),
                );
            let label = self.title_of(&location).into();
            let symbol = location_icon(&location);
            list = list.child(item(group, symbol, label, location, cx).child(tools));
        }

        let sections = [
            (PlaceKind::Known, ""),
            (PlaceKind::Drive, "本機磁碟"),
            (PlaceKind::Network, "網路位置"),
        ];
        for (kind, title) in sections {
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
                                    "連線網路磁碟機",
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
            } else if !title.is_empty() {
                list = list.child(header(title));
            }
            if kind == PlaceKind::Drive {
                list = list.child(item(
                    "this-pc".into(),
                    IconName::Monitor,
                    path::THIS_PC.into(),
                    Location::ThisPc,
                    cx,
                ));
            }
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
                list = list.child(item(
                    format!("place-{index}").into(),
                    symbol,
                    place.display.to_string().into(),
                    place.location.clone(),
                    cx,
                ));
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
                        .child(r"在網址列輸入 \\伺服器 再按圖釘"),
                );
            }
        }
        list.children(self.site_rows(width - SIDE_ROW_REST, colors, window, cx))
    }

    /// 狀態列左邊那句話。
    pub fn status_text(&self) -> String {
        let pane = self.ws.pane();
        let listing = &pane.listing;
        if let Some(mut text) = self.results_text(pane.id, listing.matched()) {
            if listing.selected_count() > 0 {
                text.push_str(&format!("，選取 {} 個", listing.selected_count()));
            }
            return text;
        }
        let mut text = if listing.filter().is_empty() {
            format!("{} 個項目", listing.matched())
        } else {
            format!("顯示 {}／{} 個項目", listing.matched(), listing.total())
        };
        let selected = listing.selected_count();
        if selected > 0 {
            text.push_str(&format!("，選取 {selected} 個"));
            if listing.selected_size() > 0 {
                text.push_str(&format!("（{}）", size_text(listing.selected_size())));
            }
        }
        match &pane.state {
            LoadState::Loading => text.push_str("　載入中…"),
            LoadState::Slow => text.push_str("　等待回應…"),
            LoadState::Failed(_) if listing.total() > 0 => text.push_str("　清單不完整"),
            _ => {}
        }
        text
    }

    pub(super) fn status_bar(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pane = self.ws.pane();
        let thumbs = pane.view == ViewMode::Thumbnails;
        let sizes = [
            (ThumbSize::Small, "小"),
            (ThumbSize::Medium, "中"),
            (ThumbSize::Large, "大"),
        ];
        let git = self.git_text(pane.id);
        let ai = self.can_connect_ai() && self.settings.remote.enabled;
        let card =
            f32::from(window.viewport_size().width) - self.sides(window).sidebar - theme::CARD_GAP;
        let tight = card < TIGHT_STATUS;
        let job = self.job_summary(tight, colors, cx);
        // 放不下時先收起「可用空間」：同一排還要放的東西越多，越早收。
        let room = 404.
            + [
                (git.is_some(), 180.),
                (ai, 80.),
                (thumbs, 100.),
                (true, 64.),
                (job.is_some(), 150.),
            ]
            .iter()
            .filter_map(|&(shown, width)| shown.then_some(width))
            .sum::<f32>();
        let available = path::folder(&pane.location)
            .filter(|_| card >= room)
            .and_then(|folder| self.disk_of(folder))
            .map(|disk| format!("可用 {}", size_text(disk.free)));
        div()
            .h(px(theme::STATUS_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(if tight { 4. } else { 6. }))
            .pl(px(if tight { 8. } else { 16. }))
            .pr(px(if tight { 4. } else { 8. }))
            .border_t_1()
            .border_color(colors.border)
            .text_size(px(SMALL))
            .text_color(colors.muted)
            // 左邊的文字放不下就截尾，右邊的按鈕不可以被擠出去。
            .child(
                div()
                    .flex_auto()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(if tight { 4. } else { 6. }))
                    // 項目數最要緊：先讓 Git 那段字讓位。
                    .child(line(self.status_text()).flex_shrink_0().max_w_full())
                    .children(git.map(|text| {
                        line(text)
                            .id("git-status")
                            .when(!tight, |this| this.pl_4())
                            .text_color(colors.accent)
                            .test_support()
                    }))
                    .child(
                        line(self.notice.clone().unwrap_or_default())
                            .flex_1()
                            .when(!tight, |this| this.pl_4())
                            .text_color(colors.warning),
                    ),
            )
            .children(job)
            .when(ai, |this| {
                let label = match (tight, self.ai.clients > 0) {
                    (true, _) => "AI",
                    (false, true) => "AI 已連線",
                    (false, false) => "AI 可連線",
                };
                this.child(
                    text_button("ai-status", label, self.ai.clients > 0, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.show_ai_settings(w, cx)))
                        .test_support(),
                )
            })
            .children(available.map(|text| {
                div()
                    .id("disk-free")
                    .flex_shrink_0()
                    .px(px(8.))
                    .child(text)
                    .test_support()
            }))
            .when(thumbs, |this| {
                this.child(segments(colors).children(sizes.map(|(size, label)| {
                    segment(label, label, pane.thumb == size, colors)
                        .when(tight, |this| this.px(px(5.)))
                        .test_support()
                        .on_click(cx.listener(move |m, _, _, cx| m.set_thumb_size(size, cx)))
                })))
            })
            .child(
                segments(colors).child(
                    segment("show-hidden", "隱藏檔", self.ws.show_hidden(), colors)
                        .when(tight, |this| this.px(px(5.)))
                        .tooltip(|window, cx| Tooltip::new("顯示隱藏檔 (Ctrl+H)").build(window, cx))
                        .test_support()
                        .on_click(cx.listener(|m, _, _, cx| m.toggle_hidden(cx))),
                ),
            )
            .child(
                segments(colors).children(
                    [
                        ("view-details", "詳細", ViewMode::Details),
                        ("view-compact", "精簡", ViewMode::Compact),
                        ("view-list", "清單", ViewMode::List),
                        ("view-thumbs", "縮圖", ViewMode::Thumbnails),
                    ]
                    .map(|(id, label, view)| {
                        segment(id, label, pane.view == view, colors)
                            .when(tight, |this| this.px(px(5.)))
                            .test_support()
                            .on_click(cx.listener(move |m, _, _, cx| m.set_view(view, cx)))
                    }),
                ),
            )
    }
}

/// 箭頭：列出第 `index` 格裡面的資料夾，直接換到旁邊那一個。
fn crumb_chevron(index: usize, colors: Palette, cx: &mut Context<Main>) -> AnyElement {
    div()
        .id(("chevron", index))
        .test_support()
        .flex_shrink_0()
        .w(px(CHEVRON))
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .hover(|s| s.bg(colors.hover))
        .on_click(cx.listener(move |m, event: &ClickEvent, _, cx| {
            let x = event.position().x - px(20.);
            m.open_crumb_list(index, x, cx);
        }))
        .child(icon(IconName::ChevronRight, 12., colors.muted))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::elided;

    #[test]
    fn long_breadcrumbs_keep_the_current_folder() {
        let widths = [40., 30., 80., 90., 50.];
        assert_eq!(elided(&widths, 20., 290.), (0..0, false));
        assert_eq!(elided(&widths, 20., 250.), (1..3, true));
        assert_eq!(elided(&widths, 20., 110.), (1..4, true));
        // 最上層放不下就連它一起收，換目前資料夾完整。
        assert_eq!(elided(&widths, 20., 100.), (0..4, true));
        assert_eq!(elided(&widths, 20., 60.), (0..4, false));
        assert_eq!(elided(&[40., 90.], 20., 100.), (0..1, false));
        assert_eq!(elided(&[40.], 20., 10.), (0..0, false));
    }
}
