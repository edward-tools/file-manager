//! 資料夾一直在變的時候不可以一直重列。

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::*;

#[gpui_kit::test]
fn a_folder_that_keeps_changing_is_listed_at_most_once_a_second(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let add = |app: &mut App, after: u64, name: &str| {
        advance(app, after);
        app.fake.demo.add_file(Path::new(PROJECT), name);
        app.settle();
    };
    let shows = |app: &mut App, name: &str| app.names().iter().any(|n| n == name);
    let start = app.listed();
    // 單獨一個新檔：馬上出現。
    add(&mut app, 0, "單獨.txt");
    assert!(shows(&mut app, "單獨.txt"));
    assert_eq!(app.listed(), start + 1);
    // 接下來每 0.2 秒一個，共 5 秒：頭一下照做，之後每秒一次。
    for i in 0..25 {
        add(&mut app, 200, &format!("連續{i:02}.txt"));
    }
    let busy = app.listed() - start;
    assert!((5..=8).contains(&busy), "重列了 {busy} 次");
    // 停下來一秒內，最後一個一定在清單裡。
    advance(&mut app, 1_000);
    assert!(shows(&mut app, "連續24.txt"));
    // 之後偶爾多一個又是馬上。
    advance(&mut app, 3_000);
    add(&mut app, 0, "之後.txt");
    assert!(shows(&mut app, "之後.txt"));
}

/// 清單由測試自己送；回傳「列過幾次」。
fn held(app: &App) -> usize {
    app.fake.held.lock().unwrap().len()
}

fn advance(app: &mut App, millis: u64) {
    app.cx
        .background_executor
        .advance_clock(Duration::from_millis(millis));
    app.settle();
}

fn touch(app: &mut App) {
    app.fake.demo.touch(Path::new(PROJECT));
    app.settle();
}

fn finish(app: &mut App, event: ListEvent) {
    app.fake.sender().try_send(event).unwrap();
    advance(app, 50);
}

fn slow_folder(cx: &mut TestAppContext) -> App {
    let fake = fake();
    fake.hold.lock().unwrap().insert(PROJECT.into());
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    finish(&mut app, ListEvent::Done);
    advance(&mut app, 5_000);
    app
}

#[gpui_kit::test]
fn a_folder_that_takes_long_to_list_still_rests_between_listings(cx: &mut TestAppContext) {
    let mut app = slow_folder(cx);
    touch(&mut app);
    assert_eq!(held(&app), 2);
    // 每次都列兩秒，期間一直有變更。
    let mut lists = 2;
    for _ in 0..3 {
        advance(&mut app, 2_000);
        touch(&mut app);
        finish(&mut app, ListEvent::Done);
        lists = held(&app);
    }
    // 這時剛列完、還有沒列到的變更：要隔一下，不可以立刻又列。
    advance(&mut app, 500);
    assert_eq!(held(&app), lists);
    advance(&mut app, 600);
    assert_eq!(held(&app), lists + 1, "最後一次變更要列到");
}

#[gpui_kit::test]
fn a_change_during_a_failed_listing_is_not_lost(cx: &mut TestAppContext) {
    let mut app = slow_folder(cx);
    touch(&mut app);
    touch(&mut app);
    let before = held(&app);
    finish(
        &mut app,
        ListEvent::Failed(FmError {
            kind: ErrorKind::Unreachable,
            message: "連不上".into(),
            code: Some(53),
        }),
    );
    advance(&mut app, 2_000);
    assert_eq!(held(&app), before + 1);
}

#[gpui_kit::test]
fn a_relist_keeps_a_half_shown_top_row(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\相片");
    app.main.update(&mut app.cx, |m, cx| {
        let scroll = &m.panes[&m.active_id()].scroll;
        let handle = scroll.0.borrow().base_handle.clone();
        handle.set_offset(gpui_kit::point(
            gpui_kit::px(0.),
            gpui_kit::px(-(ROW_HEIGHT * 40.5)),
        ));
        cx.notify();
    });
    app.settle();
    let before = app.scroll_offset().0;
    app.fake.demo.touch(Path::new(r"D:\相片"));
    app.settle();
    assert!((app.scroll_offset().0 - before).abs() < 0.5);
}

/// 改名、刪除做到一半時，排好的重列不可以又把資料夾開住。
#[gpui_kit::test]
fn a_delayed_relist_is_dropped_when_the_folder_is_being_changed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let spec = Path::new(PROJECT).join("spec");
    app.keys("f9");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.submit(&spec.to_string_lossy());
    advance(&mut app, 3_000);
    for _ in 0..3 {
        advance(&mut app, 100);
        app.fake.demo.touch(&spec);
        app.settle();
    }
    app.cx
        .update(|window, cx| window.click(("pane", 0usize), cx));
    app.settle();
    app.ops.hold_jobs.store(true, Ordering::SeqCst);
    app.click_item("spec", ClickOptions::new());
    app.keys("delete");
    assert_eq!(app.ops.started_count(), 1, "刪除要已經在做");
    let before = app.listed();
    advance(&mut app, 3_000);
    assert_eq!(app.listed(), before);
}
