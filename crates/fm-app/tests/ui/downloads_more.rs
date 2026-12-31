//! 1.5 的下載功能的畫面。剪貼簿是 GPUI 測試平台的假剪貼簿，通知只記在假後端。

use fm_app::demo::DemoDownloads;
use fm_app::main_view::Dialog;
use fm_app::main_view::download_url::{expand, looks_like_file, minute_of_day};
use fm_app::main_view::downloads::{self, Form};
use fm_app::main_view::downloads_more::More;
use fm_core::download::{Command, Item, ItemState, NewDownload, When};
use gpui_kit::component::input::InputState;
use gpui_kit::{ClipboardItem, Entity, SharedString, px, size};

use super::*;

const URL: &str = "https://files.example.com/a/tool.zip";

fn open(cx: &mut TestAppContext) -> (App, Arc<DemoDownloads>) {
    let engine = Arc::new(DemoDownloads::new(true));
    let backend = engine.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.downloads = Some(backend);
    });
    (app, engine)
}

fn item(id: &str, state: ItemState) -> Item {
    Item {
        id: id.into(),
        name: format!("{id}.zip"),
        host: "files.example.com".into(),
        folder: PROJECT.into(),
        file: Some(Path::new(PROJECT).join(format!("{id}.zip"))),
        state,
        done: 10,
        total: Some(100),
        bytes_per_second: 0,
        connections: 0,
        single: false,
        plain: false,
        note: None,
        retryable: true,
        extra: Default::default(),
    }
}

impl App {
    fn more<R>(&mut self, read: impl FnOnce(&More) -> R) -> R {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::DownloadMore(more)) => read(more),
            _ => panic!("下載的小視窗沒打開"),
        })
    }

    fn download_form<R>(&mut self, read: impl FnOnce(&Form) -> R) -> R {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Download(form)) => read(form),
            _ => panic!("下載視窗沒打開"),
        })
    }

    fn put_into(&mut self, input: Entity<InputState>, text: &str) {
        let text = text.to_owned();
        input.update_in(&mut self.cx, |input, window, cx| {
            input.set_value(text, window, cx);
        });
        self.settle();
    }

    fn field(&mut self, index: usize, text: &str) {
        let input = self.download_form(|f| f.inputs[index].clone());
        self.put_into(input, text);
    }

    fn add(&mut self, engine: &DemoDownloads, items: impl IntoIterator<Item = Item>) {
        for item in items {
            engine.set(item);
        }
        self.settle();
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

fn id(text: &str) -> String {
    text.to_owned()
}

#[test]
fn ranges_expand_with_the_same_width_and_stop_at_500() {
    let urls = expand("https://a.example/p[008-011].jpg\n\nhttps://a.example/x.zip").unwrap();
    assert_eq!(
        urls,
        [
            "https://a.example/p008.jpg",
            "https://a.example/p009.jpg",
            "https://a.example/p010.jpg",
            "https://a.example/p011.jpg",
            "https://a.example/x.zip",
        ]
    );
    assert_eq!(expand("https://a.example/[1-500]").unwrap().len(), 500);
    assert!(expand("https://a.example/[1-501]").is_none());
    assert!(expand("https://a.example/[0-99999999999999999]").is_none());
    assert_eq!(
        expand("https://a.example/[100-099]").unwrap(),
        ["https://a.example/100", "https://a.example/099"]
    );
    assert_eq!(
        expand("https://a.example/[010-9]").unwrap(),
        ["https://a.example/010", "https://a.example/009"]
    );
    assert!(looks_like_file("https://a.example/x/setup.EXE?k=1"));
    assert!(!looks_like_file("https://a.example/page.html"));
    assert!(!looks_like_file("https://a.example/"));
    assert!(!looks_like_file("看一下 https://a.example/x.zip"));
    assert_eq!(minute_of_day("23:05"), Some(23 * 60 + 5));
    assert_eq!(minute_of_day("24:00"), None);
}

#[gpui_kit::test]
fn settings_are_checked_saved_and_sent_to_the_engine(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.add(&engine, [item("a", ItemState::Running)]);
    app.click("dl-panel-settings");
    let (speed, parallel) = app.more(|more| match more {
        More::Settings(form) => (form.speed.clone(), form.parallel.clone()),
        _ => panic!("不是下載設定"),
    });
    app.put_into(speed.clone(), "500");
    app.put_into(parallel.clone(), "99");
    app.click("dl-save");
    assert!(app.read(|m| m.files.dialog.is_some()), "填錯要留著");
    app.put_into(parallel, "2");
    app.click("dl-save");
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Limits {
            bytes_per_second: 500 * 1024,
            parallel: 2
        })
    );
    assert_eq!(app.read(|m| m.settings.downloads.speed_kb), 500);
    assert_eq!(app.read(|m| m.settings.downloads.parallel), 2);
}

#[gpui_kit::test]
fn advanced_options_travel_with_the_new_download(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.click("downloads-button");
    app.field(downloads::URL, URL);
    app.click("dl-advanced");
    app.click("dl-extract");
    app.field(downloads::START, "25:00");
    app.click("dl-start");
    assert!(app.download_form(|f| f.error.is_some()));
    app.field(downloads::START, "23:30");
    app.field(downloads::FROM, "22:00");
    app.field(downloads::TO, "07:00");
    let cookie = app.download_form(|f| f.cookie.clone());
    app.put_into(cookie, "sess=abc");
    app.click("dl-start");
    let new = started(&engine).remove(0);
    assert!(new.options.extract);
    assert_eq!(
        new.options.when,
        Some(When {
            start: Some(23 * 60 + 30),
            at: None,
            window: Some((22 * 60, 7 * 60)),
        })
    );
    assert_eq!(
        new.options.secrets.headers(),
        [("Cookie".to_owned(), "sess=abc".to_owned())]
    );
    // 沒開依類型分資料夾。
    assert_eq!(new.options.sort, None);
    // 登入資料不在設定裡。
    let saved = app.read(|m| format!("{:?}", m.settings));
    assert!(!saved.contains("sess=abc"));
}

#[gpui_kit::test]
fn sorting_by_type_applies_only_when_the_folder_was_left_alone(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.main.update(&mut app.cx, |main, cx| {
        main.settings.downloads.sort = true;
        main.settings.downloads.folders[0] = r"D:\Docs".into();
        cx.notify();
    });
    app.click("downloads-button");
    app.field(downloads::URL, URL);
    app.click("dl-start");
    app.click("dl-new");
    app.field(downloads::URL, URL);
    app.field(downloads::FOLDER, r"D:\Mine");
    app.click("dl-start");
    let all = started(&engine);
    let sort = all[0].options.sort.as_ref().unwrap();
    assert_eq!(sort.folder("a.pdf"), Some(&PathBuf::from(r"D:\Docs")));
    assert!(sort.folder("a.unknown").is_none());
    assert_eq!(all[1].options.sort, None);
}

#[gpui_kit::test]
fn a_range_in_the_address_is_listed_for_picking(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.click("downloads-button");
    app.field(downloads::URL, "https://files.example.com/p[1-3].zip");
    app.click("dl-start");
    assert_eq!(
        app.more(|more| match more {
            More::Urls(list) => list.chosen(),
            _ => 0,
        }),
        3
    );
    assert!(started(&engine).is_empty());
    app.click("dl-none");
    app.click("dl-start-listed");
    assert!(started(&engine).is_empty(), "一個都沒勾");
    app.click("dl-all");
    app.cx
        .update(|window, cx| window.click(("dl-url", 1usize), cx));
    app.settle();
    app.click("dl-start-listed");
    let urls: Vec<String> = started(&engine).into_iter().map(|n| n.url).collect();
    assert_eq!(
        urls,
        [
            "https://files.example.com/p1.zip",
            "https://files.example.com/p3.zip"
        ]
    );
    let ids: Vec<String> = started(&engine).into_iter().map(|n| n.id).collect();
    assert_ne!(ids[0], ids[1]);
}

#[gpui_kit::test]
fn several_pasted_lines_are_listed_then_started(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.click("downloads-button");
    app.click("dl-many");
    let text = app.more(|more| match more {
        More::Urls(list) => list.text.clone(),
        _ => panic!("不是多個網址"),
    });
    let paste = |app: &mut App, lines: &str| {
        let lines = lines.to_owned();
        text.update_in(&mut app.cx, |input, window, cx| {
            input.set_value(lines, window, cx);
        });
        app.settle();
        app.click("dl-list-urls");
    };
    paste(&mut app, "https://files.example.com/a.zip\nftp://nope/b");
    assert!(app.more(|more| matches!(more, More::Urls(l) if l.error.is_some())));
    paste(
        &mut app,
        "https://files.example.com/a.zip\nhttps://files.example.com/b.zip",
    );
    app.click("dl-start-listed");
    assert_eq!(started(&engine).len(), 2);
    assert!(app.read(|m| m.files.dialog.is_none()));
}

#[gpui_kit::test]
fn pause_all_asks_before_losing_a_download_that_cannot_resume(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    let mut single = item("b", ItemState::Running);
    single.single = true;
    app.add(
        &engine,
        [
            item("a", ItemState::Running),
            single,
            item("c", ItemState::Queued),
        ],
    );
    app.click("dl-pause-all");
    app.click("dl-pause-resumable");
    let pauses = |engine: &DemoDownloads| -> Vec<String> {
        engine
            .commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::Pause { id } => Some(id),
                _ => None,
            })
            .collect()
    };
    assert_eq!(pauses(&engine), ["c", "a"], "排隊的先停");
    app.click("dl-resume-all");
    let resumed = engine
        .commands()
        .into_iter()
        .filter(|c| matches!(c, Command::Resume { .. }))
        .count();
    assert_eq!(resumed, 2);
}

#[gpui_kit::test]
fn clear_finished_removes_only_the_finished_ones(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.add(
        &engine,
        [
            item("a", ItemState::Done),
            item("b", ItemState::Paused),
            item("c", ItemState::Done),
        ],
    );
    app.click("dl-clear-done");
    let left: Vec<String> = app.read(|m| m.loads.items.iter().map(|i| i.id.clone()).collect());
    assert_eq!(left, ["b"]);
}

#[gpui_kit::test]
fn queued_downloads_can_be_reordered(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    let queued = ["a", "b", "c"].map(|id| item(id, ItemState::Queued));
    app.add(&engine, queued);
    app.click("dl-up-2");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Move {
            id: id("c"),
            before: Some(id("b"))
        })
    );
    let order = |app: &mut App| -> Vec<String> {
        app.read(|m| m.loads.items.iter().map(|i| i.id.clone()).collect())
    };
    assert_eq!(order(&mut app), ["a", "c", "b"]);
    app.click("dl-down-0");
    assert_eq!(order(&mut app), ["c", "a", "b"]);
}

#[gpui_kit::test]
fn a_new_address_and_sign_in_are_asked_in_small_windows(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    let mut signed = item("b", ItemState::Paused);
    signed.extra.login = true;
    signed.extra.missing_login = true;
    app.add(&engine, [item("a", ItemState::Paused), signed]);
    app.click("dl-newurl-0");
    let input = app.more(|more| match more {
        More::NewUrl(form) => form.url.clone(),
        _ => panic!("不是換網址"),
    });
    app.put_into(input.clone(), "不是網址");
    app.click("dl-new-url-ok");
    assert!(app.read(|m| m.files.dialog.is_some()));
    app.put_into(input, URL);
    app.click("dl-new-url-ok");
    assert_eq!(
        engine.commands().last(),
        Some(&Command::Retarget {
            id: id("a"),
            url: URL.into()
        })
    );
    app.click("dl-signin-1");
    app.click("dl-login-ok");
    assert!(app.read(|m| m.files.dialog.is_some()), "什麼都沒貼");
    let cookie = app.more(|more| match more {
        More::Login(form) => form.cookie.clone(),
        _ => panic!("不是重貼登入資料"),
    });
    app.put_into(cookie, "sess=xyz");
    app.click("dl-login-ok");
    let Some(Command::SignIn { id: who, secrets }) = engine.commands().pop() else {
        panic!("沒有送出");
    };
    assert_eq!(who, "b");
    assert_eq!(secrets.headers()[0].1, "sess=xyz");
}

#[gpui_kit::test]
fn finishing_notifies_once_and_extracts_when_asked(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.add(&engine, [item("a", ItemState::Running)]);
    app.add(&engine, [item("a", ItemState::Done)]);
    app.add(&engine, [item("a", ItemState::Done)]);
    let notices = engine.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].1, "a.zip");
    // 上次就完成的（清單讀出來的）不通知。
    app.add(&engine, [item("old", ItemState::Done)]);
    assert_eq!(engine.notices().len(), 1);
}

#[gpui_kit::test]
fn a_copied_file_address_is_offered_once_and_can_be_turned_off(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    let copy = |app: &mut App, text: &str| {
        app.cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
        app.cx.deactivate_window();
        app.settle();
        app.cx.update(|window, _| window.activate_window());
        app.settle();
    };
    copy(&mut app, "https://files.example.com/page.html");
    assert!(!app.has("dl-hint-take"));
    copy(&mut app, URL);
    assert!(app.has("dl-hint-take"));
    app.click("dl-hint-no");
    copy(&mut app, URL);
    assert!(!app.has("dl-hint-take"), "同一個網址只提示一次");
    copy(&mut app, "https://files.example.com/other.iso");
    app.click("dl-hint-take");
    assert_eq!(
        app.download_form(|f| f.inputs[downloads::URL].clone())
            .read_with(&app.cx, |input, _| input.value().to_string()),
        "https://files.example.com/other.iso"
    );
    app.keys("escape");
    app.main.update(&mut app.cx, |main, _| {
        main.settings.downloads.no_clipboard = true;
    });
    copy(&mut app, "https://files.example.com/third.msi");
    assert!(!app.has("dl-hint-take"));
}

#[gpui_kit::test]
fn a_dropped_link_opens_the_form_filled_in(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.cx.update(|window, cx| {
        app.main
            .update(cx, |main, cx| main.link_dropped(URL, window, cx));
    });
    app.settle();
    assert_eq!(app.download_form(|f| f.inputs.len()), 7);
    app.click("dl-start");
    assert_eq!(started(&engine)[0].url, URL);
}

#[gpui_kit::test]
fn every_new_control_stays_inside_a_narrow_window(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.add(
        &engine,
        [
            item("a", ItemState::Running),
            item("b", ItemState::Paused),
            item("c", ItemState::Done),
            item("d", ItemState::Queued),
            item("e", ItemState::Queued),
        ],
    );
    app.cx.simulate_resize(size(px(560.), px(640.)));
    app.settle();
    let inside = |app: &mut App, id: &str| {
        let bounds = app.bounds_of(SharedString::from(id.to_owned()));
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(560.) && bounds.size.width > px(10.),
            "{id} {bounds:?}"
        );
    };
    for id in [
        "dl-pause-all",
        "dl-resume-all",
        "dl-clear-done",
        "dl-panel-settings",
        "dl-new",
        "dl-hide",
        "dl-newurl-1",
    ] {
        inside(&mut app, id);
    }
    app.click("dl-new");
    app.click("dl-advanced");
    for id in ["dl-advanced", "dl-many", "dl-settings", "dl-start"] {
        inside(&mut app, id);
    }
}

#[gpui_kit::test]
fn a_finished_download_can_be_hashed_from_the_list(cx: &mut TestAppContext) {
    let engine = Arc::new(DemoDownloads::new(true));
    let backend = engine.clone();
    let mut app = open_extra(cx, PROJECT, None, move |_, options| {
        options.downloads = Some(backend);
        options.shell = Some(Arc::new(fm_app::demo::DemoShell::default()));
    });
    app.add(&engine, [item("a", ItemState::Done)]);
    app.click("downloads-button");
    if !app.has("dl-sha-0") {
        app.click("downloads-button");
    }
    app.click("dl-sha-0");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Hash(_)))));
}

#[gpui_kit::test]
fn an_address_that_really_has_brackets_can_be_downloaded_as_typed(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.click("downloads-button");
    let url = "https://files.example.com/report[2020-2025].zip";
    app.field(downloads::URL, url);
    app.click("dl-start");
    app.click("dl-as-typed");
    let urls: Vec<String> = started(&engine).into_iter().map(|n| n.url).collect();
    assert_eq!(urls, [url]);
    assert!(app.read(|m| m.files.dialog.is_none()));
    // 超過上限的範圍展不開，就當一般網址。
    let url = "https://files.example.com/y[1000-2025].zip";
    app.click("dl-new");
    app.field(downloads::URL, url);
    app.click("dl-start");
    assert_eq!(started(&engine).last().unwrap().url, url);
}

#[gpui_kit::test]
fn a_download_finished_by_another_window_is_not_handled_again(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    // 清單裡讀到的是暫停（別的視窗在下載），重讀時已經完成。
    app.add(&engine, [item("a", ItemState::Paused)]);
    app.add(&engine, [item("a", ItemState::Done)]);
    assert!(engine.notices().is_empty());
}

#[gpui_kit::test]
fn everything_unfinished_without_sign_in_data_offers_to_paste_it(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    let states = [ItemState::WebPage, ItemState::Changed, ItemState::Unsure];
    for (n, state) in states.into_iter().enumerate() {
        let mut one = item(&n.to_string(), state);
        one.extra.login = true;
        one.extra.missing_login = true;
        app.add(&engine, [one]);
    }
    for index in 0..3 {
        assert!(app.has(&format!("dl-signin-{index}")), "{index}");
        for gone in ["resume", "restart", "accept"] {
            assert!(!app.has(&format!("dl-{gone}-{index}")), "{gone}-{index}");
        }
    }
}

#[gpui_kit::test]
fn the_extra_buttons_share_the_row_only_when_the_window_is_wide(cx: &mut TestAppContext) {
    let (mut app, engine) = open(cx);
    app.add(&engine, [item("a", ItemState::Paused)]);
    let top = |app: &mut App, id: &'static str| app.bounds_of(SharedString::from(id)).top();
    app.cx.simulate_resize(size(px(1100.), px(700.)));
    app.settle();
    assert_eq!(top(&mut app, "dl-newurl-0"), top(&mut app, "dl-resume-0"));
    app.cx.simulate_resize(size(px(560.), px(700.)));
    app.settle();
    assert!(top(&mut app, "dl-newurl-0") > top(&mut app, "dl-resume-0"));
}

#[test]
fn compound_tar_names_count_as_archives() {
    let archives = fm_core::download::Category::Archives.extensions();
    for ext in ["tbz2", "txz", "tzst"] {
        assert!(archives.contains(&ext), "{ext}");
    }
}
