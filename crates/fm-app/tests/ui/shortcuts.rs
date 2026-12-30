//! 指向資料夾的捷徑在 FM 裡打開。

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::*;

const DESKTOP: &str = r"C:\Users\demo\Desktop";

#[gpui_kit::test]
fn a_folder_shortcut_opens_here_by_enter_or_double_click(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    assert_eq!(app.location(), PROJECT);
    assert!(app.fake.demo.opened.lock().unwrap().is_empty());
    app.keys("alt-left");
    assert_eq!(app.location(), DESKTOP);
    let at = app.center("專案捷徑.lnk");
    app.press(at, MouseButton::Left, 1);
    app.press(at, MouseButton::Left, 2);
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn a_folder_shortcut_opens_in_a_new_tab(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    let tabs = |app: &mut App| app.read(|m| m.ws.tabs().len());
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("ctrl-enter");
    assert_eq!(tabs(&mut app), 2);
    assert_eq!(app.location(), DESKTOP);
    let at = app.center("專案捷徑.lnk");
    app.press(at, MouseButton::Middle, 1);
    assert_eq!(tabs(&mut app), 3);
}

#[gpui_kit::test]
fn a_missing_target_is_explained_and_other_shortcuts_are_left_to_windows(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    for keys in ["enter", "ctrl-enter"] {
        app.keys(keys);
        assert_eq!(app.notice(), r"捷徑指向的資料夾找不到了：D:\已經搬走的照片");
        assert_eq!(app.location(), DESKTOP);
        assert_eq!(app.read(|m| m.ws.tabs().len()), 1);
    }
    assert!(app.fake.demo.opened.lock().unwrap().is_empty());
    app.click_item("捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 1);
    assert_eq!(app.location(), DESKTOP);
}

fn advance(app: &mut App, millis: u64) {
    app.cx
        .background_executor
        .advance_clock(Duration::from_millis(millis));
    app.settle();
}

fn tabs(app: &mut App) -> usize {
    app.read(|m| m.ws.tabs().len())
}

#[gpui_kit::test]
fn a_moved_target_is_followed(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    *app.fake.moved_to.lock().unwrap() = Some(PROJECT.into());
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    app.keys("ctrl-enter");
    assert_eq!((tabs(&mut app), app.location()), (2, DESKTOP.to_owned()));
    app.keys("enter");
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.notice(), "");
}

#[gpui_kit::test]
fn a_slow_shortcut_says_what_it_waits_for_and_gives_up(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.fake.hold_shortcuts.store(true, Ordering::SeqCst);
    // 讀捷徑就很慢。
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    advance(&mut app, 600);
    assert!(app.notice().contains("等待回應"), "{}", app.notice());
    app.keys("down");
    assert_eq!(app.selected(), 1);
    // 不知道是什麼：Enter 逾時照原本交給 Windows。
    advance(&mut app, 10_000);
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 1);
    assert_eq!(app.notice(), "");
    // Ctrl+Enter 逾時說明原因。
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("ctrl-enter");
    advance(&mut app, 10_600);
    assert_eq!(app.notice(), "開不了「專案捷徑.lnk」：超過時間沒有回應");
    assert_eq!(tabs(&mut app), 1);
    // 追搬走的目標很慢。
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    let answer = app.fake.held_targets.lock().unwrap().pop().unwrap();
    let gone = PathBuf::from(r"D:\已經搬走的照片");
    answer.try_send(Ok(Some((gone, Some(true))))).unwrap();
    app.settle();
    advance(&mut app, 600);
    assert_eq!(app.notice(), r"等待回應：D:\已經搬走的照片");
    advance(&mut app, 10_000);
    assert_eq!(app.notice(), "開不了「舊照片捷徑.lnk」：超過時間沒有回應");
    assert_eq!(app.location(), DESKTOP);
}

#[gpui_kit::test]
fn a_late_shortcut_result_leaves_other_tabs_and_messages_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.fake.hold_shortcuts.store(true, Ordering::SeqCst);
    let target = |app: &mut App, path: &str| {
        let sender = app.fake.held_targets.lock().unwrap().pop().unwrap();
        sender
            .try_send(Ok(Some((path.into(), Some(true)))))
            .unwrap();
        app.settle();
    };
    let say = |app: &mut App| {
        app.main
            .update(&mut app.cx, |m, _| m.notice = Some("別的訊息".into()));
    };
    // 追搬走的目標途中切了分頁。
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    target(&mut app, r"D:\已經搬走的照片");
    app.keys("ctrl-t");
    let here = app.location();
    say(&mut app);
    advance(&mut app, 11_000);
    assert_eq!(
        (app.location(), app.notice()),
        (here, "別的訊息".to_owned())
    );
    // 讀捷徑途中切了分頁：之後才找到目標不見，也不追。
    app.keys("ctrl-w");
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    app.keys("enter ctrl-t");
    say(&mut app);
    target(&mut app, r"D:\已經搬走的照片");
    assert_eq!(app.notice(), "別的訊息");
    // 先列列看目標途中切了分頁，之後回報不存在：不追、不帶走新分頁。
    app.fake.hold_shortcuts.store(false, Ordering::SeqCst);
    *app.fake.moved_to.lock().unwrap() = Some(PROJECT.into());
    app.fake
        .hold
        .lock()
        .unwrap()
        .insert(r"D:\已經搬走的照片".into());
    app.keys("ctrl-w");
    app.click_item("舊照片捷徑.lnk", ClickOptions::new());
    app.keys("enter");
    app.keys("ctrl-t");
    let here = app.location();
    say(&mut app);
    app.fake
        .sender()
        .try_send(ListEvent::Failed(FmError {
            kind: ErrorKind::NotFound,
            message: "找不到路徑".into(),
            code: Some(3),
        }))
        .unwrap();
    app.settle();
    assert_eq!(
        (app.location(), app.notice()),
        (here, "別的訊息".to_owned())
    );
    app.fake.hold_shortcuts.store(true, Ordering::SeqCst);
    // 在原分頁去了別的地方。
    app.keys("ctrl-w");
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("enter backspace");
    let here = app.location();
    target(&mut app, PROJECT);
    assert_eq!(app.location(), here);
}

#[gpui_kit::test]
fn switching_tabs_still_opens_a_file_but_does_not_move_a_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.fake.hold_shortcuts.store(true, Ordering::SeqCst);
    let answer = |app: &mut App, target: Option<(PathBuf, Option<bool>)>| {
        let sender = app.fake.held_targets.lock().unwrap().pop().unwrap();
        sender.try_send(Ok(target)).unwrap();
        app.settle();
    };
    app.click_item("捷徑.lnk", ClickOptions::new());
    app.keys("enter ctrl-t backspace");
    answer(&mut app, Some((r"D:\程式.exe".into(), Some(false))));
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 1);
    app.keys("ctrl-w");
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("enter ctrl-t backspace");
    let here = app.location();
    answer(&mut app, Some((PROJECT.into(), Some(true))));
    assert_eq!(app.location(), here);
}

#[gpui_kit::test]
fn an_unreachable_target_does_not_leave_a_dead_tab(cx: &mut TestAppContext) {
    let mut app = open(cx, DESKTOP);
    app.fake.fail_once.lock().unwrap().insert(PROJECT.into());
    app.click_item("專案捷徑.lnk", ClickOptions::new());
    app.keys("ctrl-enter");
    assert_eq!(tabs(&mut app), 1);
    assert!(app.notice().starts_with("開不了"), "{}", app.notice());
    app.fake.fail_once.lock().unwrap().insert(PROJECT.into());
    let at = app.center("專案捷徑.lnk");
    app.press(at, MouseButton::Middle, 1);
    assert_eq!(tabs(&mut app), 1);
}
