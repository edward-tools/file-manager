//! 加出來的欄位：標題列右鍵勾選、背景讀照片資料、拖曳換順序、每個資料夾各自記住。

use fm_core::columns::Column;
use fm_core::listing::SortColumn;
use gpui_kit::{point, px};

use super::*;

const PHOTOS: &str = r"D:\相片";

fn shown(app: &mut App) -> Vec<Column> {
    app.read(|m| {
        let columns = m.ws.pane().columns.unwrap_or_default();
        columns.shown().collect()
    })
}

fn reads(app: &App) -> Vec<usize> {
    let reads = app.fake.media_reads.lock().unwrap();
    reads.iter().map(Vec::len).collect()
}

fn read_count(app: &mut App) -> usize {
    app.read(|m| {
        let entries = m.ws.pane().listing.all_entries();
        entries.iter().filter(|e| e.media.is_some()).count()
    })
}

/// 在標題列按右鍵，勾一個欄位。
fn pick(app: &mut App, label: &str) {
    let at = app.bounds_of(("sort", 0usize)).center();
    app.press(at, MouseButton::Right, 1);
    app.click(label);
}

#[gpui_kit::test]
fn a_ticked_column_is_read_and_remembered_by_that_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    assert_eq!(reads(&app), Vec::<usize>::new());
    pick(&mut app, "拍攝日期");
    use Column::*;
    assert_eq!(shown(&mut app), [Modified, Kind, Size, Taken]);
    assert_eq!(reads(&app), [240]);
    assert_eq!(read_count(&mut app), 240);
    assert!(app.read(|m| !m.ws.pane().listing.is_reading()));
    app.bounds_of(("sort", 5usize));

    app.submit(PROJECT);
    assert_eq!(shown(&mut app), [Modified, Kind, Size]);
    app.submit(PHOTOS);
    assert_eq!(shown(&mut app), [Modified, Kind, Size, Taken]);
    assert_eq!(read_count(&mut app), 240);

    pick(&mut app, "拍攝日期");
    assert_eq!(shown(&mut app), [Modified, Kind, Size]);
}

#[gpui_kit::test]
fn sorting_waits_until_everything_is_read(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.fake.hold_media.store(true, Ordering::SeqCst);
    pick(&mut app, "圖片尺寸");
    let by_name = app.names();
    app.click_header(6);
    assert_eq!(
        app.read(|m| m.ws.pane().listing.sort().column),
        SortColumn::Dimensions
    );
    // 清單先照名稱排著。
    assert!(app.read(|m| m.ws.pane().listing.is_reading()));
    assert_eq!(app.names(), by_name);
    app.bounds_of("reading-note");

    let sender = app.fake.media_held.lock().unwrap().take().unwrap();
    let files = app.fake.media_reads.lock().unwrap()[0].clone();
    let demo = app.fake.demo.media(files);
    while let Ok(item) = demo.try_recv() {
        sender.try_send(item).unwrap();
    }
    drop(sender);
    app.settle();
    assert!(app.read(|m| !m.ws.pane().listing.is_reading()));
    assert_ne!(app.names(), by_name);
    let pixels: Vec<u64> = app.read(|m| {
        let listing = &m.ws.pane().listing;
        (0..listing.len())
            .filter_map(|row| listing.entry(row)?.media.as_ref()?.dimensions)
            .map(|(w, h)| u64::from(w) * u64::from(h))
            .collect()
    });
    assert!(pixels.is_sorted());
}

#[gpui_kit::test]
fn leaving_the_folder_stops_the_reading(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.fake.hold_media.store(true, Ordering::SeqCst);
    pick(&mut app, "拍攝日期");
    let sender = app.fake.media_held.lock().unwrap().take().unwrap();
    assert!(!sender.is_closed());
    app.submit(PROJECT);
    assert!(sender.is_closed());
    assert!(app.read(|m| !m.ws.pane().listing.is_reading()));
}

#[gpui_kit::test]
fn headers_drag_into_a_new_order_and_widths_stay_with_the_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    let from = app.bounds_of(("sort", 3usize)).center();
    let to = app.bounds_of(("sort", 1usize)).center();
    let sort = app.read(|m| m.ws.pane().listing.sort());
    app.drag_drop(from, to, Modifiers::default());
    use Column::*;
    assert_eq!(shown(&mut app), [Size, Modified, Kind]);
    // 拖曳不算點一下。
    assert_eq!(app.read(|m| m.ws.pane().listing.sort()), sort);

    let handle = app.bounds_of(("resize", 1usize)).center();
    let before = app.bounds_of(("sort", 1usize)).size.width;
    app.drag_drop(
        handle,
        handle - point(px(40.), px(0.)),
        Modifiers::default(),
    );
    let after = app.bounds_of(("sort", 1usize)).size.width;
    assert!(after > before, "{before:?} {after:?}");
    app.submit(PROJECT);
    assert_eq!(shown(&mut app), [Modified, Kind, Size]);
    app.submit(PHOTOS);
    assert_eq!(shown(&mut app), [Size, Modified, Kind]);
    assert_eq!(app.bounds_of(("sort", 1usize)).size.width, after);
}

impl App {
    fn click_header(&mut self, position: usize) {
        self.cx
            .update(|window, cx| window.click(("sort", position), cx));
        self.settle();
    }
}
