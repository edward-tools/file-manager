//! 網址列自動完成與麵包屑箭頭。

use super::*;

impl App {
    fn popup(&mut self) -> Vec<String> {
        self.read(|m| {
            m.popup
                .as_ref()
                .map(|p| p.items.iter().map(|i| i.label.to_string()).collect())
                .unwrap_or_default()
        })
    }

    fn popup_note(&mut self) -> String {
        self.read(|m| {
            let note = m.popup.as_ref().and_then(|p| p.note.clone());
            note.unwrap_or_default().to_string()
        })
    }

    fn address_text(&mut self) -> String {
        self.main
            .read_with(&self.cx, |m, cx| m.address.read(cx).value().to_string())
    }

    fn click_at(&mut self, id: (&'static str, usize)) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.settle();
    }
}

#[gpui_kit::test]
fn typing_a_path_lists_matching_folders_for_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    // 剛開時框裡是目前位置，不跳清單。
    assert!(app.popup().is_empty());
    app.type_text(r"D:\專案\網站\t");
    assert_eq!(
        app.popup(),
        [
            r"D:\專案\網站\target",
            r"D:\專案\網站\third_party",
            r"D:\專案\網站\tools",
        ]
    );
    app.keys("down down");
    assert_eq!(app.address_text(), r"D:\專案\網站\third_party");
    app.keys("up");
    assert_eq!(app.address_text(), r"D:\專案\網站\target");
    // Esc 先收清單，打字框還在；再按一次才離開。
    app.keys("escape");
    assert!(app.popup().is_empty());
    assert!(app.read(|m| m.address_editing));
    app.keys("escape");
    assert!(!app.read(|m| m.address_editing));
    assert_eq!(app.location(), PROJECT);

    app.keys("ctrl-l");
    app.type_text(r"D:\專");
    assert_eq!(app.popup(), [r"D:\專案"]);
    app.keys("down enter");
    assert_eq!(app.location(), r"D:\專案");
    assert!(app.popup().is_empty());
}

#[gpui_kit::test]
fn enter_without_a_pick_goes_to_what_was_typed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    app.type_text(r"D:\專案");
    app.keys("enter");
    assert_eq!(app.location(), r"D:\專案");
}

#[gpui_kit::test]
fn a_suggestion_can_be_clicked_and_a_slow_folder_does_not_block(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    app.type_text(r"D:\專案\網站\sp");
    assert_eq!(app.popup(), [r"D:\專案\網站\spec"]);
    app.click_at(("popup-row", 0));
    assert_eq!(app.location(), r"D:\專案\網站\spec");

    // 一直不回的位置：清單寫讀取中，照樣可以繼續打字與離開。
    let slow = PathBuf::from(r"\\192.0.2.1\share");
    app.fake.hold.lock().unwrap().insert(slow.clone());
    app.keys("ctrl-l");
    app.type_text(r"\\192.0.2.1\share\a");
    assert!(app.popup().is_empty());
    assert_eq!(app.popup_note(), "讀取中…");
    let _ = app.fake.sender().try_send(ListEvent::Slow);
    app.settle();
    assert_eq!(app.popup_note(), "等待回應…");
    app.keys("escape escape");
    assert!(!app.read(|m| m.address_editing));
    assert_eq!(app.location(), r"D:\專案\網站\spec");
}

#[gpui_kit::test]
fn remote_addresses_say_there_is_no_completion(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    app.type_text("sftp://192.0.2.1/a");
    assert!(app.popup_note().contains("不支援自動完成"));
}

#[gpui_kit::test]
fn the_crumb_arrow_switches_to_a_sibling(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    // 麵包屑：本機、D:、專案、網站；專案後面的箭頭。
    app.click_at(("chevron", 2));
    assert_eq!(app.popup(), ["photo-tools", "website", "網站"]);
    assert!(app.read(|m| m.popup.as_ref().unwrap().items[2].current));
    app.keys("down enter");
    assert_eq!(app.location(), r"D:\專案\photo-tools");
    app.click_at(("chevron", 1));
    assert!(app.popup().contains(&"專案".to_owned()));
    app.keys("escape");
    assert!(app.popup().is_empty());
}

#[gpui_kit::test]
fn the_arrow_after_the_dots_still_lists_siblings(cx: &mut TestAppContext) {
    let deep = r"D:\專案\網站\一個名字很長的資料夾\另一個也很長的資料夾\再一個名字很長的資料夾\目前所在的資料夾";
    let mut app = open(cx, deep);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(560.), gpui_kit::px(700.)));
    app.settle();
    // 找「…」後面那一格：它前面那個箭頭列的是它的同層。
    let (hidden, arrow) = app.cx.update(|window, _| {
        let shown = |i: usize| window.try_find(("crumb", i)).is_some();
        let gap = (1..7).find(|&i| !shown(i));
        let after = gap.and_then(|gap| (gap..8).find(|&i| shown(i)));
        (gap, after.map(|i| i - 1))
    });
    assert!(hidden.is_some(), "這個寬度要有收起來的層才測得到");
    app.click_at(("chevron", arrow.unwrap()));
    assert!(app.read(|m| m.popup.is_some()));
}
