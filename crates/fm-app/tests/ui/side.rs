//! 左側欄：右鍵選單、網路位置中斷連線、拉寬窄、截掉的名稱。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::main_view::{Dialog, PreviewBody};
use fm_core::download::{Item, ItemState};
use gpui_kit::{Modifiers, point, px};

use super::*;

/// 沒有磁碟代號的共用。
pub(super) const SHARE: &str = r"\\nas\home";
const DRIVE: &str = r"Z:\";
const DRIVE_NAME: &str = "home (Z:)";
const SHARE_NAME: &str = r"home (\\nas)";

fn open_at(cx: &mut TestAppContext, start: &str) -> App {
    let fake = fake();
    fake.unmapped_share.store(true, SeqCst);
    open_fake(cx, fake, Some(start), None)
}

/// 每次都是空的設定資料夾。
fn scratch(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata/side")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

impl App {
    fn side_click(&mut self, id: &str) {
        let at = self.bounds_of(gpui_kit::SharedString::from(id.to_owned()));
        self.press(at.center(), MouseButton::Right, 1);
    }

    pub(super) fn side_place(&mut self, name: &str) {
        let at = self.place(name);
        self.press(at, MouseButton::Right, 1);
    }

    fn listed_place(&mut self, path: &str) -> bool {
        let path = Location::Folder(path.into());
        self.read(|m| m.places.iter().any(|p| p.location == path))
    }

    /// 「中斷連線」確認視窗裡寫的話。
    fn warnings(&mut self) -> Vec<String> {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Disconnect(ask)) => ask.warnings(),
            _ => Vec::new(),
        })
    }

    fn disconnect_calls(&self) -> Vec<(PathBuf, bool)> {
        self.fake.disconnects.lock().unwrap().clone()
    }

    fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(gpui_kit::size(px(width), px(600.)));
        self.settle();
        self.settle();
    }

    fn sidebar_width(&mut self) -> f32 {
        // 一列左右各空 10。
        f32::from(self.bounds_of("this-pc").size.width) + 20.
    }

    /// 拖分隔處；正的往右。
    fn drag_edge(&mut self, id: &'static str, by: f32) {
        let from = self.bounds_of(id).center();
        let to = from + point(px(by), px(0.));
        self.down(from, Modifiers::default());
        self.move_to(to, Modifiers::default());
        self.up(to, Modifiers::default());
    }
}

#[gpui_kit::test]
fn every_side_item_has_open_and_network_ones_can_be_disconnected(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_pin(cx);
    });
    app.settle();
    let plain = ["開啟", "在新分頁開啟"];
    // 前面有箭頭的多一項。
    let tree = ["開啟", "在新分頁開啟", "-", "展開到目前資料夾"];
    for (id, menu) in [("pin-0", &tree[..]), ("this-pc", &plain[..])] {
        app.side_click(id);
        assert_eq!(app.menu(), menu, "{id}");
        app.keys("escape");
    }
    for (name, menu) in [
        ("桌面", &plain[..]),
        ("系統 (C:)", &tree[..]),
        ("nas", &tree[..]),
    ] {
        app.side_place(name);
        assert_eq!(app.menu(), menu, "{name}");
        app.keys("escape");
    }
    for name in [DRIVE_NAME, SHARE_NAME] {
        app.side_place(name);
        assert_eq!(
            app.menu(),
            [
                "開啟",
                "在新分頁開啟",
                "-",
                "中斷連線",
                "-",
                "展開到目前資料夾"
            ],
            "{name}"
        );
        app.keys("escape");
        assert!(app.read(|m| m.files.menu.is_none()));
    }
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn the_side_menu_opens_here_or_in_a_new_tab(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.side_place("系統 (C:)");
    app.click("在新分頁開啟");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 2);
    assert_eq!(app.location(), PROJECT, "目前這一頁不動");
    app.side_place("系統 (C:)");
    app.keys("down enter");
    assert_eq!(app.location(), r"C:\", "鍵盤：第一項是開啟");
}

#[gpui_kit::test]
fn an_optical_drive_can_be_ejected_from_the_sidebar(cx: &mut TestAppContext) {
    let fake = fake();
    let iso = PathBuf::from(r"D:\壓縮示範\安裝光碟.iso");
    let _ = fm_core::archive::Discs::mount(&fake.demo.discs(), &iso);
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.side_place("DEMO_DISC (E:)");
    assert_eq!(
        app.menu(),
        ["開啟", "在新分頁開啟", "-", "退出", "-", "展開到目前資料夾"]
    );
    app.click("退出");
    app.settle();
    assert!(!app.listed_place(r"E:\"), "{}", app.notice());
}

#[gpui_kit::test]
fn disconnecting_moves_the_tabs_away_first(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    app.side_place("系統 (C:)");
    app.click("在新分頁開啟");
    app.keys("ctrl-t");
    app.submit(DRIVE);
    assert!(app.fake.demo.watching(Path::new(DRIVE)) > 0);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(app.disconnect_calls(), [(PathBuf::from(DRIVE), false)]);
    let locations = app.read(|m| {
        let panes = m.ws.tabs().iter().map(|t| t.pane().location.clone());
        panes.collect::<Vec<_>>()
    });
    assert_eq!(
        locations,
        [
            Location::ThisPc,
            Location::Folder(r"C:\".into()),
            Location::ThisPc
        ]
    );
    assert_eq!(app.fake.demo.watching(Path::new(DRIVE)), 0);
    assert!(!app.listed_place(DRIVE), "側欄的項目要消失");
    assert!(!app.names().iter().any(|n| n.contains("(Z:)")));
    assert_eq!(app.notice(), format!("已中斷連線：{DRIVE_NAME}"));
}

#[gpui_kit::test]
fn a_share_without_a_letter_can_be_disconnected(cx: &mut TestAppContext) {
    let mut app = open_at(cx, SHARE);
    app.side_place(SHARE_NAME);
    app.click("中斷連線");
    // Windows 不會回報有沒有檔案開著，所以一定先問。
    assert_eq!(
        app.warnings(),
        ["如果有程式正開著這裡的檔案，還沒存的內容可能會遺失。"]
    );
    app.click("dialog-cancel");
    assert!(app.disconnect_calls().is_empty());
    assert_eq!(app.location(), SHARE);

    app.side_place(SHARE_NAME);
    app.click("中斷連線");
    assert!(app.disconnect_calls().is_empty(), "按中斷才斷");
    app.click("disconnect-ok");
    assert_eq!(app.disconnect_calls(), [(PathBuf::from(SHARE), true)]);
    assert_eq!(app.read(|m| m.ws.pane().location.clone()), Location::ThisPc);
    assert!(!app.listed_place(SHARE));
    assert!(app.listed_place(DRIVE), "別的網路位置不動");
}

#[gpui_kit::test]
fn open_files_are_asked_about_before_forcing(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    app.fake.busy_share.store(true, SeqCst);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Disconnect(_)))));
    assert_eq!(app.location(), DRIVE, "問之前放回原本的地方");
    app.click("dialog-cancel");
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert_eq!(app.location(), DRIVE);
    assert!(app.listed_place(DRIVE));
    assert_eq!(app.disconnect_calls(), [(PathBuf::from(DRIVE), false)]);

    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    app.click("disconnect-force");
    assert_eq!(
        app.disconnect_calls().last(),
        Some(&(PathBuf::from(DRIVE), true))
    );
    assert_eq!(app.read(|m| m.ws.pane().location.clone()), Location::ThisPc);
    assert!(!app.listed_place(DRIVE));
}

#[gpui_kit::test]
fn running_jobs_are_asked_about_first(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    // 一件從這裡複製出去、還沒做完的工作，加一件下載到這裡的。
    app.ops.hold_jobs.store(true, SeqCst);
    let file = app.names()[0].clone();
    app.pick(&file);
    app.keys("ctrl-c");
    app.submit(PROJECT);
    app.keys("ctrl-v");
    assert_eq!(app.ops.started_count(), 1);
    app.main.update(&mut app.cx, |m, cx| {
        for (id, state) in [("a", ItemState::Running), ("b", ItemState::Paused)] {
            m.loads.items.push(Item {
                id: id.into(),
                name: "a.zip".into(),
                host: "files.example.com".into(),
                folder: DRIVE.into(),
                file: None,
                state,
                done: 0,
                total: None,
                bytes_per_second: 0,
                connections: 1,
                single: false,
                plain: false,
                note: None,
                retryable: true,
                extra: Default::default(),
            });
        }
        cx.notify();
    });
    app.settle();
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(
        app.warnings(),
        [
            "還有 2 個工作正在用這個位置，中斷後會失敗。",
            "如果有程式正開著這裡的檔案，還沒存的內容可能會遺失。"
        ]
    );
    assert!(app.disconnect_calls().is_empty());
    // 框開著的時候又多一個：不直接斷，用新的數字再問一次。
    app.main.update(&mut app.cx, |m, cx| {
        let mut more = m.loads.items.last().unwrap().clone();
        more.id = "c".into();
        more.state = ItemState::Running;
        m.loads.items.push(more);
        cx.notify();
    });
    app.click("disconnect-ok");
    assert!(app.disconnect_calls().is_empty());
    assert_eq!(
        app.warnings()[0],
        "還有 3 個工作正在用這個位置，中斷後會失敗。"
    );
    app.click("disconnect-ok");
    assert_eq!(app.disconnect_calls(), [(PathBuf::from(DRIVE), true)]);
    assert!(!app.listed_place(DRIVE));
}

#[gpui_kit::test]
fn another_failure_puts_the_tabs_back(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    app.fake.broken_share.store(true, SeqCst);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(app.location(), DRIVE);
    assert!(app.listed_place(DRIVE));
    assert!(app.read(|m| m.files.dialog.is_none()));
    let notice = app.notice();
    assert!(
        notice.starts_with(&format!("沒有中斷「{DRIVE_NAME}」：")),
        "{notice}"
    );
}

#[gpui_kit::test]
fn ejecting_one_disc_leaves_the_other(cx: &mut TestAppContext) {
    let fake = fake();
    for name in ["安裝光碟.iso", "另一片.iso"] {
        let iso = Path::new(r"D:\壓縮示範").join(name);
        let _ = fm_core::archive::Discs::mount(&fake.demo.discs(), &iso);
    }
    let mut app = open_fake(cx, fake, Some(r"F:\"), None);
    app.side_place("DEMO_DISC (E:)");
    app.click("退出");
    app.settle();
    assert!(!app.listed_place(r"E:\"), "{}", app.notice());
    assert!(app.listed_place(r"F:\"));
    assert_eq!(app.location(), r"F:\");
}

#[gpui_kit::test]
fn a_real_optical_drive_has_no_eject(cx: &mut TestAppContext) {
    let fake = fake();
    fake.real_disc.store(true, SeqCst);
    let iso = PathBuf::from(r"D:\壓縮示範\安裝光碟.iso");
    let _ = fm_core::archive::Discs::mount(&fake.demo.discs(), &iso);
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.side_place("DEMO_DISC (E:)");
    let menu = ["開啟", "在新分頁開啟", "-", "展開到目前資料夾"];
    assert_eq!(app.menu(), menu);
    app.keys("escape");
    app.side_click("this-pc");
    app.click("開啟");
    let names = app.names();
    let disc = names.iter().find(|n| n.contains("(E:)")).unwrap().clone();
    app.right_click_item(&disc);
    assert!(!app.menu().contains(&"退出".to_owned()), "{:?}", app.menu());
}

#[gpui_kit::test]
fn remote_sites_have_open_and_new_tab(cx: &mut TestAppContext) {
    let servers = Arc::new(fm_app::demo::DemoServers::new(true));
    let mut app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(servers);
    });
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.sites = vec![fm_core::net::Site {
            id: "a".into(),
            name: "測試主機".into(),
            protocol: fm_core::net::Protocol::Sftp,
            host: "open.example".into(),
            port: 22,
            user: "demo".into(),
            login: fm_core::net::Login::Agent,
            start: String::new(),
            remember: false,
            encoding: fm_core::net::NameEncoding::Utf8,
            tls: fm_core::net::TlsVersion::Auto,
            trusted: None,
            plain_accepted: false,
            direct: false,
            detected: false,
            ai_added: false,
            ai_uploaded: false,
            ai: Default::default(),
        }];
        cx.notify();
    });
    app.settle();
    app.side_click("site-0");
    assert_eq!(app.menu(), ["開啟", "在新分頁開啟"]);
    // 原本的按鈕還在。
    for id in ["site-edit", "site-copy", "site-delete"] {
        let found = app
            .cx
            .update(|window, _| window.try_find((id, 0usize)).is_some());
        assert!(found, "{id}");
    }
    app.click("在新分頁開啟");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 2);
    assert_eq!(app.location(), PROJECT, "目前這一頁不動");
    app.side_click("site-0");
    app.click("開啟");
    let here = app.read(|m| m.ws.pane().location.clone());
    assert!(
        matches!(&here, Location::Site { id, .. } if id == "a"),
        "{here:?}"
    );
}

#[gpui_kit::test]
fn the_this_pc_page_offers_disconnect_for_network_drives(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.side_click("this-pc");
    app.click("開啟");
    let row = |app: &mut App, letter: &str| {
        let names = app.names();
        names.iter().find(|n| n.contains(letter)).cloned().unwrap()
    };
    let local = row(&mut app, "(C:)");
    app.right_click_item(&local);
    assert!(
        !app.menu().contains(&"中斷連線".to_owned()),
        "{:?}",
        app.menu()
    );
    app.keys("escape");
    let mapped = row(&mut app, "(Z:)");
    app.right_click_item(&mapped);
    app.click("中斷連線");
    assert_eq!(app.disconnect_calls(), [(PathBuf::from(DRIVE), false)]);
    assert!(!app.names().iter().any(|n| n.contains("(Z:)")));
}

#[gpui_kit::test]
fn dragged_widths_are_remembered_and_double_click_resets(cx: &mut TestAppContext) {
    let config = scratch("widths");
    let mut app = open_with(cx, Some(PROJECT), Some(config.clone()));
    app.resize(1400.);
    app.pick("main.rs");
    app.keys("space");
    let preview = f32::from(app.bounds_of("preview").size.width);
    assert_eq!(app.sidebar_width(), 220., "沒拖過就跟原本一樣");
    assert!((preview - 1400. * 0.36).abs() < 1., "{preview}");

    app.drag_edge("sidebar-edge", 80.);
    assert!((app.sidebar_width() - 300.).abs() < 1.);
    app.drag_edge("preview-edge", -40.);
    let wider = f32::from(app.bounds_of("preview").size.width);
    assert!((wider - preview - 40.).abs() < 1., "{preview} → {wider}");
    // 拖得再遠也有上下限。
    app.drag_edge("sidebar-edge", -250.);
    assert_eq!(app.sidebar_width(), 140.);
    app.drag_edge("sidebar-edge", 160.);

    app.advance(1000);
    let saved = Store::new(&config).load().unwrap().0;
    assert_eq!(saved.sidebar_width.map(f32::round), Some(300.));
    assert_eq!(saved.preview_width.map(f32::round), Some(wider.round()));

    // 重開還在。
    let mut again = open_with(cx, Some(PROJECT), Some(config.clone()));
    again.resize(1400.);
    assert_eq!(again.sidebar_width().round(), 300.);

    let at = again.bounds_of("sidebar-edge").center();
    again.press(at, MouseButton::Left, 2);
    assert_eq!(again.sidebar_width(), 220.);
    again.advance(1000);
    assert_eq!(Store::new(&config).load().unwrap().0.sidebar_width, None);
}

#[gpui_kit::test]
fn a_small_window_keeps_room_for_the_list(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.resize(1600.);
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.sidebar_width = Some(460.);
        m.settings.preview_width = Some(800.);
        cx.notify();
    });
    app.pick("main.rs");
    app.keys("space");
    assert_eq!(app.sidebar_width(), 460.);
    let list = |app: &mut App| app.bounds_of(("pane", 0usize));
    assert!(f32::from(list(&mut app).size.width) >= 300.);

    // 最小的視窗、雙欄加預覽：清單看得到、不重疊。
    app.keys("f9");
    app.resize(560.);
    assert!(app.sidebar_width() <= 200., "{}", app.sidebar_width());
    let left = list(&mut app);
    let right = app.bounds_of(("pane", 1usize));
    assert!(f32::from(left.size.width) >= 150., "{left:?}");
    assert!(f32::from(right.size.width) >= 150., "{right:?}");
    assert!(left.right() <= right.left() + px(0.5));
    assert!(right.right() <= px(560.5));
    assert!(!app.has("preview"), "擠不下就先收起預覽");

    // 放大後回到使用者拉的寬度。
    app.resize(1600.);
    assert_eq!(app.sidebar_width(), 460.);
    assert!(app.has("preview"));
}

#[gpui_kit::test]
fn a_cut_off_name_gets_a_tip(cx: &mut TestAppContext) {
    let long = r"D:\專案\這是一個很長很長很長很長很長很長很長很長很長的資料夾名稱";
    let mut app = open_at(cx, PROJECT);
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.toggle_pin(&Location::Folder(long.into()));
        m.settings.toggle_pin(&Location::Folder(PROJECT.into()));
        cx.notify();
    });
    app.settle();
    assert!(app.has("cut-pin-0"), "放不下的要有提示");
    assert!(!app.has("cut-pin-1"), "放得下的沒有");
    assert!(!app.has("side-tip"));
    let at = app.bounds_of("pin-0").center();
    app.cx.simulate_mouse_move(at, None, Modifiers::default());
    app.advance(1000);
    let tip = app.cx.update(|window, _| {
        window.refresh();
        window
            .try_find("side-tip")
            .and_then(|tip| tip.label().map(str::to_owned))
    });
    assert_eq!(
        tip.as_deref(),
        Some("這是一個很長很長很長很長很長很長很長很長很長的資料夾名稱")
    );
}

/// 預覽裡的文字現在折成幾個字一行、總共幾個字。
fn wrapped(app: &mut App) -> (usize, usize) {
    app.read(|m| match m.preview.as_ref().map(|p| &p.body) {
        Some(PreviewBody::Lines { lines, .. }) => (
            lines[0].text.len(),
            lines.iter().map(|l| l.text.len()).sum(),
        ),
        _ => panic!("要是文字預覽"),
    })
}

#[gpui_kit::test]
fn text_is_wrapped_again_while_the_preview_is_dragged(cx: &mut TestAppContext) {
    let fake = fake();
    fake.long_line.store(true, SeqCst);
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.resize(1400.);
    app.pick("main.rs");
    app.keys("space");
    app.advance(200);
    let (before, total) = wrapped(&mut app);
    assert_eq!(total, 600);

    // 按著拖、還沒放開就已經跟著排。
    let from = app.bounds_of("preview-edge").center();
    let to = from - point(px(200.), px(0.));
    app.down(from, Modifiers::default());
    app.move_to(to, Modifiers::default());
    let (wider, total) = wrapped(&mut app);
    assert!(wider > before, "{before} → {wider}");
    assert_eq!(total, 600);
    app.up(to, Modifiers::default());

    app.drag_edge("preview-edge", 300.);
    let (narrower, total) = wrapped(&mut app);
    assert!(narrower < before, "{before} → {narrower}");
    assert_eq!(total, 600);
    // 只讀過一次，沒有為了重排再去讀檔。
    assert_eq!(app.fake.previews_of(&Path::new(PROJECT).join("main.rs")), 1);
}

#[gpui_kit::test]
fn both_edges_stop_at_their_limits_and_reset(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.resize(2000.);
    app.pick("main.rs");
    app.keys("space");
    let width = |app: &mut App| f32::from(app.bounds_of("preview").size.width);
    let original = width(&mut app);
    assert_eq!(original, 560.);

    app.drag_edge("sidebar-edge", 900.);
    assert_eq!(app.sidebar_width(), 480.);
    app.drag_edge("sidebar-edge", -450.);
    assert_eq!(app.sidebar_width(), 140.);
    app.drag_edge("preview-edge", -1000.);
    assert_eq!(width(&mut app), 900.);
    app.drag_edge("preview-edge", 800.);
    assert_eq!(width(&mut app), 240.);

    let at = app.bounds_of("preview-edge").center();
    app.press(at, MouseButton::Left, 2);
    assert_eq!(width(&mut app), original);
    assert_eq!(app.read(|m| m.settings.preview_width), None);
}

#[gpui_kit::test]
fn a_single_pane_keeps_its_room_in_the_smallest_window(cx: &mut TestAppContext) {
    let mut app = open_at(cx, PROJECT);
    app.resize(1400.);
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.sidebar_width = Some(460.);
        m.settings.preview_width = Some(800.);
        cx.notify();
    });
    app.pick("main.rs");
    app.keys("space");
    for width in [560., 700., 790.] {
        app.resize(width);
        let list = f32::from(app.bounds_of(("pane", 0usize)).size.width);
        assert!(list >= 290., "{width}: {list}");
    }
    app.resize(560.);
    assert!(!app.has("preview"), "放不下就先收起");

    app.resize(1400.);
    assert!(app.has("preview"), "拉寬自己回來");
    assert_eq!(
        app.read(|m| (m.settings.sidebar_width, m.settings.preview_width)),
        (Some(460.), Some(800.)),
        "存的寬度不動"
    );
}

#[gpui_kit::test]
fn moving_back_to_this_pc_updates_the_title_and_the_filter(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    let title = |app: &mut App| app.cx.window_title().unwrap_or_default();
    let filter = app.read(|m| m.filter.clone());
    filter.update_in(&mut app.cx, |input, window, cx| input.focus(window, cx));
    app.type_text("a");
    assert_eq!(app.filter_text(), "a");
    let before = title(&mut app);

    // 做不成：分頁放回去，標題也跟著回來。
    app.fake.broken_share.store(true, SeqCst);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(app.location(), DRIVE);
    assert_eq!(title(&mut app), before);

    app.fake.broken_share.store(false, SeqCst);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(title(&mut app), "本機 - 檔案總管");
    assert_eq!(app.filter_text(), "");
}

/// 對應的網路磁碟跟它的 `\\伺服器\共用` 是同一個地方；走另一個代號的不算。
#[gpui_kit::test]
fn jobs_on_the_mapped_share_count_for_the_drive(cx: &mut TestAppContext) {
    let mut app = open_at(cx, DRIVE);
    app.main.update(&mut app.cx, |m, cx| {
        for folder in [r"\\NAS\Share\x", r"Y:\x", r"\\nas\other"] {
            m.loads.items.push(Item {
                id: folder.into(),
                name: "a.zip".into(),
                host: "files.example.com".into(),
                folder: folder.into(),
                file: None,
                state: ItemState::Running,
                done: 0,
                total: None,
                bytes_per_second: 0,
                connections: 1,
                single: false,
                plain: false,
                note: None,
                retryable: true,
                extra: Default::default(),
            });
        }
        cx.notify();
    });
    app.settle();
    let using = app.read(|m| {
        let roots = [DRIVE, r"Y:\", r"\\nas\share", r"\\nas\else", r"C:\"];
        roots.map(|root| m.jobs_using(Path::new(root)))
    });
    // 只記得共用的分不出代號，兩個代號都算；直接講共用時走代號的也算進來。
    assert_eq!(using, [1, 2, 2, 0, 0]);
    app.side_place(DRIVE_NAME);
    app.click("中斷連線");
    assert_eq!(
        app.warnings()[0],
        "還有 1 個工作正在用這個位置，中斷後會失敗。"
    );
    assert!(app.disconnect_calls().is_empty());
}

#[gpui_kit::test]
fn the_plus_opens_windows_own_dialog_and_rereads_only_after_connecting(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(app.has("connect-drive"));
    let before = app.fake.places_asked.load(Ordering::SeqCst);
    // 使用者在 Windows 的視窗按取消：不重讀。
    app.click("connect-drive");
    assert_eq!(app.fake.connects.load(Ordering::SeqCst), 1);
    assert_eq!(app.fake.places_asked.load(Ordering::SeqCst), before);
    app.fake.connected.store(true, Ordering::SeqCst);
    app.click("connect-drive");
    assert_eq!(app.fake.connects.load(Ordering::SeqCst), 2);
    assert_eq!(app.fake.places_asked.load(Ordering::SeqCst), before + 1);
}
