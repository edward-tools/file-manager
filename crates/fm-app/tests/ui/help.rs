//! 工具列的「說明」：選單三項、F1、關於視窗、找不到說明檔。

use std::fs;

use super::*;

const ITEMS: [&str; 4] = ["使用說明", "這一版更新了什麼", "關於", "設定（Language）"];

fn temp(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// 一份有 `docs` 的假程式資料夾。
fn installed(app: &mut App, name: &str) -> PathBuf {
    let folder = temp(name);
    fs::create_dir_all(folder.join("docs")).unwrap();
    for file in ["使用說明.html", "THIRD-PARTY-LICENSES.html"] {
        fs::write(folder.join("docs").join(file), "x").unwrap();
    }
    app.main
        .update(&mut app.cx, |m, _| m.program_dir = folder.clone());
    folder
}

fn opened(app: &App) -> Vec<PathBuf> {
    app.fake.demo.opened.lock().unwrap().clone()
}

#[gpui_kit::test]
fn the_help_button_is_the_last_one_and_lists_four_items(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let help = app.bounds_of("help-button");
    for other in ["dual", "pin", "undo"] {
        assert!(app.bounds_of(other).right() <= help.left(), "{other}");
    }
    app.click("help-button");
    for item in ITEMS {
        assert!(app.has(item), "{item}");
    }
    app.keys("escape");
    assert!(!app.has("context-menu"));
}

#[gpui_kit::test]
fn the_help_tooltip_stays_away_while_the_menu_is_open(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.hover_on("help-button");
    app.advance(1000);
    assert!(app.has("help-tip"), "平常停在上面要有提示框");
    app.click("help-button");
    app.hover_on("help-button");
    app.advance(1000);
    assert!(app.has("context-menu"));
    assert!(!app.has("help-tip"), "提示框蓋住選單");
}

#[gpui_kit::test]
fn the_help_menu_hangs_under_its_button(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    for width in [1100., 720., 560.] {
        app.cx
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
        app.settle();
        app.settle();
        let button = app.bounds_of("help-button");
        app.click("help-button");
        let menu = app.bounds_of("context-menu");
        assert!(
            menu.top() >= button.bottom(),
            "{width}: {menu:?} {button:?}"
        );
        assert!(menu.left() >= gpui_kit::px(0.), "{width}: {menu:?}");
        assert!(menu.right() <= gpui_kit::px(width), "{width}: {menu:?}");
        let off = |a: Pixels, b: Pixels| f32::from(a - b).abs();
        assert!(
            off(menu.right(), button.right()) < 1. || off(menu.left(), button.left()) < 1.,
            "{width}: {menu:?} {button:?}"
        );
        app.keys("escape");
    }
}

#[gpui_kit::test]
fn the_menu_and_f1_open_the_installed_manual(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let folder = installed(&mut app, "help-manual");
    let manual = folder.join("docs").join("使用說明.html");

    app.keys("f1");
    assert_eq!(opened(&app), std::slice::from_ref(&manual));
    app.click("help-button");
    app.click("使用說明");
    assert!(!app.has("context-menu"));
    app.click("help-button");
    app.click("這一版更新了什麼");
    let news = PathBuf::from(format!("{}#new", manual.display()));
    assert_eq!(opened(&app), [manual.clone(), manual, news]);
}

#[gpui_kit::test]
fn a_missing_manual_is_named(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let folder = temp("help-portable");
    app.main
        .update(&mut app.cx, |m, _| m.program_dir = folder.clone());
    app.keys("f1");
    let warning = app.read(|m| m.warning.clone()).unwrap();
    let missing = folder.join("docs").join("使用說明.html");
    assert!(warning.contains(&*missing.to_string_lossy()), "{warning}");
    assert!(opened(&app).is_empty());

    // 從「關於」看授權清單也一樣，視窗收掉讓提醒看得到。
    app.click("help-button");
    app.click("關於");
    app.click("about-licenses");
    assert!(!app.has("dialog"));
    let warning = app.read(|m| m.warning.clone()).unwrap();
    assert!(warning.contains("THIRD-PARTY-LICENSES.html"), "{warning}");
}

#[gpui_kit::test]
fn about_copies_version_information_and_opens_licenses(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let folder = installed(&mut app, "help-about");
    app.click("help-button");
    app.click("關於");
    assert!(app.has("dialog"));
    // 裝在使用者自己資料夾底下的樣子：路徑裡有使用者名稱。
    let local = std::env::var("LOCALAPPDATA").unwrap();
    let real = PathBuf::from(local).join(r"Programs\FileManagerFm");
    app.main.update(&mut app.cx, |m, _| m.program_dir = real);
    app.click("about-copy");
    let copied = app.cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(copied.starts_with("檔案總管 FM "), "{copied}");
    assert!(
        copied.contains(r"安裝位置：%LOCALAPPDATA%\Programs\FileManagerFm"),
        "{copied}"
    );
    let user = std::env::var("USERNAME").unwrap().to_lowercase();
    assert!(!copied.to_lowercase().contains(&user), "{copied}");
    let docs = folder.clone();
    app.main.update(&mut app.cx, |m, _| m.program_dir = docs);
    app.click("about-licenses");
    assert_eq!(
        opened(&app),
        [folder.join("docs").join("THIRD-PARTY-LICENSES.html")]
    );
    app.keys("escape");
    assert!(!app.has("dialog"));
}

#[gpui_kit::test]
fn f1_does_nothing_over_a_dialog(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    installed(&mut app, "help-dialog");
    app.click("help-button");
    app.click("關於");
    app.keys("f1");
    assert!(opened(&app).is_empty());
}
