//! 1.5.1 用起來不順的地方。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DemoDownloads, DemoServers};
use fm_app::main_view::net_work::NetReport;
use fm_app::main_view::quick::QuickKind;
use fm_core::download::ItemState;
use fm_core::fileops::{Report, ReportLine};
use fm_core::ops::{OpEvent, Progress};
use gpui_kit::{ScrollDelta, ScrollEvent, px};

use super::*;

const ACTIONS: &str = r"D:\動作測試";

/// 兩個卡住不做完的複製：第一個做到一半後暫停，第二個在排隊。
fn two_copies(cx: &mut TestAppContext) -> App {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    let into = std::path::Path::new(ACTIONS).join("子資料夾");
    app.submit(into.to_str().unwrap());
    app.keys("ctrl-v");
    app.keys("ctrl-v");
    assert_eq!(app.read(|m| m.files.running.len()), 2);
    app.advance(1_100);
    app.ops.send(
        0,
        OpEvent::Progress(Progress {
            bytes_done: 30,
            bytes_total: 100,
            ..Progress::default()
        }),
    );
    app.ops.send(1, OpEvent::Queued);
    app.settle();
    let key = app.read(|m| m.files.running[0].key);
    app.main
        .update(&mut app.cx, |m, cx| m.pause_job(key, true, cx));
    app.settle();
    app
}

#[gpui_kit::test]
fn a_paused_and_a_queued_copy_are_named_in_the_status_bar(cx: &mut TestAppContext) {
    let mut app = two_copies(cx);
    assert!(app.has("job-line") && app.has("job-queued"));
    let words = app.read(|m| m.job_words()).unwrap();
    let line = words.text;
    assert!(line.starts_with("已暫停：複製"), "{line}");
    assert!(
        line.contains("到 子資料夾") && !line.contains('\\'),
        "{line}"
    );
    assert!(line.ends_with("30%"), "{line}");
    assert_eq!(words.queued, 1);
    assert!(words.full.is_some_and(|full| full.contains(r"D:\")));
}

#[gpui_kit::test]
fn closing_with_everything_waiting_says_so(cx: &mut TestAppContext) {
    let mut app = two_copies(cx);
    assert!(!app.cx.simulate_close());
    app.settle();
    let (said, button) = app.read(|m| m.closing_words());
    assert_eq!(said, "2 個動作還沒做完（1 個暫停、1 個排隊中），要怎麼關？");
    assert_eq!(button, "繼續並做完");
    app.click("close-wait");
    assert!(app.read(|m| m.files.running.iter().all(|r| !r.paused())));
}

#[gpui_kit::test]
fn ctrl_p_finds_the_common_places(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-p");
    app.type_text("下載");
    let main = app.main.clone();
    let items = app.cx.update(|_, cx| main.read(cx).quick_items(cx));
    assert!(
        items
            .iter()
            .any(|i| i.name == "下載" && i.kind == QuickKind::Known),
        "{:?}",
        items.iter().map(|i| &i.name).collect::<Vec<_>>()
    );
}

fn item(n: usize, state: ItemState) -> fm_core::download::Item {
    let mut one = super::downloads::item(state);
    one.id = format!("i{n}");
    one.name = format!("檔案-{n}.zip");
    one
}

struct Panels {
    app: App,
    engine: Arc<DemoDownloads>,
}

/// 下載、暫存籃都有東西的主視窗。
fn panels(cx: &mut TestAppContext, downloads: usize) -> Panels {
    let engine = Arc::new(DemoDownloads::new(true));
    let backend = engine.clone();
    let mut app = open_extra(cx, PROJECT, None, move |_, options| {
        options.downloads = Some(backend);
        options.servers = Some(Arc::new(DemoServers::new(true)));
    });
    let at = app.center("README.md");
    app.press(at, MouseButton::Right, 1);
    app.click("加到暫存籃");
    for n in 0..downloads {
        engine.set(item(n, ItemState::Paused));
    }
    app.main.update(&mut app.cx, |m, cx| {
        m.loads.open = true;
        cx.notify();
    });
    app.settle();
    Panels { app, engine }
}

fn resize(app: &mut App, width: f32, height: f32) {
    app.cx
        .simulate_resize(gpui_kit::size(px(width), px(height)));
    app.settle();
}

#[gpui_kit::test]
fn a_short_window_folds_the_lower_panels_to_one_line_each(cx: &mut TestAppContext) {
    let mut p = panels(cx, 3);
    resize(&mut p.app, 1340., 745.);
    assert!(p.app.has("shelf") && p.app.has("downloads"), "平常高度不收");

    resize(&mut p.app, 900., 480.);
    assert!(p.app.has("panel-line-shelf") && p.app.has("panel-line-downloads"));
    assert!(!p.app.has("shelf") && !p.app.has("downloads"));
    let (status, pane) = p.app.cx.update(|window, _| {
        (
            window.find("show-hidden").bounds(),
            window.find(("pane", 0usize)).bounds(),
        )
    });
    assert!(f32::from(status.origin.y + status.size.height) <= 480.);
    assert!(f32::from(pane.size.height) >= 150., "{pane:?}");

    // 一次展開一個。
    p.app.click("panel-expand-shelf");
    assert!(p.app.has("shelf") && p.app.has("panel-line-downloads"));
    p.app.click("panel-expand-downloads");
    assert!(p.app.has("downloads") && p.app.has("panel-line-shelf"));
}

#[gpui_kit::test]
fn a_running_or_failed_download_opens_by_itself(cx: &mut TestAppContext) {
    let mut p = panels(cx, 3);
    resize(&mut p.app, 900., 480.);
    assert!(p.app.has("panel-line-downloads"));
    p.engine.set(item(0, ItemState::Running));
    p.app.settle();
    assert!(p.app.has("downloads") && p.app.has("panel-line-shelf"));
    // 使用者挑了別的就照他的。
    p.app.click("panel-expand-shelf");
    p.engine.set(item(
        0,
        ItemState::Failed {
            message: "x".into(),
        },
    ));
    p.app.settle();
    assert!(p.app.has("shelf") && p.app.has("panel-line-downloads"));
}

fn wheel(app: &mut App, id: &'static str, down: f32) {
    app.cx.update(|window, cx| {
        let position = window.find(id).bounds().center();
        let event = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-down))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(event.to_platform_input(), cx);
    });
    app.settle();
}

#[gpui_kit::test]
fn a_long_download_list_only_draws_what_is_seen_and_still_scrolls(cx: &mut TestAppContext) {
    let mut p = panels(cx, 500);
    resize(&mut p.app, 1340., 745.);
    assert!(p.app.has("dl-resume-0"));
    // 面板只佔一小塊，不會照 500 筆的總高撐開。
    let panel = p
        .app
        .cx
        .update(|window, _| window.find("downloads").bounds());
    assert!(f32::from(panel.size.height) <= 210. + 60., "{panel:?}");
    assert!(!p.app.has("dl-resume-100"), "看不到的不畫");
    for _ in 0..40 {
        wheel(&mut p.app, "dl-list", 200.);
    }
    assert!(!p.app.has("dl-resume-0"));
    let seen = (100..500).any(|n| {
        let id = gpui_kit::SharedString::from(format!("dl-resume-{n}"));
        p.app.cx.update(|window, _| window.try_find(id).is_some())
    });
    assert!(seen, "滾輪捲得下去");
}

#[gpui_kit::test]
fn the_download_advanced_part_scrolls_with_the_wheel(cx: &mut TestAppContext) {
    let mut p = panels(cx, 0);
    resize(&mut p.app, 900., 480.);
    p.app
        .main
        .update_in(&mut p.app.cx, |m, window, cx| m.new_download(window, cx));
    p.app.settle();
    p.app.click("dl-advanced");
    let top = |app: &mut App| {
        app.read(|m| match &m.files.dialog {
            Some(fm_app::main_view::Dialog::Download(form)) => f32::from(form.scroll.offset().y),
            _ => panic!("下載視窗沒打開"),
        })
    };
    assert_eq!(top(&mut p.app), 0.);
    wheel(&mut p.app, "dl-advanced-body", 120.);
    assert!(top(&mut p.app) < 0., "滾輪沒有捲動");
}

#[gpui_kit::test]
fn many_transfer_errors_scroll_instead_of_pushing_the_status_bar_out(cx: &mut TestAppContext) {
    let mut p = panels(cx, 0);
    p.app.main.update(&mut p.app.cx, |m, cx| {
        for n in 0..4 {
            m.net.reports.push(NetReport {
                report: Report {
                    title: format!("沒有全部完成 {n}"),
                    lines: (0..3)
                        .map(|i| ReportLine {
                            path: format!("{i}.txt").into(),
                            text: "連線中斷".into(),
                            uncertain: false,
                        })
                        .collect(),
                },
                again: None,
            });
        }
        cx.notify();
    });
    p.app.settle();
    resize(&mut p.app, 900., 480.);
    let (status, pane, last) = p.app.cx.update(|window, _| {
        (
            window.find("show-hidden").bounds(),
            window.find(("pane", 0usize)).bounds(),
            window.find("transfer-errors").bounds(),
        )
    });
    assert!(
        f32::from(status.origin.y + status.size.height) <= 480.,
        "{status:?}"
    );
    // 下方面板最多占一半，檔案清單還在。
    assert!(f32::from(pane.size.height) >= 120., "{pane:?}");
    assert!(
        last.origin.y + last.size.height <= status.origin.y,
        "{last:?}"
    );
    // 捲得到最後一筆。
    let shown = |app: &mut App| {
        app.cx.update(|window, _| {
            let area = window.find("transfer-errors").bounds();
            let close = window.find(("net-report-close", 3usize)).bounds();
            close.origin.y >= area.origin.y
                && close.origin.y + close.size.height <= area.origin.y + area.size.height
        })
    };
    assert!(!shown(&mut p.app));
    wheel(&mut p.app, "transfer-errors", 2000.);
    assert!(shown(&mut p.app));
}
