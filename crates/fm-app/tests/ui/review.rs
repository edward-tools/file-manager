//! 「最近」、浮動清單的按鍵、清除確認、Tab 走得到。

use fm_app::demo::DemoRemote;
use fm_app::main_view::{Dialog, MenuCommand, PopupKind, SubMenu};
use fm_core::group::GroupBy;
use fm_core::listing::{Sort, SortColumn};
use fm_core::net::{Login, RemotePath};
use fm_core::recent::{FILE_NAME, Recent, RecentItem};
use fm_core::settings::SavedLocation;
use gpui_kit::{Modifiers, MouseButton};

use super::servers::site;
use super::*;

fn config(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// 「最近」裡放一個遠端資料夾。
fn with_remote_item(app: &mut App) {
    app.main.update(&mut app.cx, |m, _| {
        m.settings.sites = vec![site("a", "open.example", Login::Agent)];
        let at = SavedLocation::Remote {
            site: "a".into(),
            path: Some(RemotePath::try_from("/pub/資料".to_owned()).unwrap()),
        };
        let item = RecentItem::now(at, false);
        m.recent.list = Recent { items: vec![item] };
    });
}

impl App {
    fn open_popup(&mut self) -> Option<PopupKind> {
        self.read(|m| m.popup.as_ref().map(|p| p.kind.clone()))
    }

    fn highlight(&mut self) -> Option<usize> {
        self.read(|m| m.popup.as_ref().and_then(|p| p.highlight))
    }

    fn cursor_name(&mut self) -> String {
        self.read(|m| {
            let entry = m.ws.pane().listing.cursor_entry();
            entry.map(|e| e.display.to_string()).unwrap_or_default()
        })
    }

    fn open_list(&mut self, kind: PopupKind) {
        self.main.update(&mut self.cx, |m, cx| {
            m.open_filter_list(
                kind,
                gpui_kit::point(gpui_kit::px(500.), gpui_kit::px(200.)),
                cx,
            )
        });
        self.settle();
    }

    fn open_crumb(&mut self, index: usize) {
        self.main.update(&mut self.cx, |m, cx| {
            m.open_crumb_list(index, gpui_kit::px(400.), cx)
        });
        self.settle();
    }

    fn press_far_away(&mut self, button: MouseButton) {
        let at = self.cx.update(|window, _| {
            let size = window.viewport_size();
            gpui_kit::point(
                size.width - gpui_kit::px(20.),
                size.height - gpui_kit::px(60.),
            )
        });
        self.cx
            .simulate_mouse_down(at, button, Modifiers::default());
        self.cx.simulate_mouse_up(at, button, Modifiers::default());
        self.settle();
    }

    /// 一直按 Tab 直到按 Enter 會做到想要的事。
    fn tab_until_enter(&mut self, done: impl Fn(&mut App) -> bool) -> bool {
        for tabs in 1..40 {
            self.keys("escape");
            self.main
                .update_in(&mut self.cx, |m, w, cx| m.focus_pane(w, cx));
            self.settle();
            for _ in 0..tabs {
                self.keys("tab");
            }
            self.press_enter_key();
            if done(self) {
                return true;
            }
        }
        false
    }

    fn press_enter_key(&mut self) {
        let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
        self.cx.simulate_keystrokes("enter");
        self.cx.simulate_event(gpui_kit::KeyUpEvent { keystroke });
        self.settle();
    }

    /// 每一種下拉都一樣：按鍵不可以落到底下的清單。
    fn keys_stay_in_the_list(&mut self) {
        let cursor = self.cursor_name();
        let names = self.names();
        let kind = self.open_popup().expect("清單沒開");
        self.keys("delete");
        self.keys("shift-delete");
        self.keys("ctrl-x");
        self.keys("f2");
        self.keys("backspace");
        assert!(self.ops.prepared().is_empty(), "{kind:?}");
        assert!(self.read(|m| m.files.rename.is_none() && m.files.cut.is_none()));
        assert_eq!(self.notice(), "", "{kind:?}");
        assert_eq!(self.names(), names);
        assert_eq!(self.open_popup(), Some(kind.clone()));
        self.keys("down");
        let first = self.highlight();
        assert!(first.is_some(), "{kind:?}");
        self.keys("up");
        assert_ne!(self.highlight(), first);
        assert_eq!(self.cursor_name(), cursor, "上下只動清單");
    }
}

#[gpui_kit::test]
fn typing_recent_in_the_address_bar_opens_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let listed = app.listed();
    app.submit("最近");
    assert_eq!(app.location(), "最近");
    assert_eq!(app.notice(), "");
    // 多的那一次是打字時自動完成列磁碟，不是拿「最近」去查。
    assert!(app.listed() <= listed + 1);
}

#[gpui_kit::test]
fn a_remote_item_in_recent_opens_and_copies_its_own_address(cx: &mut TestAppContext) {
    let remote = Arc::new(DemoRemote::new(true));
    let mut app = open_extra(cx, PROJECT, None, move |_, options| {
        options.remote = Some(remote);
    });
    with_remote_item(&mut app);
    app.click("recent");
    assert_eq!(app.names(), ["資料"]);
    app.keys("ctrl-shift-c");
    assert_eq!(app.notice(), "");
    app.pick("資料");
    app.keys("ctrl-shift-c");
    let copied = app.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("sftp://open.example/pub/資料"));

    app.right_click_item("資料");
    let enabled = app.read(|m| {
        let menu = m.files.menu.as_ref().unwrap();
        let rows = m.menu_groups(menu).concat();
        rows.iter()
            .filter(|r| r.command.is_some())
            .map(|r| (r.command.unwrap(), r.enabled))
            .collect::<Vec<_>>()
    });
    let on = |command| enabled.iter().find(|r| r.0 == command).map(|r| r.1);
    assert_eq!(on(MenuCommand::Open), Some(true));
    assert_eq!(on(MenuCommand::CopyPath), Some(true));
    assert_eq!(on(MenuCommand::OpenContaining), Some(false));
    assert_eq!(on(MenuCommand::Copy), Some(false));

    // 空白處、沒選東西：沒有路徑可以複製。
    app.keys("escape");
    app.keys("escape");
    let at = app.center("資料") + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(200.));
    app.press(at, gpui_kit::MouseButton::Right, 1);
    app.settle();
    let blank = app.read(|m| {
        let menu = m.files.menu.as_ref().unwrap();
        m.menu_enabled(menu, MenuCommand::CopyPath)
    });
    assert!(!blank);
    app.keys("escape");

    app.right_click_item("資料");
    app.click("開啟");
    let here = app.read(|m| m.ws.pane().location.clone());
    assert!(
        matches!(&here, Location::Site { id, path: Some(p) } if id == "a" && p.to_string() == "/pub/資料"),
        "{here:?}"
    );
}

#[gpui_kit::test]
fn recent_does_not_keep_the_view_of_the_folder_before_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.main
        .update(&mut app.cx, |m, cx| m.set_view(ViewMode::Thumbnails, cx));
    app.settle();
    app.click("recent");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Details);
    app.keys("alt-left");
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Thumbnails);
    app.click("recent");
    app.submit(r"D:\專案\網站\spec");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Details);
}

#[gpui_kit::test]
fn refusals_name_the_list_you_are_in(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(r"D:\相片");
    app.click("recent");
    for keys in ["delete", "f2", "ctrl-x", "ctrl-v"] {
        app.main.update(&mut app.cx, |m, _| m.notice = None);
        app.pick("相片");
        app.keys(keys);
        assert!(
            app.notice().starts_with("「最近」"),
            "{keys}: {}",
            app.notice()
        );
    }
    assert!(app.ops.prepared().is_empty());
}

#[gpui_kit::test]
fn an_address_list_with_nothing_in_it_does_not_eat_escape(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    app.type_text(r"D:\沒有這種資料夾");
    assert_eq!(app.open_popup(), Some(PopupKind::Address));
    assert!(app.read(|m| m.popup.as_ref().unwrap().items.is_empty()));
    app.keys("escape");
    assert!(!app.read(|m| m.address_editing), "一次 Esc 就離開網址列");
}

#[gpui_kit::test]
fn the_address_list_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    app.type_text(r"D:\");
    assert_eq!(app.open_popup(), Some(PopupKind::Address));
    app.keys("down");
    assert_eq!(app.highlight(), Some(0));
    app.keys("up");
    assert_ne!(app.highlight(), Some(0));
    app.keys("delete");
    assert!(app.ops.prepared().is_empty());
    // 第一下收清單、還在打字；第二下離開。
    app.keys("down");
    app.keys("escape");
    assert_eq!(app.open_popup(), None);
    assert!(app.read(|m| m.address_editing));
    app.keys("escape");
    assert!(!app.read(|m| m.address_editing));
    // 點旁邊收起來。
    app.keys("ctrl-l");
    app.type_text(r"D:\");
    app.press_far_away(MouseButton::Left);
    assert_eq!(app.open_popup(), None);
    // Enter 走到選的那一個。
    app.keys("ctrl-l");
    app.type_text(r"D:\相");
    app.keys("down enter");
    assert_eq!(app.location(), r"D:\相片");
    assert_eq!(app.open_popup(), None);
}

#[gpui_kit::test]
fn the_crumb_list_keeps_keys_away_from_the_files(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("README.md");
    app.open_crumb(1);
    app.keys_stay_in_the_list();
    app.keys("escape");
    assert_eq!(app.open_popup(), None);
    assert_eq!(app.location(), PROJECT);
    for button in [MouseButton::Left, MouseButton::Right] {
        app.open_crumb(1);
        app.press_far_away(button);
        assert_eq!(app.open_popup(), None, "{button:?}");
    }
    app.open_crumb(1);
    app.keys("down enter");
    assert_eq!(app.open_popup(), None);
    assert_ne!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn the_scope_list_keeps_keys_away_from_the_files(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("README.md");
    app.open_list(PopupKind::Scope);
    app.keys_stay_in_the_list();
    app.keys("escape");
    assert_eq!(app.open_popup(), None);
    app.open_list(PopupKind::Scope);
    app.press_far_away(MouseButton::Right);
    assert_eq!(app.open_popup(), None);
    app.open_list(PopupKind::Scope);
    app.keys("enter");
    assert_eq!(app.open_popup(), None);
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn the_filter_lists_keep_keys_away_from_the_files(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click("scope-under");
    app.type_text("a");
    app.advance(400);
    for kind in [PopupKind::Kind, PopupKind::Date, PopupKind::Size] {
        app.main.update(&mut app.cx, |m, _| m.notice = None);
        app.open_list(kind.clone());
        app.keys_stay_in_the_list();
        app.keys("escape");
        assert_eq!(app.open_popup(), None, "{kind:?}");
        app.open_list(kind.clone());
        app.press_far_away(MouseButton::Left);
        assert_eq!(app.open_popup(), None, "{kind:?}");
        app.open_list(kind);
        app.keys("enter");
        assert_eq!(app.open_popup(), None);
    }
}

#[gpui_kit::test]
fn changing_folders_closes_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.open_crumb(1);
    let go = Location::Folder(r"D:\相片".into());
    app.main.update_in(&mut app.cx, |m, w, cx| m.go(go, w, cx));
    app.settle();
    assert_eq!(app.open_popup(), None);
}

#[gpui_kit::test]
fn composing_in_the_filter_box_is_not_interrupted(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-f");
    let filter = app.read(|m| m.filter.clone());
    app.open_list(PopupKind::Scope);
    filter.update_in(&mut app.cx, |input, window, cx| {
        input.focus(window, cx);
        input.replace_and_mark_text_in_range(None, "ㄓ", None, window, cx);
    });
    app.settle();
    app.keys("escape enter down");
    assert!(filter.read_with(&app.cx, |input, _| input.is_composing()));
    assert!(app.open_popup().is_some(), "組字中的鍵是輸入法的");
}

#[gpui_kit::test]
fn the_search_and_recent_buttons_can_be_reached_with_tab(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(app.tab_until_enter(|app| {
        app.read(|m| m.search_scope(m.active_id())) == fm_app::main_view::SearchScope::Under
    }));
    app.click("recent");
    assert!(app.tab_until_enter(|app| app.read(|m| m.settings.recent_off)));
}

#[gpui_kit::test]
fn clearing_recent_asks_first(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(r"D:\相片");
    app.click("recent");
    let asking = |app: &mut App| app.read(|m| matches!(m.files.dialog, Some(Dialog::ClearRecent)));
    let clear = |app: &mut App| {
        app.cx
            .update(|window, cx| window.click(("recent-clear", 0usize), cx));
        app.settle();
    };
    clear(&mut app);
    assert!(asking(&mut app));
    app.keys("escape");
    assert!(!asking(&mut app));
    assert!(!app.names().is_empty(), "取消就什麼都不動");
    clear(&mut app);
    app.click("recent-clear-ok");
    assert!(app.names().is_empty());
}

#[gpui_kit::test]
fn a_clear_that_fails_says_so_and_keeps_the_list(cx: &mut TestAppContext) {
    let folder = config("ui-recent-clear-fails");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.submit(r"D:\相片");
    app.advance(2_000);
    let file = folder.join(FILE_NAME);
    assert!(file.exists());
    // 換成同名的資料夾：讀寫都會失敗。
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    app.click("recent");
    let names = app.names();
    assert!(!names.is_empty());
    app.main.update(&mut app.cx, |m, cx| m.clear_recent(cx));
    app.settle();
    assert!(
        app.notice().contains("清除「最近」失敗"),
        "{}",
        app.notice()
    );
    assert_eq!(app.names(), names);
}

#[gpui_kit::test]
fn visits_are_written_together_after_a_pause(cx: &mut TestAppContext) {
    let folder = config("ui-recent-batch");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.advance(2_000);
    let file = folder.join(FILE_NAME);
    let before = std::fs::read(&file).ok();
    app.submit(r"D:\相片");
    app.advance(1_000);
    app.submit(r"D:\專案");
    app.advance(1_000);
    assert_eq!(std::fs::read(&file).ok(), before, "還沒停夠久");
    app.advance(1_500);
    assert_ne!(std::fs::read(&file).ok(), before);
}

#[gpui_kit::test]
fn turning_recording_off_drops_what_is_not_written_yet(cx: &mut TestAppContext) {
    let folder = config("ui-recent-off-pending");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.advance(2_000);
    let file = folder.join(FILE_NAME);
    let before = std::fs::read(&file).ok();
    app.submit(r"D:\相片");
    app.main.update(&mut app.cx, |m, cx| m.toggle_recording(cx));
    app.settle();
    app.advance(5_000);
    assert_eq!(std::fs::read(&file).ok(), before);
}

#[gpui_kit::test]
fn closing_writes_what_is_still_waiting(cx: &mut TestAppContext) {
    let folder = config("ui-recent-close");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.advance(2_000);
    let file = folder.join(FILE_NAME);
    let before = std::fs::read(&file).ok();
    app.submit(r"D:\相片");
    assert_eq!(std::fs::read(&file).ok(), before);
    assert!(!app.cx.simulate_close());
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(100));
    app.cx.run_until_parked();
    assert_ne!(std::fs::read(&file).ok(), before);
}

#[gpui_kit::test]
fn sorting_in_recent_is_by_opened_time(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(r"D:\相片");
    app.click("recent");
    app.right_click_item("相片");
    for sub in [SubMenu::Sort, SubMenu::Group] {
        let labels = app.submenu(sub);
        assert!(labels.iter().any(|l| l == "開啟時間"), "{labels:?}");
        assert!(labels.iter().all(|l| l != "修改日期"), "{labels:?}");
    }
}

#[gpui_kit::test]
fn the_view_of_the_folder_is_saved_while_searching(cx: &mut TestAppContext) {
    let folder = config("ui-view-while-searching");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.main
        .update(&mut app.cx, |m, cx| m.set_view(ViewMode::Thumbnails, cx));
    app.settle();
    app.click("scope-under");
    app.type_text("a");
    app.advance(400);
    app.main
        .update(&mut app.cx, |m, cx| m.set_view(ViewMode::Details, cx));
    app.settle();
    app.advance(2_000);
    let (saved, _) = Store::new(&folder).load().unwrap();
    assert_eq!(saved.tabs[0].panes[0].view, ViewMode::Thumbnails);
}

/// 記住 `D:\相片` 照類型分組，然後回專案資料夾。
fn remember_photos_by_kind(app: &mut App) {
    app.submit(r"D:\相片");
    app.main
        .update(&mut app.cx, |m, cx| m.set_group(Some(GroupBy::Kind), cx));
    app.settle();
    app.submit(PROJECT);
}

fn group_of_active(app: &mut App) -> Option<GroupBy> {
    app.read(|m| m.ws.pane().prefs().group)
}

#[gpui_kit::test]
fn a_new_tab_from_recent_takes_the_folders_own_view(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    remember_photos_by_kind(&mut app);
    app.click("recent");
    // 「最近」自己的排序：開啟時間新到舊，不沿用前一個資料夾的。
    let newest = Sort {
        column: SortColumn::Modified,
        descending: true,
    };
    assert_eq!(app.read(|m| m.ws.pane().listing.sort()), newest);
    app.pick("相片");
    app.keys("ctrl-enter ctrl-tab");
    assert_eq!(app.location(), r"D:\相片");
    assert_eq!(group_of_active(&mut app), Some(GroupBy::Kind));
    assert_eq!(app.read(|m| m.ws.pane().listing.sort()), Sort::default());
}

#[gpui_kit::test]
fn a_new_window_takes_the_folders_own_view(cx: &mut TestAppContext) {
    let folder = config("ui-view-new-window");
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    remember_photos_by_kind(&mut app);
    app.advance(2_000);
    let fake = fake();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    let start = Some(r"D:\相片");
    let mut second = open_tuned(cx, fake, ops, true, start, Some(folder), |_, options| {
        options.secondary = true;
    });
    assert_eq!(second.location(), r"D:\相片");
    assert_eq!(group_of_active(&mut second), Some(GroupBy::Kind));
}

#[gpui_kit::test]
fn the_first_dual_pane_takes_the_folders_own_view(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(r"D:\相片");
    app.main
        .update(&mut app.cx, |m, cx| m.set_group(Some(GroupBy::Kind), cx));
    app.settle();
    app.keys("f9");
    let other = app.read(|m| {
        let pane = &m.ws.tab().panes[1];
        (pane.location.clone(), pane.prefs().group)
    });
    let photos = Location::Folder(r"D:\相片".into());
    assert_eq!(other, (photos, Some(GroupBy::Kind)));
}

#[gpui_kit::test]
fn buttons_above_the_list_give_the_keys_back(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit(r"D:\相片");
    app.click("recent");
    let listed = |app: &mut App| {
        app.cx
            .update(|window, cx| app.main.read(cx).list_focused(window))
    };
    assert!(listed(&mut app));
    app.keys("tab");
    while listed(&mut app) {
        app.keys("tab");
    }
    let here = app.location();
    app.keys("backspace");
    assert_eq!(app.location(), here, "按鈕上的 Backspace 不回上一層");
    app.keys("escape");
    assert!(listed(&mut app), "Esc 回清單");
    // 一直按 Tab 走得回清單。
    app.keys("tab");
    let mut back = false;
    for _ in 0..40 {
        app.keys("tab");
        back |= listed(&mut app);
    }
    assert!(back);
}

#[gpui_kit::test]
fn an_empty_recent_has_no_clear_button_to_press(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click("recent");
    app.main.update(&mut app.cx, |m, cx| m.clear_recent(cx));
    app.settle();
    assert!(app.names().is_empty());
    app.cx
        .update(|window, cx| window.click(("recent-clear", 0usize), cx));
    app.settle();
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert!(!app.tab_until_enter(|app| app.read(|m| m.files.dialog.is_some())));
}
