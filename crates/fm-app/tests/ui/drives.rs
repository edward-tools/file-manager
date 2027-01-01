//! 「本機」頁的磁碟欄位、磁碟預覽與側欄的剩餘空間提示。

use fm_core::drive::Health;
use fm_core::listing::SortColumn;

use super::*;

const DATA: &str = r"D:\";

fn this_pc(cx: &mut TestAppContext, fake: Fake) -> App {
    let mut app = open_fake(cx, fake, Some(r"D:\"), None);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(600.)));
    app.settle();
    app.click("this-pc");
    app
}

/// 按欄位標題。
fn header(app: &mut App, position: usize) {
    let at = app.bounds_of(("sort", position)).center();
    app.press(at, MouseButton::Left, 1);
}

/// 清單上每一列的磁碟代號。
fn letters(app: &mut App) -> Vec<String> {
    app.read(|m| {
        let listing = &m.ws.pane().listing;
        (0..listing.len())
            .map(|row| {
                let path = &listing.entry(row).unwrap().location;
                path.to_string_lossy()[..1].to_owned()
            })
            .collect()
    })
}

fn facts(app: &mut App) -> Vec<(String, String)> {
    app.read(|m| {
        let facts = &m.preview.as_ref().unwrap().facts;
        facts
            .iter()
            .map(|(label, value)| ((*label).to_owned(), value.to_string()))
            .collect()
    })
}

fn row_of(app: &mut App, letter: &str) {
    let name = app
        .names()
        .into_iter()
        .find(|n| n.contains(letter))
        .unwrap();
    app.pick(&name);
}

fn sort_column(app: &mut App) -> SortColumn {
    app.read(|m| m.ws.pane().listing.sort().column)
}

#[gpui_kit::test]
fn each_drive_column_sorts_and_unreadable_ones_stay_last(cx: &mut TestAppContext) {
    let fake = fake();
    // D 槽一直沒回應。
    fake.hold_info.lock().unwrap().insert(DATA.into());
    let mut app = this_pc(cx, fake);
    assert_eq!(letters(&mut app), ["C", "D", "Z"]);
    let disks = app.read(|m| {
        let listing = &m.ws.pane().listing;
        (0..listing.len())
            .map(|row| {
                let entry = listing.entry(row).unwrap();
                let facts = entry.drive.as_ref();
                facts.and_then(|f| f.disk_text(&entry.type_name))
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(disks[0].as_deref(), Some("Demo NVMe 1TB，NVMe SSD"));
    assert_eq!(disks[1], None);
    assert_eq!(disks[2].as_deref(), Some("網路磁碟"));

    // 使用比例：C 62%、Z 62% 上下、D 91%。
    header(&mut app, 1);
    assert_eq!(sort_column(&mut app), SortColumn::Usage);
    assert_eq!(letters(&mut app).last().unwrap(), "D");
    header(&mut app, 1);
    assert_eq!(letters(&mut app)[0], "D");
    // 硬碟：D 還沒查到，遞增遞減都在最後。
    header(&mut app, 4);
    assert_eq!(sort_column(&mut app), SortColumn::Disk);
    assert_eq!(letters(&mut app), ["C", "Z", "D"]);
    header(&mut app, 4);
    assert_eq!(letters(&mut app), ["Z", "C", "D"]);
    header(&mut app, 2);
    assert_eq!(letters(&mut app), ["D", "C", "Z"]);
    header(&mut app, 3);
    assert_eq!(sort_column(&mut app), SortColumn::Format);
    assert_eq!(letters(&mut app).last().unwrap(), "D");
}

#[gpui_kit::test]
fn the_preview_of_a_drive_asks_for_health_only_while_open(cx: &mut TestAppContext) {
    let mut app = this_pc(cx, fake());
    row_of(&mut app, "(D:)");
    assert!(
        app.fake.health_asked.lock().unwrap().is_empty(),
        "沒開預覽不問"
    );
    app.keys("space");
    assert_eq!(*app.fake.health_asked.lock().unwrap(), [vec![1]]);
    let shown = facts(&mut app);
    let want = [
        ("型號", "Demo HDD 2TB"),
        ("類型", "傳統硬碟"),
        ("接法", "SATA"),
        ("實際容量", "1.8 TB"),
        ("同一顆上的其他磁碟", "無"),
        ("健康狀態", "正常"),
        ("格式", "NTFS"),
    ];
    for (label, value) in want {
        assert!(
            shown.iter().any(|f| f.0 == label && f.1 == value),
            "{label} {value}：{shown:?}"
        );
    }
    row_of(&mut app, "(Z:)");
    let shown = facts(&mut app);
    assert_eq!(shown[0], ("類型".to_owned(), "網路磁碟".to_owned()));
    assert!(!shown.iter().any(|f| f.0 == "健康狀態"), "{shown:?}");
    assert_eq!(app.fake.health_asked.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn a_folder_keeps_its_own_columns_and_sort(cx: &mut TestAppContext) {
    let mut app = this_pc(cx, fake());
    header(&mut app, 1);
    let name = app
        .names()
        .into_iter()
        .find(|n| n.contains("(C:)"))
        .unwrap();
    app.click_item(&name, ClickOptions::new());
    app.keys("enter");
    assert_eq!(app.location(), r"C:\");
    assert_eq!(sort_column(&mut app), SortColumn::Name);
    // 資料夾第一欄仍是修改日期。
    header(&mut app, 1);
    assert_eq!(sort_column(&mut app), SortColumn::Modified);
}

#[gpui_kit::test]
fn the_sidebar_drive_says_how_much_is_free(cx: &mut TestAppContext) {
    let mut app = this_pc(cx, fake());
    let at = app.place(r"系統 (C:)");
    app.cx.simulate_mouse_move(at, None, Modifiers::default());
    app.advance(1000);
    let tip = app.cx.update(|window, _| {
        window.refresh();
        window
            .try_find("side-tip")
            .and_then(|tip| tip.label().map(str::to_owned))
    });
    assert_eq!(tip.as_deref(), Some("可用 354 GB，共 931 GB"));
}

fn held_health(cx: &mut TestAppContext) -> App {
    let fake = fake();
    fake.hold_health
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let mut app = this_pc(cx, fake);
    row_of(&mut app, "(D:)");
    app.keys("space");
    app
}

fn asked(app: &App) -> Vec<Vec<u32>> {
    app.fake.health_asked.lock().unwrap().clone()
}

/// 放行最早那一個還沒回的健康查詢。
fn answer(app: &mut App, health: Health) {
    let sender = app.fake.held_health.lock().unwrap().remove(0);
    sender.try_send(Ok(vec![health])).unwrap();
    app.settle();
}

fn health_shown(app: &mut App) -> String {
    let shown = facts(app);
    let row = shown.into_iter().find(|f| f.0 == "健康狀態");
    row.unwrap().1
}

#[gpui_kit::test]
fn only_one_health_query_runs_at_a_time(cx: &mut TestAppContext) {
    let mut app = held_health(cx);
    // 關掉再開、換別顆：上一個沒回來都不再問。
    app.keys("space");
    app.keys("space");
    row_of(&mut app, "(C:)");
    assert_eq!(asked(&app), [vec![1]]);
    answer(&mut app, Health::Warning);
    assert_eq!(asked(&app), [vec![1], vec![0]]);
    assert_eq!(health_shown(&mut app), "讀取中…");
    answer(&mut app, Health::Normal);
    assert_eq!(health_shown(&mut app), "正常");
}

#[gpui_kit::test]
fn a_drive_change_drops_the_old_health_answer(cx: &mut TestAppContext) {
    let mut app = held_health(cx);
    let sender = app.fake.drives.lock().unwrap().clone().expect("要訂閱通知");
    sender.try_send(1 << 3).unwrap();
    app.advance(1000);
    answer(&mut app, Health::Warning);
    assert_eq!(asked(&app), [vec![1], vec![1]]);
    assert_eq!(health_shown(&mut app), "讀取中…");
    answer(&mut app, Health::Normal);
    assert_eq!(health_shown(&mut app), "正常");
}

#[gpui_kit::test]
fn a_disk_that_went_to_sleep_keeps_what_was_known(cx: &mut TestAppContext) {
    let mut app = this_pc(cx, fake());
    app.fake.sleeping.lock().unwrap().insert(DATA.into());
    app.keys("f5");
    let shown = app.read(|m| {
        let all = m.ws.pane().listing.all_entries().iter();
        let found = all
            .filter_map(|e| e.drive.as_deref())
            .filter_map(|f| f.info.as_ref())
            .find(|i| i.disks.iter().any(|d| d.asleep));
        found.map(|i| (i.format.clone(), i.disks[0].model.clone()))
    });
    let want = (Some("NTFS".to_owned()), "Demo HDD 2TB".to_owned());
    assert_eq!(shown, Some(want));
    row_of(&mut app, "(D:)");
    app.keys("space");
    let shown = facts(&mut app);
    assert!(shown.iter().any(|f| f.1 == "Demo HDD 2TB"), "{shown:?}");
    assert!(!shown.iter().any(|f| f.0 == "健康狀態"), "{shown:?}");
    assert!(app.fake.health_asked.lock().unwrap().is_empty());
}
