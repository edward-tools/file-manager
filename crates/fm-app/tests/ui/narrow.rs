//! 窄視窗：狀態列與工具列的按鈕要完整、點得到。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DemoDownloads, DemoRemote};
use fm_app::theme::{CARD_GAP, STATUS_HEIGHT};
use fm_core::download::Downloads;
use fm_core::remote::Remote;
use fm_core::search::Search;
use fm_core::tools::Tools;

use super::*;

/// AI 連線、下載、搜尋、Git 都接上。
fn crowded(cx: &mut TestAppContext) -> App {
    let mut app = open_extra(cx, PROJECT, None, |demo, options| {
        options.tools = Some(Arc::new(demo.tools()) as Arc<dyn Tools>);
        options.search = Some(Arc::new(demo.search()) as Arc<dyn Search>);
        options.remote = Some(Arc::new(DemoRemote::new(true)) as Arc<dyn Remote>);
        options.downloads = Some(Arc::new(DemoDownloads::new(true)) as Arc<dyn Downloads>);
    });
    app.main
        .update(&mut app.cx, |m, cx| m.set_ai_enabled(true, cx));
    app.settle();
    app
}

fn resize(app: &mut App, width: f32) {
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
    app.settle();
    app.settle();
}

/// `id` 整個在 `left..right` 之內，而且沒有被壓扁。
fn inside(app: &mut App, id: &str, left: f32, right: f32) -> gpui_kit::Bounds<Pixels> {
    let owned = id.to_owned();
    let bounds = app.cx.update(|window, _| window.find(owned).bounds());
    let (x, w) = (f32::from(bounds.origin.x), f32::from(bounds.size.width));
    assert!(
        w >= 18. && x >= left - 0.5 && x + w <= right + 0.5,
        "{id}：{x}..{}，可用範圍 {left}..{right}",
        x + w
    );
    bounds
}

const VIEWS: [&str; 3] = ["view-details", "view-compact", "view-thumbs"];
const SIZES: [&str; 3] = ["小", "中", "大"];

fn check_status_bar(app: &mut App, width: f32, extra: &[&str]) {
    // 側欄在 1000 以下是 180；右邊留卡片間距與框線。
    let (left, right) = (180., width - CARD_GAP - 1.);
    let mut ids: Vec<&str> = VIEWS.to_vec();
    ids.extend(SIZES);
    ids.extend(extra);
    for id in ids {
        let bounds = inside(app, id, left, right);
        let top = f32::from(bounds.origin.y);
        assert!(
            top >= 700. - CARD_GAP - STATUS_HEIGHT - 1.,
            "寬 {width}：{id} 不在狀態列那一排（y={top}）"
        );
    }
}

#[gpui_kit::test]
fn the_view_switch_stays_whole_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut app = crowded(cx);
    app.click("view-thumbs");
    for width in [560., 600., 650., 699., 700., 780.] {
        resize(&mut app, width);
        assert!(app.has("git-status"), "寬 {width}：要有 Git 狀態");
        check_status_bar(&mut app, width, &["ai-status"]);
    }
    resize(&mut app, 560.);
    app.click("view-details");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Details);
}

#[gpui_kit::test]
fn a_running_job_does_not_push_the_view_switch_out(cx: &mut TestAppContext) {
    let mut app = crowded(cx);
    app.keys("f9");
    app.click("view-thumbs");
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("README.md");
    app.keys("delete");
    app.advance(1_100);
    for width in [560., 640., 699.] {
        resize(&mut app, width);
        check_status_bar(&mut app, width, &["ai-status", "jobs-toggle"]);
        // 進度那一段縮短時，「展開」不可以疊到 AI 按鈕上。
        let job = app
            .cx
            .update(|window, _| window.find("jobs-toggle").bounds());
        let ai = app.cx.update(|window, _| window.find("ai-status").bounds());
        assert!(job.right() <= ai.left(), "寬 {width}：{job:?} {ai:?}");
    }
}

#[gpui_kit::test]
fn free_space_gives_way_before_the_buttons(cx: &mut TestAppContext) {
    let mut app = crowded(cx);
    resize(&mut app, 1100.);
    assert!(app.has("disk-free"), "寬視窗看得到可用空間");
    app.click("view-thumbs");
    resize(&mut app, 560.);
    assert!(!app.has("disk-free"), "放不下就先收起可用空間");
}

#[gpui_kit::test]
fn a_pulled_drive_drops_its_old_free_space(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(app.has("disk-free"));
    app.fake.pulled_drive.store(true, SeqCst);
    app.keys("f5");
    assert!(!app.has("disk-free"), "磁碟不見了，狀態列不再顯示舊數字");
}

#[gpui_kit::test]
fn toolbar_buttons_are_not_cut_off(cx: &mut TestAppContext) {
    let mut app = crowded(cx);
    for width in [560., 599., 600., 640., 699., 700., 790., 850.] {
        resize(&mut app, width);
        let left = if width < 700. { 0. } else { 180. };
        for id in [
            "back",
            "forward",
            "up",
            "refresh",
            "new-folder",
            "undo",
            "pin",
            "scope-menu",
            "dual",
            "downloads-button",
            "ai-button",
            "help-button",
        ] {
            inside(&mut app, id, left, width);
        }
    }
}

#[gpui_kit::test]
fn a_tight_toolbar_folds_the_scopes_into_one_list(cx: &mut TestAppContext) {
    let mut app = crowded(cx);
    resize(&mut app, 1100.);
    assert!(app.has("scope-menu") && !app.has("scope-folder"));
    app.click("scope-menu");
    let listed = app.read(|m| {
        let popup = m.popup.as_ref().unwrap();
        popup
            .items
            .iter()
            .map(|i| i.label.to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(listed, ["這個資料夾", "含子資料夾", "檔案內容", "整台電腦"]);
    app.keys("down enter");
    let scope = app.read(|m| m.search_scope(m.ws.pane().id));
    assert_eq!(scope, fm_app::main_view::search::SearchScope::Under);
    resize(&mut app, 1800.);
    assert!(app.has("scope-folder") && !app.has("scope-menu"));
}
