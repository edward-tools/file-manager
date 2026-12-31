//! 下載的畫面。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::DemoDownloads;
use fm_app::main_view::Dialog;
use fm_app::main_view::downloads::{self, Form};
use fm_core::download::{Command, Connections, Item, ItemState, NewDownload};
use gpui_kit::{ClipboardItem, px};

use super::*;

const URL: &str = "https://files.example.com/a/工具.zip";

fn open_downloads(cx: &mut TestAppContext) -> (App, Arc<DemoDownloads>) {
    let engine = Arc::new(DemoDownloads::new(true));
    let backend = engine.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.downloads = Some(backend);
    });
    (app, engine)
}

pub(super) fn item(state: ItemState) -> Item {
    Item {
        id: "a".into(),
        name: "README.md".into(),
        host: "files.example.com".into(),
        folder: PROJECT.into(),
        file: Some(Path::new(PROJECT).join("README.md")),
        state,
        done: 10,
        total: Some(100),
        bytes_per_second: 5,
        connections: 4,
        single: false,
        plain: false,
        note: None,
        retryable: true,
        extra: Default::default(),
    }
}

impl App {
    fn form<R>(&mut self, read: impl FnOnce(&Form) -> R) -> R {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Download(form)) => read(form),
            _ => panic!("下載視窗沒打開"),
        })
    }

    fn put(&mut self, index: usize, text: &str) {
        let input = self.form(|f| f.inputs[index].clone());
        let text = text.to_owned();
        input.update_in(&mut self.cx, |input, window, cx| {
            input.set_value(text, window, cx);
        });
        self.settle();
    }

    fn value(&mut self, index: usize) -> String {
        let input = self.form(|f| f.inputs[index].clone());
        input.read_with(&self.cx, |input, _| input.value().to_string())
    }

    fn error(&mut self) -> String {
        self.form(|f| f.error.clone().unwrap_or_default().to_string())
    }
}

fn started(engine: &DemoDownloads) -> Vec<NewDownload> {
    engine
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::Start(new) => Some(new),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_window_prefills_and_sends_what_was_typed(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    app.cx
        .write_to_clipboard(ClipboardItem::new_string(format!(" {URL}\n")));
    app.click("downloads-button");
    assert_eq!(app.value(downloads::URL), URL);
    assert_eq!(app.value(downloads::FOLDER), PROJECT);
    app.click("dl-fixed");
    app.put(downloads::COUNT, "3");
    app.click("dl-start");
    let new = started(&engine).remove(0);
    assert_eq!(new.url, URL);
    assert_eq!(new.folder, Path::new(PROJECT));
    assert_eq!(new.connections, Connections::Fixed(3));
    assert_eq!(new.sha256, None);
    assert!(app.has("downloads"));
}

#[gpui_kit::test]
fn bad_input_is_explained_and_nothing_starts(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    app.cx
        .write_to_clipboard(ClipboardItem::new_string("不是網址".into()));
    app.click("downloads-button");
    assert_eq!(app.value(downloads::URL), "");
    let cases = [
        (downloads::URL, "ftp://a/b"),
        (downloads::URL, "https://me:pw@example.com/a"),
        (downloads::FOLDER, r"\\nas\share"),
        (downloads::SHA, "1234"),
    ];
    for (index, text) in cases {
        app.put(downloads::URL, URL);
        app.put(downloads::FOLDER, PROJECT);
        app.put(downloads::SHA, "");
        app.put(index, text);
        app.click("dl-start");
        assert!(!app.error().is_empty(), "{text}");
    }
    app.put(downloads::SHA, "");
    app.click("dl-fixed");
    for count in ["0", "33", "x"] {
        app.put(downloads::COUNT, count);
        app.click("dl-start");
        assert!(app.error().contains("1～32"), "{count}");
    }
    app.keys("escape");
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert!(started(&engine).is_empty());
}

#[gpui_kit::test]
fn when_another_window_is_downloading_the_form_stays(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    app.click("downloads-button");
    app.put(downloads::URL, URL);
    engine.set_blocked(Some("另一個檔案總管視窗正在下載"));
    app.click("dl-start");
    assert!(app.error().contains("另一個"));
    assert_eq!(app.value(downloads::URL), URL);
    assert_eq!(app.value(downloads::FOLDER), PROJECT);
    assert!(started(&engine).is_empty());
    engine.set_blocked(None);
    app.click("dl-start");
    assert_eq!(started(&engine).len(), 1);
}

#[gpui_kit::test]
fn the_panel_follows_each_state(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    assert_eq!(engine.commands(), [Command::List], "只列出，不自動繼續");
    engine.set(item(ItemState::Running));
    app.settle();
    app.click("dl-pause-0");
    app.click("dl-resume-0");
    app.click("dl-cancel-0");
    let id = || "a".to_owned();
    assert_eq!(
        engine.commands()[1..],
        [
            Command::Pause { id: id() },
            Command::Resume { id: id() },
            Command::Cancel { id: id() }
        ]
    );
    assert!(app.read(|m| m.loads.items.is_empty()));

    let mut changed = item(ItemState::Changed);
    changed.plain = true;
    engine.set(changed);
    app.settle();
    app.click("dl-restart-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Restart { id: id() })
    );

    engine.set(item(ItemState::Done));
    app.settle();
    app.click("downloads-button");
    assert!(!app.has("downloads"), "工具列的鈕收起清單");
    app.click("downloads-button");
    app.cx
        .update(|window, cx| window.click(("dl-show", 0usize), cx));
    app.settle();
    assert_eq!(app.selected_names(), ["README.md"]);
}

#[gpui_kit::test]
fn a_failed_download_offers_resume_and_restart(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut failed = item(ItemState::Failed {
        message: "重試 5 次仍然失敗：伺服器錯誤（500）。".into(),
    });
    failed.name = "一個名字很長很長很長很長很長很長很長很長的安裝程式.zip".into();
    failed.plain = true;
    // 窄視窗：按鈕不能被擠出去或壓扁。
    app.cx.simulate_resize(gpui_kit::size(px(520.), px(420.)));
    engine.set(failed.clone());
    app.settle();
    // 只有失敗的項目不會自己打開清單。
    app.click("downloads-button");
    app.settle();
    for id in ["dl-resume-0", "dl-restart-0", "dl-remove-0"] {
        let bounds = app.cx.update(|window, _| window.find(id).bounds());
        assert!(bounds.right() <= px(520.), "{id}：{bounds:?}");
        assert!(bounds.size.width >= px(30.), "{id}：{bounds:?}");
    }
    let id = || "a".to_owned();
    app.click("dl-resume-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Resume { id: id() })
    );
    engine.set(failed);
    app.settle();
    app.click("dl-restart-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Restart { id: id() })
    );
}

#[gpui_kit::test]
fn closing_with_downloads_asks_first(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    engine.set(item(ItemState::Running));
    app.settle();
    assert!(!app.cx.simulate_close());
    app.settle();
    app.click("downloads-stay");
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert!(!app.cx.simulate_close());
    app.settle();
    app.cx
        .update(|window, cx| window.click("downloads-close", cx));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn closing_with_downloads_and_a_slow_copy_keeps_the_window(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    engine.set(item(ItemState::Running));
    app.settle();
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("README.md");
    app.keys("delete");
    // 檔案動作還在準備：先問檔案的事，不是只問下載。
    assert!(!app.cx.simulate_close());
    app.settle();
    app.click("close-wait");
    app.ops.release_prepare();
    app.settle();
    // 檔案做完了才輪到下載。
    app.cx
        .update(|window, cx| window.click("downloads-close", cx));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
    assert_eq!(app.ops.started_count(), 1);
}

#[gpui_kit::test]
fn files_still_pending_after_downloads_are_saved_keep_the_window(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    engine.set(item(ItemState::Running));
    app.settle();
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("README.md");
    app.keys("delete");
    let main = app.main.clone();
    main.update_in(&mut app.cx, |main, window, cx| {
        main.close_downloading(window, cx);
    });
    app.settle();
    assert_eq!(app.cx.windows().len(), 1, "檔案動作還沒做完");
    // 這時不接新的下載與檔案動作。
    let before = engine.commands().len();
    main.update_in(&mut app.cx, |main, _, cx| {
        main.download_command(Command::Resume { id: "a".into() }, cx);
    });
    assert_eq!(engine.commands().len(), before);
    app.keys("ctrl-shift-n");
    assert_eq!(app.ops.prepared().len(), 1);
    app.ops.release_prepare();
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
    assert_eq!(app.ops.started_count(), 1);
}

#[gpui_kit::test]
fn paused_downloads_close_quietly_and_without_engine_there_is_no_button(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    engine.set(item(ItemState::Paused));
    app.settle();
    assert!(app.cx.simulate_close());
    let mut plain = open(cx, PROJECT);
    assert!(!plain.has("downloads-button"));
}

#[gpui_kit::test]
fn the_button_looks_again_before_offering_a_new_download(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    // 別的視窗後來暫停的：這個視窗啟動時沒列到。
    engine.set_quietly(item(ItemState::Paused));
    app.click("downloads-button");
    assert!(
        app.read(|m| m.files.dialog.is_none()),
        "有東西就不開新增視窗"
    );
    assert!(app.has("downloads"));
    app.click("dl-resume-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Resume { id: "a".into() })
    );
}

#[gpui_kit::test]
fn opening_the_panel_drops_what_is_no_longer_recorded(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut done = item(ItemState::Done);
    done.id = "b".into();
    engine.set(item(ItemState::Paused));
    engine.set(done);
    app.settle();
    app.click("downloads-button");
    assert!(!app.has("downloads"));
    engine.drop_quietly("a");
    app.click("downloads-button");
    let ids = app.read(|m| {
        m.loads
            .items
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(ids, ["b"]);
    assert!(app.has("downloads"));
    // 全部都沒了：下次按鈕就是新增下載。
    app.click("downloads-button");
    engine.drop_quietly("b");
    app.click("downloads-button");
    assert!(app.read(|m| m.loads.items.is_empty()));
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Download(_)))));
}

#[gpui_kit::test]
fn a_download_that_cannot_be_retried_only_offers_removal(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut failed = item(ItemState::Failed {
        message: "只支援 http 與 https 網址。".into(),
    });
    failed.retryable = false;
    engine.set(failed);
    app.settle();
    app.click("downloads-button");
    assert!(app.has("dl-remove-0"));
    assert!(!app.has("dl-resume-0") && !app.has("dl-restart-0"));
}

#[gpui_kit::test]
fn a_web_page_is_asked_about_in_its_row(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut page = item(ItemState::WebPage);
    page.done = 0;
    engine.set(page);
    app.settle();
    assert!(app.has("dl-resume-0") && app.has("dl-cancel-0"));
    app.click("dl-resume-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Resume { id: "a".into() })
    );
}

#[gpui_kit::test]
fn pausing_what_cannot_resume_asks_first(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut single = item(ItemState::Running);
    single.single = true;
    engine.set(single);
    app.settle();
    app.click("dl-pause-0");
    assert_eq!(engine.commands(), [Command::List], "還沒暫停");
    assert!(!app.has("dl-pause-0"));
    app.click("dl-no-0");
    assert!(app.has("dl-pause-0"));
    app.click("dl-pause-0");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Pause { id: "a".into() })
    );
}

#[gpui_kit::test]
fn cancelling_a_large_download_asks_first(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut large = item(ItemState::Paused);
    large.done = downloads::ASK_BEFORE_CANCEL;
    large.total = Some(large.done * 2);
    engine.set(large);
    app.settle();
    app.click("dl-cancel-0");
    assert_eq!(engine.commands(), [Command::List], "還沒取消");
    app.click("dl-no-0");
    app.click("dl-cancel-0");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Cancel { id: "a".into() })
    );
    assert!(app.read(|m| m.loads.items.is_empty()));
}

#[gpui_kit::test]
fn a_download_that_starts_over_says_so_before_resuming(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut single = item(ItemState::Paused);
    single.single = true;
    engine.set(single);
    app.settle();
    app.click("dl-resume-0");
    assert_eq!(engine.commands().len(), 1, "只有列清單，還沒繼續");
    app.click("dl-no-0");
    app.click("dl-resume-0");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Resume { id: "a".into() })
    );
}

#[gpui_kit::test]
fn removing_or_restarting_a_large_failed_download_asks_first(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut failed = item(ItemState::Failed {
        message: "網路一直連不上".into(),
    });
    failed.done = downloads::ASK_BEFORE_CANCEL;
    failed.total = Some(failed.done * 2);
    engine.set(failed);
    app.settle();
    app.click("downloads-button");
    for button in ["dl-remove-0", "dl-restart-0"] {
        let before = engine.commands().len();
        app.click(button);
        assert_eq!(engine.commands().len(), before, "{button}：先問");
        app.click("dl-no-0");
        assert_eq!(engine.commands().len(), before);
    }
    // 按「是」才真的做。重新下載之後那一列會變，先做它再放回失敗的。
    let failed = app.read(|m| m.loads.items[0].clone());
    app.click("dl-restart-0");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Restart { id: "a".into() })
    );
    engine.set(failed);
    app.settle();
    app.click("dl-remove-0");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Remove { id: "a".into() })
    );
    assert!(app.read(|m| m.loads.items.is_empty()));
}

#[gpui_kit::test]
fn restarting_a_large_changed_download_asks_first(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut changed = item(ItemState::Changed);
    changed.done = downloads::ASK_BEFORE_CANCEL + 1;
    changed.total = Some(changed.done * 2);
    engine.set(changed);
    app.settle();
    app.click("dl-restart-0");
    assert_eq!(engine.commands(), [Command::List], "還沒重新下載");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Restart { id: "a".into() })
    );
}

#[gpui_kit::test]
fn a_web_page_in_the_middle_offers_to_continue(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let mut page = item(ItemState::WebPage);
    page.single = true;
    engine.set(page);
    app.settle();
    let label = app.read(|m| fm_app::download_buttons(&m.loads.items[0]));
    assert_eq!(label, ["繼續", "取消"]);
    let (short, full) = app.read(|m| fm_app::web_page_help(&m.loads.items[0]));
    assert!(short.contains("繼續") && full.contains("Wi-Fi") && full.contains("用不到瀏覽器"));
    let mut fresh = item(ItemState::WebPage);
    fresh.done = 0;
    assert_eq!(fm_app::download_buttons(&fresh), ["照樣存", "取消"]);
    // 這時沒有「繼續」鈕，說明不能叫人去按。
    let (short, full) = fm_app::web_page_help(&fresh);
    assert!(!short.contains("繼續") && !full.contains("繼續") && full.contains("照樣存"));
    // 不能續傳的照樣先說會從頭下載。
    app.click("dl-resume-0");
    assert_eq!(engine.commands(), [Command::List], "還沒繼續");
    app.click("dl-yes-0");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Resume { id: "a".into() })
    );
}

#[gpui_kit::test]
fn closing_never_promises_to_resume_what_cannot(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let waiting = ItemState::Waiting {
        seconds: 3,
        offline: true,
        attempt: 2,
    };
    for state in [
        ItemState::Queued,
        ItemState::Running,
        waiting,
        ItemState::Checking,
    ] {
        let mut single = item(state.clone());
        single.single = true;
        engine.set(single);
        app.settle();
        assert!(!app.cx.simulate_close());
        app.settle();
        let text = app.read(|m| m.closing_downloads_text());
        assert!(text.contains("不能續傳"), "{state:?}：{text}");
        assert!(!text.contains("接著下載"), "{state:?}：{text}");
        app.click("downloads-stay");
    }
}

#[gpui_kit::test]
fn a_state_from_a_newer_version_only_marks_its_row(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    let future: ItemState = serde_json::from_str(r#"{"mirroring":{"from":2}}"#).unwrap();
    assert!(matches!(future, ItemState::Unknown(_)));
    let mut other = item(ItemState::Paused);
    other.id = "b".into();
    engine.set(item(future));
    engine.set(other);
    app.settle();
    assert!(app.has("downloads"));
    assert!(!app.has("dl-resume-0") && !app.has("dl-cancel-0"));
    assert!(app.has("dl-resume-1") && app.has("dl-cancel-1"));
}

/// 量 500 筆時畫一次要多久：`cargo test --release -p fm-app --test ui bench_500 -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "量時間用"]
fn bench_500_rows(cx: &mut TestAppContext) {
    let (mut app, engine) = open_downloads(cx);
    for n in 0..500 {
        let mut one = item(ItemState::Paused);
        one.id = format!("i{n}");
        one.name = format!("檔案-{n}.zip");
        engine.set(one);
    }
    app.main.update(&mut app.cx, |m, cx| {
        m.loads.open = true;
        cx.notify();
    });
    app.settle();
    assert!(app.has("downloads"), "清單沒打開");
    assert_eq!(app.read(|m| m.loads.items.len()), 500);
    let mut times = Vec::new();
    for _ in 0..120 {
        app.main.update(&mut app.cx, |_, cx| cx.notify());
        let start = std::time::Instant::now();
        app.cx.update(|window, cx| window.render_frame(cx));
        times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "500 筆每格（毫秒）：最小 {:.2}　中位 {:.2}　最大 {:.2}",
        times[0],
        times[times.len() / 2],
        times[times.len() - 1]
    );
}
