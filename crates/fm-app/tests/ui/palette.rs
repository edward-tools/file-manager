//! 功能搜尋框（Ctrl+Shift+P）。

use fm_app::main_view::Dialog;
use fm_app::main_view::quick::QuickKind;
use fm_core::i18n::{Lang, pin};
use fm_core::pane::ViewMode;

use super::*;

fn found(app: &mut App) -> Vec<(QuickKind, String)> {
    let main = app.main.clone();
    app.cx.update(|_, cx| {
        let items = main.read(cx).quick_items(cx);
        items.into_iter().map(|i| (i.kind, i.name)).collect()
    })
}

fn names(app: &mut App) -> Vec<String> {
    found(app).into_iter().map(|(_, name)| name).collect()
}

fn ask(app: &mut App, text: &str) -> Vec<String> {
    app.keys("ctrl-shift-p");
    app.type_text(text);
    names(app)
}

#[gpui_kit::test]
fn ten_common_commands_are_found_in_chinese_and_english(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    for (chinese, english) in [
        ("複製", "Copy"),
        ("剪下", "Cut"),
        ("改名", "Rename"),
        ("資源回收筒", "Delete"),
        ("新增資料夾", "New folder"),
        ("全選", "Select all"),
        ("重新整理", "Refresh"),
        ("雙欄", "Dual"),
        ("新分頁", "New tab"),
        ("設定", "Language"),
    ] {
        for word in [chinese, english] {
            let shown = ask(&mut app, &word.to_lowercase());
            assert!(!shown.is_empty(), "{word}");
            // 顯示的一律是目前語言。
            assert!(
                shown.iter().any(|name| name.contains(chinese)),
                "{word}: {shown:?}"
            );
            app.keys("escape");
            assert!(!app.has("dialog"));
        }
    }
}

#[gpui_kit::test]
fn english_screen_also_finds_chinese_names(cx: &mut TestAppContext) {
    let _english = pin(Lang::En);
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    let shown = ask(&mut app, "改名");
    assert_eq!(shown, ["Rename"]);
}

#[gpui_kit::test]
fn only_what_can_be_done_now_is_listed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    // 沒有選取：沒有改名、丟回收筒。
    for word in ["改名", "資源回收筒", "上一頁"] {
        let shown = ask(&mut app, word);
        assert!(shown.is_empty(), "{word}: {shown:?}");
        app.keys("escape");
    }
    app.click_item("README.md", ClickOptions::new());
    assert!(!ask(&mut app, "改名").is_empty());
}

#[gpui_kit::test]
fn running_is_the_same_as_the_menu_and_recent_ones_come_first(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    // 改名：跟 F2、右鍵一樣進入改名框。
    ask(&mut app, "改名");
    app.keys("enter");
    assert!(!app.has("dialog"));
    assert!(app.read(|m| m.files.rename.is_some() && m.files.menu.is_none()));
    app.keys("escape");

    // 雙欄：跟工具列那顆一樣。
    assert!(!app.read(|m| m.ws.tab().dual));
    ask(&mut app, "雙欄");
    app.keys("enter");
    assert!(app.read(|m| m.ws.tab().dual));

    // 語言：打開設定視窗。
    let shown = ask(&mut app, "語言");
    assert_eq!(shown, ["設定（Language）"]);
    app.keys("enter");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Settings))));
    app.keys("escape");

    // 最近用過的排前面，新的在前。
    let shown = ask(&mut app, "");
    assert_eq!(shown[0], "設定（Language）", "{shown:?}");
    assert_eq!(shown[1], "雙欄", "{shown:?}");
    assert!(shown[2].contains("改名"), "{shown:?}");
}

#[gpui_kit::test]
fn pinned_folders_and_tabs_are_listed_and_opened(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-t");
    app.keys("alt-up");
    ask(&mut app, "網站");
    let at = found(&mut app)
        .iter()
        .position(|(kind, _)| *kind == QuickKind::Tab)
        .expect("要列出開著的分頁");
    let row = app.bounds_of(("quick-item", at)).center();
    app.press(row, MouseButton::Left, 1);
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn ime_composition_is_left_to_the_input(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    app.keys("ctrl-shift-p");
    let input = app.read(|m| match &m.files.dialog {
        Some(Dialog::Quick(form)) => form.input.clone(),
        _ => panic!("沒有打開"),
    });
    app.cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "ㄔㄨㄥ", None, window, cx);
        });
    });
    app.settle();
    // 組字中的 Enter 是輸入法的：框還開著。
    app.keys("enter");
    assert!(app.has("dialog"));
    app.cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "改名", window, cx);
        });
    });
    app.settle();
    app.keys("enter");
    assert!(app.read(|m| m.files.rename.is_some()));
}

#[gpui_kit::test]
fn views_search_ranges_and_window_keys_are_listed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    for word in [
        "檢視：詳細",
        "檢視：精簡",
        "檢視：清單",
        "檢視：縮圖",
        "隱藏檔",
        "開新視窗",
        "快速前往",
        "搜尋：內容",
        "view: list",
        "new window",
    ] {
        assert!(!ask(&mut app, word).is_empty(), "{word}");
        app.keys("escape");
    }
    assert!(ask(&mut app, "縮圖大小").is_empty(), "不是縮圖檢視時沒有");
    app.keys("escape");
    ask(&mut app, "檢視：縮圖");
    app.keys("enter");
    assert!(app.read(|m| m.ws.pane().view == ViewMode::Thumbnails));
    assert!(!ask(&mut app, "縮圖大小").is_empty());
}

#[gpui_kit::test]
fn recent_order_stays_while_the_box_is_open(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-shift-p");
    let before = names(&mut app);
    // 別的視窗記了一個新的，同步進來。
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.recent_commands = vec!["refresh".into()];
        cx.notify();
    });
    app.settle();
    assert_eq!(names(&mut app), before);
    // 下一次打開才照新的排。
    app.keys("escape");
    app.keys("ctrl-shift-p");
    assert_ne!(names(&mut app), before);
}

#[gpui_kit::test]
fn the_highlight_stays_on_its_tab_when_two_show_the_same_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-t");
    app.keys("ctrl-t");
    let tabs = app.read(|m| {
        let tabs = m.ws.tabs().iter();
        tabs.map(|t| (t.panes[0].id, t.pane().location.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(tabs[0].1, tabs[1].1, "兩個分頁同一個位置");
    let title = Path::new(PROJECT).file_name().unwrap().to_str().unwrap();
    ask(&mut app, title);
    let second = found(&mut app)
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| *kind == QuickKind::Tab)
        .nth(1)
        .expect("要列出兩個分頁")
        .0;
    for _ in 0..second {
        app.keys("down");
    }
    // 清單開著時分頁換了順序。
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.move_tab(0, 1);
        cx.notify();
    });
    app.settle();
    app.keys("enter");
    assert_eq!(app.read(|m| m.ws.pane().id), tabs[1].0);
}

#[gpui_kit::test]
fn the_new_list_features_are_listed(cx: &mut TestAppContext) {
    use fm_core::columns::Column;

    let (mut app, _) = super::menu::open_shell(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    let run = |app: &mut App, word: &str| {
        let shown = ask(app, word);
        assert!(!shown.is_empty(), "{word}");
        app.keys("enter");
    };
    for word in ["反向選取", "invert", "選取同類型"] {
        assert!(!ask(&mut app, word).is_empty(), "{word}");
        app.keys("escape");
    }
    // 欄位開關，打開之後排序也列得到。
    assert!(ask(&mut app, "排序 建立日期").is_empty());
    app.keys("escape");
    run(&mut app, "欄位 建立日期");
    let shown = app.read(|m| {
        let columns = m.ws.pane().columns;
        columns.is_some_and(|c| c.is_shown(Column::Created))
    });
    assert!(shown);
    assert!(!ask(&mut app, "排序 建立日期").is_empty());
    app.keys("escape");
    // 同步瀏覽只在雙欄時。
    assert!(ask(&mut app, "同步瀏覽").is_empty());
    app.keys("escape");
    app.keys("f9");
    run(&mut app, "同步瀏覽");
    assert!(app.read(|m| m.ws.tab().sync));
    // 反向選取照目前的選取做。
    app.click_item("README.md", ClickOptions::new());
    let rows = app.names().len();
    run(&mut app, "反向選取");
    assert_eq!(app.selected(), rows - 1);
}

#[gpui_kit::test]
fn every_row_of_quick_go_can_be_reached_with_the_arrows(cx: &mut TestAppContext) {
    use fm_core::net::{Login, RemotePath};
    use fm_core::recent::{Recent, RecentItem};
    use fm_core::settings::SavedLocation;

    let mut app = open(cx, PROJECT);
    app.keys("ctrl-t");
    app.keys("ctrl-t");
    // 釘選、遠端連線，和同一個遠端資料夾裡的兩個最近檔、加上那個資料夾本身。
    app.main.update(&mut app.cx, |m, _| {
        m.settings.sites = vec![
            super::servers::site("a", "open.example", Login::Agent),
            super::servers::site("b", "open.example", Login::Agent),
        ];
        m.settings.pins = vec![SavedLocation::Folder(r"D:\相片".into())];
        // 兩個常用位置指到同一個資料夾（例如「下載」改指到「文件」）。
        let known = |p: &&fm_core::api::Place| p.kind == fm_core::api::PlaceKind::Known;
        let mut twin = m.places.iter().find(known).unwrap().clone();
        twin.display = "同一個地方".into();
        m.places.push(twin);
        let item = |path: &str, file: bool| {
            let at = SavedLocation::Remote {
                site: "a".into(),
                path: Some(RemotePath::try_from(path.to_owned()).unwrap()),
            };
            RecentItem::now(at, file)
        };
        m.recent.list = Recent {
            items: vec![
                item("/pub/a.txt", true),
                item("/pub/b.txt", true),
                item("/pub", false),
            ],
        };
    });
    app.keys("ctrl-p");
    let kinds: Vec<QuickKind> = found(&mut app).into_iter().map(|(kind, _)| kind).collect();
    for kind in [
        QuickKind::Tab,
        QuickKind::Pinned,
        QuickKind::Known,
        QuickKind::Recent,
        QuickKind::Remote,
        QuickKind::Drive,
    ] {
        assert!(kinds.contains(&kind), "{kind:?}: {kinds:?}");
    }
    let picked = |app: &mut App| {
        let main = app.main.clone();
        app.cx.update(|_, cx| {
            let main = main.read(cx);
            main.quick_picked(&main.quick_items(cx))
        })
    };
    assert_eq!(picked(&mut app), 0);
    for row in 1..kinds.len() {
        app.keys("down");
        assert_eq!(picked(&mut app), row, "往下");
    }
    for row in (0..kinds.len() - 1).rev() {
        app.keys("up");
        assert_eq!(picked(&mut app), row, "往上");
    }
}
