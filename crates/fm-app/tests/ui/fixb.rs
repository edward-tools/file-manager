//! 畫面與快取：縮圖快取何時縮小、忙碌檔案的圖示、過濾後保留量好的資料夾大小。

use std::sync::atomic::Ordering::SeqCst;

use fm_core::search::{FolderSize, SizeEvent, Sizes};

use super::*;

const IDLE: usize = 32 * 1024 * 1024;

/// 只重畫這一次（`settle` 會多畫一格，蓋掉「沒有下一格」的情況）。
fn once(app: &mut App, change: impl FnOnce(&mut Main, &mut gpui_kit::Context<Main>)) {
    app.main.update(&mut app.cx, |main, cx| {
        change(main, cx);
        cx.notify();
    });
    app.cx.run_until_parked();
}

/// 照片資料夾的縮圖檢視，快取裡超過 32 MB。
fn full_cache(cx: &mut TestAppContext) -> App {
    let fake = fake();
    fake.answer_thumbs.store(true, SeqCst);
    fake.thumb_side.store(2048, SeqCst);
    let mut app = open_fake(cx, fake, Some(r"D:\相片"), None);
    app.click("view-thumbs");
    assert!(app.read(|m| m.image_cache_bytes()) > IDLE, "縮圖要撐過上限");
    app
}

#[gpui_kit::test]
fn filtering_thumbnails_away_shrinks_the_cache_without_another_frame(cx: &mut TestAppContext) {
    let mut app = full_cache(cx);
    let asked = app.fake.thumbs.lock().unwrap().len();
    // 畫面上還有圖時不可以丟掉（不然會一直重讀、閃爍）。
    once(&mut app, |_, _| {});
    once(&mut app, |_, _| {});
    assert_eq!(app.fake.thumbs.lock().unwrap().len(), asked);
    once(&mut app, |m, _| {
        m.ws.pane_mut().listing.set_filter("沒有這種名字");
    });
    assert!(app.read(|m| m.image_cache_bytes()) <= IDLE);
}

#[gpui_kit::test]
fn leaving_the_thumbnail_view_shrinks_the_cache_at_once(cx: &mut TestAppContext) {
    let mut app = full_cache(cx);
    once(&mut app, |m, _| m.ws.pane_mut().view = ViewMode::Details);
    assert!(app.read(|m| m.image_cache_bytes()) <= IDLE);
}

#[gpui_kit::test]
fn a_busy_file_does_not_have_its_own_icon_read_again(cx: &mut TestAppContext) {
    let mut app = open(cx, r"C:\Users\demo\Desktop");
    let shortcut = |app: &App| {
        let icons = app.fake.icons.lock().unwrap();
        icons
            .iter()
            .filter(|key| matches!(key, IconKey::File { path, .. } if path.ends_with("捷徑.lnk")))
            .count()
    };
    assert_eq!(shortcut(&app), 1);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("捷徑.lnk");
    app.keys("delete");
    app.settle();
    app.settle();
    assert_eq!(shortcut(&app), 1, "作業中不可以重新讀");
}

/// 大小由測試自己送。
#[derive(Default)]
struct Held {
    asked: Mutex<Vec<(PathBuf, async_channel::Sender<SizeEvent>)>>,
}

impl Sizes for Held {
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent> {
        let (sender, receiver) = async_channel::unbounded();
        self.asked.lock().unwrap().push((folder.to_owned(), sender));
        receiver
    }
}

#[gpui_kit::test]
fn a_filtered_out_folder_keeps_its_measured_size_after_a_reload(cx: &mut TestAppContext) {
    let held = Arc::new(Held::default());
    let backend = held.clone();
    let mut app = open_extra(cx, r"D:\動作測試", None, move |_, options| {
        options.sizes = Some(backend);
    });
    let folder = PathBuf::from(r"D:\動作測試\子資料夾");
    once(&mut app, |m, cx| {
        m.measure_folders(vec![(folder.clone(), None)], cx);
    });
    let done = SizeEvent::Done(FolderSize {
        bytes: 123,
        files: 1,
        folders: 0,
        unreadable: 0,
    });
    held.asked.lock().unwrap()[0].1.try_send(done).unwrap();
    app.settle();
    once(&mut app, |m, _| {
        m.ws.pane_mut().listing.set_filter("目的");
    });
    app.keys("f5");
    once(&mut app, |m, _| m.ws.pane_mut().listing.set_filter(""));
    let size = app.read(|m| {
        let listing = &m.ws.pane().listing;
        (0..listing.len())
            .filter_map(|row| listing.entry(row))
            .find(|e| e.location == folder)
            .and_then(|e| e.size)
    });
    assert_eq!(size, Some(123), "排序用的大小要跟顯示的一致");
}

fn resize(app: &mut App, width: f32) {
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
    app.settle();
    app.settle();
}

fn bounds(app: &mut App, id: impl Into<gpui_kit::ElementId>) -> gpui_kit::Bounds<Pixels> {
    let id = id.into();
    app.cx.update(|window, _| window.find(id).bounds())
}

#[track_caller]
fn within(app: &mut App, id: impl Into<gpui_kit::ElementId>, width: f32) {
    let found = bounds(app, id);
    assert!(
        f32::from(found.left()) >= -0.5 && f32::from(found.right()) <= width + 0.5,
        "{found:?} 超出寬度 {width}"
    );
    assert!(f32::from(found.size.width) >= 18., "{found:?} 被壓扁");
}

#[gpui_kit::test]
fn ten_tabs_in_the_narrowest_window_stay_usable(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    resize(&mut app, 560.);
    for _ in 0..9 {
        app.keys("ctrl-t");
    }
    assert_eq!(app.read(|m| m.ws.tabs().len()), 10);
    for id in ["new-tab", "minimize", "close"] {
        within(&mut app, id, 560.);
    }
    // 切到的分頁自動捲進畫面。
    within(&mut app, ("close-tab", 9usize), 560.);
    app.keys("ctrl-tab");
    assert_eq!(app.read(|m| m.ws.active_index()), 0);
    within(&mut app, ("tab", 0usize), 560.);
    // 滾輪可以捲到後面的分頁。
    let at = bounds(&mut app, ("tab", 0usize)).center();
    app.cx.simulate_event(gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
            gpui_kit::px(0.),
            gpui_kit::px(-5000.),
        )),
        ..Default::default()
    });
    app.settle();
    within(&mut app, ("tab", 9usize), 560.);
    within(&mut app, "new-tab", 560.);
}

#[gpui_kit::test]
fn a_few_tabs_keep_their_usual_size(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    resize(&mut app, 1100.);
    app.keys("ctrl-t");
    let tab = bounds(&mut app, ("tab", 1usize));
    assert_eq!(f32::from(tab.size.width), 200.);
    let add = bounds(&mut app, "new-tab");
    assert!(
        f32::from(add.left() - tab.right()) <= 8.,
        "新增鈕緊跟著分頁"
    );
}

#[gpui_kit::test]
fn a_narrow_dual_view_folds_the_preview_away_and_brings_it_back(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    resize(&mut app, 1100.);
    app.keys("f9 down space");
    assert!(app.has("preview"));
    resize(&mut app, 560.);
    assert!(!app.has("preview"));
    assert!(app.read(|m| m.preview_open), "使用者的設定不動");
    for index in [0usize, 1] {
        assert!(f32::from(bounds(&mut app, ("pane", index)).size.width) >= 150.);
    }
    resize(&mut app, 1100.);
    assert!(app.has("preview"));
}

#[gpui_kit::test]
fn space_in_a_folded_preview_says_so_and_reads_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\相片");
    resize(&mut app, 560.);
    app.keys("f9 down space");
    assert!(!app.has("preview"));
    let notice = app.read(|m| m.notice.clone()).expect("要講一句");
    assert!(notice.contains("拉寬"), "{notice}");
    app.keys("down down");
    assert!(app.fake.previews.lock().unwrap().is_empty(), "看不到就不讀");
    // 再按一次還是同一句話，不會偷偷關掉。
    app.keys("space");
    assert!(app.read(|m| m.preview_open));
    resize(&mut app, 1100.);
    assert!(app.has("preview"));
    assert_eq!(app.fake.previews.lock().unwrap().len(), 1);
    assert_eq!(app.read(|m| m.notice.clone()), None);
}

/// 通知之後等合併的時間過去。
fn drives_changed(app: &mut App) {
    notify(app, 0);
}

fn notify(app: &mut App, mask: u32) {
    let sender = app.fake.drives.lock().unwrap().clone().expect("要訂閱通知");
    for _ in 0..5 {
        let _ = sender.try_send(mask);
    }
    app.cx.run_until_parked();
    app.advance(1_000);
}

#[gpui_kit::test]
fn the_sidebar_follows_drives_without_f5(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let lists = |app: &mut App, drive: &str| {
        let drive = Location::Folder(drive.into());
        app.read(|m| m.places.iter().any(|p| p.location == drive))
    };
    assert!(lists(&mut app, r"D:\"));
    app.fake.pulled_drive.store(true, SeqCst);
    app.fake.spaces.lock().unwrap().clear();
    drives_changed(&mut app);
    assert!(!lists(&mut app, r"D:\"), "拔掉的磁碟要從側欄消失");
    let network: Vec<PathBuf> = app.read(|m| {
        m.places
            .iter()
            .filter(|p| p.kind == PlaceKind::Network)
            .filter_map(|p| match &p.location {
                Location::Folder(path) => Some(path.clone()),
                _ => None,
            })
            .collect()
    });
    let asked = app.fake.spaces.lock().unwrap().clone();
    assert!(
        !asked.iter().any(|root| network.contains(root)),
        "原本就在的網路磁碟不要因為別的磁碟插拔再去問：{asked:?}"
    );
    app.fake.pulled_drive.store(false, SeqCst);
    drives_changed(&mut app);
    assert!(lists(&mut app, r"D:\"));
}

/// 回答最早那個還沒回的查詢。
fn answer<T>(app: &mut App, held: fn(&Fake) -> &std::sync::Mutex<Vec<Waiting<T>>>) {
    let (sender, value) = held(&app.fake).lock().unwrap().remove(0);
    let _ = sender.try_send(Ok(value));
    app.settle();
}

#[gpui_kit::test]
fn changes_during_a_places_query_wait_for_one_more(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let before = app.fake.places_asked.load(SeqCst);
    let asked = |app: &App| app.fake.places_asked.load(SeqCst) - before;
    app.fake.hold_places.store(true, SeqCst);
    for _ in 0..3 {
        drives_changed(&mut app);
    }
    assert_eq!(asked(&app), 1, "同一時間只有一個查詢");
    answer(&mut app, |f| &f.held_places);
    assert_eq!(asked(&app), 2, "做完再查一次");
    answer(&mut app, |f| &f.held_places);
    assert_eq!(asked(&app), 2);
}

#[gpui_kit::test]
fn only_the_changed_disk_is_asked_and_a_stuck_one_only_once(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let d = PathBuf::from(r"D:\");
    let asked = |app: &App| app.fake.spaces.lock().unwrap().clone();
    app.fake.spaces.lock().unwrap().clear();
    app.fake.hold_disks.lock().unwrap().insert(d.clone());
    let unplug_and_plug = |app: &mut App| {
        app.fake.pulled_drive.store(true, SeqCst);
        drives_changed(app);
        app.fake.pulled_drive.store(false, SeqCst);
        drives_changed(app);
    };
    unplug_and_plug(&mut app);
    assert_eq!(asked(&app), std::slice::from_ref(&d), "只問插回來的那一個");
    for _ in 0..3 {
        unplug_and_plug(&mut app);
    }
    assert_eq!(
        asked(&app),
        std::slice::from_ref(&d),
        "還沒回來就不再開一個"
    );
    assert!(app.read(|m| {
        m.places
            .iter()
            .any(|p| p.location == Location::Folder(d.clone()))
    }));
    // 舊的答案是拔掉之前的，回來後重問一次。
    answer(&mut app, |f| &f.held_disks);
    assert_eq!(asked(&app), [d.clone(), d.clone()]);
}

/// 換記憶卡：磁碟清單沒變，通知指到哪個就只問哪個。
#[gpui_kit::test]
fn a_media_change_asks_only_the_disk_named(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.fake.spaces.lock().unwrap().clear();
    notify(&mut app, 1 << 2);
    assert_eq!(*app.fake.spaces.lock().unwrap(), [PathBuf::from(r"C:\")]);
    app.keys("f5");
    let asked = app.fake.spaces.lock().unwrap().clone();
    assert!(asked.len() == 1, "剛問過的不重問：{asked:?}");
    app.advance(6_000);
    app.keys("f5");
    assert!(app.fake.spaces.lock().unwrap().len() > 3, "F5 全部重問");
}

#[gpui_kit::test]
fn pulling_the_drive_being_browsed_reloads_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let before = app.listed();
    app.fake.pulled_drive.store(true, SeqCst);
    drives_changed(&mut app);
    assert!(app.listed() > before, "照資料夾不見了處理：重新列出");
}

#[gpui_kit::test]
fn drive_names_are_all_read_again_only_at_start_and_on_f5(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let last = |app: &App| app.fake.rereads.lock().unwrap().last().copied();
    assert_eq!(last(&app), Some(u32::MAX), "啟動");
    notify(&mut app, 1 << 3);
    assert_eq!(last(&app), Some(1 << 3), "只重讀變動的磁碟");
    drives_changed(&mut app);
    assert_eq!(last(&app), Some(0), "不知道是哪個：已知的都沿用");
    app.keys("f5");
    app.settle();
    assert_eq!(last(&app), Some(u32::MAX), "F5");
}
