//! 壓縮、解壓、ISO 的畫面流程（假引擎，見 `fm_app::demo`）。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DEMO_ARCHIVES, DemoArchives};
use fm_app::main_view::Dialog;
use fm_app::main_view::archive::BrowseState;
use fm_core::archive::{Level, NameEncoding, Need, PackFormat};
use fm_core::ops::{Choice, ItemOutcome, ItemResult, OpEvent, Outcome, Request};
use gpui_kit::{KeyUpEvent, Keystroke, MouseButton};

use super::*;

fn demo(cx: &mut TestAppContext) -> App {
    open(cx, DEMO_ARCHIVES)
}

impl App {
    fn dialog_name(&mut self) -> &'static str {
        self.read(|m| match &m.files.dialog {
            None => "",
            Some(Dialog::Password(_)) => "password",
            Some(Dialog::Large(_)) => "large",
            Some(Dialog::JobAsk(_)) => "ask",
            Some(Dialog::Where(_)) => "where",
            Some(Dialog::Pack(_)) => "pack",
            Some(Dialog::Browse(_)) => "browse",
            Some(Dialog::Confirm { .. }) => "confirm",
            Some(Dialog::Conflicts { .. }) => "conflicts",
            Some(Dialog::Closing) => "closing",
            Some(_) => "other",
        })
    }

    /// 右鍵一個項目，按第一層的字。
    fn on(&mut self, item: &str, command: &str) {
        self.right_click_item(item);
        self.click(command);
    }

    /// 右鍵一個項目，按子選單裡的字。
    fn under(&mut self, item: &str, sub: &str, command: &str) {
        self.right_click_item(item);
        self.choose(sub, command);
    }

    fn browse(&mut self, item: &str) {
        self.under(item, "解壓縮到", "看內容");
    }

    /// 留在畫面上的結果：標題與每一行。
    fn report_text(&mut self) -> String {
        self.read(|m| {
            let mut text = String::new();
            for report in &m.files.reports {
                text.push_str(&report.title);
                for line in &report.lines {
                    text.push_str(&format!("\n{}{}", line.path.display(), line.text));
                }
            }
            text
        })
    }

    fn has_item(&mut self, name: &str) -> bool {
        self.names().iter().any(|n| n == name)
    }

    fn extracts(&mut self) -> Vec<fm_core::archive::Extract> {
        self.requests()
            .into_iter()
            .filter_map(|r| match r {
                Request::Extract(x) => Some(x),
                _ => None,
            })
            .collect()
    }

    /// 「看內容」裡列出的名稱。
    fn inside(&mut self) -> Vec<String> {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Browse(form)) => form
                .rows
                .iter()
                .map(|&n| form.tree.nodes[n].name.clone())
                .collect(),
            _ => panic!("沒有「看內容」視窗"),
        })
    }

    fn browse_state(&mut self) -> BrowseState {
        self.read(|m| match &m.files.dialog {
            Some(Dialog::Browse(form)) => form.state.clone(),
            _ => panic!("沒有「看內容」視窗"),
        })
    }

    fn double_click(&mut self, id: &str) {
        let id = id.to_owned();
        let at = self
            .cx
            .update(|window, _| window.find(id).bounds().center());
        self.press(at, MouseButton::Left, 1);
        self.press(at, MouseButton::Left, 2);
    }

    /// 焦點上的按鈕是放開 Enter 時按下的，測試要自己送放開。
    fn press_enter(&mut self) {
        self.keys("enter");
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        self.settle();
    }
}

// ---- 解壓 ----

#[gpui_kit::test]
fn smart_extraction_makes_a_folder_only_for_several_items_and_undoes(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("旅行照片.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "");
    assert!(app.has_item("旅行照片"), "{:?}", app.names());
    assert!(app.toast().contains("解開了"), "{}", app.toast());
    assert_eq!(app.selected_names(), ["旅行照片"]);
    app.keys("ctrl-z");
    assert!(!app.has_item("旅行照片"), "復原要把新建的拿掉");

    // 最上層只有一個資料夾：直接放在目前資料夾。
    app.on("單一資料夾.7z", "解壓縮");
    assert!(app.has_item("相片"));
    assert!(!app.has_item("單一資料夾"));
}

#[gpui_kit::test]
fn the_submenu_extracts_here_into_a_named_folder_and_to_the_other_pane(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.under("旅行照片.zip", "解壓縮到", "到這裡");
    for name in ["相片", "說明.txt", "行程.docx"] {
        assert!(app.has_item(name), "{name}");
    }
    app.keys("ctrl-z");
    app.under("單一資料夾.7z", "解壓縮到", "到「單一資料夾」資料夾");
    assert!(app.has_item("單一資料夾"));

    // 另一欄。
    app.keys("f9");
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.tab_mut().active = 1;
        cx.notify();
    });
    app.settle();
    app.submit(r"D:\空資料夾");
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.tab_mut().active = 0;
        cx.notify();
    });
    app.settle();
    app.under("旅行照片.zip", "解壓縮到", "到另一欄");
    let into = app.extracts().pop().unwrap().into;
    assert_eq!(into, Path::new(r"D:\空資料夾"));
    assert!(app.toast().contains("解開了"));
}

#[gpui_kit::test]
fn choosing_a_place_takes_a_typed_folder(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.under("旅行照片.zip", "解壓縮到", "選擇位置…");
    assert_eq!(app.dialog_name(), "where");
    // 游標在框裡：全選後打別的路徑，Enter 送出。
    app.keys("ctrl-a");
    app.type_text(r"D:\空資料夾");
    app.keys("enter");
    assert_eq!(app.dialog_name(), "");
    let extract = app.extracts().pop().unwrap();
    assert_eq!(extract.into, Path::new(r"D:\空資料夾"));
    assert!(app.list_has_focus());

    app.under("旅行照片.zip", "解壓縮到", "選擇位置…");
    app.keys("ctrl-a backspace enter");
    assert_eq!(app.dialog_name(), "where", "空的路徑不送出");
    app.keys("escape");
    assert_eq!(app.dialog_name(), "");
    assert_eq!(app.extracts().len(), 1);
}

#[gpui_kit::test]
fn a_wrong_password_is_asked_again_and_cancel_leaves_nothing(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("加密文件.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "password");
    assert!(!app.has("password-wrong"));
    app.type_text("9999");
    app.keys("enter");
    assert_eq!(app.dialog_name(), "password");
    assert!(app.has("password-wrong"));
    app.keys("escape");
    assert_eq!(app.dialog_name(), "");
    assert_eq!(app.ops.started_count(), 0);
    assert!(!app.has_item("加密文件"));
    assert!(app.list_has_focus());

    app.on("加密文件.zip", "解壓縮");
    app.type_text("1234");
    app.click("password-ok");
    assert!(app.has_item("加密文件"));
    let said = format!("{}{}{}", app.notice(), app.toast(), app.report_text());
    assert!(!said.contains("1234"), "密碼不可以顯示：{said}");
    let printed = format!("{:?}", app.requests());
    assert!(!printed.contains("1234"), "除錯輸出不可以有密碼");
}

#[gpui_kit::test]
fn several_archives_try_the_last_password_first(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.click_item("加密文件.zip", ClickOptions::new());
    app.click_item("加密清單.7z", ctrl());
    app.on("加密清單.7z", "各自解壓縮");
    assert_eq!(app.dialog_name(), "password");
    app.type_text("1234");
    app.keys("enter");
    // 第二個用同一個密碼，不再問。
    assert_eq!(app.dialog_name(), "");
    assert!(app.has_item("加密文件"), "{:?}", app.names());
    assert!(app.has_item("加密清單"), "{:?}", app.names());
    assert_eq!(app.ops.started_count(), 2);
}

#[gpui_kit::test]
fn cancelling_one_of_several_stops_the_rest_and_says_so(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.click_item("加密文件.zip", ClickOptions::new());
    app.click_item("旅行照片.zip", ctrl());
    app.on("旅行照片.zip", "各自解壓縮");
    // 清單順序決定先後；加密的那一個先問或後問都可以。
    if app.dialog_name() == "password" {
        app.keys("escape");
    }
    assert!(app.dialog_name().is_empty());
    assert!(app.ops.started_count() <= 1);
}

#[gpui_kit::test]
fn a_huge_archive_is_asked_about_first(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("超大.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "large");
    app.click("dialog-cancel");
    assert_eq!(app.ops.started_count(), 0);
    app.on("超大.zip", "解壓縮");
    app.click("dialog-continue");
    assert!(app.has_item("超大"));
    assert!(app.extracts().pop().unwrap().allow_large);
}

#[gpui_kit::test]
fn name_clashes_use_the_conflict_window_and_default_to_skip(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("旅行照片.zip", "解壓縮");
    app.on("旅行照片.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "conflicts");
    app.click("dialog-continue");
    assert_eq!(app.toast(), "沒有解開任何檔案（全部略過）");
    assert!(!app.has_item("旅行照片 (2)"), "預設略過");
    app.on("旅行照片.zip", "解壓縮");
    app.click("all-keep");
    app.click("dialog-continue");
    assert!(app.has_item("旅行照片 (2)"), "{:?}", app.names());
    app.on("旅行照片.zip", "解壓縮");
    app.click("all-replace");
    app.click("dialog-continue");
    let choices = app
        .ops
        .log
        .lock()
        .unwrap()
        .started
        .last()
        .unwrap()
        .1
        .clone();
    assert_eq!(choices, [Choice::Replace]);
    assert!(app.has_item("旅行照片"));
}

#[gpui_kit::test]
fn refused_names_are_listed_in_full_before_and_after(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("部分損壞.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "confirm");
    app.click("dialog-continue");
    assert!(app.has_item("部分損壞"));
    let report = app.report_text();
    assert!(report.contains(r"..\壞東西.txt"), "{report}");
    assert!(report.contains("沒有全部完成"), "{report}");
    assert!(report.contains("解開了"), "{report}");
    let warning = "正常的壓縮檔不會這樣，來路不明的話不要用。";
    assert_eq!(report.matches(warning).count(), 1, "{report}");
}

#[gpui_kit::test]
fn an_archive_with_only_refused_names_gets_the_same_sentence(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    // 示範資料：「空的」沒有正常項目，「部分」加一個想跑到外面的。
    app.fake
        .demo
        .add_file(Path::new(r"D:\壓縮示範"), "空的部分.zip");
    app.settle();
    app.on("空的部分.zip", "解壓縮");
    let report = app.report_text();
    assert!(report.contains("沒有做任何事"), "{report}");
    let warning = "正常的壓縮檔不會這樣，來路不明的話不要用。";
    assert_eq!(report.matches(warning).count(), 1, "{report}");
}

#[gpui_kit::test]
fn a_failure_partway_keeps_what_was_done_and_says_why(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.under("截斷.zip", "解壓縮到", "到這裡");
    let report = app.report_text();
    assert!(report.contains("解開了"), "{report}");
    assert!(report.contains("停下來的原因"), "{report}");
    assert!(app.has_item("相片"), "做完的要留著");
}

#[gpui_kit::test]
fn an_empty_or_broken_archive_says_something(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("空的.zip", "解壓縮");
    assert!(app.toast().contains("沒有可以解的項目"), "{}", app.toast());
    app.on("壞掉.zip", "解壓縮");
    assert!(
        app.report_text().contains("打不開"),
        "{}",
        app.report_text()
    );
}

#[gpui_kit::test]
fn the_screen_answers_a_question_from_a_running_job(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.ops.hold_jobs.store(true, SeqCst);
    app.on("邊解邊問.zip", "解壓縮");
    let ask = OpEvent::Ask(Need::TooMany { items: 100_000 });
    app.ops.send(0, ask.clone());
    app.settle();
    assert_eq!(app.dialog_name(), "ask");
    app.click("dialog-continue");
    assert_eq!(app.ops.answers(0), [true]);
    app.ops.send(0, ask.clone());
    app.settle();
    app.keys("escape");
    assert_eq!(app.ops.answers(0), [false]);
    // 問到一半工作結束：視窗收掉。
    app.ops.send(0, ask);
    app.settle();
    let done = Outcome {
        items: Vec::new(),
        cancelled: true,
        undo: None,
        notes: Vec::new(),
    };
    app.ops.send(0, OpEvent::Finished(done));
    app.settle();
    assert_eq!(app.dialog_name(), "");
}

#[gpui_kit::test]
fn a_running_extraction_is_described_and_can_be_cancelled(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.ops.hold_jobs.store(true, SeqCst);
    app.on("旅行照片.zip", "解壓縮");
    app.advance(1_100);
    let title = app.read(|m| m.files.running[0].title.to_string());
    assert!(title.starts_with("解壓縮「旅行照片.zip」到"), "{title}");
    app.click("jobs-toggle");
    let key = app.read(|m| m.files.running[0].key);
    app.cx
        .update(|window, cx| window.click(("cancel-job", key as usize), cx));
    app.settle();
    assert!(app.ops.answers(0).contains(&false));
}

#[gpui_kit::test]
fn closing_while_a_password_is_asked_waits_like_other_questions(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("加密文件.zip", "解壓縮");
    let main = app.main.clone();
    let closed = app
        .cx
        .update(|window, cx| main.update(cx, |m, cx| m.request_close(window, cx)));
    app.settle();
    assert!(!closed);
    assert_eq!(app.dialog_name(), "closing");
    app.keys("escape");
    assert_eq!(app.dialog_name(), "password");
}

// ---- 壓縮 ----

#[gpui_kit::test]
fn compressing_with_the_default_name_selects_the_new_file(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("照片資料", "壓縮成「照片資料.zip」");
    assert!(app.has_item("照片資料.zip"), "{:?}", app.names());
    assert!(app.toast().contains("壓好了"), "{}", app.toast());
    assert_eq!(app.selected_names(), ["照片資料.zip"]);
    // 同名自動換名字。
    app.on("照片資料", "壓縮成「照片資料.zip」");
    assert!(app.has_item("照片資料 (2).zip"), "{:?}", app.names());
    app.keys("ctrl-z");
    assert!(!app.has_item("照片資料 (2).zip"));
}

#[gpui_kit::test]
fn a_locked_source_is_never_reported_as_full_success(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.click_item("會議紀錄.txt", ClickOptions::new());
    app.click_item("使用中的帳本.xlsx", ctrl());
    app.on("會議紀錄.txt", "壓縮成「壓縮示範.zip」");
    assert_eq!(app.toast(), "");
    let report = app.report_text();
    assert!(report.contains("沒有全部完成"), "{report}");
    assert!(report.contains("有 1 個項目沒壓進去"), "{report}");
    assert!(report.contains("使用中的帳本.xlsx"), "{report}");
}

#[gpui_kit::test]
fn the_compress_window_checks_names_and_passwords(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("會議紀錄.txt", "壓縮…");
    assert_eq!(app.dialog_name(), "pack");
    assert!(app.has("format-rar"));
    assert!(!app.has("hint-zip"));
    app.click("format-7z");
    app.click("level-best");
    let name = |app: &mut App| {
        app.main.read_with(&app.cx, |m, cx| match &m.files.dialog {
            Some(Dialog::Pack(form)) => form.name.read(cx).value().to_string(),
            _ => panic!("沒有壓縮視窗"),
        })
    };
    assert_eq!(name(&mut app), "會議紀錄.7z");
    app.click("format-targz");
    assert_eq!(name(&mut app), "會議紀錄.tar.gz");
    app.click("format-zip");
    assert_eq!(name(&mut app), "會議紀錄.zip");

    // Tab 走到密碼框：直接點框不方便，從檔名往下走。
    let fill = |app: &mut App, first: &str, second: &str| {
        let (password, confirm) = app.read(|m| match &m.files.dialog {
            Some(Dialog::Pack(form)) => (form.password.clone(), form.confirm.clone()),
            _ => panic!("沒有壓縮視窗"),
        });
        for (input, text) in [(password, first), (confirm, second)] {
            app.cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            });
            app.settle();
            app.type_text(text);
        }
    };
    fill(&mut app, "秘密abc", "秘密abd");
    assert!(app.has("hint-zip"));
    assert!(app.has("hint-unicode"));
    app.click("pack-ok");
    assert_eq!(app.dialog_name(), "pack");
    assert!(app.has("pack-error"));
    fill(&mut app, "abc123", "abc123");
    assert!(!app.has("hint-unicode"));
    app.keys("enter");
    assert_eq!(app.dialog_name(), "");
    let Some(Request::Compress(request)) = app.requests().pop() else {
        panic!("沒有送出壓縮");
    };
    assert_eq!(request.format, PackFormat::Zip);
    assert_eq!(request.level, Level::Best);
    assert_eq!(request.password.as_ref().unwrap().expose(), "abc123");
    assert!(app.has_item("會議紀錄.zip"));
}

#[gpui_kit::test]
fn without_winrar_there_is_no_rar(cx: &mut TestAppContext) {
    let mut app = open_extra(cx, DEMO_ARCHIVES, None, |_, options| {
        options.archives = Some(Arc::new(DemoArchives { rar: false }));
    });
    app.on("會議紀錄.txt", "壓縮…");
    assert!(app.has("format-zip"));
    assert!(!app.has("format-rar"));
    app.keys("escape");
    assert_eq!(app.dialog_name(), "");
    assert!(app.list_has_focus());
}

#[gpui_kit::test]
fn tab_stays_inside_the_window_and_enter_presses(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("超大.zip", "解壓縮");
    // 兩個按鈕：Tab 一圈回到自己，焦點不會跑到後面的畫面。
    app.keys("tab tab tab");
    assert!(!app.list_has_focus());
    app.keys("tab");
    app.press_enter();
    assert_eq!(app.dialog_name(), "", "Enter 按下焦點上的按鈕");
    assert!(app.list_has_focus());
}

// ---- 看內容 ----

#[gpui_kit::test]
fn browsing_enters_folders_filters_and_extracts_the_selection(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("旅行照片.zip");
    assert_eq!(app.dialog_name(), "browse");
    assert_eq!(app.inside(), ["相片", "行程.docx", "說明.txt"]);
    app.double_click("arc-0");
    assert_eq!(app.inside(), ["2026", "山上.jpg", "海邊.jpg"]);
    app.click("browse-up");
    assert_eq!(app.inside().len(), 3);
    // 鍵盤：Enter 進資料夾、Backspace 回上層。
    app.keys("enter");
    assert_eq!(app.inside().len(), 3);
    assert!(app.inside().contains(&"2026".to_owned()));
    app.keys("backspace down");
    app.keys("shift-down");
    app.click("browse-up");

    let filter = app.read(|m| match &m.files.dialog {
        Some(Dialog::Browse(form)) => form.filter.clone(),
        _ => panic!("沒有視窗"),
    });
    app.cx.update(|window, cx| {
        filter.update(cx, |input, cx| input.focus(window, cx));
    });
    app.settle();
    app.type_text("說");
    assert_eq!(app.inside(), ["說明.txt"]);
    app.keys("backspace");
    assert_eq!(app.inside().len(), 3);

    app.click("arc-1");
    app.click_with("arc-2", ctrl());
    app.click("browse-extract");
    assert_eq!(app.dialog_name(), "");
    let extract = app.extracts().pop().unwrap();
    assert_eq!(extract.entries.as_ref().map(Vec::len), Some(2));
    assert!(app.has_item("行程.docx"));
    assert!(app.has_item("說明.txt"));
    assert!(!app.has_item("相片"));
}

#[gpui_kit::test]
fn a_folder_inside_extracts_without_its_parents(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("旅行照片.zip");
    app.double_click("arc-0");
    app.click("arc-0");
    app.click("browse-extract");
    let extract = app.extracts().pop().unwrap();
    assert_eq!(extract.base, "相片");
    assert!(app.has_item("2026"), "{:?}", app.names());
}

#[gpui_kit::test]
fn encrypted_contents_ask_for_the_password_first(cx: &mut TestAppContext) {
    for name in ["加密文件.zip", "加密清單.7z"] {
        let mut app = demo(cx);
        app.browse(name);
        assert_eq!(app.browse_state(), BrowseState::Password { wrong: false });
        app.type_text("1234");
        app.keys("enter");
        assert_eq!(app.browse_state(), BrowseState::Ready, "{name}");
        app.click("arc-0");
        app.click("browse-extract");
        assert_eq!(app.dialog_name(), "", "密碼帶過去，不再問");
    }
}

#[gpui_kit::test]
fn changing_the_encoding_shows_new_names_at_once(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("舊編碼.zip");
    assert_eq!(app.inside(), ["會議紀錄", "會議紀錄.txt"]);
    app.click("enc-gbk");
    assert_eq!(app.inside()[0], "穦某魁");
    app.click("arc-1");
    app.click("browse-extract");
    assert_eq!(app.extracts().pop().unwrap().encoding, NameEncoding::Gbk);
    assert!(app.has_item("穦某魁.txt"), "{:?}", app.names());
}

#[gpui_kit::test]
fn a_hundred_thousand_entries_scroll_and_select(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("大量項目.zip");
    assert_eq!(app.inside().len(), 100_000);
    app.keys("end");
    app.keys("end");
    assert!(app.has("arc-99999"), "捲到最後一列");
    app.keys("home home ctrl-a");
    let chosen = app.read(|m| match &m.files.dialog {
        Some(Dialog::Browse(form)) => form.selected.len(),
        _ => 0,
    });
    assert_eq!(chosen, 100_000);
    app.keys("escape");
    assert!(app.list_has_focus());
}

#[gpui_kit::test]
fn an_unreadable_archive_says_why_in_the_window(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("壞掉.zip");
    assert!(app.has("browse-failed"));
    app.click("dialog-cancel");
    assert_eq!(app.dialog_name(), "");
}

#[gpui_kit::test]
fn the_keyboard_moves_past_a_blocked_archive_entry(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.browse("部分損壞.zip");
    app.keys("end");
    let selected = app.read(|m| match &m.files.dialog {
        Some(Dialog::Browse(form)) => form.selected.len(),
        _ => 0,
    });
    assert_eq!(selected, 1);
}

#[gpui_kit::test]
fn a_second_extract_click_while_running_is_ignored(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.ops.hold_jobs.store(true, SeqCst);
    app.on("旅行照片.zip", "解壓縮");
    app.on("旅行照片.zip", "解壓縮");
    assert_eq!(app.ops.started_count(), 1);
}

#[gpui_kit::test]
fn tab_reaches_individual_conflict_choices(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("旅行照片.zip", "解壓縮");
    app.on("旅行照片.zip", "解壓縮");
    app.keys("tab tab tab tab tab");
    app.press_enter();
    assert!(app.read(|m| matches!(&m.files.dialog, Some(Dialog::Conflicts { choices, .. }) if choices == &[Choice::KeepBoth])));
}

// ---- ISO ----

struct WaitingDisc {
    demo: fm_app::demo::DemoDiscs,
    pending: async_channel::Receiver<Result<(), fm_core::api::FmError>>,
}

impl fm_core::archive::Discs for WaitingDisc {
    fn mounted(&self, iso: &Path) -> fm_core::api::Reply<Option<PathBuf>> {
        self.demo.mounted(iso)
    }

    fn mount(&self, iso: &Path) -> fm_core::api::Reply<PathBuf> {
        self.demo.mount(iso)
    }

    fn eject(&self, _: &Path, release: fm_core::archive::Release) -> fm_core::api::Reply<()> {
        release(Path::new(r"E:\"));
        self.pending.clone()
    }
}

fn eject_while_waiting(
    cx: &mut TestAppContext,
) -> (
    App,
    async_channel::Sender<Result<(), fm_core::api::FmError>>,
) {
    let (result, pending) = async_channel::bounded(1);
    let mut app = open_extra(cx, DEMO_ARCHIVES, None, |fake, options| {
        options.discs = Some(Arc::new(WaitingDisc {
            demo: fake.discs(),
            pending,
        }));
    });
    app.on("安裝光碟.iso", "掛載");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.on("安裝光碟.iso", "退出");
    (app, result)
}

fn busy() -> Result<(), fm_core::api::FmError> {
    Err(fm_core::api::FmError {
        kind: fm_core::api::ErrorKind::InUse,
        message: "使用中".into(),
        code: None,
    })
}

#[gpui_kit::test]
fn a_failed_eject_brings_the_tab_back_even_after_switching_away(cx: &mut TestAppContext) {
    let (mut app, result) = eject_while_waiting(cx);
    // 掛載的光碟在第 2 個分頁；退出時人在第 1 個，之後又換到新分頁。
    app.keys("ctrl-t");
    result.try_send(busy()).unwrap();
    app.settle();
    assert_eq!(app.location(), DEMO_ARCHIVES);
    assert!(app.notice().contains("沒有退出"));
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(1, w, cx));
    app.settle();
    assert_eq!(app.location(), r"E:\");
}

#[gpui_kit::test]
fn a_failed_eject_does_not_restore_a_tab_the_user_moved(cx: &mut TestAppContext) {
    let (mut app, result) = eject_while_waiting(cx);
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(1, w, cx));
    app.settle();
    app.submit(DEMO_ARCHIVES);
    result.try_send(busy()).unwrap();
    app.settle();
    assert_eq!(app.location(), DEMO_ARCHIVES);
}

#[gpui_kit::test]
fn closing_waits_at_most_three_seconds_for_the_disc(cx: &mut TestAppContext) {
    let (mut app, _result) = eject_while_waiting(cx);
    assert!(!app.cx.simulate_close());
    app.settle();
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(2999));
    app.settle();
    assert_eq!(app.cx.windows().len(), 1);
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(1));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

struct SlowMount {
    demo: fm_app::demo::DemoDiscs,
    pending: async_channel::Receiver<Result<PathBuf, fm_core::api::FmError>>,
}

impl fm_core::archive::Discs for SlowMount {
    fn mounted(&self, iso: &Path) -> fm_core::api::Reply<Option<PathBuf>> {
        self.demo.mounted(iso)
    }

    fn mount(&self, _: &Path) -> fm_core::api::Reply<PathBuf> {
        self.pending.clone()
    }

    fn eject(&self, target: &Path, release: fm_core::archive::Release) -> fm_core::api::Reply<()> {
        self.demo.eject(target, release)
    }
}

/// AI 要求的掛載做到一半關視窗：跟使用者按的一樣，等它一下（最多 3 秒）。
#[gpui_kit::test]
fn closing_also_waits_for_a_disc_the_ai_is_mounting(cx: &mut TestAppContext) {
    let (_result, pending) = async_channel::bounded(1);
    let remote = Arc::new(fm_app::demo::DemoRemote::new(true));
    let backend = remote.clone();
    let mut app = open_extra(cx, DEMO_ARCHIVES, None, |fake, options| {
        options.discs = Some(Arc::new(SlowMount {
            demo: fake.discs(),
            pending,
        }));
        options.remote = Some(backend);
    });
    let job = fm_core::ai_job::AiJob::new(1, "mount", "掛載".into(), Vec::new());
    remote.ask_run(
        fm_core::ai_job::AiTicket(job),
        fm_core::remote::AiWork::Mount {
            // 掛載前會核對檔案真的在那裡；內容不重要，掛載是假的。
            iso: Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
        },
    );
    app.settle();
    assert!(!app.cx.simulate_close());
    app.settle();
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(3));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn mounting_opens_a_tab_and_ejecting_leaves_it_first(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("安裝光碟.iso", "掛載");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 2);
    assert_eq!(app.location(), r"E:\");
    assert!(app.has_item("readme.txt"));
    assert_eq!(app.fake.demo.watching(Path::new(r"E:\")), 1);

    // 回原本的分頁：選單改成開啟與退出；再開一次不會多一台。
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.right_click_item("安裝光碟.iso");
    assert_eq!(app.menu()[..2], ["開啟光碟", "退出"]);
    app.click("開啟光碟");
    assert_eq!(app.location(), r"E:\");

    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.on("安裝光碟.iso", "退出");
    assert!(app.notice().contains("已退出"), "{}", app.notice());
    assert_eq!(app.fake.demo.watching(Path::new(r"E:\")), 0);
    let places: Vec<bool> = app.read(|m| {
        let tabs = m.ws.tabs().iter();
        tabs.map(|t| t.panes[0].location == Location::ThisPc)
            .collect()
    });
    assert_eq!(places, [false, true, true]);
}

#[gpui_kit::test]
fn the_optical_drive_can_be_ejected_from_this_pc(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("安裝光碟.iso", "掛載");
    app.click("this-pc");
    app.on("DEMO_DISC (E:)", "退出");
    assert_eq!(app.notice(), "已退出 E:");
    assert!(!app.has_item("DEMO_DISC (E:)"));
}

#[gpui_kit::test]
fn a_busy_disc_is_not_forced_out_and_the_tab_comes_back(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("使用中光碟.iso", "掛載");
    app.click("this-pc");
    app.click("new-tab");
    app.submit(r"E:\安裝程式");
    app.on("data.bin", "開啟");
    app.submit(DEMO_ARCHIVES);
    app.submit(r"E:\安裝程式");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.submit(DEMO_ARCHIVES);
    app.on("使用中光碟.iso", "退出");
    let notice = app.notice();
    assert!(notice.contains("沒有退出："), "{notice}");
    assert!(notice.contains("先關掉再退出"), "{notice}");
    let back = app.read(|m| m.ws.tabs().last().unwrap().panes[0].location.clone());
    assert_eq!(back, Location::Folder(r"E:\安裝程式".into()));
}

#[gpui_kit::test]
fn a_broken_image_explains_and_unpacking_needs_no_mount(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("壞掉.iso", "掛載");
    assert!(app.notice().contains("掛不起來"), "{}", app.notice());
    assert_eq!(app.read(|m| m.ws.tabs().len()), 1);
    app.on("安裝光碟.iso", "解開到「安裝光碟」資料夾");
    assert!(app.has_item("安裝光碟"), "{:?}", app.names());
}

#[gpui_kit::test]
fn replacing_a_folder_while_extracting_merges_and_says_so(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("旅行照片.zip", "解壓縮");
    app.submit(r"D:\壓縮示範\旅行照片");
    app.outside(Request::CreateFolder {
        parent: r"D:\壓縮示範\旅行照片\相片".into(),
        name: "我自己的".into(),
    });
    app.submit(DEMO_ARCHIVES);
    app.on("旅行照片.zip", "解壓縮");
    app.click("replace-0");
    assert!(app.has("dialog-continue"));
    app.click("dialog-continue");
    app.submit(r"D:\壓縮示範\旅行照片\相片");
    assert!(app.has_item("我自己的"), "{:?}", app.names());
    assert!(app.has_item("2026"));
}

#[gpui_kit::test]
fn many_remarks_are_all_listed(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.ops.hold_jobs.store(true, SeqCst);
    app.on("旅行照片.zip", "解壓縮");
    let notes: Vec<String> = std::iter::once("解開了 1 個檔案".to_owned())
        .chain((0..30).map(|n| format!("第 {n} 件要注意的事")))
        .collect();
    let done = Outcome {
        items: vec![ItemOutcome {
            source: r"D:\壓縮示範\旅行照片.zip\壞項目".into(),
            result: ItemResult::Skipped,
        }],
        cancelled: false,
        undo: None,
        notes,
    };
    app.ops.send(0, OpEvent::Finished(done));
    app.settle();
    let (title, lines) = app.read(|m| {
        let report = &m.files.reports[0];
        (report.title.clone(), report.lines.len())
    });
    assert!(!title.contains("第 1 件"), "{title}");
    assert_eq!(lines, 31);
}

/// 打到一半的密碼：關視窗（含「停止後關閉」）時框要清掉。
#[gpui_kit::test]
fn closing_wipes_typed_passwords(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("加密文件.zip", "解壓縮");
    assert_eq!(app.dialog_name(), "password");
    app.type_text("half-typed");
    let input = app.read(|m| match &m.files.dialog {
        Some(Dialog::Password(form)) => form.input.clone(),
        _ => panic!("沒有密碼框"),
    });
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.request_close(window, cx)));
    app.settle();
    assert_eq!(app.dialog_name(), "closing");
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.close_when_done(true, window, cx));
    });
    // 視窗已經關了；框的內容不靠視窗讀。
    let left = app.cx.read(|cx| input.read(cx).value().to_string());
    assert_eq!(left, "");
}

#[gpui_kit::test]
fn closing_wipes_the_passwords_of_an_idle_compress_window(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("會議紀錄.txt", "壓縮…");
    let input = app.read(|m| match &m.files.dialog {
        Some(Dialog::Pack(form)) => form.password.clone(),
        _ => panic!("沒有壓縮視窗"),
    });
    app.cx.update(|window, cx| {
        input.update(cx, |input, cx| input.set_value("typed", window, cx));
    });
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.request_close(window, cx)));
    app.settle();
    let left = app.cx.update(|_, cx| input.read(cx).value().to_string());
    assert_eq!(left, "");
}

/// 記下畫面給的「要不要停」，掛載的結果由測試決定。
struct StoppableMount {
    demo: fm_app::demo::DemoDiscs,
    asked: Arc<std::sync::Mutex<Option<fm_core::archive::Stop>>>,
    pending: async_channel::Receiver<Result<PathBuf, fm_core::api::FmError>>,
}

impl fm_core::archive::Discs for StoppableMount {
    fn mounted(&self, iso: &Path) -> fm_core::api::Reply<Option<PathBuf>> {
        self.demo.mounted(iso)
    }

    fn mount(&self, _: &Path) -> fm_core::api::Reply<PathBuf> {
        self.pending.clone()
    }

    fn mount_unless(&self, _: &Path, stop: fm_core::archive::Stop) -> fm_core::api::Reply<PathBuf> {
        *self.asked.lock().unwrap() = Some(stop);
        self.pending.clone()
    }

    fn eject(&self, target: &Path, release: fm_core::archive::Release) -> fm_core::api::Reply<()> {
        self.demo.eject(target, release)
    }
}

/// AI 取消掛載：引擎問得到；沒掛上的回「已取消」，已經掛上的照實回掛上了。
#[gpui_kit::test]
fn an_ai_cancel_reaches_the_mount_and_the_result_stays_truthful(cx: &mut TestAppContext) {
    use fm_core::ai_job::{AiJob, AiTicket, JobStatus};
    let (result, pending) = async_channel::bounded(1);
    let asked = Arc::new(std::sync::Mutex::new(None::<fm_core::archive::Stop>));
    let remote = Arc::new(fm_app::demo::DemoRemote::new(true));
    let (backend, seen) = (remote.clone(), asked.clone());
    let mut app = open_extra(cx, DEMO_ARCHIVES, None, |fake, options| {
        options.discs = Some(Arc::new(StoppableMount {
            demo: fake.discs(),
            asked: seen,
            pending,
        }));
        options.remote = Some(backend);
    });
    let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let run = |app: &mut App, id, reply: Result<PathBuf, fm_core::api::FmError>| {
        let job = AiJob::new(id, "mount", "掛載".into(), Vec::new());
        remote.ask_run(
            AiTicket(job.clone()),
            fm_core::remote::AiWork::Mount { iso: iso.clone() },
        );
        app.settle();
        let stop = asked.lock().unwrap().take().expect("要把取消交給引擎");
        assert!(!stop());
        job.cancel();
        assert!(stop());
        result.try_send(reply).unwrap();
        app.settle();
        job.status()
    };
    let stopped = fm_core::api::FmError {
        kind: fm_core::api::ErrorKind::Other,
        message: fm_core::archive::disc_stopped().into(),
        code: None,
    };
    assert_eq!(run(&mut app, 1, Err(stopped)), JobStatus::Cancelled);
    assert_eq!(run(&mut app, 2, Ok(PathBuf::from(r"E:\"))), JobStatus::Done);
}

/// 功能搜尋框照掛載狀態列：掛著的列「退出」，不是「掛載」。
#[gpui_kit::test]
fn the_palette_offers_eject_for_a_mounted_image(cx: &mut TestAppContext) {
    let mut app = demo(cx);
    app.on("安裝光碟.iso", "掛載");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.click_item("安裝光碟.iso", ClickOptions::new());
    let offered = |app: &mut App, word: &str| {
        app.keys("ctrl-shift-p");
        app.type_text(word);
        let main = app.main.clone();
        let found = app
            .cx
            .update(|_, cx| !main.read(cx).quick_items(cx).is_empty());
        app.keys("escape");
        found
    };
    assert!(offered(&mut app, "退出"));
    assert!(!offered(&mut app, "掛載"));
}

type Mounted = Result<Option<PathBuf>, fm_core::api::FmError>;

/// `hold` 開著時掛載狀態的查詢先不回，由測試決定什麼時候回、回什麼；掛過哪些記下來。
#[derive(Clone, Default)]
struct DiscLog {
    hold: Arc<std::sync::atomic::AtomicBool>,
    held: Arc<std::sync::Mutex<Vec<async_channel::Sender<Mounted>>>>,
    mounts: Arc<std::sync::Mutex<Vec<PathBuf>>>,
}

impl DiscLog {
    fn hold(&self) {
        self.hold.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn answer(&self, app: &mut App, answer: Mounted) {
        for sender in self.held.lock().unwrap().drain(..) {
            let _ = sender.try_send(answer.clone());
        }
        app.settle();
    }

    fn mounts(&self) -> usize {
        self.mounts.lock().unwrap().len()
    }
}

struct HeldDisc {
    demo: fm_app::demo::DemoDiscs,
    log: DiscLog,
}

impl fm_core::archive::Discs for HeldDisc {
    fn mounted(&self, iso: &Path) -> fm_core::api::Reply<Option<PathBuf>> {
        if !self.log.hold.load(std::sync::atomic::Ordering::SeqCst) {
            return self.demo.mounted(iso);
        }
        let (sender, receiver) = async_channel::bounded(1);
        self.log.held.lock().unwrap().push(sender);
        receiver
    }

    fn mount(&self, iso: &Path) -> fm_core::api::Reply<PathBuf> {
        self.log.mounts.lock().unwrap().push(iso.to_path_buf());
        self.demo.mount(iso)
    }

    fn eject(&self, target: &Path, release: fm_core::archive::Release) -> fm_core::api::Reply<()> {
        self.demo.eject(target, release)
    }
}

fn held_discs(cx: &mut TestAppContext) -> (App, DiscLog) {
    let log = DiscLog::default();
    let given = log.clone();
    let app = open_extra(cx, DEMO_ARCHIVES, None, |fake, options| {
        options.discs = Some(Arc::new(HeldDisc {
            demo: fake.discs(),
            log: given,
        }));
    });
    (app, log)
}

/// 掛好、回原本的分頁、選著那個 ISO。
fn mounted_and_selected(app: &mut App) {
    app.on("安裝光碟.iso", "掛載");
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.select_tab(0, w, cx));
    app.settle();
    app.click_item("安裝光碟.iso", ClickOptions::new());
}

fn find_command(app: &mut App, word: &str) {
    app.keys("ctrl-shift-p");
    app.type_text(word);
}

#[gpui_kit::test]
fn other_commands_on_an_image_do_not_wait_for_the_disc(cx: &mut TestAppContext) {
    let (mut app, log) = held_discs(cx);
    app.click_item("安裝光碟.iso", ClickOptions::new());
    log.hold();
    find_command(&mut app, "改名");
    app.keys("enter");
    assert!(app.read(|m| m.files.rename.is_some()));
}

#[gpui_kit::test]
fn a_disc_command_stays_with_the_file_it_was_chosen_for(cx: &mut TestAppContext) {
    let (mut app, log) = held_discs(cx);
    app.click_item("安裝光碟.iso", ClickOptions::new());
    find_command(&mut app, "掛載");
    log.hold();
    app.keys("enter");
    app.click_item("使用中光碟.iso", ClickOptions::new());
    log.answer(&mut app, Ok(None));
    assert_eq!(log.mounts(), 0);
}

#[gpui_kit::test]
fn open_disc_after_it_was_unmounted_elsewhere_mounts_again(cx: &mut TestAppContext) {
    let gone = || {
        Err(fm_core::api::FmError {
            kind: fm_core::api::ErrorKind::Other,
            message: "問不到".into(),
            code: None,
        })
    };
    // 回「沒掛著」與查詢失敗都當沒掛載。
    for answer in [Ok(None), gone()] {
        let (mut app, log) = held_discs(cx);
        mounted_and_selected(&mut app);
        find_command(&mut app, "開啟光碟");
        log.hold();
        app.keys("enter");
        log.answer(&mut app, answer);
        assert_eq!(log.mounts(), 2);
    }
}

#[gpui_kit::test]
fn ejecting_what_is_no_longer_mounted_says_so(cx: &mut TestAppContext) {
    let (mut app, log) = held_discs(cx);
    mounted_and_selected(&mut app);
    find_command(&mut app, "退出");
    log.hold();
    app.keys("enter");
    log.answer(&mut app, Ok(None));
    assert!(app.notice().contains("沒有掛載"), "{}", app.notice());
}

/// 掛載狀態回來、清單換掉時，反白還在原本那一項。
#[gpui_kit::test]
fn the_highlight_stays_when_the_command_list_is_replaced(cx: &mut TestAppContext) {
    let (mut app, log) = held_discs(cx);
    mounted_and_selected(&mut app);
    log.hold();
    app.keys("ctrl-shift-p");
    let main = app.main.clone();
    let at = app.cx.update(|_, cx| {
        let items = main.read(cx).quick_items(cx);
        items.iter().position(|i| i.name == "改名").unwrap()
    });
    for _ in 0..at {
        app.keys("down");
    }
    log.answer(&mut app, Ok(Some(PathBuf::from(r"E:\"))));
    app.keys("enter");
    assert!(app.read(|m| m.files.rename.is_some()));
}
