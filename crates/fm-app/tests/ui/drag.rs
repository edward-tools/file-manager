//! 視窗內拖放：每一種起點與終點、修飾鍵、取消、放不了的地方、衝突。

use fm_app::demo::DemoBackend;
use fm_app::main_view::Dialog;
use fm_core::ops::{Request, Target};
use fm_core::pane::ViewMode;
use gpui_kit::{Bounds, Modifiers, point, px};

use super::*;

const ACTIONS: &str = r"D:\動作測試";
const DEST: &str = r"D:\動作測試\目的地";

type At = Point<Pixels>;

impl App {
    pub(super) fn down(&mut self, at: At, modifiers: Modifiers) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, modifiers);
        self.settle();
    }

    pub(super) fn move_to(&mut self, at: At, modifiers: Modifiers) {
        self.cx
            .simulate_mouse_move(at, MouseButton::Left, modifiers);
        self.settle();
    }

    pub(super) fn up(&mut self, at: At, modifiers: Modifiers) {
        self.cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
        self.settle();
    }

    /// 按住 `from` 拖到 `to`，還不放。
    pub(super) fn hold_drag(&mut self, from: At, to: At, modifiers: Modifiers) {
        self.down(from, modifiers);
        self.move_to(from + point(px(9.), px(3.)), modifiers);
        self.move_to(to, modifiers);
    }

    pub(super) fn drag_drop(&mut self, from: At, to: At, modifiers: Modifiers) {
        self.hold_drag(from, to, modifiers);
        self.up(to, modifiers);
    }

    pub(super) fn bounds_of(&mut self, id: impl Into<gpui_kit::ElementId>) -> Bounds<Pixels> {
        let id = id.into();
        self.cx.update(|window, _| window.find(id).bounds())
    }

    /// 某一欄某個名稱的列或縮圖中心。
    pub(super) fn at(&mut self, pane: usize, name: &str) -> At {
        let row = self.read(|m| {
            let listing = &m.ws.tab().panes[pane].listing;
            (0..listing.len())
                .find(|&row| &*listing.entry(row).unwrap().display == name)
                .unwrap_or_else(|| panic!("第 {pane} 欄沒有 {name}"))
        });
        self.bounds_of(gpui_kit::SharedString::from(format!("item-{pane}-{row}")))
            .center()
    }

    /// 某一欄下方的空白處。
    pub(super) fn blank(&mut self, pane: usize) -> At {
        self.bounds_of(("pane", pane)).bottom_left() + point(px(60.), px(-6.))
    }

    pub(super) fn place(&mut self, name: &str) -> At {
        let id = self.read(|m| {
            let index = m.places.iter().position(|p| &*p.display == name).unwrap();
            gpui_kit::SharedString::from(format!("place-{index}"))
        });
        self.bounds_of(id).center()
    }

    pub(super) fn drag_text(&mut self) -> Option<String> {
        let main = self.main.clone();
        self.cx
            .update(|window, cx| main.read(cx).drag_text(window).map(|t| t.to_string()))
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.ops.prepared()
    }

    fn pane_names(&mut self, pane: usize) -> Vec<String> {
        self.read(|m| {
            let listing = &m.ws.tab().panes[pane].listing;
            (0..listing.len())
                .map(|row| listing.entry(row).unwrap().display.to_string())
                .collect()
        })
    }

    /// 雙欄，右邊開到 `folder`，回到左邊。
    fn right_pane(&mut self, folder: &str) {
        self.keys("f9");
        let at = self.blank(1);
        self.press(at, MouseButton::Left, 1);
        self.submit(folder);
        let at = self.blank(0);
        self.press(at, MouseButton::Left, 1);
    }
}

fn names(items: &[Target]) -> Vec<String> {
    let mut names: Vec<String> = items
        .iter()
        .map(|t| t.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn moved(request: &Request) -> (Vec<String>, String) {
    match request {
        Request::Move { items, into } => (names(items), into.to_string_lossy().into_owned()),
        other => panic!("不是搬移：{other:?}"),
    }
}

fn copied(request: &Request) -> (Vec<String>, String) {
    match request {
        Request::Copy { items, into } => (names(items), into.to_string_lossy().into_owned()),
        other => panic!("不是複製：{other:?}"),
    }
}

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

fn file(name: &str) -> Vec<String> {
    vec![name.to_owned()]
}

#[gpui_kit::test]
fn a_row_dropped_on_a_folder_moves_and_can_be_undone(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "目的地"));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().as_deref(), Some("搬移 1 個項目到 目的地"));
    assert!(app.has("drag-label"));
    app.up(to, NONE);
    assert!(app.drag_text().is_none());
    assert!(!app.has("drag-label"));
    assert_eq!(
        moved(&app.requests()[0]),
        (file("使用中.docx"), DEST.to_owned())
    );
    assert_eq!(app.ops.started_count(), 1);
}

#[gpui_kit::test]
fn the_keys_change_what_the_drop_will_do(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "搬移 1 個項目到 子資料夾");
    // 滑鼠沒動，只按下 Ctrl。
    app.cx.simulate_modifiers_change(Modifiers::control());
    app.settle();
    assert_eq!(app.drag_text().unwrap(), "複製 1 個項目到 子資料夾");
    app.up(to, Modifiers::control());
    assert_eq!(copied(&app.requests()[0]).0, file("使用中.docx"));
}

#[gpui_kit::test]
fn another_disk_copies_unless_shift_is_held(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let from = app.at(0, "使用中.docx");
    // 側欄的「下載」在 C:。
    let to = app.place("下載");
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "複製 1 個項目到 Downloads");
    app.up(to, NONE);
    assert_eq!(
        copied(&app.requests()[0]).1,
        r"C:\Users\demo\Downloads".to_owned()
    );
    let from = app.at(0, "不確定.dat");
    app.drag_drop(from, to, Modifiers::shift());
    assert_eq!(moved(&app.requests()[1]).0, file("不確定.dat"));
}

#[gpui_kit::test]
fn a_drive_in_the_sidebar_and_this_pc_rows(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let from = app.at(0, "使用中.docx");
    let to = app.place("系統 (C:)");
    app.drag_drop(from, to, NONE);
    assert_eq!(copied(&app.requests()[0]).1, r"C:\");
    // 另一欄的「本機」裡，磁碟那一列也可以放。
    app.keys("f9");
    let at = app.blank(1);
    app.press(at, MouseButton::Left, 1);
    app.click("this-pc");
    let at = app.blank(0);
    app.press(at, MouseButton::Left, 1);
    let (from, to) = (app.at(0, "不確定.dat"), app.at(1, "資料 (D:)"));
    app.drag_drop(from, to, NONE);
    assert_eq!(moved(&app.requests()[1]).1, r"D:\");
    // 「本機」的空白處不能放。
    let (from, to) = (app.at(0, "超大影片.mp4"), app.blank(1));
    app.drag_drop(from, to, NONE);
    assert_eq!(app.requests().len(), 2);
}

#[gpui_kit::test]
fn the_other_panes_blank_takes_the_whole_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.right_pane(DEST);
    app.pick("使用中.docx");
    app.click_item("不確定.dat", ctrl());
    app.click_item("超大影片.mp4", ctrl());
    // 按住已選取的：按下不改選取。
    let from = app.at(0, "不確定.dat");
    app.down(from, NONE);
    assert_eq!(app.selected(), 3);
    let to = app.blank(1);
    app.move_to(from + point(px(9.), px(0.)), NONE);
    app.move_to(to, NONE);
    assert_eq!(app.drag_text().unwrap(), "搬移 3 個項目到 目的地");
    app.up(to, NONE);
    let (items, into) = moved(&app.requests()[0]);
    assert_eq!(items, ["不確定.dat", "使用中.docx", "超大影片.mp4"]);
    assert_eq!(into, DEST);
    assert!(app.pane_names(1).contains(&"超大影片.mp4".to_owned()));
}

#[gpui_kit::test]
fn a_click_on_a_selection_narrows_it_only_on_release(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("使用中.docx");
    app.click_item("不確定.dat", ctrl());
    let at = app.at(0, "不確定.dat");
    app.down(at, NONE);
    assert_eq!(app.selected(), 2);
    // 不到 5 像素不算拖。
    app.move_to(at + point(px(3.), px(2.)), NONE);
    assert!(app.drag_text().is_none());
    app.up(at + point(px(3.), px(2.)), NONE);
    assert_eq!(app.selected_names(), ["不確定.dat"]);
    // Ctrl 點已選取的照舊取消它，Shift 照舊延伸。
    app.click_item("使用中.docx", ctrl());
    assert_eq!(app.selected(), 2);
    app.click_item("使用中.docx", ctrl());
    assert_eq!(app.selected_names(), ["不確定.dat"]);
    app.click_item("超大影片.mp4", shift());
    let selected = app.selected();
    app.click_item("超大影片.mp4", shift());
    assert_eq!(app.selected(), selected);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn ctrl_dragging_a_selection_copies_all_of_it(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("使用中.docx");
    app.click_item("不確定.dat", ctrl());
    let (from, to) = (app.at(0, "不確定.dat"), app.at(0, "子資料夾"));
    app.drag_drop(from, to, Modifiers::control());
    assert_eq!(copied(&app.requests()[0]).0, ["不確定.dat", "使用中.docx"]);
}

#[gpui_kit::test]
fn dragging_an_unselected_row_takes_only_that_row(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("使用中.docx");
    app.click_item("超大影片.mp4", ctrl());
    let (from, to) = (app.at(0, "不確定.dat"), app.at(0, "子資料夾"));
    app.drag_drop(from, to, Modifiers::control());
    assert_eq!(copied(&app.requests()[0]).0, file("不確定.dat"));
}

#[gpui_kit::test]
fn escape_and_leaving_the_window_cancel(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("使用中.docx");
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    app.keys("escape");
    assert!(app.drag_text().is_none());
    // 放開時什麼都不做，Esc 也沒有順便取消選取。
    app.up(to, NONE);
    assert_eq!(app.selected_names(), ["使用中.docx"]);
    app.hold_drag(from, to, NONE);
    app.cx.deactivate_window();
    app.settle();
    assert!(app.drag_text().is_none());
    app.up(to, NONE);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn a_release_that_was_never_seen_does_not_drop_later(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    app.cx.simulate_mouse_move(to, None, NONE);
    app.settle();
    assert!(app.drag_text().is_none());
    app.up(to, NONE);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn back_where_it_was_or_into_itself_does_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let from = app.at(0, "使用中.docx");
    let to = app.blank(0);
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "不能放到這裡");
    app.up(to, NONE);
    // 資料夾拖到自己身上、拖到側欄裡自己底下。
    let folder = app.at(0, "子資料夾");
    let own = folder + point(px(120.), px(0.));
    app.hold_drag(folder, own, Modifiers::control());
    assert_eq!(app.drag_text().unwrap(), "不能放到這裡");
    app.up(own, Modifiers::control());
    // 檔案列不是目的地：等於放回原來的資料夾。
    let other = app.at(0, "不確定.dat");
    app.drag_drop(from, other, NONE);
    assert!(app.requests().is_empty());
    assert!(!app.has("dialog"));
}

#[gpui_kit::test]
fn a_folder_cannot_go_under_itself(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.right_pane(DEST);
    let (from, to) = (app.at(0, "目的地"), app.at(1, "子資料夾"));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "不能放到這裡");
    app.up(to, NONE);
    let to = app.blank(1);
    app.drag_drop(from, to, NONE);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn conflicts_still_ask_first(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "會取代的.txt"), app.at(0, "目的地"));
    app.drag_drop(from, to, NONE);
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Conflicts { .. }))));
    assert_eq!(app.ops.started_count(), 0);
    app.keys("escape");
    assert_eq!(app.ops.started_count(), 0);
    app.drag_drop(from, to, NONE);
    app.click("all-keep");
    app.click("dialog-continue");
    assert_eq!(app.ops.started_count(), 1);
    assert!(!app.names().contains(&"會取代的.txt".to_owned()));
    app.keys("ctrl-z");
    assert!(app.names().contains(&"會取代的.txt".to_owned()));
}

#[gpui_kit::test]
fn what_was_pressed_is_what_gets_moved(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let from = app.at(0, "超大影片.mp4");
    app.down(from, NONE);
    let pressed = app.read(|m| m.ws.pane().listing.selected_paths());
    // 還沒起拖，清單就重排了：同一個位置換成別的檔。
    app.outside(Request::CreateFolder {
        parent: ACTIONS.into(),
        name: "000".into(),
    });
    app.move_to(from + point(px(9.), px(0.)), NONE);
    let to = app.at(0, "子資料夾");
    app.move_to(to, NONE);
    app.up(to, NONE);
    let requests = app.requests();
    let Some(Request::Move { items, .. }) = requests.last() else {
        panic!("{requests:?}");
    };
    assert_eq!(items[0].path, pressed[0]);
    assert!(items[0].id.is_some());
}

#[gpui_kit::test]
fn a_file_that_vanished_mid_drag_is_reported_not_replaced(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "會取代的.txt"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    let gone = app.read(|m| {
        let listing = &m.ws.pane().listing;
        let entry = listing.cursor_entry().unwrap();
        Target {
            path: entry.location.clone(),
            id: entry.id,
        }
    });
    app.outside(Request::Recycle { items: vec![gone] });
    let before = app.ops.started_count();
    let to = app.at(0, "子資料夾");
    app.move_to(to, NONE);
    app.up(to, NONE);
    assert_eq!(app.ops.started_count(), before);
    assert!(app.read(|m| !m.files.reports.is_empty()));
}

#[gpui_kit::test]
fn thumbnails_drag_the_same_way(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.right_pane(DEST);
    app.main
        .update(&mut app.cx, |m, cx| m.set_view(ViewMode::Thumbnails, cx));
    app.settle();
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.drag_drop(from, to, NONE);
    assert_eq!(moved(&app.requests()[0]).1, r"D:\動作測試\子資料夾");
    let (from, to) = (app.at(0, "不確定.dat"), app.at(1, "子資料夾"));
    app.drag_drop(from, to, NONE);
    assert_eq!(moved(&app.requests()[1]).1, r"D:\動作測試\目的地\子資料夾");
}

#[gpui_kit::test]
fn a_nas_only_takes_copies(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.right_pane(r"\\nas\home");
    let (from, to) = (app.at(0, "使用中.docx"), app.blank(1));
    app.hold_drag(from, to, Modifiers::shift());
    assert_eq!(app.drag_text().unwrap(), "複製 1 個項目到 home");
    app.up(to, Modifiers::shift());
    assert_eq!(copied(&app.requests()[0]).1, r"\\nas\home");
    // 從 NAS 拖出來也一樣。
    let (from, to) = (app.at(1, "Drive"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "複製 1 個項目到 子資料夾");
    app.keys("escape");
}

#[gpui_kit::test]
fn resting_on_a_tab_switches_to_it(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.click("new-tab");
    app.submit(DEST);
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    let from = app.at(0, "使用中.docx");
    let tab = app.bounds_of(("tab", 1usize)).center();
    app.hold_drag(from, tab, NONE);
    app.advance(500);
    assert_eq!(app.read(|m| m.ws.active_index()), 0);
    // 移開就重新算。
    let away = app.blank(0);
    app.move_to(away, NONE);
    app.advance(500);
    app.move_to(tab, NONE);
    app.advance(400);
    assert_eq!(app.read(|m| m.ws.active_index()), 0);
    app.advance(400);
    assert_eq!(app.read(|m| m.ws.active_index()), 1);
    // 切過去之後放在那一頁的空白處。
    let to = app.blank(0);
    app.move_to(to, NONE);
    assert_eq!(app.drag_text().unwrap(), "搬移 1 個項目到 目的地");
    app.up(to, NONE);
    assert_eq!(
        moved(&app.requests()[0]),
        (file("使用中.docx"), DEST.to_owned())
    );
}

#[gpui_kit::test]
fn dropping_on_a_tab_itself_does_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.click("new-tab");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    let from = app.at(0, "使用中.docx");
    let tab = app.bounds_of(("tab", 1usize)).center();
    app.drag_drop(from, tab, NONE);
    app.advance(1000);
    assert_eq!(app.read(|m| m.ws.active_index()), 0);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn the_edges_of_a_long_list_scroll(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\大量資料");
    let second = app.names()[1].clone();
    let from = app.center(&second);
    let area = app.read(|m| m.panes[&m.active_id()].size);
    let pane = app.bounds_of(("pane", 0usize));
    let bottom = point(from.x, pane.bottom() - px(8.));
    assert!(area.height > px(100.));
    app.hold_drag(from, bottom, NONE);
    for _ in 0..10 {
        app.advance(30);
    }
    let (down, _) = app.scroll_offset();
    assert!(down > 50., "{down}");
    let top = point(from.x, pane.bottom() - area.height + px(8.));
    app.move_to(top, NONE);
    for _ in 0..30 {
        app.advance(30);
    }
    assert_eq!(app.scroll_offset().0, 0.);
    app.keys("escape");
    let after = app.scroll_offset().0;
    app.advance(300);
    assert_eq!(app.scroll_offset().0, after);
}

#[gpui_kit::test]
fn search_results_only_copy(cx: &mut TestAppContext) {
    let mut search = None;
    let mut app = open_extra(cx, ACTIONS, None, |demo: &DemoBackend, options| {
        let fake = Arc::new(demo.search());
        search = Some(fake.clone());
        options.search = Some(fake);
    });
    app.right_pane(r"D:\專案");
    app.keys("ctrl-shift-f");
    app.type_text("readme");
    app.advance(250);
    // 搜尋結果的名稱欄比較窄：列中間可能是「所在資料夾」欄，那裡拉是框選。
    let row = app.bounds_of("item-0-0");
    let from = point(row.left() + px(40.), row.center().y);
    let to = app.blank(1);
    app.hold_drag(from, to, Modifiers::shift());
    assert_eq!(app.drag_text().unwrap(), "複製 1 個項目到 專案");
    app.up(to, Modifiers::shift());
    assert!(matches!(app.requests()[0], Request::Copy { .. }));
    // 搜尋結果那一欄本身不是目的地。
    let (from, to) = (app.at(1, "website"), app.blank(0));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.drag_text().unwrap(), "1 個項目");
    app.up(to, NONE);
    assert_eq!(app.requests().len(), 1);
}

impl App {
    /// 拖著停在原地這麼久。
    fn dwell(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(750));
        self.settle();
    }
}

#[gpui_kit::test]
fn resting_on_a_folder_opens_it_and_dropping_there_stays(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    assert_eq!(app.location(), ACTIONS);
    app.dwell();
    assert_eq!(app.location(), r"D:\動作測試\子資料夾");
    let at = app.blank(0);
    app.move_to(at, NONE);
    app.up(at, NONE);
    assert_eq!(
        moved(&app.requests()[0]),
        (file("使用中.docx"), r"D:\動作測試\子資料夾".to_owned())
    );
    assert_eq!(app.location(), r"D:\動作測試\子資料夾");
}

#[gpui_kit::test]
fn a_cancelled_or_refused_drag_goes_back_where_it_started(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    app.dwell();
    app.keys("escape");
    app.up(to, NONE);
    assert_eq!(app.location(), ACTIONS);
    assert!(app.requests().is_empty());
    // 上一頁沒有多出打開過的那一層。
    assert!(!app.read(|m| m.ws.pane().history.can_go_back()));

    // 放到放不了的地方也一樣。
    let from = app.at(0, "使用中.docx");
    let to = app.at(0, "子資料夾");
    app.hold_drag(from, to, NONE);
    app.dwell();
    let nowhere = app.bounds_of("address-bar").top_right() + point(px(-3.), px(3.));
    app.move_to(nowhere, NONE);
    app.up(nowhere, NONE);
    assert_eq!(app.location(), ACTIONS);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn a_breadcrumb_and_the_sidebar_open_the_same_way(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\動作測試\子資料夾");
    app.right_pane(ACTIONS);
    let from = app.at(1, "使用中.docx");
    let crumb = app.bounds_of(("crumb", 1usize)).center();
    app.hold_drag(from, crumb, NONE);
    app.dwell();
    // 麵包屑是作用中那一欄的。
    let at = app.read(|m| m.ws.pane().location.clone());
    assert_eq!(at, fm_core::api::Location::Folder(r"D:\".into()));
    app.keys("escape");
    app.up(crumb, NONE);
    assert_eq!(app.location(), ACTIONS);

    let from = app.at(1, "使用中.docx");
    let to = app.place("下載");
    app.hold_drag(from, to, NONE);
    app.dwell();
    assert_eq!(app.location(), r"C:\Users\demo\Downloads");
    app.up(to, NONE);
    assert_eq!(app.location(), r"C:\Users\demo\Downloads");
}

#[gpui_kit::test]
fn a_drop_that_ends_up_doing_nothing_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    // 停住打開「目的地」再放在空白處；那裡有同名的，要問。
    let drop_inside = |app: &mut App| {
        let (from, to) = (app.at(0, "會取代的.txt"), app.at(0, "目的地"));
        app.hold_drag(from, to, NONE);
        app.dwell();
        assert_eq!(app.location(), DEST);
        let at = app.blank(0);
        app.move_to(at, NONE);
        app.up(at, NONE);
        assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Conflicts { .. }))));
        // 還在問：先留著。
        assert_eq!(app.location(), DEST);
    };
    drop_inside(&mut app);
    app.keys("escape");
    assert_eq!(app.location(), ACTIONS);
    assert_eq!(app.ops.started_count(), 0);

    drop_inside(&mut app);
    app.click("all-keep");
    app.click("dialog-continue");
    assert_eq!(app.ops.started_count(), 1);
    assert_eq!(app.location(), DEST);
}

#[gpui_kit::test]
fn dropping_on_the_shelf_after_opening_a_folder_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let (from, to) = (app.at(0, "使用中.docx"), app.at(0, "子資料夾"));
    app.hold_drag(from, to, NONE);
    app.dwell();
    let size = app.cx.update(|window, _| window.viewport_size());
    let status = point(size.width * 0.6, size.height - px(14.));
    app.move_to(status, NONE);
    app.up(status, NONE);
    assert_eq!(app.read(|m| m.shelf.items.len()), 1);
    assert_eq!(app.location(), ACTIONS);
    assert!(app.requests().is_empty());
}
