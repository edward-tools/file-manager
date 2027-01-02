//! 遠端連線的畫面。假的引擎是 `DemoServers`，不連任何地方。

use fm_app::demo::{DemoDownloads, DemoRemote, DemoServers, DemoShell, ShellCall};
use std::sync::atomic::Ordering::SeqCst;

use fm_app::main_view::net_work::NetDialog;
use fm_app::main_view::{Dialog, MenuCommand, PreviewBody};
use fm_core::net::*;
use fm_core::pane::ThumbSize;
use fm_core::settings::{SavedLocation, SavedPane, SavedTab, Settings};
use gpui_kit::{Modifiers, MouseButton};

use super::*;

pub(super) fn site(id: &str, host: &str, login: Login) -> Site {
    Site {
        id: id.into(),
        name: format!("主機{id}"),
        protocol: Protocol::Sftp,
        host: host.into(),
        port: 22,
        user: "demo".into(),
        login,
        start: String::new(),
        remember: false,
        encoding: NameEncoding::Utf8,
        tls: TlsVersion::Auto,
        trusted: None,
        plain_accepted: false,
        direct: false,
        detected: false,
        ai_added: false,
        ai_uploaded: false,
        ai: Default::default(),
    }
}

fn sites() -> Vec<Site> {
    vec![
        site("a", "open.example", Login::Agent),
        site("b", "pass.example", Login::Password),
        site("c", "new.example", Login::Agent),
        site("d", "changed.example", Login::Agent),
        site("e", "other.example", Login::Agent),
    ]
}

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

struct Net {
    app: App,
    servers: Arc<DemoServers>,
}

fn open_net_at(cx: &mut TestAppContext, config: Option<PathBuf>) -> Net {
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let app = open_extra(cx, PROJECT, config, move |_, options| {
        options.servers = Some(backend);
    });
    Net { app, servers }
}

fn open_net(cx: &mut TestAppContext) -> Net {
    let mut net = open_net_at(cx, None);
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites = sites());
    net.app.main.update(&mut net.app.cx, |_, cx| cx.notify());
    net.app.settle();
    net
}

impl Net {
    fn connect(&mut self, id: &str) {
        let id = id.to_owned();
        self.app
            .main
            .update_in(&mut self.app.cx, |m, w, cx| m.open_site(&id, w, cx));
        self.app.settle();
    }

    fn dialog<R>(&mut self, read: impl FnOnce(Option<&Dialog>) -> R) -> R {
        self.app.read(|m| read(m.files.dialog.as_ref()))
    }

    fn no_dialog(&mut self) -> bool {
        self.dialog(|d| d.is_none())
    }

    fn has(&mut self, id: (&'static str, usize)) -> bool {
        self.app
            .cx
            .update(|window, _| window.try_find(id).is_some())
    }

    fn tap(&mut self, id: (&'static str, usize)) {
        self.app.cx.update(|window, cx| window.click(id, cx));
        self.app.settle();
    }

    fn pick(&mut self, name: &str) {
        self.app.click_item(name, ClickOptions::new());
    }

    fn lists(&self) -> usize {
        self.servers
            .commands()
            .iter()
            .filter(|c| matches!(c, Command::List { .. }))
            .count()
    }

    fn works(&self) -> Vec<Work> {
        self.servers
            .commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::Prepare { work, .. } => Some(work),
                _ => None,
            })
            .collect()
    }

    /// 在詢問視窗的第幾個框打字。
    fn fill(&mut self, index: usize, value: &str) {
        let value = value.to_owned();
        self.app.main.update_in(&mut self.app.cx, |m, window, cx| {
            let input = match &m.files.dialog {
                Some(Dialog::Ask(form)) => form.inputs[index].clone(),
                Some(Dialog::Site(form)) => form.inputs[index].clone(),
                _ => panic!("沒有可以打字的視窗"),
            };
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        });
        self.app.settle();
    }

    /// 點那一欄的空白處。
    fn focus(&mut self, index: usize) {
        self.app.cx.update(|window, cx| {
            let bounds = window.find(("pane", index)).bounds();
            let at = bounds.bottom_left() + gpui_kit::point(gpui_kit::px(60.), gpui_kit::px(-6.));
            window.drag(at, at, cx);
        });
        self.app.settle();
    }

    fn dual(&mut self, id: &str) {
        self.app.keys("f9");
        let other = self.app.read(|m| m.ws.tab().panes.len());
        assert_eq!(other, 2);
        self.focus(1);
        self.connect(id);
    }
}

#[gpui_kit::test]
fn without_the_service_the_section_is_absent(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(!app.has("site-add"));
}

#[gpui_kit::test]
fn the_form_checks_fields_changes_ports_and_saves(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites.clear());
    net.app.click("site-add");
    assert!(!net.no_dialog());
    net.app.click("site-save");
    assert!(net.app.has("site-error"));
    net.fill(0, "NAS");
    net.fill(1, "nas.example");
    net.fill(3, "me");
    let port = |net: &mut Net| {
        net.app.main.read_with(&net.app.cx, |m, cx| {
            let Some(Dialog::Site(form)) = &m.files.dialog else {
                panic!("沒有設定視窗");
            };
            form.inputs[2].read(cx).value().to_string()
        })
    };
    net.app.click("type-ftp");
    assert_eq!(port(&mut net), "21");
    net.app.click("site-save");
    assert!(!net.no_dialog(), "FTP 沒勾選不能存");
    net.app.click("type-ftps-implicit");
    assert_eq!(port(&mut net), "990");
    // 自己改過的埠不動。
    net.fill(2, "2222");
    net.app.click("type-sftp");
    assert_eq!(port(&mut net), "2222");
    net.app.click("site-advanced");
    net.app.click("enc-big5");
    net.app.click("site-save");
    assert!(net.no_dialog());
    let saved = net.app.read(|m| m.settings.sites.clone());
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (saved[0].name.as_str(), saved[0].port, saved[0].encoding),
        ("NAS", 2222, NameEncoding::Big5)
    );
    assert!(!saved[0].id.is_empty());
}

impl Net {
    fn edit_and_save(&mut self, id: &str, field: usize, value: &str) {
        self.open_form(id);
        self.fill(field, value);
        self.app.click("site-save");
    }

    fn open_form(&mut self, id: &str) {
        let id = id.to_owned();
        self.app
            .main
            .update_in(&mut self.app.cx, |m, w, cx| m.edit_site(&id, w, cx));
        self.app.settle();
    }

    fn forgot(&self, id: &str) -> bool {
        self.servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Forget { site } if site == id))
    }
}

fn stored(folder: &Path) -> Vec<Site> {
    fm_core::settings::Store::new(folder)
        .read_sites()
        .unwrap()
        .unwrap()
}

fn seed(name: &str, list: Vec<Site>) -> PathBuf {
    let folder = folder(name);
    fm_core::settings::Store::new(&folder)
        .update_sites(|sites| *sites = list)
        .unwrap();
    folder
}

#[gpui_kit::test]
fn two_windows_change_the_list_without_undoing_each_other(cx: &mut TestAppContext) {
    let config = seed("two-windows", sites());
    let mut first = open_net_at(cx, Some(config.clone()));
    let mut second = open_net_at(cx, Some(config.clone()));
    // 一邊刪掉 b。
    first
        .app
        .main
        .update_in(&mut first.app.cx, |m, w, cx| m.ask_remove_site("b", w, cx));
    first.app.settle();
    first.app.click("site-remove-ok");
    // 另一邊手上還是舊清單，改 a：b 不會被寫回來。
    second.edit_and_save("a", 0, "新名字");
    let now = stored(&config);
    assert!(now.iter().all(|s| s.id != "b"), "{now:?}");
    assert_eq!(now.iter().find(|s| s.id == "a").unwrap().name, "新名字");
    assert!(second.app.read(|m| m.site("b").is_none()));

    // 編輯視窗開著時，指紋與 TLS 記下來了：存檔不可以清掉。
    second.open_form("c");
    // 改到別的主機之前那次連線晚到的結果：整個不套。
    first.servers.emit(Event::SiteChanged {
        site: "c".into(),
        host: "old.example".into(),
        protocol: Protocol::FtpsExplicit,
        port: 21,
        trusted: Some("SHA256:stale".into()),
        tls: TlsVersion::Only12,
        plain_accepted: false,
    });
    first.app.settle();
    let c = stored(&config).into_iter().find(|s| s.id == "c").unwrap();
    assert_eq!(
        (c.protocol, c.port, c.trusted, c.tls),
        (Protocol::Sftp, 22, None, TlsVersion::Auto)
    );
    first.servers.emit(Event::SiteChanged {
        site: "c".into(),
        host: "new.example".into(),
        protocol: Protocol::Sftp,
        port: 22,
        trusted: Some("SHA256:seen".into()),
        tls: TlsVersion::Only12,
        plain_accepted: false,
    });
    first.app.settle();
    second.fill(0, "改名");
    second.app.click("site-save");
    let c = stored(&config).into_iter().find(|s| s.id == "c").unwrap();
    assert_eq!(
        (c.name.as_str(), c.trusted.as_deref(), c.tls),
        ("改名", Some("SHA256:seen"), TlsVersion::Only12)
    );
}

#[gpui_kit::test]
fn a_new_destination_drops_the_remembered_password(cx: &mut TestAppContext) {
    let mut list = sites();
    for found in &mut list {
        found.remember = true;
        found.trusted = Some("SHA256:old".into());
    }
    let config = seed("moved", list);
    let mut net = open_net_at(cx, Some(config.clone()));
    net.edit_and_save("a", 0, "只改名字");
    assert!(!net.forgot("a"));
    let a = stored(&config)[0].clone();
    assert!(a.remember && a.trusted.is_some());
    // 主機、埠、帳號。
    for (id, field, value, keeps_identity) in [
        ("a", 1, "moved.example", false),
        ("b", 2, "2222", false),
        ("c", 3, "someone", true),
    ] {
        net.edit_and_save(id, field, value);
        assert!(net.forgot(id), "{id}");
        let found = stored(&config).into_iter().find(|s| s.id == id).unwrap();
        assert!(!found.remember, "{id}");
        assert_eq!(found.trusted.is_some(), keeps_identity, "{id}");
    }
    // 協定。
    net.open_form("d");
    net.app.click("type-ftps");
    net.app.click("site-save");
    assert!(net.forgot("d"));
    // 登入方式。
    net.open_form("e");
    net.app
        .main
        .update(&mut net.app.cx, |m, cx| m.set_login(Login::Password, cx));
    net.app.click("site-save");
    assert!(net.forgot("e"));
    let d = stored(&config).into_iter().find(|s| s.id == "d").unwrap();
    assert!(!d.remember && d.trusted.is_none());
}

#[gpui_kit::test]
fn browsing_selects_names_that_differ_only_in_case(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.app.click("site-0");
    assert_eq!(net.app.location(), "/home/demo");
    assert!(net.app.names().contains(&"報告.pdf".to_owned()));
    assert!(!net.app.names().contains(&".bashrc".to_owned()), "隱藏檔");
    net.pick("Readme.txt");
    net.app.click_item("readme.txt", ctrl());
    assert_eq!(net.app.selected(), 2);
    let items = net
        .app
        .read(|m| m.remote_selection(m.active_id()).unwrap().1);
    assert_eq!(items.len(), 2);
    assert_ne!(items[0].path, items[1].path);
    net.app.keys("ctrl-shift-c");
    let copied = net
        .app
        .cx
        .read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap();
    assert!(
        copied.contains("sftp://open.example/home/demo/readme.txt"),
        "{copied}"
    );
    assert!(!copied.contains("demo@"));
    // 走進資料夾、上一層、上一頁、打路徑。
    net.app
        .click_item("文件", ClickOptions::new().with_count(2));
    assert_eq!(net.app.location(), "/home/demo/文件");
    let location = net.app.read(|m| m.ws.pane().location.clone());
    let labels: Vec<String> = fm_core::path::breadcrumbs(&location)
        .into_iter()
        .skip(1)
        .map(|crumb| crumb.0)
        .collect();
    assert_eq!(labels, ["home", "demo", "文件"]);
    net.app.keys("alt-up");
    assert_eq!(net.app.location(), "/home/demo");
    assert_eq!(net.app.selected_names().len(), 1, "回上層選著剛才的資料夾");
    net.app.submit("/home/demo/照片");
    assert_eq!(net.app.names(), ["海邊.jpg"]);
    net.app.submit("sftp://open.example/home");
    assert_eq!(net.app.location(), "/home");
    net.app.submit("/home/demo/不存在");
    assert!(
        net.app
            .read(|m| matches!(m.ws.pane().state, LoadState::Failed(_)))
    );
    net.app.submit("/home/demo/沒有權限");
    assert!(net.has(("retry", 0)));
}

#[gpui_kit::test]
fn passwords_are_asked_masked_and_dropped_with_the_window(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("b");
    let masked = net.app.main.read_with(&net.app.cx, |m, cx| {
        let Some(Dialog::Ask(form)) = &m.files.dialog else {
            panic!("應該要問密碼");
        };
        (
            form.inputs[0].read(cx).presentation().is_masked(),
            form.inputs[0].downgrade(),
        )
    });
    assert!(masked.0);
    net.fill(0, "wrong");
    net.app.click("ask-ok");
    assert!(net.app.has("ask-reason"), "退回要寫原因");
    net.fill(0, "hunter2");
    net.app.click("ask-remember");
    net.app.click("ask-ok");
    assert!(net.no_dialog());
    assert_eq!(net.app.location(), "/home/demo");
    assert!(masked.1.upgrade().is_none(), "打字框要丟掉");
    assert!(net.app.read(|m| m.site("b").unwrap().remember));
    let log = format!("{:?}", net.servers.commands());
    assert!(!log.contains("hunter2") && log.contains("Secret"));
}

#[gpui_kit::test]
fn cancelling_the_question_stops_and_nothing_reconnects_by_itself(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("b");
    net.app.keys("escape");
    assert!(net.no_dialog());
    assert!(net.servers.commands().iter().any(|c| matches!(
        c,
        Command::Answer {
            answer: Answer::Cancel,
            ..
        }
    )));
    let before = net.lists();
    net.app.keys("ctrl-t");
    net.app.keys("ctrl-shift-tab");
    assert_eq!(net.lists(), before);
    net.tap(("retry", 0));
    assert_eq!(net.lists(), before + 1);
}

#[gpui_kit::test]
fn a_new_host_key_needs_a_yes_and_a_changed_one_only_stops(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("c");
    assert!(net.app.has("ask-trust"));
    // Enter 不會替人答應。
    net.app.keys("enter");
    assert!(net.app.has("ask-trust"));
    net.app.click("ask-trust");
    assert_eq!(net.app.location(), "/home/demo");
    assert!(net.app.read(|m| m.site("c").unwrap().trusted.is_some()));
    net.connect("d");
    assert!(net.dialog(|d| matches!(d, Some(Dialog::Identity { .. }))));
    assert!(!net.app.has("ask-trust"));
    net.app.click("identity-settings");
    assert!(net.app.has("enc-utf8"), "直接開到進階");
}

#[gpui_kit::test]
fn restored_tabs_wait_and_disconnect_says_why(cx: &mut TestAppContext) {
    let config = seed("ui-net-restore", sites());
    let mut settings = Settings::default();
    let pane = SavedPane {
        columns: None,
        group: None,
        location: SavedLocation::Remote {
            site: "a".into(),
            path: RemotePath::parse("/home/demo/文件"),
        },
        sort: Sort::default(),
        view: ViewMode::Details,
        thumb: ThumbSize::default(),
        list: false,
    };
    settings.tabs = vec![SavedTab {
        panes: [pane.clone(), pane],
        dual: false,
        active: 0,
    }];
    Store::new(config.clone()).save(&settings).unwrap();
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let ops_fake = fake();
    let ops = Arc::new(files::FakeOps::new(ops_fake.demo.file_ops()));
    let app = open_tuned(cx, ops_fake, ops, true, None, Some(config), |_, options| {
        options.servers = Some(backend);
    });
    let mut net = Net { app, servers };
    assert_eq!(net.lists(), 0, "還原的分頁不自己連");
    net.tap(("retry", 0));
    assert_eq!(net.app.names(), ["合約.docx", "清單.csv"]);
    net.app
        .main
        .update(&mut net.app.cx, |m, cx| m.disconnect("a", cx));
    net.app.settle();
    assert_eq!(net.app.names().len(), 2, "清單留著");
    assert!(net.has(("retry-banner", 0)));
    // 斷線後不能改。
    net.pick("合約.docx");
    net.app.keys("delete");
    assert!(net.works().is_empty());
    net.tap(("retry-banner", 0));
    assert!(!net.has(("retry-banner", 0)));
}

/// 下載中、遠端的確認框還開著就關視窗：那件工作要收掉，不能丟著沒人回答。
#[gpui_kit::test]
fn closing_while_downloading_cancels_the_unanswered_remote_job(cx: &mut TestAppContext) {
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let downloads = Arc::new(fm_app::demo::DemoDownloads::new(true));
    let engine = downloads.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(backend);
        options.downloads = Some(engine);
    });
    let mut net = Net { app, servers };
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.settings.sites = sites();
        cx.notify();
    });
    net.app.settle();
    net.connect("a");
    downloads.set(super::downloads::item(
        fm_core::download::ItemState::Running,
    ));
    net.app.settle();
    net.pick("旅行影片.mp4");
    net.app.keys("shift-delete");
    assert!(!net.no_dialog());
    let main = net.app.main.clone();
    main.update_in(&mut net.app.cx, |m, w, cx| m.close_downloading(w, cx));
    assert!(
        net.servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Cancel { .. }))
    );
    net.app.cx.run_until_parked();
    assert!(net.app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn remote_items_never_reach_local_paths(cx: &mut TestAppContext) {
    let remote = Arc::new(DemoRemote::new(true));
    let servers = Arc::new(DemoServers::new(true));
    let (ai, backend) = (remote.clone(), servers.clone());
    let app = open_extra(cx, PROJECT, None, move |demo, options| {
        options.servers = Some(backend);
        options.remote = Some(ai);
        options.sizes = Some(Arc::new(demo.sizes()));
        options.search = Some(Arc::new(demo.search()));
    });
    let mut net = Net { app, servers };
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites = sites());
    net.connect("a");
    net.app.keys("space");
    net.pick("報告.pdf");
    let key = net
        .app
        .read(|m| m.ws.pane().listing.cursor_entry().unwrap().location.clone());
    assert!(fm_core::site::is_key(&key));
    // 直接把鍵塞進每一條本機路徑。
    net.app.main.update_in(&mut net.app.cx, |m, window, cx| {
        m.open_containing(key.clone(), window, cx);
        m.measure_folders(vec![(key.clone(), None)], cx);
    });
    net.app.settle();
    assert!(
        net.app
            .read(|m| fm_core::fileops::targets(&m.ws.pane().listing).is_empty())
    );
    net.app.keys("enter");
    assert!(
        net.dialog(|d| matches!(d, Some(Dialog::Fetch(_)))),
        "只問下載：{}",
        net.app.notice()
    );
    net.app.keys("escape");
    net.app.keys("ctrl-c");
    net.app.keys("ctrl-x");
    net.app.keys("f2");
    assert!(net.dialog(|d| matches!(d, Some(Dialog::RemoteName(_)))));
    net.app.keys("escape");
    net.app.keys("shift-delete");
    assert!(net.dialog(|d| matches!(
        d,
        Some(Dialog::Net(dialog)) if matches!(**dialog, NetDialog::Delete { .. })
    )));
    net.app.keys("escape");
    assert!(
        net.app
            .fake
            .previews
            .lock()
            .unwrap()
            .iter()
            .all(|p| !fm_core::site::is_key(p))
    );
    assert!(
        net.app
            .fake
            .thumbs
            .lock()
            .unwrap()
            .iter()
            .all(|(p, _)| !fm_core::site::is_key(p))
    );
    assert!(net.app.fake.demo.opened.lock().unwrap().is_empty());
    assert!(net.app.ops.prepared().is_empty());
    assert_eq!(net.app.ops.log.lock().unwrap().clipboard, 0);
    // AI 總開關關著時遠端欄位整個不給；這裡要看的是開著時給了什麼。
    net.app
        .main
        .update(&mut net.app.cx, |m, cx| m.set_ai_enabled(true, cx));
    let state = remote.ask_state();
    net.app.settle();
    let state = state.try_recv().unwrap();
    let pane = &state.tabs[0].panes[0];
    assert_eq!(pane.folder, None);
    // 1.3 起遠端分頁給連線與路徑；主機名稱仍然不在裡面。
    let remote = pane.remote.as_ref().unwrap();
    assert_eq!(
        (remote.id.as_str(), remote.name.as_deref()),
        ("a", Some("主機a"))
    );
    assert_eq!(remote.path.as_deref(), Some("/home/demo"));
    assert!(!format!("{state:?}").contains("open.example"));
}

#[gpui_kit::test]
fn new_folder_rename_and_delete(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.app.keys("ctrl-shift-n");
    assert!(net.dialog(|d| matches!(d, Some(Dialog::RemoteName(_)))));
    net.app.keys("enter");
    assert!(net.no_dialog());
    assert!(net.servers.has("a", "/home/demo/新增資料夾"));
    assert!(net.app.names().contains(&"新增資料夾".to_owned()));
    net.pick("報告.pdf");
    net.app.keys("f2");
    net.app.type_text("總結");
    net.app.keys("enter");
    assert!(net.servers.has("a", "/home/demo/總結.pdf"), "只選主檔名");
    net.pick("文件");
    net.app.keys("delete");
    assert!(net.servers.has("a", "/home/demo/文件"), "要先問");
    net.app.click("dialog-continue");
    assert!(!net.servers.has("a", "/home/demo/文件"));
    assert!(!net.app.names().contains(&"文件".to_owned()));
}

#[gpui_kit::test]
fn two_panes_on_one_host_copy_to_the_other(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.dual("a");
    net.app.submit("/home/demo/照片");
    net.focus(0);
    net.pick("報告.pdf");
    let at = net.app.center("報告.pdf");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("複製到另一欄");
    assert!(matches!(net.works().last(), Some(Work::Copy { .. })));
    assert!(net.servers.has("a", "/home/demo/照片/報告.pdf"));
    assert!(net.servers.has("a", "/home/demo/報告.pdf"), "來源還在");
}

#[gpui_kit::test]
fn copying_between_panes_is_upload_and_download_with_clashes(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/README.md", 5);
    net.dual("a");
    net.focus(0);
    net.pick("README.md");
    let at = net.app.center("README.md");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("上傳到另一欄");
    assert!(
        net.dialog(|d| matches!(d, Some(Dialog::Net(_)))),
        "同名要問"
    );
    net.app.click("all-keep");
    net.app.click("dialog-continue");
    assert!(net.servers.has("a", "/home/demo/README (2).md"));
    assert!(matches!(net.works().last(), Some(Work::Upload { .. })));
    // 反方向：下載到左欄。
    net.focus(1);
    net.pick("readme.txt");
    let at = net.app.center("readme.txt");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("下載到另一欄");
    let Some(Work::Download { into, .. }) = net.works().pop() else {
        panic!("應該是下載");
    };
    assert_eq!(into, PathBuf::from(PROJECT));
    assert!(net.app.ops.prepared().is_empty());
}

#[gpui_kit::test]
fn ctrl_c_and_v_work_inside_the_app_and_not_across_hosts(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.pick("報告.pdf");
    net.app.keys("ctrl-x");
    net.app.submit("/home/demo/照片");
    net.app.keys("ctrl-v");
    assert!(net.servers.has("a", "/home/demo/照片/報告.pdf"));
    net.pick("海邊.jpg");
    net.app.keys("ctrl-c");
    net.app.keys("ctrl-v");
    assert!(
        net.servers.has("a", "/home/demo/照片/海邊 (2).jpg"),
        "同一個資料夾自動取名"
    );
    net.app.keys("ctrl-v");
    assert!(
        net.servers.has("a", "/home/demo/照片/海邊 (3).jpg"),
        "剪貼簿留著"
    );
    assert!(net.servers.has("a", "/home/demo/照片/海邊.jpg"));
    net.connect("e");
    net.app.keys("ctrl-v");
    assert!(
        net.app.notice().contains("兩台遠端主機"),
        "{}",
        net.app.notice()
    );
    assert_eq!(net.works().len(), 3);
    assert_eq!(net.app.ops.log.lock().unwrap().clipboard, 0);
}

#[gpui_kit::test]
fn a_transfer_can_be_paused_and_resumed(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    net.pick("旅行影片.mp4");
    net.app.keys("enter");
    net.app.click("fetch-ok");
    let id = net.app.read(|m| m.net.jobs[0].id);
    for paused in [true, false] {
        net.tap(("pause-transfer", id as usize));
        assert_eq!(net.app.read(|m| m.net.jobs[0].paused), paused);
        assert_eq!(
            net.servers.commands().last(),
            Some(&Command::Pause { id, paused })
        );
    }
    net.tap(("pause-transfer", id as usize));
    net.tap(("cancel-transfer", id as usize));
    assert_eq!(net.app.read(|m| m.transfers_running()), 0);
}

#[gpui_kit::test]
fn running_transfers_cancel_resume_and_ask_before_closing(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    net.pick("旅行影片.mp4");
    net.app.keys("enter");
    net.app.click("fetch-ok");
    assert_eq!(net.app.read(|m| m.transfers_running()), 1);
    let closed = net
        .app
        .main
        .update_in(&mut net.app.cx, |m, w, cx| m.request_close(w, cx));
    assert!(!closed);
    net.app.settle();
    assert!(net.dialog(|d| matches!(d, Some(Dialog::ClosingRemote))));
    net.app.click("dialog-cancel");
    let id = net.app.read(|m| m.net.jobs[0].id);
    net.tap(("cancel-transfer", id as usize));
    assert_eq!(net.app.read(|m| m.transfers_running()), 0);
    assert!(net.has(("resume", 0)));
    // 伺服器還沒回來時按「繼續」：失敗了，「繼續」要還在。
    net.servers.fail_next_prepare();
    net.tap(("resume", 0));
    assert!(net.has(("resume", 0)));
    net.tap(("resume", 0));
    assert_eq!(net.works().len(), 3);
    assert_eq!(net.works()[0], net.works()[2]);
}

#[gpui_kit::test]
fn closing_stays_open_when_an_old_file_was_left_renamed(cx: &mut TestAppContext) {
    closing_stays_open(cx, "舊檔在 /home/demo/a.fmold1。");
}

#[gpui_kit::test]
fn closing_stays_open_when_an_incomplete_file_was_left(cx: &mut TestAppContext) {
    closing_stays_open(cx, &format!("連線中斷。{}/home/demo/a", left_partial()));
}

#[gpui_kit::test]
fn closing_stays_open_when_the_server_needs_a_look(cx: &mut TestAppContext) {
    closing_stays_open(cx, &format!("連線中斷。{}/home/demo/a", check_server()));
}

fn closing_stays_open(cx: &mut TestAppContext, message: &str) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    net.servers.fail_on_close(message);
    net.pick("旅行影片.mp4");
    net.app.keys("enter");
    net.app.click("fetch-ok");
    let close = |net: &mut Net| {
        let closed = net
            .app
            .main
            .update_in(&mut net.app.cx, |m, w, cx| m.request_close(w, cx));
        net.app.settle();
        closed
    };
    assert!(!close(&mut net));
    net.app.click("close-transfers");
    assert_eq!(net.app.cx.windows().len(), 1);
    assert!(net.has(("net-report", 0)));
    assert!(
        net.app
            .read(|m| m.net.reports[0].report.lines[0].text.contains(message))
    );
    // 看過了，再關一次就關。
    assert!(close(&mut net));
}

#[gpui_kit::test]
fn uncertain_results_stay_on_screen_and_deleting_a_site_forgets_it(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/不確定.dat", 1);
    net.connect("a");
    net.pick("不確定.dat");
    net.app.keys("delete");
    net.app.click("dialog-continue");
    assert!(net.has(("net-report", 0)));
    assert!(net.app.read(|m| m.net.reports[0].report.lines[0].uncertain));
    net.app
        .main
        .update_in(&mut net.app.cx, |m, w, cx| m.ask_remove_site("a", w, cx));
    net.app.settle();
    assert!(net.dialog(|d| matches!(d, Some(Dialog::RemoveSite(_)))));
    net.app.click("site-remove-ok");
    assert!(net.app.read(|m| m.site("a").is_none()));
    assert_eq!(
        net.app.read(|m| m.ws.pane().location.clone()),
        Location::ThisPc
    );
    assert!(
        net.servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Forget { site } if site == "a"))
    );
}

#[gpui_kit::test]
fn dragging_uploads_downloads_and_moves(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.dual("a");
    let none = Modifiers::default();
    // 本機檔案拖到遠端空白處、遠端資料夾列、側欄的連線：都是上傳。
    let from = net.app.at(0, "README.md");
    let blank = net.app.blank(1);
    net.app.hold_drag(from, blank, none);
    assert_eq!(net.app.drag_text().unwrap(), "上傳 1 個項目到 demo");
    net.app.up(blank, none);
    for to in [
        net.app.at(1, "備份"),
        net.app
            .bounds_of(gpui_kit::SharedString::from("site-0"))
            .center(),
    ] {
        let from = net.app.at(0, "README.md");
        net.app.hold_drag(from, to, none);
        assert!(net.app.drag_text().unwrap().starts_with("上傳 1 個項目到 "));
        net.app.up(to, none);
    }
    assert!(net.works().iter().all(|w| matches!(w, Work::Upload { .. })));
    assert!(net.servers.has("a", "/home/demo/備份/README.md"));
    // 側欄上傳到起始資料夾：剛剛傳過，同名要問。
    assert!(net.dialog(|d| matches!(d, Some(Dialog::Net(_)))));
    net.app.click("dialog-cancel");
    // 沒連線的主機放不了。
    let from = net.app.at(0, "README.md");
    let other = net
        .app
        .bounds_of(gpui_kit::SharedString::from("site-4"))
        .center();
    net.app.hold_drag(from, other, none);
    assert_eq!(net.app.drag_text().unwrap(), "還沒連線，不能放");
    let before = net.works().len();
    net.app.up(other, none);
    assert_eq!(net.works().len(), before);
    // 同一台主機：按 Ctrl 是複製，來源還在。
    let ctrl = Modifiers {
        control: true,
        ..none
    };
    let from = net.app.at(1, "Readme.txt");
    let to = net.app.at(1, "備份");
    net.app.hold_drag(from, to, ctrl);
    assert_eq!(net.app.drag_text().unwrap(), "複製 1 個項目到 備份");
    net.app.up(to, ctrl);
    assert!(matches!(net.works().last(), Some(Work::Copy { .. })));
    assert!(net.servers.has("a", "/home/demo/備份/Readme.txt"));
    assert!(net.servers.has("a", "/home/demo/Readme.txt"), "來源還在");
    assert!(net.app.requests().is_empty(), "沒有一次走到本機的檔案操作");
}

#[gpui_kit::test]
fn remote_items_dragged_to_local_places_only_download(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.dual("a");
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    // 按著 Shift（本機是「搬移」）也只會下載。
    for to in [net.app.blank(0), net.app.place("文件")] {
        let from = net.app.at(1, "readme.txt");
        net.app.hold_drag(from, to, shift);
        assert!(net.app.drag_text().unwrap().starts_with("下載 1 個項目到 "));
        net.app.up(to, shift);
    }
    let works = net.works();
    assert_eq!(works.len(), 2);
    assert!(works.iter().all(|w| matches!(w, Work::Download { .. })));
    assert!(net.servers.has("a", "/home/demo/readme.txt"), "來源留著");
    assert!(net.app.requests().is_empty());
}

#[gpui_kit::test]
fn nothing_goes_straight_between_two_hosts(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("e");
    net.dual("a");
    let other = net
        .app
        .bounds_of(gpui_kit::SharedString::from("site-4"))
        .center();
    let from = net.app.at(1, "readme.txt");
    net.app.hold_drag(from, other, Modifiers::default());
    assert_eq!(net.app.drag_text().unwrap(), "兩台主機之間不能直接傳");
    net.app.up(other, Modifiers::default());
    assert!(net.works().is_empty());
    assert!(net.app.requests().is_empty());
}

#[gpui_kit::test]
fn an_automatic_tls_downgrade_is_visible_and_can_be_undone(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.settings.sites[0].protocol = Protocol::FtpsExplicit;
        m.settings.sites[0].port = 21;
        m.settings.sites[0].tls = TlsVersion::Only12;
        cx.notify();
    });
    net.app
        .main
        .update_in(&mut net.app.cx, |m, w, cx| m.edit_site("a", w, cx));
    net.app.settle();
    assert!(net.app.has("tls-note"), "進階已經打開");
    net.app.click("tls-auto");
    net.app.click("site-save");
    let tls = net.app.read(|m| m.settings.sites[0].tls);
    assert_eq!(tls, TlsVersion::Auto);
}

#[gpui_kit::test]
fn staying_after_choosing_to_wait_really_stays(cx: &mut TestAppContext) {
    for stay in ["button", "escape"] {
        let mut net = open_net(cx);
        net.connect("a");
        net.servers.hold();
        net.pick("旅行影片.mp4");
        net.app.keys("enter");
        net.app.click("fetch-ok");
        // 同時有一個本機動作。
        net.app.ops.hold_jobs.store(true, SeqCst);
        net.dual("a");
        net.focus(1);
        net.app.submit(PROJECT);
        net.pick("README.md");
        net.app.keys("delete");
        let closed = net
            .app
            .main
            .update_in(&mut net.app.cx, |m, w, cx| m.request_close(w, cx));
        assert!(!closed);
        net.app.settle();
        net.app.click("close-wait");
        net.app.ops.send(0, super::files::nothing_done());
        net.app.settle();
        assert!(net.dialog(|d| matches!(d, Some(Dialog::ClosingRemote))));
        match stay {
            "button" => net.app.click("dialog-cancel"),
            _ => net.app.keys("escape"),
        }
        assert!(net.no_dialog(), "{stay}：又跳出來了");
        assert_eq!(net.app.cx.windows().len(), 1);
        // 之後照常使用。
        net.app.keys("delete");
        assert!(!net.app.notice().contains("關"), "{}", net.app.notice());
        net.app.cx.update(|window, _| window.remove_window());
        net.app.cx.run_until_parked();
    }
}

fn right_click(net: &mut Net) {
    let first = net.app.names()[0].clone();
    let at = net.app.center(&first);
    net.app.press(at, MouseButton::Right, 1);
    net.app.settle();
}

#[gpui_kit::test]
fn menu_paste_and_ctrl_v_agree_on_what_was_copied_last(cx: &mut TestAppContext) {
    for by_menu in [false, true] {
        let mut net = open_net(cx);
        // 先在本機複製一個檔，再到遠端複製另一個。
        net.pick("README.md");
        net.app.keys("ctrl-c");
        net.connect("a");
        net.pick("旅行影片.mp4");
        net.app.keys("ctrl-c");
        net.app.submit(PROJECT);
        let paste = |net: &mut Net| {
            if by_menu {
                right_click(net);
                net.app.main.update_in(&mut net.app.cx, |m, w, cx| {
                    m.run_menu(MenuCommand::Paste, w, cx)
                });
                net.app.settle();
            } else {
                net.app.keys("ctrl-v");
            }
        };
        paste(&mut net);
        assert!(
            matches!(net.works()[..], [Work::Download { .. }]),
            "選單 {by_menu}：{:?}",
            net.works()
        );
        assert!(net.app.ops.prepared().is_empty(), "貼到舊的本機檔了");
        // 之後又在本機複製：以最後一次為準。
        net.pick("Cargo.toml");
        net.app.keys("ctrl-c");
        net.app.submit(&format!(r"{PROJECT}\spec"));
        paste(&mut net);
        assert_eq!(net.works().len(), 1);
        assert_eq!(net.app.ops.prepared().len(), 1);
        net.app.cx.update(|window, _| window.remove_window());
        net.app.cx.run_until_parked();
    }
}

/// 複製遠端之後，Windows 剪貼簿被別的程式換掉：用新的那份。
#[gpui_kit::test]
fn menu_paste_is_offered_for_a_remote_copy(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.pick("報告.pdf");
    net.app.keys("ctrl-c");
    net.app.submit(PROJECT);
    right_click(&mut net);
    assert!(net.app.read(|m| {
        let menu = m.files.menu.as_ref().unwrap();
        m.menu_enabled(menu, MenuCommand::Paste)
    }));
}

#[gpui_kit::test]
fn a_remembered_password_can_be_cleared(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    let edit = |net: &mut Net| {
        net.app
            .main
            .update_in(&mut net.app.cx, |m, w, cx| m.edit_site("a", w, cx));
        net.app.settle();
    };
    edit(&mut net);
    assert!(!net.app.has("password-clear"), "沒記住就不出現");
    net.app.click("dialog-cancel");
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.change_sites(|sites| sites.iter_mut().for_each(|s| s.remember = true), cx)
    });
    edit(&mut net);
    net.app.click("password-clear");
    assert!(!net.app.has("password-clear"));
    assert!(
        net.servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Forget { site } if site == "a"))
    );
    net.app.click("dialog-cancel");
    assert!(
        net.app.read(|m| !m.site("a").unwrap().remember),
        "按取消也不復原"
    );
}

fn port_box(net: &mut Net) -> String {
    net.app.main.read_with(&net.app.cx, |m, cx| {
        let Some(Dialog::Site(form)) = &m.files.dialog else {
            panic!("沒有設定視窗");
        };
        form.inputs[2].read(cx).value().to_string()
    })
}

fn picked(net: &mut Net) -> Protocol {
    net.dialog(|d| match d {
        Some(Dialog::Site(form)) => form.base.protocol,
        _ => panic!("沒有設定視窗"),
    })
}

#[gpui_kit::test]
fn a_new_connection_starts_as_auto_with_a_blank_port(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites.clear());
    net.app.click("site-add");
    assert_eq!(picked(&mut net), Protocol::Auto);
    assert_eq!(port_box(&mut net), "");
    // 自動：有登入方式，沒有主機身分、TLS 版本與 FTP 警告。
    net.app.click("site-advanced");
    assert!(net.app.has("login-agent") && net.app.has("enc-utf8"));
    assert!(!net.app.has("tls-auto") && !net.app.has("plain-ok"));
    assert!(!net.app.has("identity-clear"));
    // 切過去、切回來：預設埠跟著換，自己改的不動。
    net.app.click("type-ftps");
    assert_eq!(port_box(&mut net), "21");
    net.app.click("type-auto");
    assert_eq!(port_box(&mut net), "");
    net.app.click("type-sftp");
    assert_eq!(port_box(&mut net), "22");
    net.app.click("login-agent");
    net.app.click("type-auto");
    net.fill(0, "NAS");
    net.fill(1, "nas.example");
    net.fill(3, "me");
    net.app.click("site-save");
    assert!(net.no_dialog(), "埠可以不填");
    let saved = net.app.read(|m| m.settings.sites[0].clone());
    assert_eq!(
        (saved.protocol, saved.port, saved.login),
        (Protocol::Auto, 0, Login::Agent)
    );
}

#[gpui_kit::test]
fn what_auto_finds_is_saved_and_reopening_does_not_ask_again(cx: &mut TestAppContext) {
    let mut found = site("a", "open.example", Login::Agent);
    (found.protocol, found.port) = (Protocol::Auto, 0);
    // 換了類型，舊的主機身分不能留著。
    found.trusted = Some("SHA256:old".into());
    let config = seed("auto-found", vec![found]);
    let mut net = open_net_at(cx, Some(config.clone()));
    net.connect("a");
    let now = stored(&config)[0].clone();
    assert_eq!(
        (now.protocol, now.port, now.trusted.as_deref()),
        (Protocol::Sftp, 22, None)
    );
    net.open_form("a");
    assert_eq!(picked(&mut net), Protocol::Sftp);
    assert_eq!(port_box(&mut net), "22");

    // 重新開程式：交給引擎的是認出來的那一筆。
    let mut again = open_net_at(cx, Some(config));
    again.connect("a");
    assert!(again.servers.commands().iter().any(
        |c| matches!(c, Command::Site { site } if site.protocol == Protocol::Sftp && site.port == 22)
    ));
}

#[gpui_kit::test]
fn plain_ftp_is_only_used_after_agreeing(cx: &mut TestAppContext) {
    let mut found = site("a", "plain.example", Login::Password);
    (found.protocol, found.port) = (Protocol::Auto, 0);
    let config = seed("auto-plain", vec![found]);
    let mut net = open_net_at(cx, Some(config.clone()));
    net.connect("a");
    assert!(net.dialog(|d| matches!(
        d,
        Some(Dialog::Ask(form)) if form.question == (Question::PlainOnly { port: 21 })
    )));
    // Enter 不算同意；取消就不連，類型還是自動。
    net.app.keys("enter");
    assert_eq!(stored(&config)[0].protocol, Protocol::Auto);
    assert!(!net.no_dialog());
    net.app.click("dialog-cancel");
    assert!(net.no_dialog());
    let now = stored(&config)[0].clone();
    assert_eq!(
        (now.protocol, now.port, now.plain_accepted),
        (Protocol::Auto, 0, false)
    );

    net.connect("a");
    net.app.click("ask-trust");
    let now = stored(&config)[0].clone();
    assert_eq!(
        (now.protocol, now.port, now.plain_accepted),
        (Protocol::Ftp, 21, true)
    );
    // 接著照平常問密碼。
    assert!(net.dialog(|d| matches!(
        d,
        Some(Dialog::Ask(form)) if matches!(form.question, Question::Secrets { .. })
    )));
}

#[gpui_kit::test]
fn a_window_takes_what_another_window_found(cx: &mut TestAppContext) {
    let mut found = site("a", "open.example", Login::Agent);
    (found.protocol, found.port) = (Protocol::Auto, 0);
    let config = seed("auto-two", vec![found]);
    let mut first = open_net_at(cx, Some(config.clone()));
    let mut second = open_net_at(cx, Some(config));
    first.connect("a");
    // 第二個視窗手上還是「自動」，直接按這一欄的連線。
    second.app.main.update(&mut second.app.cx, |m, cx| {
        let pane = m.active_id();
        if let Some(state) = m.ws.pane_by_id_mut(pane) {
            state.relocate(fm_core::site::location("a", None));
        }
        m.connect(pane, cx);
    });
    second.app.settle();
    let sent: Vec<Protocol> = second
        .servers
        .commands()
        .iter()
        .filter_map(|c| match c {
            Command::Site { site } => Some(site.protocol),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [Protocol::Sftp]);
}

#[gpui_kit::test]
fn a_server_that_cannot_rename_is_saved_without_disconnecting(cx: &mut TestAppContext) {
    let config = seed("no-rename", sites());
    let mut net = open_net_at(cx, Some(config.clone()));
    net.connect("a");
    let before = net.servers.commands().len();
    let direct = |config: &Path| stored(config)[0].direct;
    let told = |net: &mut Net| {
        net.app.read(|m| {
            m.net
                .reports
                .iter()
                .map(|r| format!("{} {}", r.report.title, r.report.lines[0].text))
                .collect::<Vec<_>>()
        })
    };
    let no_rename = |host: &str| Event::NoRename {
        site: "a".into(),
        host: host.into(),
    };
    // 改到別台之前那次連線晚到的結果：不套。
    net.servers.emit(no_rename("old.example"));
    net.app.settle();
    assert!(!direct(&config));
    assert!(told(&mut net).is_empty());
    net.servers.emit(no_rename("open.example"));
    net.app.settle();
    assert!(direct(&config));
    assert!(net.app.read(|m| m.site("a").unwrap().direct));
    // 講出記住了什麼、去哪裡取消。
    let told = told(&mut net);
    assert!(
        told.len() == 1
            && told[0].contains("已記住這台不能改名")
            && told[0].contains("可以在連線設定的進階取消"),
        "{told:?}"
    );
    // 用著的連線不受影響：沒有重送設定、沒有中斷。
    assert_eq!(net.servers.commands().len(), before);
    assert!(!net.app.read(|m| m.is_offline(m.active_id())));
    assert!(net.no_dialog());
    drop(net);
    // 關掉重開：設定還在，也會告訴引擎。
    let mut again = open_net_at(cx, Some(config));
    again.connect("a");
    assert!(again.app.read(|m| m.site("a").unwrap().direct));
    assert!(
        again
            .servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Site { site } if site.id == "a" && site.direct))
    );
}

#[gpui_kit::test]
fn the_direct_upload_box_is_under_advanced_and_saved(cx: &mut TestAppContext) {
    let config = seed("direct-box", sites());
    let mut net = open_net_at(cx, Some(config.clone()));
    net.open_form("a");
    assert!(!net.app.has("site-direct"));
    net.app.click("site-advanced");
    net.app.click("site-direct");
    net.app.click("site-save");
    assert!(stored(&config)[0].direct);
    net.open_form("a");
    net.app.click("site-advanced");
    net.app.click("site-direct");
    net.app.click("site-save");
    assert!(!stored(&config)[0].direct);
}

/// 開一個刪除工作停在半路，回它的編號。
fn held_job(net: &mut Net) -> u64 {
    net.servers.add("a", "/home/demo/x.dat", 1);
    net.connect("a");
    net.servers.hold();
    net.pick("x.dat");
    net.app.keys("delete");
    net.app.click("dialog-continue");
    net.servers
        .commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Start { id, .. } => Some(id),
            _ => None,
        })
        .unwrap()
}

/// 停在進行中的上傳。
fn held_upload(net: &mut Net) -> u64 {
    net.servers.add("a", "/home/demo/README.md", 5);
    net.dual("a");
    net.servers.hold();
    net.focus(0);
    net.pick("README.md");
    let at = net.app.center("README.md");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("上傳到另一欄");
    net.app.click("all-keep");
    net.app.click("dialog-continue");
    net.servers
        .commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Start { id, .. } => Some(id),
            _ => None,
        })
        .unwrap()
}

fn failed(message: String) -> ItemReport {
    ItemReport {
        brief: None,
        source: "x.dat".into(),
        state: ItemState::Failed {
            message,
            kind: Default::default(),
        },
    }
}

#[gpui_kit::test]
fn what_was_left_on_the_server_is_not_called_uncertain(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    let id = held_job(&mut net);
    net.servers.emit(Event::Finished {
        id,
        items: vec![
            failed(format!("{}但暫存檔刪不掉。", uploaded_but())),
            failed(format!("連線中斷。{}/home/demo/x.dat", left_partial())),
        ],
        cancelled: false,
        resumable: false,
        from_start: true,
        left: Vec::new(),
    });
    net.app.settle();
    net.app.read(|m| {
        let report = &m.net.reports[0].report;
        assert!(report.title.starts_with("沒有全部完成"), "{}", report.title);
        assert!(report.lines.iter().all(|l| !l.text.contains("不確定")));
    });
}

#[gpui_kit::test]
fn a_direct_upload_does_not_promise_to_continue_half_files(cx: &mut TestAppContext) {
    for (from_start, expected) in [(true, "要從頭傳"), (false, "可以接著傳")] {
        let mut net = open_net(cx);
        let id = held_job(&mut net);
        net.servers.emit(Event::Finished {
            id,
            items: vec![failed("連線中斷。".into())],
            cancelled: false,
            resumable: true,
            from_start,
            left: Vec::new(),
        });
        net.app.settle();
        net.app.read(|m| {
            let lines = &m.net.reports[0].report.lines;
            assert!(lines.last().unwrap().text.contains(expected));
        });
    }
}

#[gpui_kit::test]
fn closing_stays_open_when_a_temporary_file_was_left(cx: &mut TestAppContext) {
    closing_stays_open(cx, "暫存檔刪不掉，伺服器上還留著：/home/demo/a.1234.fmpart");
}

#[gpui_kit::test]
fn closing_stays_open_when_the_original_is_gone(cx: &mut TestAppContext) {
    closing_stays_open(cx, &format!("連線中斷。{}/home/demo/a", original_gone()));
}

#[gpui_kit::test]
fn closing_says_what_stopping_does_to_a_direct_upload(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    let id = held_upload(&mut net);
    let text = |net: &mut Net, direct, overwriting| {
        net.servers.emit(Event::Progress {
            id,
            progress: WorkProgress {
                direct,
                overwriting,
                relayed: false,
                skipped_links: 0,
                bytes_done: 1,
                ..Default::default()
            },
        });
        net.app.settle();
        net.app.read(|m| m.closing_remote_text())
    };
    assert!(text(&mut net, false, false).contains("下次可以接著傳"));
    let direct = text(&mut net, true, false);
    assert!(
        direct.contains("會刪掉傳到一半的檔案") && !direct.contains("接著傳"),
        "{direct}"
    );
    assert!(!direct.contains("原檔"), "{direct}");
    let replacing = text(&mut net, true, true);
    assert!(replacing.contains("原檔會不完整或不見"), "{replacing}");
}

#[gpui_kit::test]
fn closing_while_deleting_does_not_promise_to_continue(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    net.pick("文件");
    net.app.keys("delete");
    net.app.click("dialog-continue");
    let text = net.app.read(|m| m.closing_remote_text());
    assert!(
        text.contains("會停在一半，已經做完的不會復原") && !text.contains("接著傳"),
        "{text}"
    );
}

#[gpui_kit::test]
fn closing_before_the_first_progress_does_not_promise_to_continue(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    let id = held_upload(&mut net);
    let early = net.app.read(|m| m.closing_remote_text());
    assert!(
        early.contains("還不確定能不能接著傳") && !early.contains("可以接著傳"),
        "{early}"
    );
    net.servers.emit(Event::Progress {
        id,
        progress: WorkProgress {
            bytes_done: 1,
            ..Default::default()
        },
    });
    net.app.settle();
    let later = net.app.read(|m| m.closing_remote_text());
    assert!(later.contains("下次可以接著傳"), "{later}");
}

#[gpui_kit::test]
fn an_old_file_backup_left_behind_has_its_own_title(cx: &mut TestAppContext) {
    for (message, title) in [
        (
            format!("{}但舊檔的備份刪不掉：/a.fmold1", uploaded_but()),
            "傳好了，但舊檔的備份刪不掉",
        ),
        (
            format!("{}但舊檔的備份刪不掉：/a.fmold1", moved_but()),
            "搬好了，但舊檔的備份刪不掉",
        ),
    ] {
        let mut net = open_net(cx);
        let id = held_job(&mut net);
        net.servers.emit(Event::Finished {
            id,
            items: vec![failed(message)],
            cancelled: false,
            resumable: false,
            from_start: false,
            left: Vec::new(),
        });
        net.app.settle();
        net.app.read(|m| {
            let report = &m.net.reports[0].report;
            assert!(report.title.starts_with(title), "{}", report.title);
        });
    }
}

#[gpui_kit::test]
fn typing_jumps_to_a_name_in_a_remote_folder(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let last = net.app.names().pop().unwrap();
    net.app.type_text(&last);
    assert_eq!(super::type_ahead::at(&mut net.app), last);
}

#[gpui_kit::test]
fn a_remote_folder_can_be_boxed_too(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.app.submit("sftp://open.example/home/demo");
    let count = net.app.names().len();
    assert!(count >= 2);
    let none = Modifiers::default();
    let from = net.app.blank(0);
    let last = net.app.bounds_of(gpui_kit::SharedString::from(format!(
        "item-0-{}",
        count - 2
    )));
    net.app.hold_drag(from, last.center(), none);
    net.app.up(last.center(), none);
    assert_eq!(net.app.selected(), 2);
}

#[gpui_kit::test]
fn the_form_limits_what_ai_can_use(cx: &mut TestAppContext) {
    let config = seed("site-ai", sites());
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let app = open_extra(cx, PROJECT, Some(config.clone()), move |_, options| {
        options.servers = Some(backend);
        options.remote = Some(Arc::new(DemoRemote::new(true)));
    });
    let mut net = Net { app, servers };
    let of = |folder: &Path| stored(folder).into_iter().find(|s| s.id == "a").unwrap();
    net.open_form("a");
    assert!(net.app.has("site-ai"));
    net.fill(6, "home/demo");
    net.app.click("site-save");
    assert!(net.app.has("site-error"), "要用 / 開頭");
    net.fill(6, "/home/demo/../x");
    net.app.click("site-save");
    assert!(net.app.has("site-error"));
    net.fill(6, " /home/demo/文件/ ");
    net.app.click("site-save");
    assert!(net.no_dialog());
    assert_eq!(of(&config).ai.root, "/home/demo/文件");
    assert!(of(&config).ai.allowed);
    net.open_form("a");
    net.app.click("site-ai");
    net.app.click("site-save");
    assert!(!of(&config).ai.allowed);
    assert_eq!(of(&config).ai.root, "/home/demo/文件", "勾掉不清掉資料夾");
    // 填錯之後勾掉：欄位藏起來了，照樣存得了，原本的值留著。
    net.open_form("a");
    net.app.click("site-ai");
    net.fill(6, "不是路徑");
    net.app.click("site-ai");
    net.app.click("site-save");
    assert!(net.no_dialog());
    assert!(!of(&config).ai.allowed);
    assert_eq!(of(&config).ai.root, "/home/demo/文件");
}

#[gpui_kit::test]
fn without_ai_the_connection_form_has_no_ai_fields(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.open_form("a");
    assert!(!net.app.has("site-ai"));
}

#[gpui_kit::test]
fn a_remote_move_leaves_the_shelf_only_when_it_worked(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let at = net.app.center("報告.pdf");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("加到暫存籃");
    net.app.submit("/home/demo/照片");
    net.servers.hold();
    let started = |net: &Net| {
        let commands = net.servers.commands();
        let found = commands.iter().rev().find_map(|c| match c {
            Command::Start { id, .. } => Some(*id),
            _ => None,
        });
        found.expect("沒有開始")
    };
    let finish = |net: &mut Net, id: u64, state: ItemState| {
        net.servers.emit(Event::Finished {
            id,
            items: vec![ItemReport {
                brief: None,
                source: "/home/demo/報告.pdf".into(),
                state,
            }],
            cancelled: false,
            resumable: false,
            from_start: false,
            left: Vec::new(),
        });
        net.app.settle();
    };
    net.app.click("shelf-move");
    let id = started(&net);
    assert_eq!(net.app.read(|m| m.shelf.items.len()), 1, "還沒做完");
    let broken = ItemState::Failed {
        message: "連線中斷。".into(),
        kind: Default::default(),
    };
    finish(&mut net, id, broken);
    assert_eq!(net.app.read(|m| m.shelf.items.len()), 1);
    net.app.click("shelf-move");
    let id = started(&net);
    let done = ItemState::Done {
        now: Some("/home/demo/照片/報告.pdf".into()),
    };
    finish(&mut net, id, done);
    assert!(!net.app.has("shelf"));
}

/// 右鍵「編輯」第一個檔案：回（名稱、本機副本）。
fn edit_one(net: &mut Net, name: &str) -> PathBuf {
    net.app.right_click_item(name);
    net.app.main.update_in(&mut net.app.cx, |m, w, cx| {
        m.run_menu(MenuCommand::EditRemote, w, cx)
    });
    net.app.settle();
    net.servers.demo_edits().records()[0].local.clone()
}

fn save_copy(net: &mut Net, local: &std::path::Path) {
    net.servers.demo_edits().save(local);
    net.app.advance(1_100);
}

fn last_start(net: &Net) -> Option<Vec<Decision>> {
    net.servers
        .commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Command::Start { decisions, .. } => Some(decisions),
            _ => None,
        })
}

#[gpui_kit::test]
fn a_remote_file_is_edited_and_uploaded_only_when_asked(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let local = edit_one(&mut net, "旅行影片.mp4");
    assert_eq!(
        *net.app.fake.demo.opened.lock().unwrap(),
        std::slice::from_ref(&local)
    );
    assert!(!net.has(("edit-upload", 0)), "沒存檔不問");

    save_copy(&mut net, &local);
    assert!(net.has(("edit-upload", 0)));
    // 不自動上傳。
    assert_eq!(last_start(&net), Some(Vec::new()), "只有下載那一次");
    net.tap(("edit-later", 0));
    assert!(!net.has(("edit-upload", 0)));

    save_copy(&mut net, &local);
    net.tap(("edit-upload", 0));
    assert_eq!(last_start(&net), Some(vec![Decision::Replace]));
    assert!(!net.has(("edit-upload", 0)));
    assert!(net.dialog(|d| d.is_none()));

    // 遠端那份被別人改過：先問。
    let remote = net.servers.demo_edits().records()[0].remote.to_string();
    net.servers.add("a", &remote, 99);
    save_copy(&mut net, &local);
    net.tap(("edit-upload", 0));
    assert!(net.dialog(|d| matches!(d, Some(Dialog::Net(_)))));
    let starts = |net: &Net| {
        let commands = net.servers.commands();
        commands
            .iter()
            .filter(|c| matches!(c, Command::Start { .. }))
            .count()
    };
    let before = starts(&net);
    // 剛跳出來就按 Enter：什麼都不傳，不會蓋掉別人的修改。
    net.app.cx.simulate_keystrokes("enter");
    net.app.settle();
    assert_eq!(starts(&net), before);
    assert!(net.app.has("edit-overwrite") && net.app.has("edit-new-name"));
    net.app.click("dialog-cancel");
    assert_eq!(starts(&net), before, "取消就不傳");
    assert!(net.has(("edit-upload", 0)), "提示條留著");
    net.tap(("edit-upload", 0));
    net.app.click("edit-new-name");
    assert_eq!(last_start(&net), Some(vec![Decision::KeepBoth]));

    // 關掉之後：沒改過的副本清掉。
    assert!(net.servers.demo_edits().exists(&local));
    assert!(net.app.cx.simulate_close());
    net.app.cx.update(|window, _| window.remove_window());
    net.app.cx.run_until_parked();
    assert!(!net.servers.demo_edits().exists(&local));
}

#[gpui_kit::test]
fn someone_else_changing_the_file_in_between_is_asked_about(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let remote = "/home/demo/旅行影片.mp4";
    // 下載完、問遠端樣子之前被改了。
    net.servers.change_after_next(remote, 77);
    let local = edit_one(&mut net, "旅行影片.mp4");
    save_copy(&mut net, &local);
    net.tap(("edit-upload", 0));
    assert!(net.app.has("edit-overwrite"));
    // 傳回去的途中又被改：傳回後查到的不拿來當基準，下次照樣問。
    net.servers.change_after_next(remote, 55);
    net.app.click("edit-overwrite");
    assert!(net.no_dialog());
    save_copy(&mut net, &local);
    net.tap(("edit-upload", 0));
    assert!(net.app.has("edit-overwrite"));
}

#[gpui_kit::test]
fn a_deleted_connection_leaves_only_save_and_discard(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let local = edit_one(&mut net, "旅行影片.mp4");
    save_copy(&mut net, &local);
    net.app
        .main
        .update_in(&mut net.app.cx, |m, w, cx| m.ask_remove_site("a", w, cx));
    net.app.settle();
    net.app.click("site-remove-ok");
    assert!(!net.has(("edit-upload", 0)));
    assert!(net.has(("edit-keep", 0)) && net.has(("edit-discard", 0)));
    assert!(net.has(("edit-later", 0)));
}

#[gpui_kit::test]
fn editing_the_same_file_again_never_removes_an_open_copy(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let again = |net: &mut Net| {
        net.app.right_click_item("旅行影片.mp4");
        net.app.main.update_in(&mut net.app.cx, |m, w, cx| {
            m.run_menu(MenuCommand::EditRemote, w, cx)
        });
    };
    let downloads = |net: &Net| {
        let commands = net.servers.commands();
        commands
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    Command::Prepare {
                        work: Work::Download { .. },
                        ..
                    }
                )
            })
            .count()
    };
    let local = edit_one(&mut net, "旅行影片.mp4");

    // 編輯器開著、還沒存檔：開原本那份。
    again(&mut net);
    net.app.settle();
    assert_eq!(downloads(&net), 1);
    assert_eq!(net.app.fake.demo.opened.lock().unwrap().len(), 2);

    // 遠端換了新內容：下載新的一份，舊的不刪。
    let remote = net.servers.demo_edits().records()[0].remote.to_string();
    net.servers.add("a", &remote, 99);
    net.app.keys("f5");
    again(&mut net);
    net.app.settle();
    assert_eq!(downloads(&net), 2);
    assert!(net.servers.demo_edits().exists(&local));
    save_copy(&mut net, &local);
    assert!(net.has(("edit-upload", 0)), "舊副本存檔照樣提醒");

    // 還在下載時再按一次：不開第二份。
    net.servers.add("a", &remote, 7);
    net.app.keys("f5");
    net.servers.hold();
    again(&mut net);
    again(&mut net);
    net.app.settle();
    assert_eq!(downloads(&net), 3);
}

#[gpui_kit::test]
fn unsent_changes_are_shown_at_the_next_start(cx: &mut TestAppContext) {
    let servers = Arc::new(DemoServers::new(true));
    servers.demo_edits().leave_unsent();
    let backend = servers.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(backend)
    });
    let mut net = Net { app, servers };
    // 連線不在（刪掉了）：不給「上傳」。
    assert!(!net.has(("edit-upload", 0)));
    assert!(net.has(("edit-keep", 0)) && net.has(("edit-discard", 0)));
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.settings.sites = sites();
        cx.notify();
    });
    net.app.settle();
    assert!(net.has(("edit-upload", 0)));
    assert!(net.has(("edit-keep", 0)) && net.has(("edit-discard", 0)));
    net.tap(("edit-discard", 0));
    assert!(!net.has(("edit-upload", 0)));
    assert!(net.servers.demo_edits().records().is_empty());
}

/// 遠端編輯的提示條、暫存籃、下載面板一起開著時，小視窗還看得到檔案清單。
#[gpui_kit::test]
fn the_list_stays_visible_under_the_edit_bar_shelf_and_downloads(cx: &mut TestAppContext) {
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let downloads = Arc::new(fm_app::demo::DemoDownloads::new(true));
    let engine = downloads.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(backend);
        options.downloads = Some(engine);
    });
    let mut net = Net { app, servers };
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.settings.sites = sites();
        cx.notify();
    });
    net.app.settle();
    let at = net.app.center("README.md");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("加到暫存籃");
    net.connect("a");
    let local = edit_one(&mut net, "旅行影片.mp4");
    save_copy(&mut net, &local);
    downloads.set(super::downloads::item(fm_core::download::ItemState::Paused));
    net.app.settle();
    assert!(net.app.has("downloads"));
    for (width, height) in [(560., 600.), (900., 360.), (560., 360.)] {
        net.app
            .cx
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)));
        net.app.settle();
        // 矮視窗時暫存籃收成一行。
        assert!(net.has(("edit-upload", 0)));
        assert!(net.app.has("shelf") || net.app.has("panel-line-shelf"));
        let pane = net
            .app
            .cx
            .update(|window, _| window.find(("pane", 0usize)).bounds());
        let (top, tall) = (f32::from(pane.origin.y), f32::from(pane.size.height));
        assert!(
            tall >= 80. && top + tall <= height,
            "{width}x{height}: {top} {tall}"
        );
    }
}

fn marks_site(id: &str, protocol: Protocol, user: &str) -> Site {
    Site {
        protocol,
        user: user.into(),
        plain_accepted: true,
        ..site(id, &format!("{id}.example"), Login::Password)
    }
}

#[gpui_kit::test]
fn plain_and_anonymous_ftp_stay_marked(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    let list = vec![
        marks_site("plain", Protocol::Ftp, "demo"),
        marks_site("anon", Protocol::FtpsExplicit, ""),
        marks_site("auto", Protocol::Auto, "anonymous"),
        site("a", "open.example", Login::Agent),
    ];
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites = list);
    net.app.main.update(&mut net.app.cx, |_, cx| cx.notify());
    net.app.settle();
    let shown = |net: &mut Net, id: &'static str| {
        net.app.cx.update(|window, _| window.try_find(id).is_some())
    };
    // 側欄不用連線就標；沒連線時路徑列不標。
    assert!(shown(&mut net, "site-plain"));
    assert!(shown(&mut net, "site-anonymous"));
    assert!(!shown(&mut net, "address-plain"));
    net.connect("plain");
    assert!(shown(&mut net, "address-plain"));
    assert!(!shown(&mut net, "address-anonymous"));
    net.connect("anon");
    assert!(!shown(&mut net, "address-plain"));
    assert!(shown(&mut net, "address-anonymous"));
    net.connect("a");
    assert!(!shown(&mut net, "address-plain"));
    assert!(!shown(&mut net, "address-anonymous"));
}

#[gpui_kit::test]
fn ai_uploads_are_announced_once_and_when_there_are_many(cx: &mut TestAppContext) {
    let local = std::path::absolute(folder("ai-upload-local")).unwrap();
    std::fs::create_dir_all(local.join("many")).unwrap();
    std::fs::write(local.join("one.txt"), "1").unwrap();
    for n in 0..20 {
        std::fs::write(local.join(format!("many/{n}.txt")), "1").unwrap();
    }
    let servers = Arc::new(DemoServers::new(true));
    let remote = Arc::new(DemoRemote::new(true));
    let downloads = Arc::new(DemoDownloads::new(true));
    let backends = (servers.clone(), remote.clone(), downloads.clone());
    let config = folder("ai-upload-config");
    let app = open_extra(cx, PROJECT, Some(config.clone()), move |_, options| {
        options.servers = Some(backends.0);
        options.remote = Some(backends.1);
        options.downloads = Some(backends.2);
    });
    let mut net = Net { app, servers };
    net.app.main.update(&mut net.app.cx, |m, cx| {
        m.settings.remote.enabled = true;
        m.change_sites(
            |list| *list = vec![site("a", "open.example", Login::Agent)],
            cx,
        );
    });
    net.app.settle();
    let upload = |net: &mut Net, number: u64, source: PathBuf, into: &str| {
        let job = fm_core::ai_job::AiJob::new(number, "remote_upload", String::new(), Vec::new());
        let watched = job.clone();
        remote.ask_run(
            fm_core::ai_job::AiTicket(job),
            fm_core::remote::AiWork::RemoteUpload {
                connection: "a".into(),
                sources: vec![source],
                into: fm_core::net::RemotePath::parse(into).unwrap(),
                replace: false,
            },
        );
        net.app.settle();
        let done = watched.info();
        assert_eq!(done.status, fm_core::ai_job::JobStatus::Done, "{done:?}");
    };
    let told = |net: &mut Net| {
        net.app
            .read(|m| m.net.ai_notices.iter().map(|n| n.files).collect::<Vec<_>>())
    };

    upload(&mut net, 1, local.join("one.txt"), "/home/demo");
    assert_eq!(told(&mut net), [1]);
    assert!(net.has(("ai-upload-log", 0)));
    assert!(net.app.read(|m| m.site("a").unwrap().ai_uploaded));
    // 檔案總管在最前面：不發 Windows 通知。
    assert!(downloads.notices().is_empty());
    net.tap(("ai-upload-close", 0));
    assert!(told(&mut net).is_empty());

    // 第一次的提醒不壓掉接著的大量上傳。
    upload(&mut net, 2, local.join("many"), "/home/second");
    assert_eq!(told(&mut net), [21]);
    net.tap(("ai-upload-close", 0));
    // 大量上傳的提醒十分鐘內不重複。
    upload(&mut net, 5, local.join("many"), "/home/fifth");
    assert!(told(&mut net).is_empty());

    net.app
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(601));
    net.app.settle();
    upload(&mut net, 3, local.join("one.txt"), "/home/third");
    assert!(told(&mut net).is_empty());
    net.app.cx.deactivate_window();
    upload(&mut net, 4, local.join("many"), "/home/fourth");
    assert_eq!(told(&mut net), [21]);
    let notices = downloads.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].1.contains("21"), "{notices:?}");
    assert!(notices[0].1.starts_with("AI 在 "), "{notices:?}");
}

#[gpui_kit::test]
fn select_menu_in_a_remote_folder(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    let first = net.app.names()[0].clone();
    super::fixes17::select_from_menu(&mut net.app, &first);
}

/// 預覽窗格裡寫的字；不是說明文字就回種類。
fn shown(net: &mut Net) -> String {
    net.app.read(|m| match m.preview.as_ref().map(|p| &p.body) {
        Some(PreviewBody::Info(text)) => text.to_string(),
        Some(PreviewBody::Lines { .. }) => "lines".into(),
        Some(PreviewBody::Table(_)) => "table".into(),
        Some(PreviewBody::Image(_)) => "image".into(),
        Some(PreviewBody::Loading) => "loading".into(),
        _ => "none".into(),
    })
}

/// FM 自己把本機檔案上傳到目前的遠端資料夾（同名的覆蓋）。
fn upload(net: &mut Net, name: &str, data: &[u8]) {
    let from = folder("up");
    std::fs::create_dir_all(&from).unwrap();
    let file = from.join(name);
    std::fs::write(&file, data).unwrap();
    net.app.main.update(&mut net.app.cx, |m, cx| {
        let (at, into) = m.remote_folder(m.ws.pane().id).unwrap();
        m.upload(vec![file], at, into, cx);
    });
    wait(net, 500);
    // 同名會問：取代。
    if !net.no_dialog() {
        net.app.click("all-replace");
        net.app.click("dialog-continue");
        wait(net, 500);
    }
}

/// 分段走：停留的計時器跑完才排得到解碼的延遲。
fn wait(net: &mut Net, millis: u64) {
    for _ in 0..millis / 100 {
        net.app
            .cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        net.app.settle();
    }
}

fn reads(net: &Net) -> Vec<(String, u64)> {
    net.servers
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::Preview { path, limit, .. } => Some((path.to_string(), limit)),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn remote_pictures_and_text_preview_after_a_short_stay(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers
        .add("a", "/home/demo/大圖.jpg", 25 * 1024 * 1024);
    net.servers
        .add("a", "/home/demo/超大.jpg", 300 * 1024 * 1024);
    net.connect("a");
    net.pick("Readme.txt");
    net.app.keys("space");
    wait(&mut net, 100);
    assert_eq!(reads(&net), [], "還沒停夠久");
    // 停夠久之前換檔：前一個不抓。
    net.pick("readme.txt");
    wait(&mut net, 500);
    assert_eq!(reads(&net), [("/home/demo/readme.txt".into(), 256 * 1024)]);
    assert_eq!(shown(&mut net), "lines");
    // 剛看過的不重抓。
    net.pick("Readme.txt");
    wait(&mut net, 500);
    net.pick("readme.txt");
    wait(&mut net, 500);
    assert_eq!(reads(&net).len(), 2);
    assert_eq!(shown(&mut net), "lines");
    net.pick("報告.pdf");
    wait(&mut net, 500);
    assert!(shown(&mut net).contains("沒有預覽"), "{}", shown(&mut net));
    net.pick("大圖.jpg");
    wait(&mut net, 500);
    assert!(shown(&mut net).contains("25"), "{}", shown(&mut net));
    assert_eq!(reads(&net).len(), 2);
    net.app.cx.update(|w, cx| w.click("preview-fetch", cx));
    net.app.settle();
    wait(&mut net, 500);
    assert_eq!(
        reads(&net)[2],
        ("/home/demo/大圖.jpg".into(), 256 * 1024 * 1024)
    );
    assert_eq!(shown(&mut net), "image");
    // 按過「抓來看」的大圖：別的檔上傳完、重新列出後照樣留著，不重抓。
    let fetched = reads(&net).len();
    upload(&mut net, "同名.txt", b"x");
    assert_eq!(reads(&net).len(), fetched);
    assert_eq!(shown(&mut net), "image");
    // 大小變了：直接重抓，不退回按鈕。
    net.servers
        .add("a", "/home/demo/大圖.jpg", 26 * 1024 * 1024);
    upload(&mut net, "同名.txt", b"x");
    assert_eq!(reads(&net).len(), fetched + 1);
    assert_eq!(reads(&net)[fetched].1, 256 * 1024 * 1024);
    assert_eq!(shown(&mut net), "image");
    // FM 覆寫目前看的檔：清單上的大小、時間一樣也重抓。
    net.pick("同名.txt");
    wait(&mut net, 500);
    let before = reads(&net).len();
    upload(&mut net, "同名.txt", b"x");
    assert_eq!(reads(&net).len(), before + 1);
    assert_eq!(shown(&mut net), "lines");
    // 重新整理後記著的作廢：剛看過的也重抓。
    net.pick("readme.txt");
    wait(&mut net, 500);
    let before = reads(&net).len();
    net.app.keys("f5");
    wait(&mut net, 500);
    assert_eq!(reads(&net).len(), before + 1);
    assert_eq!(shown(&mut net), "lines");
    net.pick("超大.jpg");
    wait(&mut net, 500);
    assert!(shown(&mut net).contains("下載後看"), "{}", shown(&mut net));
    assert!(!net.app.has("preview-fetch"));
}

#[gpui_kit::test]
fn open_in_terminal_on_a_server_passes_no_password(cx: &mut TestAppContext) {
    let servers = Arc::new(DemoServers::new(true));
    let shell = Arc::new(DemoShell::default());
    let (backend, given) = (servers.clone(), shell.clone());
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(backend);
        options.shell = Some(given);
    });
    let mut net = Net { app, servers };
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites = sites());
    net.connect("a");
    net.app.right_click_item("文件");
    net.app.settle();
    net.app.click("在終端機開啟");
    let calls = shell.calls();
    let [ShellCall::Ssh(args)] = &calls[..] else {
        panic!("{calls:?}");
    };
    let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    assert_eq!(
        args[..7],
        ["-p", "22", "-l", "demo", "-t", "--", "open.example"]
    );
    assert!(
        args[7].starts_with(r"sh -c 'cd '\''/home/demo/文件'"),
        "{}",
        args[7]
    );
}

#[gpui_kit::test]
fn a_putty_key_is_not_passed_to_ssh(cx: &mut TestAppContext) {
    let key = folder("ppk");
    std::fs::create_dir_all(&key).unwrap();
    let key = key.join("k.ppk");
    std::fs::write(&key, "PuTTY-User-Key-File-3: ssh-ed25519\n").unwrap();
    let servers = Arc::new(DemoServers::new(true));
    let shell = Arc::new(DemoShell::default());
    let (backend, given) = (servers.clone(), shell.clone());
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.servers = Some(backend);
        options.shell = Some(given);
    });
    let mut net = Net { app, servers };
    let mut list = sites();
    list[0].login = Login::Key(key);
    net.app
        .main
        .update(&mut net.app.cx, |m, _| m.settings.sites = list);
    net.connect("a");
    net.app.right_click_item("文件");
    net.app.settle();
    net.app.click("在終端機開啟");
    let calls = shell.calls();
    let [ShellCall::Ssh(args)] = &calls[..] else {
        panic!("{calls:?}");
    };
    assert!(!args.iter().any(|a| a == "-i"), "{args:?}");
    assert!(net.app.notice().contains("PPK"), "{}", net.app.notice());
}

fn search_box(net: &mut Net, text: &str) {
    net.app.keys("ctrl-f");
    net.app.type_text(text);
}

#[gpui_kit::test]
fn searching_below_lists_results_that_can_be_renamed_deleted_and_opened(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/照片/找我.txt", 5);
    net.servers.add("a", "/home/demo/找我看看.md", 7);
    net.connect("a");
    search_box(&mut net, "找我");
    assert_eq!(net.app.names(), ["找我看看.md"], "打字只過濾這一層");
    assert!(
        net.servers
            .commands()
            .iter()
            .all(|c| !matches!(c, Command::Search { .. }))
    );
    net.app.keys("enter");
    let mut names = net.app.names();
    names.sort();
    assert_eq!(names, ["找我.txt", "找我看看.md"]);

    // 改名、刪除後那一列跟著改。
    net.pick("找我.txt");
    net.app.keys("f2");
    net.app.type_text("找我改過");
    net.app.keys("enter");
    assert!(
        net.servers.has("a", "/home/demo/照片/找我改過.txt"),
        "在原本的資料夾改名"
    );
    assert!(
        net.app.names().contains(&"找我改過.txt".to_owned()),
        "{:?}",
        net.app.names()
    );
    net.pick("找我看看.md");
    net.app.keys("delete");
    net.app.click("dialog-continue");
    assert!(!net.servers.has("a", "/home/demo/找我看看.md"));
    assert_eq!(net.app.names(), ["找我改過.txt"]);

    // 開啟所在資料夾並選取那一項。
    let at = net.app.center("找我改過.txt");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("開啟所在資料夾");
    assert!(
        net.app.names().contains(&"海邊.jpg".to_owned()),
        "{:?}",
        net.app.names()
    );
    let selected = net.app.read(|m| m.ws.pane().listing.selected_paths().len());
    assert_eq!(selected, 1);
}

#[gpui_kit::test]
fn a_remote_search_stops_when_asked_or_when_the_text_changes(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/照片/找我.txt", 5);
    net.connect("a");
    net.servers.hold();
    search_box(&mut net, "找我");
    net.app.keys("enter");
    assert_eq!(net.app.names(), ["找我.txt"]);
    let cancels = |net: &Net| {
        net.servers
            .commands()
            .iter()
            .filter(|c| matches!(c, Command::Cancel { .. }))
            .count()
    };
    let before = cancels(&net);
    // 回到搜尋框改字：停掉，回到過濾這一層。
    search_box(&mut net, "海");
    assert!(cancels(&net) > before);
    assert!(!net.app.read(|m| m.showing_results(m.active_id())));
}

#[gpui_kit::test]
fn a_remote_folder_size_fills_the_column_and_fades_after_a_change(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers
        .add("a", "/home/demo/照片/大.bin", 3 * 1024 * 1024);
    net.connect("a");
    let at = net.app.center("照片");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("計算大小");
    let measured = |net: &mut Net| {
        net.app.read(|m| {
            let (_, size) = m.sizes.measured.iter().next().unwrap();
            (size.text(), size.stale)
        })
    };
    assert_eq!(measured(&mut net), ("6.2 MB".to_owned(), false));

    // 在裡面刪掉東西：變淡。
    net.pick("照片");
    net.app.keys("enter");
    net.pick("大.bin");
    net.app.keys("delete");
    net.app.click("dialog-continue");
    net.app.keys("alt-up");
    assert_eq!(measured(&mut net), ("6.2 MB".to_owned(), true));

    // 停掉的標未完成。
    net.servers.hold();
    let at = net.app.center("照片");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("計算大小");
    let at = net.app.center("照片");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("停止計算大小");
    assert!(
        measured(&mut net).0.ends_with("（未完成）"),
        "{:?}",
        measured(&mut net)
    );
    assert!(
        net.servers
            .commands()
            .iter()
            .any(|c| matches!(c, Command::Cancel { .. }))
    );
}

/// 第 0 欄裡，這個遠端路徑那一列的中心。
fn row_at(net: &mut Net, path: &str) -> Point<Pixels> {
    let row = net.app.read(|m| {
        let listing = &m.ws.tab().panes[0].listing;
        (0..listing.len())
            .find(|&row| {
                let remote = listing.entry(row).unwrap().remote.as_deref();
                remote.is_some_and(|r| r.path.as_str() == path)
            })
            .unwrap_or_else(|| panic!("沒有 {path}"))
    });
    net.app
        .bounds_of(gpui_kit::SharedString::from(format!("item-0-{row}")))
        .center()
}

#[gpui_kit::test]
fn dragging_remote_search_results_without_ctrl_copies(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/照片/找我.txt", 5);
    net.dual("a");
    net.focus(0);
    net.connect("a");
    search_box(&mut net, "找我");
    net.app.keys("enter");
    let none = Modifiers::default();
    // 拖到另一欄。沒選取的要從名稱上拖，先點選。
    let from = net.app.at(0, "找我.txt");
    net.app.press(from, MouseButton::Left, 1);
    net.app.up(from, none);
    let to = net.app.blank(1);
    net.app.hold_drag(from, to, none);
    assert!(
        net.app.drag_text().unwrap().starts_with("複製 1 個項目到 "),
        "{:?}",
        net.app.drag_text()
    );
    net.app.up(to, none);
    assert!(
        matches!(net.works().last(), Some(Work::Copy { .. })),
        "{:?}",
        net.works()
    );
    assert!(net.servers.has("a", "/home/demo/照片/找我.txt"), "來源還在");
    // 拖到側欄。
    let from = net.app.at(0, "找我.txt");
    let to = net
        .app
        .bounds_of(gpui_kit::SharedString::from("site-0"))
        .center();
    let before = net.works().len();
    net.app.drag_drop(from, to, none);
    assert_eq!(net.works().len(), before + 1);
    assert!(
        matches!(net.works().last(), Some(Work::Copy { .. })),
        "{:?}",
        net.works()
    );
    assert!(net.servers.has("a", "/home/demo/照片/找我.txt"), "來源還在");
}

#[gpui_kit::test]
fn the_menu_on_a_remote_search_result_acts_on_that_file(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.servers.add("a", "/home/demo/照片/找我.txt", 5);
    net.servers.add("a", "/home/demo/備份/找我.txt", 9);
    net.connect("a");
    search_box(&mut net, "找我");
    net.app.keys("enter");
    let menu = |net: &mut Net, path: &str, item: &str| {
        let at = row_at(net, path);
        net.app.press(at, MouseButton::Right, 1);
        net.app.settle();
        net.app.click(item);
    };
    menu(&mut net, "/home/demo/備份/找我.txt", "下載到「下載」資料夾");
    assert!(
        net.dialog(|d| matches!(d, Some(Dialog::Fetch(_)))),
        "下載按不下去"
    );
    net.app.click("fetch-ok");
    let Some(Work::Download { items, .. }) = net.works().pop() else {
        panic!("應該是下載");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path.as_str(), "/home/demo/備份/找我.txt");

    menu(&mut net, "/home/demo/備份/找我.txt", "改名");
    assert!(
        net.dialog(|d| matches!(d, Some(Dialog::RemoteName(_)))),
        "改名按不下去"
    );
    net.app.type_text("改過");
    net.app.keys("enter");
    assert!(net.servers.has("a", "/home/demo/備份/改過.txt"));
    assert!(net.servers.has("a", "/home/demo/照片/找我.txt"));

    menu(&mut net, "/home/demo/照片/找我.txt", "永久刪除");
    net.app.click("dialog-continue");
    assert!(!net.servers.has("a", "/home/demo/照片/找我.txt"));
    assert!(net.servers.has("a", "/home/demo/備份/改過.txt"));
}

#[gpui_kit::test]
fn f5_after_a_search_that_needs_a_login_reconnects(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    search_box(&mut net, "沒有這個");
    net.app.keys("enter");
    let id = net
        .servers
        .commands()
        .iter()
        .rev()
        .find_map(|c| match c {
            Command::Search { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    net.servers.emit(Event::Failed {
        id,
        kind: FailKind::Login,
        message: fm_core::t!(net::preview_needs_login).into(),
    });
    net.app.settle();
    let before = net.lists();
    net.app.keys("f5");
    assert!(!net.app.read(|m| m.showing_results(m.active_id())));
    assert_eq!(net.lists(), before + 1, "讀一次資料夾（才會問密碼）");
}

#[gpui_kit::test]
fn closing_while_copying_on_the_server_does_not_promise_to_continue(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.dual("a");
    net.app.submit("/home/demo/照片");
    net.focus(0);
    net.servers.hold();
    net.pick("報告.pdf");
    let at = net.app.center("報告.pdf");
    net.app.press(at, MouseButton::Right, 1);
    net.app.click("複製到另一欄");
    let text = net.app.read(|m| m.closing_remote_text());
    assert!(text.contains("不能接著傳"), "{text}");
    assert!(!text.contains("下次可以接著傳"), "{text}");
}

#[gpui_kit::test]
fn a_finished_copy_rereads_only_the_destination(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.dual("a");
    net.app.submit("/home/demo/照片");
    net.focus(0);
    net.pick("報告.pdf");
    let at = net.app.center("報告.pdf");
    net.app.press(at, MouseButton::Right, 1);
    let before = net.servers.commands().len();
    net.app.click("複製到另一欄");
    let listed: Vec<String> = net.servers.commands()[before..]
        .iter()
        .filter_map(|c| match c {
            Command::List { path, .. } => path.as_ref().map(ToString::to_string),
            _ => None,
        })
        .collect();
    assert_eq!(listed, ["/home/demo/照片"]);
}

/// 雙欄開同一台主機，左欄按連線，右欄要跟著讀。
fn connect_left_then_right_is_read(cx: &mut TestAppContext, config: &str, left: &str) {
    let config = seed(config, sites());
    let mut settings = Settings::default();
    let pane = |path: &str| SavedPane {
        columns: None,
        group: None,
        location: SavedLocation::Remote {
            site: "a".into(),
            path: RemotePath::parse(path),
        },
        sort: Sort::default(),
        view: ViewMode::Details,
        thumb: ThumbSize::default(),
        list: false,
    };
    settings.tabs = vec![SavedTab {
        panes: [pane(left), pane("/home/demo/照片")],
        dual: true,
        active: 0,
    }];
    Store::new(config.clone()).save(&settings).unwrap();
    // 從存著的分頁開（`open_net_at` 指定了起始資料夾，不會還原）。
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let ops_fake = fake();
    let ops = Arc::new(files::FakeOps::new(ops_fake.demo.file_ops()));
    let app = open_tuned(cx, ops_fake, ops, true, None, Some(config), |_, options| {
        options.servers = Some(backend);
    });
    let mut net = Net { app, servers };
    assert_eq!(net.lists(), 0);
    net.tap(("retry", 0));
    let other = net.app.read(|m| m.ws.tab().panes[1].listing.len());
    assert_eq!(other, 1, "另一欄停在載入中");
}

#[gpui_kit::test]
fn connecting_one_pane_also_reads_the_other_on_the_same_host(cx: &mut TestAppContext) {
    connect_left_then_right_is_read(cx, "ui-net-both", "/home/demo/文件");
}

#[gpui_kit::test]
fn a_missing_folder_on_one_side_does_not_leave_the_other_loading(cx: &mut TestAppContext) {
    connect_left_then_right_is_read(cx, "ui-net-both-gone", "/home/demo/不在了");
}

#[gpui_kit::test]
fn a_folder_without_access_does_not_leave_the_other_loading(cx: &mut TestAppContext) {
    connect_left_then_right_is_read(cx, "ui-net-both-denied", "/home/demo/沒有權限");
}

#[gpui_kit::test]
fn f5_after_a_partial_search_that_needs_a_login_reconnects(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    search_box(&mut net, "找我");
    net.app.keys("enter");
    let id = net
        .servers
        .commands()
        .iter()
        .rev()
        .find_map(|c| match c {
            Command::Search { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    net.servers.emit(Event::Hits {
        id,
        entries: vec![fm_core::net::RemoteEntry {
            name: "找我.txt".into(),
            path: RemotePath::parse("/home/demo/找我.txt"),
            kind: fm_core::net::RemoteKind::File,
            size: Some(1),
            modified: Some(1),
            approximate_time: false,
        }],
    });
    net.app.settle();
    net.servers.emit(Event::Failed {
        id,
        kind: FailKind::Login,
        message: fm_core::t!(net::preview_needs_login).into(),
    });
    net.app.settle();
    let before = net.lists();
    net.app.keys("f5");
    assert!(!net.app.read(|m| m.showing_results(m.active_id())));
    assert_eq!(net.lists(), before + 1);
}

#[gpui_kit::test]
fn f5_keeps_the_results_once_a_new_search_has_worked(cx: &mut TestAppContext) {
    let mut net = open_net(cx);
    net.connect("a");
    net.servers.hold();
    search_box(&mut net, "找我");
    net.app.keys("enter");
    let last = |net: &Net| {
        net.servers
            .commands()
            .iter()
            .rev()
            .find_map(|c| match c {
                Command::Search { id, .. } => Some(*id),
                _ => None,
            })
            .unwrap()
    };
    let first = last(&net);
    net.servers.emit(Event::Failed {
        id: first,
        kind: FailKind::Login,
        message: fm_core::t!(net::preview_needs_login).into(),
    });
    net.app.settle();
    net.tap(("retry", 0));
    net.app.settle();
    assert_ne!(last(&net), first);
    net.app.keys("f5");
    assert!(net.app.read(|m| m.showing_results(m.active_id())));
}

#[gpui_kit::test]
fn a_failed_connection_does_not_try_again_for_the_other_pane(cx: &mut TestAppContext) {
    let mut list = sites();
    // `slow.` 的主機一直不回應，失敗由測試自己送。
    list[0].host = "slow.example".into();
    let config = seed("ui-net-both-fail", list);
    let mut settings = Settings::default();
    let pane = |path: &str| SavedPane {
        columns: None,
        group: None,
        location: SavedLocation::Remote {
            site: "a".into(),
            path: RemotePath::parse(path),
        },
        sort: Sort::default(),
        view: ViewMode::Details,
        thumb: ThumbSize::default(),
        list: false,
    };
    settings.tabs = vec![SavedTab {
        panes: [pane("/home/demo/文件"), pane("/home/demo/照片")],
        dual: true,
        active: 0,
    }];
    Store::new(config.clone()).save(&settings).unwrap();
    let servers = Arc::new(DemoServers::new(true));
    let backend = servers.clone();
    let ops_fake = fake();
    let ops = Arc::new(files::FakeOps::new(ops_fake.demo.file_ops()));
    let app = open_tuned(cx, ops_fake, ops, true, None, Some(config), |_, options| {
        options.servers = Some(backend);
    });
    let mut net = Net { app, servers };
    net.tap(("retry", 0));
    let id = net
        .servers
        .commands()
        .iter()
        .find_map(|c| match c {
            Command::List { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    net.servers.emit(Event::Failed {
        id,
        kind: FailKind::Other,
        message: "too many connections".into(),
    });
    net.app.settle();
    assert_eq!(net.lists(), 1);
    // 另一欄不能停在載入中：要有「按這裡連線」。
    net.tap(("retry", 1));
    assert_eq!(net.lists(), 2);
}
