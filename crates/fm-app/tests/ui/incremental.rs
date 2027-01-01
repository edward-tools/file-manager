//! 知道是哪些名稱有變時只更新它們，不整個重列。

use std::time::Duration;

use super::*;

const HUGE: &str = r"D:\大量資料";

fn write(app: &mut App, folder: &str, files: &[(&str, Option<u64>)]) {
    app.fake.demo.write_outside(Path::new(folder), files);
    app.settle();
}

fn top(app: &mut App) -> String {
    app.read(|m| {
        let pane = m.ws.pane();
        let ui = &m.panes[&pane.id];
        let offset = -f32::from(ui.scroll.0.borrow().base_handle.offset().y);
        let row = (offset / ROW_HEIGHT) as usize;
        pane.listing.entry(row).unwrap().display.to_string()
    })
}

/// 這個名稱那一列離清單上緣多遠。
fn screen_y(app: &mut App, name: &str) -> f32 {
    let row = app.row(name);
    app.read(|m| {
        let ui = &m.panes[&m.active_id()];
        row as f32 * ROW_HEIGHT + f32::from(ui.scroll.0.borrow().base_handle.offset().y)
    })
}

impl App {
    fn click_row(&mut self, row: usize) {
        self.main.update(&mut self.cx, |main, cx| {
            main.ws.pane_mut().listing.click(row);
            cx.notify();
        });
        self.settle();
    }
}

fn statted(app: &App) -> usize {
    app.fake.statted.lock().unwrap().len()
}

#[gpui_kit::test]
fn a_changed_name_is_patched_without_listing_again(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let listed = app.listed();
    let first = app.names()[app.names().len() - 1].clone();
    let row = app.row(&first);
    app.click_row(row);
    write(&mut app, PROJECT, &[("新的.txt", Some(5))]);
    assert!(app.names().contains(&"新的.txt".to_owned()));
    assert_eq!(app.listed(), listed);
    assert_eq!(statted(&app), 1);
    let selected = app.read(|m| m.ws.pane().listing.selected_paths());
    assert_eq!(selected, [Path::new(PROJECT).join(&first)]);
    // 連著寫：最多一秒更新一次，最後一個不會漏。
    for i in 0..10 {
        app.cx
            .background_executor
            .advance_clock(Duration::from_millis(200));
        write(&mut app, PROJECT, &[(&format!("連續{i}.txt"), Some(1))]);
    }
    assert!((3..=6).contains(&statted(&app)), "{}", statted(&app));
    app.cx
        .background_executor
        .advance_clock(Duration::from_secs(2));
    app.settle();
    assert!(app.names().contains(&"連續9.txt".to_owned()));
    assert_eq!(app.listed(), listed);
    write(&mut app, PROJECT, &[("新的.txt", None)]);
    assert!(!app.names().contains(&"新的.txt".to_owned()));
}

#[gpui_kit::test]
fn the_view_stays_where_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, HUGE);
    app.read(|m| {
        let ui = &m.panes[&m.active_id()];
        ui.scroll.scroll_to_item_strict(500, ScrollStrategy::Top);
    });
    app.settle();
    app.settle();
    let before = top(&mut app);
    // 排在最前面的新檔不可以把畫面往下推。
    write(&mut app, HUGE, &[("000.txt", Some(1))]);
    assert_eq!(app.names()[0], "000.txt");
    assert_eq!(top(&mut app), before);
}

#[gpui_kit::test]
fn the_name_being_typed_stays_put(cx: &mut TestAppContext) {
    let mut app = open(cx, HUGE);
    app.read(|m| {
        let ui = &m.panes[&m.active_id()];
        ui.scroll.scroll_to_item_strict(500, ScrollStrategy::Top);
    });
    app.settle();
    app.settle();
    let name = app.names()[505].clone();
    app.click_row(505);
    app.keys("f2");
    app.type_text("改到一半");
    let before = screen_y(&mut app, &name);
    write(&mut app, HUGE, &[("000.txt", Some(1))]);
    app.settle();
    assert!(app.read(|m| m.files.rename.is_some()), "{name}");
    assert_eq!(screen_y(&mut app, &name), before);
    let text = app.read(|m| m.files.rename.as_ref().unwrap().target.path.clone());
    assert_eq!(text, Path::new(HUGE).join(&name));
}

#[gpui_kit::test]
fn too_many_names_list_the_folder_again(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let listed = app.listed();
    let names: Vec<String> = (0..300).map(|i| format!("{i:03}.txt")).collect();
    let files: Vec<(&str, Option<u64>)> = names.iter().map(|n| (n.as_str(), Some(1))).collect();
    write(&mut app, PROJECT, &files);
    assert_eq!(statted(&app), 0);
    assert_eq!(app.listed(), listed + 1);
    assert!(app.names().contains(&"299.txt".to_owned()));
}

#[gpui_kit::test]
fn a_backend_that_cannot_tell_lists_again(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let listed = app.listed();
    app.fake.cannot_stat.store(true, Ordering::SeqCst);
    write(&mut app, PROJECT, &[("新的.txt", Some(5))]);
    assert_eq!(app.listed(), listed + 1);
    assert!(app.names().contains(&"新的.txt".to_owned()));
}
