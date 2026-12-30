//! 分組與每個資料夾記住的顯示方式。

use std::time::Instant;

use fm_core::group::GroupBy;
use fm_core::listing::{Sort, SortColumn};
use fm_core::pane::ViewMode;
use fm_core::settings::Store;
use gpui_kit::{Modifiers, SharedString, point, px};

use super::*;

const PHOTOS: &str = r"D:\相片";
const MANY: &str = r"D:\一萬個檔案";

impl App {
    fn group(&mut self, by: GroupBy) {
        self.main
            .update(&mut self.cx, |m, cx| m.set_group(Some(by), cx));
        self.settle();
    }

    /// 每一組的標題、項數、是否收合。
    fn headings(&mut self) -> Vec<(String, usize, bool)> {
        self.read(|m| {
            m.ws.pane()
                .listing
                .groups()
                .iter()
                .map(|g| (g.title.clone(), g.count(), g.is_collapsed()))
                .collect()
        })
    }

    fn view_of(&mut self) -> (ViewMode, Option<GroupBy>, Sort) {
        self.read(|m| {
            let pane = m.ws.pane();
            (pane.view, pane.listing.group_by(), pane.listing.sort())
        })
    }

    fn set_view(&mut self, view: ViewMode) {
        self.main.update(&mut self.cx, |m, cx| m.set_view(view, cx));
        self.settle();
    }

    fn cursor_row(&mut self) -> usize {
        self.read(|m| m.ws.pane().listing.cursor_row()).unwrap()
    }

    fn status_line(&mut self) -> String {
        self.read(|m| m.status_text())
    }

    fn id_click(&mut self, id: String) {
        self.cx
            .update(|window, cx| window.click(SharedString::from(id), cx));
        self.settle();
    }
}

#[gpui_kit::test]
fn grouping_from_the_menu_collapses_and_expands(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let total = app.names().len();
    app.keys("menu");
    app.click("sub-分組方式");
    app.click("group-by-類型");
    let heads = app.headings();
    assert!(heads.len() > 1, "{heads:?}");
    assert_eq!(heads.iter().map(|h| h.1).sum::<usize>(), total);
    // 第一組是資料夾；點箭頭收合。
    let folders = heads[0].1;
    app.id_click("fold-0-0".into());
    assert!(app.headings()[0].2);
    assert_eq!(app.names().len(), total - folders);
    assert_eq!(app.status_line(), format!("{total} 個項目"), "收合的也算");
    // 全部收合後清單沒有列，但組還在，不是「空資料夾」。
    app.keys("menu");
    app.click("sub-分組方式");
    app.click("全部收合");
    assert!(app.names().is_empty());
    assert_eq!(app.headings().len(), heads.len());
    app.keys("menu");
    app.click("sub-分組方式");
    app.click("全部展開");
    assert_eq!(app.names().len(), total);
    app.keys("menu");
    app.click("sub-分組方式");
    app.click("group-by-（不分組）");
    assert!(app.headings().is_empty());
    assert_eq!(app.names().len(), total);
}

#[gpui_kit::test]
fn clicking_a_heading_selects_the_group_and_twice_folds_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.group(GroupBy::Kind);
    let folders = app.headings()[0].1;
    app.id_click("group-0-0".into());
    assert_eq!(app.selected(), folders);
    app.cx.update(|window, cx| {
        window.click_with_options("group-0-0", ClickOptions::new().with_count(2), cx)
    });
    app.settle();
    assert!(app.headings()[0].2);
    assert_eq!(app.selected(), 0, "看不到的不留在選取裡");
}

#[gpui_kit::test]
fn arrows_shift_and_typing_follow_what_is_on_screen(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.group(GroupBy::Kind);
    app.set_view(ViewMode::Thumbnails);
    let per = app.read(|m| m.panes[&m.active_id()].per_row);
    let heads = app.headings();
    // 資料夾那一組只有兩個：往下跳到下一組的同一格。
    assert_eq!(heads[0].1, 2);
    app.keys("home right down");
    assert_eq!(app.cursor_row(), 2 + 1);
    app.keys("up");
    assert_eq!(app.cursor_row(), 1);
    app.keys("down down");
    assert_eq!(app.cursor_row(), 2 + 1 + per);
    app.keys("home shift-down");
    assert_eq!(app.selected(), 3, "第 0 列到下一組第一格");
    // 打字跳檔名照畫面順序。
    app.keys("escape");
    app.type_text("IMG_0002");
    let name = app.selected_names();
    assert!(name[0].starts_with("IMG_0002"), "{name:?}");
    // 「清單」檢視左右移一欄。
    app.set_view(ViewMode::List);
    let per = app.read(|m| m.panes[&m.active_id()].per_row);
    app.keys("escape home right");
    assert_eq!(app.cursor_row(), 2, "下一組的第一欄同一列");
    app.keys("right");
    assert_eq!(app.cursor_row(), 2 + per);
}

#[gpui_kit::test]
fn a_box_over_groups_takes_only_items(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.group(GroupBy::Kind);
    app.set_view(ViewMode::Compact);
    let total = app.names().len();
    let from = app.blank(0);
    let first = app.bounds_of(SharedString::from("item-0-0")).center();
    let none = Modifiers::default();
    app.hold_drag(from, first, none);
    app.up(first, none);
    assert_eq!(app.selected(), total);
    // 收合一組之後框不到它。
    app.id_click("fold-0-0".into());
    let shown = app.names().len();
    app.keys("escape");
    let first = app.bounds_of(SharedString::from("item-0-0")).center();
    let from = app.blank(0);
    app.hold_drag(from, first, none);
    app.up(first, none);
    assert_eq!(app.selected(), shown);
    // 空白處到第一列上面的標題：不會多選。
    let from = app.blank(0);
    app.hold_drag(from, from + point(px(5.), px(-20.)), none);
    app.up(from, none);
}

#[gpui_kit::test]
fn each_folder_remembers_how_it_was_shown(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-groups-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mut app = open_extra(cx, PROJECT, Some(folder.clone()), |_, _| {});
    let start = app.view_of();
    app.submit(PHOTOS);
    app.set_view(ViewMode::Thumbnails);
    app.group(GroupBy::Size);
    app.main.update(&mut app.cx, |m, cx| {
        m.sort_by(SortColumn::Size, cx);
    });
    app.settle();
    let photos = app.view_of();
    // 回到看過的資料夾：照它自己的。
    app.submit(PROJECT);
    assert_eq!(app.view_of(), start);
    app.set_view(ViewMode::Compact);
    app.submit(PHOTOS);
    assert_eq!(app.view_of(), photos);
    assert!(!app.headings().is_empty());
    // 沒改過的照預設。
    app.submit(r"D:\專案");
    assert_eq!(app.view_of(), start);
    app.advance(2_000);
    let (saved, _) = Store::new(&folder).load().unwrap();
    let kept = saved
        .folder_view(&fm_core::settings::SavedLocation::Folder(PHOTOS.into()))
        .expect("相片資料夾要記著");
    assert_eq!(kept.view, ViewMode::Thumbnails);
    assert_eq!(kept.group, Some(GroupBy::Size));
    // 只記改過的兩個，走過的不記。
    assert_eq!(saved.folders.len(), 2);
    // 改回跟預設一樣就刪掉。
    app.submit(PROJECT);
    app.set_view(ViewMode::Details);
    app.advance(2_000);
    let (saved, _) = Store::new(&folder).load().unwrap();
    assert_eq!(saved.folders.len(), 1);
}

#[gpui_kit::test]
fn settings_from_1_4_0_look_the_same_after_upgrading(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-upgrade-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let pane = r#"{"location":{"Folder":"D:\\專案\\網站"},"sort":{"column":"Size","descending":true},"view":"Compact","thumb":"Medium"}"#;
    let old = format!(r#"{{"tabs":[{{"panes":[{pane},{pane}],"dual":false,"active":0}}]}}"#);
    std::fs::write(folder.join("settings.json"), old).unwrap();
    let mut app = open_with(cx, None, Some(folder.clone()));
    let used = app.view_of();
    assert_eq!(used.0, ViewMode::Compact);
    assert!(used.2.descending);
    // 沒調過的資料夾照升級前最後用的。
    app.submit(PHOTOS);
    assert_eq!(app.view_of(), used);
    // 只在這個資料夾改：不動預設。
    app.set_view(ViewMode::Thumbnails);
    app.submit(r"D:\專案");
    assert_eq!(app.view_of(), used);
}

#[gpui_kit::test]
fn one_view_can_be_used_for_every_folder(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-everywhere-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mut app = open_extra(cx, PROJECT, Some(folder.clone()), |_, _| {});
    app.set_view(ViewMode::Compact);
    app.submit(PHOTOS);
    app.set_view(ViewMode::Thumbnails);
    app.group(GroupBy::Kind);
    let chosen = app.view_of();
    app.keys("menu");
    app.click("所有資料夾都用這個顯示方式");
    assert_eq!(
        app.read(|m| m.notice.clone()).unwrap(),
        "之後所有資料夾都用這個顯示方式。"
    );
    // 個別紀錄清掉，調過的和沒調過的都跟著變。
    assert!(app.read(|m| m.settings.folders.is_empty()));
    app.submit(PROJECT);
    assert_eq!(app.view_of(), chosen);
    app.submit(r"D:\專案");
    assert_eq!(app.view_of(), chosen);
    app.advance(2_000);
    let (saved, _) = Store::new(&folder).load().unwrap();
    assert!(saved.folders.is_empty());
    assert_eq!(saved.default_prefs().view, ViewMode::Thumbnails);
    assert_eq!(saved.default_prefs().group, Some(GroupBy::Kind));
}

/// `cargo test -p fm-app --test ui ten_thousand -- --nocapture`
#[gpui_kit::test]
fn ten_thousand_files_group_quickly(cx: &mut TestAppContext) {
    let mut app = open(cx, MANY);
    let count = app.names().len();
    for by in [
        GroupBy::Name,
        GroupBy::Modified,
        GroupBy::Kind,
        GroupBy::Size,
    ] {
        let started = Instant::now();
        app.main
            .update(&mut app.cx, |m, cx| m.set_group(Some(by), cx));
        let grouped = started.elapsed();
        app.settle();
        let started = Instant::now();
        app.keys("end");
        let moved = started.elapsed();
        assert_eq!(app.cursor_row(), count - 1);
        let groups = app.headings().len();
        println!("{by:?}：{count} 個分成 {groups} 組 {grouped:?}，按 End {moved:?}（含重畫）");
    }
}
