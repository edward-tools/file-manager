//! PDF、Office、網頁預覽的畫面行為（內容是示範後端給的；真的解析見 `preview_worker.rs`）。

use super::*;

const FOLDER: &str = r"D:\預覽示範";

fn show(app: &mut App, name: &str) {
    app.click_item(name, ClickOptions::new());
    if !app.read(|m| m.preview_open) {
        app.keys("space");
    }
    app.settle();
}

fn page(app: &mut App) -> (u32, u32) {
    app.read(|m| {
        let doc = m.preview.as_ref().unwrap().doc.as_ref().unwrap();
        (doc.page, doc.pages)
    })
}

fn kind_of_body(app: &mut App) -> &'static str {
    app.read(|m| match &m.preview.as_ref().unwrap().body {
        PreviewBody::Loading => "loading",
        PreviewBody::Lines { .. } => "lines",
        PreviewBody::Markdown(_) => "blocks",
        PreviewBody::Table(_) => "table",
        PreviewBody::Image(_) => "image",
        PreviewBody::Page(_) => "page",
        PreviewBody::Info(_) => "info",
        PreviewBody::Drive => "drive",
    })
}

fn info(app: &mut App) -> String {
    app.read(|m| match &m.preview.as_ref().unwrap().body {
        PreviewBody::Info(text) => text.to_string(),
        other => panic!(
            "應該是說明文字：{}",
            match other {
                PreviewBody::Loading => "loading",
                PreviewBody::Page(_) => "page",
                PreviewBody::Lines { .. } => "lines",
                _ => "其他",
            }
        ),
    })
}

fn note(app: &mut App) -> String {
    app.read(|m| {
        let note = m.preview.as_ref().unwrap().note.clone();
        note.map(|n| n.to_string()).unwrap_or_default()
    })
}

#[gpui_kit::test]
fn pdf_and_slides_turn_pages(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    show(&mut app, "說明書.pdf");
    assert_eq!(kind_of_body(&mut app), "page");
    assert_eq!(page(&mut app), (0, 3));
    app.click("preview-next");
    app.click("preview-next");
    // 到底了再按也不會超過。
    app.click("preview-next");
    assert_eq!(page(&mut app), (2, 3));
    app.click("preview-previous");
    assert_eq!(page(&mut app), (1, 3));
    show(&mut app, "簡報.pptx");
    assert_eq!(kind_of_body(&mut app), "blocks");
    app.click("preview-next");
    assert_eq!(page(&mut app), (1, 2));
}

#[gpui_kit::test]
fn sheets_switch_and_word_says_layout_differs(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    show(&mut app, "表格.xlsx");
    assert_eq!(kind_of_body(&mut app), "table");
    // 捲下去之後換工作表要回到最上面。
    let offset = |app: &mut App| {
        app.read(|m| {
            let scroll = &m.preview.as_ref().unwrap().scroll;
            scroll.0.borrow().base_handle.offset()
        })
    };
    app.read(|m| {
        let scroll = &m.preview.as_ref().unwrap().scroll;
        let down = gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-100.));
        scroll.0.borrow().base_handle.set_offset(down);
    });
    let before = offset(&mut app);
    app.click("preview-sheet-1");
    assert_eq!(page(&mut app), (1, 2));
    assert_ne!(offset(&mut app), before);
    show(&mut app, "報告.docx");
    assert_eq!(kind_of_body(&mut app), "blocks");
    assert!(note(&mut app).contains("版面以 Word 為準"));
}

#[gpui_kit::test]
fn web_page_and_source_and_fallback(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    show(&mut app, "網頁.html");
    assert_eq!(kind_of_body(&mut app), "page");
    app.click("preview-source");
    assert_eq!(kind_of_body(&mut app), "lines");
    app.click("preview-web");
    assert_eq!(kind_of_body(&mut app), "page");
    // 畫不出來就直接看原始碼。
    show(&mut app, "壞網頁.html");
    assert_eq!(kind_of_body(&mut app), "lines");
    assert!(note(&mut app).contains("畫不出來"));
    // 更新後的舊視窗：不是原始碼，是請重新開啟。
    show(&mut app, "新版網頁.html");
    assert_eq!(info(&mut app), "請重新開啟檔案總管");
}

#[gpui_kit::test]
fn widening_the_pane_keeps_the_web_page(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    let resize = |app: &mut App, width: f32| {
        app.cx
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
        app.settle();
    };
    resize(&mut app, 1000.);
    show(&mut app, "網頁.html");
    app.click("preview-source");
    assert_eq!(kind_of_body(&mut app), "lines");
    app.click("preview-web");
    resize(&mut app, 1500.);
    assert_eq!(kind_of_body(&mut app), "page");
}

#[gpui_kit::test]
fn a_file_that_is_not_what_its_name_says(cx: &mut TestAppContext) {
    use fm_core::preview::{Actual, TextLayout};
    let mut app = open(cx, FOLDER);
    // .doc 裡面是網頁：照網頁畫，可以看原始碼再切回來。
    *app.fake.disguise.lock().unwrap() = Some(Actual::Web);
    show(&mut app, "舊版.doc");
    assert_eq!(kind_of_body(&mut app), "page");
    assert_eq!(note(&mut app), "這個檔案其實是網頁");
    app.click("preview-source");
    assert_eq!(kind_of_body(&mut app), "lines");
    assert_eq!(note(&mut app), "這個檔案其實是網頁");
    app.click("preview-web");
    assert_eq!(kind_of_body(&mut app), "page");
    // 裡面是 Tab 分隔的文字：照表格。
    *app.fake.disguise.lock().unwrap() = Some(Actual::Text(TextLayout::Tsv));
    show(&mut app, "表格.xlsx");
    assert_eq!(kind_of_body(&mut app), "table");
    assert_eq!(note(&mut app), "");
    assert!(app.read(|m| m.preview.as_ref().unwrap().doc.is_none()));
}

#[gpui_kit::test]
fn password_and_old_formats_say_why(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    show(&mut app, "密碼.pdf");
    assert_eq!(info(&mut app), "這個 PDF 有密碼");
    show(&mut app, "舊版.doc");
    // 舊格式跟 docx 用同一套畫法，不去要系統的縮圖。
    assert_eq!(kind_of_body(&mut app), "blocks");
    assert!(note(&mut app).contains("版面以 Word 為準"));
    let thumbs = app.fake.thumbs.lock().unwrap();
    assert!(!thumbs.iter().any(|(file, _)| file.ends_with("舊版.doc")));
}

#[gpui_kit::test]
fn a_big_network_file_is_loaded_only_when_asked(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    show(&mut app, "網路大檔.pdf");
    assert_eq!(info(&mut app), "檔案在網路上，比較大");
    app.click("preview-load");
    assert_eq!(kind_of_body(&mut app), "page");
    // 按過之後翻頁不再問。
    app.click("preview-next");
    assert_eq!(kind_of_body(&mut app), "page");
    assert_eq!(page(&mut app), (1, 3));
}

#[gpui_kit::test]
fn a_wider_pane_redraws_once_it_stops_changing(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(1000.), gpui_kit::px(700.)));
    show(&mut app, "說明書.pdf");
    let drawn = |app: &mut App| {
        app.read(|m| match &m.preview.as_ref().unwrap().body {
            PreviewBody::Page(image) => image.size(0).width.0,
            _ => 0,
        })
    };
    let narrow = drawn(&mut app);
    assert!(narrow > 0);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(1500.), gpui_kit::px(700.)));
    app.settle();
    // 寬度還在變的時候不重畫。
    assert_eq!(drawn(&mut app), narrow);
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(400));
    app.settle();
    assert!(drawn(&mut app) > narrow);
}
