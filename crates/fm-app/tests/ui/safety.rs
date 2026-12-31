//! 名稱旁的安全小標與捷徑預覽的提醒。

use fm_core::risky::ShortcutWarning;

use super::*;

const FOLDER: &str = r"D:\安全示範";

/// 這個名稱那一列有哪些小標。
fn marks(app: &mut App, name: &str) -> Vec<&'static str> {
    let row = app.row(name);
    let pane = app.read(|m| m.active_id());
    ["program", "shortcut", "hidden"]
        .into_iter()
        .filter(|kind| app.has(&format!("mark-{kind}-{pane}-{row}")))
        .collect()
}

#[gpui_kit::test]
fn disguised_names_are_marked_in_every_view(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    for view in [
        ViewMode::Details,
        ViewMode::Compact,
        ViewMode::List,
        ViewMode::Thumbnails,
    ] {
        app.main.update(&mut app.cx, |m, cx| m.set_view(view, cx));
        app.settle();
        assert_eq!(marks(&mut app, "發票.pdf.exe"), ["program"], "{view:?}");
        let spaced = "照片.jpg          .scr";
        assert_eq!(marks(&mut app, spaced), ["program"], "{view:?}");
        assert_eq!(marks(&mut app, "報告.doc.lnk"), ["shortcut"], "{view:?}");
        let reversed = "合約\u{202e}fdp.exe";
        assert_eq!(marks(&mut app, reversed), ["hidden"], "{view:?}");
        for plain in ["setup.exe", "報告.docx", "可疑捷徑.lnk"] {
            assert!(marks(&mut app, plain).is_empty(), "{view:?} {plain}");
        }
    }
    // 畫面換成代號，實際的名稱不變。
    app.click_item("合約\u{202e}fdp.exe", ClickOptions::new());
    assert_eq!(app.selected_names(), ["合約\u{202e}fdp.exe"]);
}

/// 選到這個捷徑並看預覽：（在別台電腦、注意事項、列出來的字）。
fn preview_of(app: &mut App, name: &str) -> (bool, Vec<ShortcutWarning>, String) {
    app.click_item(name, ClickOptions::new());
    if !app.read(|m| m.preview_open) {
        app.keys("space");
    }
    app.advance(200);
    app.read(|m| {
        let preview = m.preview.as_ref().unwrap();
        let notes = preview.shortcut.as_ref().unwrap();
        let PreviewBody::Lines { lines, .. } = &preview.body else {
            panic!("應該列出目標與參數");
        };
        let text: String = lines.iter().map(|l| l.text.as_str()).collect();
        (notes.elsewhere, notes.warnings.clone(), text)
    })
}

#[gpui_kit::test]
fn a_shortcut_preview_shows_its_command(cx: &mut TestAppContext) {
    let mut app = open(cx, FOLDER);
    let (elsewhere, found, text) = preview_of(&mut app, "可疑捷徑.lnk");
    assert!(!elsewhere);
    assert_eq!(
        found,
        [ShortcutWarning::RunsCommand, ShortcutWarning::ManyBlanks]
    );
    assert!(text.contains("powershell.exe"), "{text}");
    assert!(text.contains("Write-Output demo"), "{text}");
    assert!(app.has("preview-shortcut"));
    assert!(!app.has("preview-elsewhere"));
    // 公司共用捷徑指到伺服器：只說在別台電腦。
    let (elsewhere, found, _) = preview_of(&mut app, "公司共用.lnk");
    assert!(elsewhere && found.is_empty());
    assert!(app.has("preview-elsewhere"));
}
