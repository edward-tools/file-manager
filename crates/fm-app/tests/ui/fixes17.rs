//! 1.7 清單的細節：晚到的更新、同步瀏覽、重列、選取。

use fm_core::columns::Column;
use gpui_kit::{point, px};

use super::*;

const PHOTOS: &str = r"D:\相片";
const HUGE: &str = r"D:\大量資料";
const SITE: &str = r"D:\專案\網站";

type Item = (PathBuf, fm_core::columns::Media);

impl App {
    fn write_in(&mut self, folder: &str, files: &[(&str, Option<u64>)]) {
        self.fake.demo.write_outside(Path::new(folder), files);
        self.settle();
    }

    /// 送出扣住的「只重讀這幾個名稱」回覆。
    pub(super) fn answer_stat(&mut self) {
        self.fake.hold_stat.store(false, Ordering::SeqCst);
        let (sender, found) = self
            .fake
            .held_stat
            .lock()
            .unwrap()
            .take()
            .expect("沒有扣住的");
        let _ = sender.try_send(Ok(found));
        self.settle();
    }

    fn both(&mut self) -> [String; 2] {
        self.read(|m| [0, 1].map(|i| fm_core::path::text_of(&m.ws.tab().panes[i].location)))
    }

    fn tap(&mut self, id: &'static str) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.settle();
    }

    fn side(&mut self, index: usize) {
        self.cx
            .update(|window, cx| window.click(("pane", index), cx));
        self.settle();
    }

    fn header(&mut self, position: usize) {
        self.cx
            .update(|window, cx| window.click(("sort", position), cx));
        self.settle();
    }

    fn tick(&mut self, label: &str) {
        let at = self.bounds_of(("sort", 0usize)).center();
        self.press(at, MouseButton::Right, 1);
        self.click(label);
    }

    /// 扣住的照片資料回覆。
    fn media_sender(&mut self) -> (async_channel::Sender<Item>, Vec<Item>) {
        let sender = self.fake.media_held.lock().unwrap().take().unwrap();
        let files = self
            .fake
            .media_reads
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        let demo = self.fake.demo.media(files);
        let mut all = Vec::new();
        while let Ok(item) = demo.try_recv() {
            all.push(item);
        }
        (sender, all)
    }
}

#[gpui_kit::test]
fn a_late_patch_does_not_land_in_another_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.fake.hold_stat.store(true, Ordering::SeqCst);
    app.write_in(PROJECT, &[("舊資料夾的.txt", Some(1))]);
    app.submit(PHOTOS);
    assert_eq!(app.location(), PHOTOS);
    let before = app.names();
    app.answer_stat();
    assert_eq!(app.names(), before);
    // 丟掉之後，新資料夾的變動照樣只更新那幾個。
    app.write_in(PHOTOS, &[("新的.txt", Some(1))]);
    assert!(app.names().contains(&"新的.txt".to_owned()));
}

#[gpui_kit::test]
fn the_renamed_row_stays_when_the_folder_is_listed_again(cx: &mut TestAppContext) {
    let mut app = open(cx, HUGE);
    app.read(|m| {
        let ui = &m.panes[&m.active_id()];
        ui.scroll.scroll_to_item_strict(500, ScrollStrategy::Top);
    });
    app.settle();
    app.settle();
    let names = app.names();
    let name = names[505].clone();
    app.main.update(&mut app.cx, |main, cx| {
        main.ws.pane_mut().listing.click(505);
        cx.notify();
    });
    app.settle();
    app.keys("f2");
    let y = |app: &mut App| {
        let row = app.row(&name);
        app.read(|m| {
            let ui = &m.panes[&m.active_id()];
            row as f32 * ROW_HEIGHT + f32::from(ui.scroll.0.borrow().base_handle.offset().y)
        })
    };
    let before = y(&mut app);
    // 三百個排在改名那一列前面、畫面最上面那一列後面的新檔：多到整個重列。
    let more: Vec<String> = (0..300).map(|i| format!("{} {i:03}", names[502])).collect();
    let files: Vec<(&str, Option<u64>)> = more.iter().map(|n| (n.as_str(), Some(1))).collect();
    let listed = app.listed();
    app.write_in(HUGE, &files);
    assert_eq!(app.listed(), listed + 1);
    assert!(app.row(&name) > 700, "新檔要排在它前面");
    assert!(app.read(|m| m.files.rename.is_some()));
    assert_eq!(y(&mut app), before);
}

/// 兩欄：左邊 `D:\專案`、右邊照片資料夾，同步打開。
fn synced(cx: &mut TestAppContext) -> App {
    let mut app = open(cx, r"D:\專案");
    app.keys("f9");
    app.tap("sync");
    app.side(1);
    app.submit(PHOTOS);
    app.side(0);
    app
}

#[gpui_kit::test]
fn levels_that_were_not_followed_are_not_walked_back(cx: &mut TestAppContext) {
    let mut app = synced(cx);
    app.submit(SITE);
    assert_eq!(app.both(), [SITE, PHOTOS]);
    // 右邊沒跟進去，之後再往下也不跟（就算有同名的）。
    app.submit(&format!(r"{SITE}\crates"));
    assert_eq!(app.both()[1], PHOTOS);
    app.keys("alt-up");
    assert_eq!(app.both(), [SITE, PHOTOS]);
    app.keys("alt-up");
    assert_eq!(app.both(), [r"D:\專案", PHOTOS]);
    // 兩邊回到同一層：再往上就又跟了。
    app.keys("alt-up");
    assert_eq!(app.both(), [r"D:\", r"D:\"]);
}

#[gpui_kit::test]
fn a_waiting_jump_is_dropped(cx: &mut TestAppContext) {
    for how in ["sync", "dual", "tab"] {
        let mut app = open(cx, r"D:\專案");
        app.keys("f9");
        app.tap("sync");
        app.fake.hold.lock().unwrap().insert(SITE.into());
        // 兩欄都走進扣住的資料夾，左邊再往下一層：右邊要等列完才走。
        app.submit(r"D:\專案");
        let row = app.row("網站");
        app.main.update_in(&mut app.cx, |main, window, cx| {
            main.ws.pane_mut().listing.click(row);
            main.open_cursor(window, cx);
        });
        app.settle();
        assert_eq!(app.both(), [SITE, SITE], "{how}");
        app.submit(&format!(r"{SITE}\crates"));
        match how {
            "sync" => app.tap("sync"),
            "dual" => app.keys("f9"),
            _ => app.keys("ctrl-t"),
        }
        let entries = app.fake.entries(r"D:\專案\photo-tools");
        let crates = Entry {
            name: "crates".into(),
            display: "crates".into(),
            location: Path::new(SITE).join("crates"),
            kind: EntryKind::Folder,
            ..entries
                .first()
                .cloned()
                .unwrap_or_else(|| app.fake.entries(r"D:\專案")[0].clone())
        };
        let senders: Vec<_> = app.fake.held.lock().unwrap().drain(..).collect();
        for sender in senders {
            let _ = sender.try_send(ListEvent::Batch(vec![crates.clone()]));
            let _ = sender.try_send(ListEvent::Done);
        }
        app.settle();
        app.settle();
        let right = app.read(|m| fm_core::path::text_of(&m.ws.tabs()[0].panes[1].location));
        assert_eq!(right, SITE, "{how}");
    }
}

#[gpui_kit::test]
fn listing_again_while_reading_still_sorts_when_done(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.fake.hold_media.store(true, Ordering::SeqCst);
    app.tick("圖片尺寸");
    app.header(6);
    let by_name = app.names();
    let (sender, mut all) = app.media_sender();
    let rest = all.split_off(all.len() / 2);
    for item in all {
        sender.try_send(item).unwrap();
    }
    app.settle();
    app.keys("f5");
    assert!(app.read(|m| m.ws.pane().listing.is_reading()));
    assert_eq!(app.names(), by_name);
    for item in rest {
        sender.try_send(item).unwrap();
    }
    drop(sender);
    app.settle();
    assert!(app.read(|m| !m.ws.pane().listing.is_reading()));
    assert!(pixels(&mut app).is_sorted(), "讀完要重排");
}

fn pixels(app: &mut App) -> Vec<u64> {
    app.read(|m| {
        let listing = &m.ws.pane().listing;
        (0..listing.len())
            .filter_map(|row| listing.entry(row)?.media.as_ref()?.dimensions)
            .map(|(w, h)| u64::from(w) * u64::from(h))
            .collect()
    })
}

#[gpui_kit::test]
fn a_new_photo_does_not_throw_the_order_back_to_names(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.tick("圖片尺寸");
    app.header(6);
    let sorted = app.names();
    app.fake.hold_media.store(true, Ordering::SeqCst);
    app.write_in(PHOTOS, &[("新照片.jpg", Some(5))]);
    assert!(app.read(|m| m.ws.pane().listing.is_reading()));
    let now: Vec<String> = app.names();
    let kept: Vec<&String> = now.iter().filter(|n| *n != "新照片.jpg").collect();
    assert_eq!(kept, sorted.iter().collect::<Vec<_>>());
    let (sender, all) = app.media_sender();
    for item in all {
        sender.try_send(item).unwrap();
    }
    drop(sender);
    app.settle();
    assert!(pixels(&mut app).is_sorted());
}

#[gpui_kit::test]
fn a_hidden_column_keeps_its_width(cx: &mut TestAppContext) {
    let mut app = open(cx, PHOTOS);
    app.tick("拍攝日期");
    let handle = app.bounds_of(("resize", 5usize)).center();
    app.drag_drop(
        handle,
        handle - point(px(40.), px(0.)),
        Modifiers::default(),
    );
    let width = app.read(|m| m.ws.pane().columns.unwrap().width(Column::Taken));
    assert!(width.is_some());
    app.tick("拍攝日期");
    // 存起來再讀回來也還在。
    let saved = app.read(|m| {
        let columns = m.ws.pane().columns.unwrap();
        Vec::<(String, u16)>::from(columns)
    });
    let again = fm_core::columns::ColumnSet::from(saved);
    assert_eq!(again.width(Column::Taken), width);
    assert!(!again.is_shown(Column::Taken));
}

/// 右鍵「選取 ▸」裡按反向選取與同類型。
pub(super) fn select_from_menu(app: &mut App, clicked: &str) {
    let all = app.names().len();
    app.right_click_item(clicked);
    app.choose("選取", "反向選取");
    assert_eq!(app.selected(), all - 1, "反向選取");
    let next = app.selected_names()[0].clone();
    app.main.update(&mut app.cx, |main, cx| {
        main.ws.pane_mut().listing.clear_selection();
        cx.notify();
    });
    app.settle();
    let _ = next;
    app.right_click_item(clicked);
    assert_eq!(app.selected(), 1);
    app.choose("選取", "選取同類型");
    assert!(app.selected() >= 1);
    assert!(app.read(|m| m.files.menu.is_none()), "同類型要按得下去");
}

#[gpui_kit::test]
fn the_select_menu_works_in_the_bin(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click("recycle-bin");
    let first = app.names()[0].clone();
    select_from_menu(&mut app, &first);
}

#[gpui_kit::test]
fn the_select_menu_works_in_recent(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(PHOTOS);
    app.submit(HUGE);
    app.click("recent");
    assert!(app.names().len() > 1, "{:?}", app.names());
    let first = app.names()[0].clone();
    select_from_menu(&mut app, &first);
}

#[gpui_kit::test]
fn closing_a_background_tab_keeps_the_waiting_jump(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\專案");
    app.keys("ctrl-t");
    app.keys("ctrl-1");
    app.keys("f9");
    app.tap("sync");
    app.fake.hold.lock().unwrap().insert(SITE.into());
    app.submit(r"D:\專案");
    let row = app.row("網站");
    app.main.update_in(&mut app.cx, |main, window, cx| {
        main.ws.pane_mut().listing.click(row);
        main.open_cursor(window, cx);
    });
    app.settle();
    app.submit(&format!(r"{SITE}\crates"));
    app.main.update_in(&mut app.cx, |main, window, cx| {
        main.close_tab(1, window, cx)
    });
    app.settle();
    let crates = Entry {
        name: "crates".into(),
        display: "crates".into(),
        location: Path::new(SITE).join("crates"),
        kind: EntryKind::Folder,
        ..app.fake.entries(r"D:\專案")[0].clone()
    };
    let senders: Vec<_> = app.fake.held.lock().unwrap().drain(..).collect();
    for sender in senders {
        let _ = sender.try_send(ListEvent::Batch(vec![crates.clone()]));
        let _ = sender.try_send(ListEvent::Done);
    }
    app.settle();
    app.settle();
    assert_eq!(app.both()[1], format!(r"{SITE}\crates"));
}

/// 每一列單獨選起來按同類型，選到的要正好是副檔名一樣的那些。
pub(super) fn same_type_goes_by_extension(app: &mut App) {
    let key = |e: &Entry| {
        let extension = Path::new(&e.name)
            .extension()
            .map(|x| x.to_ascii_lowercase());
        (e.kind == EntryKind::File)
            .then_some(extension)
            .map(Option::unwrap_or_default)
    };
    let rows = app.names().len();
    assert!(rows > 1);
    for row in 0..rows {
        app.main.update(&mut app.cx, |main, cx| {
            main.ws.pane_mut().listing.click(row);
            main.select_same_type(cx);
        });
        app.settle();
        let (want, got) = app.read(|m| {
            let listing = &m.ws.pane().listing;
            let clicked = key(listing.entry(row).unwrap());
            let want = (0..listing.len())
                .filter(|&at| key(listing.entry(at).unwrap()) == clicked)
                .count();
            (want, listing.selected_count())
        });
        assert_eq!(got, want, "第 {row} 列");
    }
}

#[gpui_kit::test]
fn same_type_in_the_bin_goes_by_extension(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    // 回收筒裡要有副檔名一樣、原位置不同的兩個。
    app.write_in(PROJECT, &[("另一份.txt", Some(1))]);
    app.click_item("另一份.txt", ClickOptions::new());
    app.keys("delete");
    app.click("recycle-bin");
    assert!(app.names().contains(&"另一份.txt".to_owned()));
    same_type_goes_by_extension(&mut app);
}
