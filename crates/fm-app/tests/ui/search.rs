//! 整機搜尋的畫面。

use fm_app::demo::{DemoBackend, DemoSearch};
use fm_app::main_view::search::NO_CHANGES_HERE;
use fm_core::ops::Request;
use fm_core::search::{Found, IndexStatus, Query, Search};

use super::*;

/// 查詢停手後多久才送出。
const PAUSE: u64 = 200;
const ACTIONS: &str = r"D:\動作測試";

type Answer = async_channel::Sender<Result<Found, FmError>>;

/// 回不回答由測試決定的搜尋。
#[derive(Default)]
struct Held {
    queries: Mutex<Vec<(Query, Answer)>>,
    status: Mutex<Option<async_channel::Sender<IndexStatus>>>,
}

impl Search for Held {
    fn wake(&self) {}
    fn status(&self) -> Receiver<IndexStatus> {
        let (sender, receiver) = async_channel::unbounded();
        *self.status.lock().unwrap() = Some(sender);
        receiver
    }
    fn find(&self, query: Query) -> Reply<Found> {
        let (sender, receiver) = async_channel::unbounded();
        self.queries.lock().unwrap().push((query, sender));
        receiver
    }
    fn forget(&self, _: &Path) {}
}

impl Held {
    fn texts(&self) -> Vec<String> {
        let queries = self.queries.lock().unwrap();
        queries.iter().map(|(q, _)| q.text.clone()).collect()
    }

    fn answer(&self, index: usize, names: &[&str], total: usize, partial: bool) -> bool {
        let entries = names.iter().map(|n| found(n)).collect();
        let found = Found {
            entries,
            total,
            partial,
        };
        self.queries.lock().unwrap()[index]
            .1
            .try_send(Ok(found))
            .is_ok()
    }
}

fn found(name: &str) -> Entry {
    Entry {
        display: name.into(),
        name: name.into(),
        sort_key: name.as_bytes().into(),
        location: PathBuf::from(r"D:\找到").join(name),
        kind: EntryKind::File,
        size: Some(1),
        modified: None,
        type_name: "文字文件".into(),
        flags: EntryFlags::default(),
        id: None,
        remote: None,
    }
}

fn open_search(cx: &mut TestAppContext, start: &str) -> (App, Arc<DemoSearch>) {
    let mut search = None;
    let app = open_extra(cx, start, None, |demo: &DemoBackend, options| {
        let fake = Arc::new(demo.search());
        search = Some(fake.clone());
        options.search = Some(fake);
    });
    (app, search.unwrap())
}

fn open_held(cx: &mut TestAppContext) -> (App, Arc<Held>) {
    let held = Arc::new(Held::default());
    let backend = held.clone();
    let app = open_extra(cx, PROJECT, None, move |_, options| {
        options.search = Some(backend);
    });
    (app, held)
}

impl App {
    fn find(&mut self, text: &str) {
        self.keys("ctrl-shift-f");
        self.type_text(text);
        self.advance(PAUSE);
    }

    fn note_shown(&mut self) -> bool {
        let found = |w: &mut gpui_kit::Window| w.try_find(("index-note", 0usize)).is_some();
        self.cx.update(|window, _| found(window))
    }

    fn showing_results(&mut self) -> bool {
        self.read(|m| m.showing_results(m.active_id()))
    }
}

#[gpui_kit::test]
fn escape_puts_the_folder_back_as_it_was(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.pick("README.md");
    let before = app.names();
    app.find("main");
    assert!(app.showing_results());
    assert!(app.names().iter().any(|n| n == "main.rs"));
    let parent = app.read(|m| {
        let entry = m.ws.pane().listing.entry(0).unwrap();
        (entry.type_name.to_string(), entry.location.clone())
    });
    assert_eq!(Some(Path::new(&parent.0)), parent.1.parent());
    app.keys("escape");
    assert!(!app.showing_results());
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.names(), before);
    assert_eq!(app.selected_names(), ["README.md"]);
    assert_eq!(app.filter_text(), "");
}

#[gpui_kit::test]
fn clearing_the_text_returns_too(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    let before = app.names();
    app.find("main");
    app.keys("ctrl-a backspace");
    assert!(!app.showing_results());
    assert_eq!(app.names(), before);
    // 範圍還在整台電腦，再打字就再找。
    app.type_text("Cargo");
    app.advance(PAUSE);
    assert!(app.showing_results());
    app.click("scope-folder");
    assert!(!app.showing_results());
    // 同一段字改成過濾目前資料夾。
    assert_eq!(app.filter_text(), "Cargo");
    assert!(app.names().iter().all(|n| n.starts_with("Cargo")));
}

#[gpui_kit::test]
fn typing_waits_and_late_answers_are_dropped(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.keys("ctrl-shift-f");
    for letter in ["a", "b", "c"] {
        app.type_text(letter);
        app.advance(50);
    }
    assert!(held.texts().is_empty(), "還在打字就不查");
    app.advance(PAUSE);
    assert_eq!(held.texts(), ["abc"]);
    app.type_text("d");
    app.advance(PAUSE);
    assert_eq!(held.texts(), ["abc", "abcd"]);
    assert!(held.answer(1, &["新的.txt"], 1, false));
    app.settle();
    assert!(!held.answer(0, &["舊的.txt"], 1, false), "舊查詢已經丟掉");
    app.settle();
    assert_eq!(app.names(), ["新的.txt"]);
}

#[gpui_kit::test]
fn old_results_cannot_be_acted_on_while_new_ones_are_coming(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.find("舊");
    assert!(held.answer(0, &["舊的.txt"], 1, true));
    app.settle();
    // 索引建完自動重查（字沒變）：照常能開。
    app.keys("ctrl-shift-f");
    let status = held.status.lock().unwrap().clone().unwrap();
    for now in [
        IndexStatus::Scanning {
            items: 1,
            usable: true,
        },
        IndexStatus::Ready {
            items: 2,
            skipped: 0,
        },
    ] {
        status.try_send(now).unwrap();
        app.settle();
    }
    app.pick("舊的.txt");
    app.keys("enter");
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 1);
    // 改了字，新結果還沒回來。
    app.keys("ctrl-shift-f");
    app.type_text("新");
    app.pick("舊的.txt");
    for keys in ["enter", "ctrl-c", "ctrl-shift-c"] {
        app.keys(keys);
    }
    app.right_click_item("舊的.txt");
    assert!(app.read(|m| m.files.menu.is_none()));
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 1);
    assert_eq!(app.ops.log.lock().unwrap().clipboard, 0);
    assert!(!app.notice().contains("個路徑"), "{}", app.notice());
    assert_eq!(app.names(), ["舊的.txt"], "舊清單照樣看得到");
    app.advance(PAUSE);
    let last = held.texts().len() - 1;
    assert!(held.answer(last, &["新的.txt"], 1, false));
    app.settle();
    app.pick("新的.txt");
    app.keys("enter");
    assert_eq!(app.fake.demo.opened.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn counts_building_note_and_empty_text(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.find("x");
    assert_eq!(app.read(|m| m.status_text()), "搜尋中…");
    let status = held.status.lock().unwrap().clone().unwrap();
    status
        .try_send(IndexStatus::Scanning {
            items: 12_345,
            usable: true,
        })
        .unwrap();
    app.settle();
    assert!(app.note_shown());
    held.answer(0, &["x1", "x2"], 5_000, true);
    app.settle();
    assert_eq!(app.read(|m| m.status_text()), "找到 5,000 個，列出前 2 個");
    // 建完：查到一半的重查一次。
    status
        .try_send(IndexStatus::Ready {
            items: 20_000,
            skipped: 0,
        })
        .unwrap();
    app.settle();
    app.advance(PAUSE);
    assert!(!app.note_shown());
    assert_eq!(held.texts(), ["x", "x"]);
}

#[gpui_kit::test]
fn results_can_only_open_and_copy(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.find("Cargo.toml");
    app.keys("enter");
    app.pick("Cargo.toml");
    for keys in ["delete", "ctrl-x", "ctrl-v", "f2", "ctrl-shift-n"] {
        app.keys(keys);
        assert_eq!(app.notice(), NO_CHANGES_HERE, "{keys}");
    }
    assert!(app.ops.prepared().is_empty());
    app.keys("ctrl-c");
    assert_eq!(app.ops.log.lock().unwrap().clipboard, 1);
    app.right_click_item("Cargo.toml");
    for shown in ["開啟", "開啟所在資料夾", "複製", "複製路徑"] {
        assert!(app.has(shown), "{shown}");
    }
    for hidden in ["剪下", "貼上", "改名", "丟到資源回收筒", "新增資料夾"] {
        assert!(!app.has(hidden), "{hidden}");
    }
}

#[gpui_kit::test]
fn show_in_folder_selects_it_and_missing_items_are_forgotten(cx: &mut TestAppContext) {
    let (mut app, search) = open_search(cx, ACTIONS);
    app.find("裡面的檔案");
    app.keys("enter");
    app.right_click_item("裡面的檔案.txt");
    app.click("開啟所在資料夾");
    assert!(!app.showing_results());
    assert!(app.location().ends_with("子資料夾"));
    assert_eq!(app.selected_names(), ["裡面的檔案.txt"]);
    assert!(search.forgotten().is_empty());

    // 找到之後檔案被別的程式拿走了。
    app.find("會取代的.txt");
    let gone = app.read(|m| m.ws.pane().listing.entry(0).unwrap().location.clone());
    let target = fm_core::ops::Target {
        path: gone.clone(),
        id: None,
    };
    app.outside(Request::Recycle {
        items: vec![target],
    });
    app.keys("enter");
    app.right_click_item("會取代的.txt");
    app.click("開啟所在資料夾");
    assert!(app.notice().contains("已經不在了"), "{}", app.notice());
    assert_eq!(search.forgotten(), [gone]);
}

#[gpui_kit::test]
fn first_click_on_a_column_sorts_the_results(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.find("rs");
    assert!(app.read(|m| m.ws.pane().listing.is_ranked()));
    let pane = app.read(|m| m.ws.tab().active);
    app.cx
        .update(|window, cx| window.click(("sort", pane * 10 + 3), cx));
    app.settle();
    assert_eq!(
        app.read(|m| m.ws.pane().listing.sort()),
        Sort {
            column: SortColumn::Size,
            descending: false
        }
    );
    app.keys("escape");
    // 原本資料夾的排序沒有被動到。
    assert_eq!(
        app.read(|m| m.ws.pane().listing.sort().column),
        SortColumn::Name
    );
}

#[gpui_kit::test]
fn without_search_there_is_nothing_to_click(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(!app.has("scope-computer"));
    app.keys("ctrl-shift-f");
    app.type_text("main");
    assert!(!app.showing_results());
}

#[gpui_kit::test]
fn escape_from_the_list_clears_the_box_too(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.find("main");
    app.keys("enter");
    app.keys("escape");
    assert!(!app.showing_results());
    assert_eq!(app.filter_text(), "");
    // 走到別的資料夾也一樣。
    app.find("main");
    app.submit(ACTIONS);
    assert_eq!(app.filter_text(), "");
}

/// 搜尋失敗（回錯誤，或回覆的那一端不見了）之後。
fn fails_then_recovers(cx: &mut TestAppContext, fail: fn(&Held)) {
    let (mut app, held) = open_held(cx);
    app.find("x");
    assert!(held.answer(0, &["舊的.txt"], 1, false));
    app.settle();
    app.type_text("y");
    app.advance(PAUSE);
    fail(&held);
    app.settle();
    assert!(app.showing_results());
    assert!(app.names().is_empty(), "過期的列要清掉：{:?}", app.names());
    assert_eq!(app.read(|m| m.status_text()), "搜尋失敗");
    app.cx
        .update(|window, cx| window.click(("retry", 0usize), cx));
    app.settle();
    assert_eq!(app.read(|m| m.status_text()), "搜尋中…");
    app.advance(PAUSE);
    assert_eq!(held.texts().last().map(String::as_str), Some("xy"));
    let last = held.texts().len() - 1;
    assert!(held.answer(last, &["新的.txt"], 1, false));
    app.settle();
    assert_eq!(app.names(), ["新的.txt"]);
}

#[gpui_kit::test]
fn a_failed_search_clears_old_rows_and_can_retry(cx: &mut TestAppContext) {
    fails_then_recovers(cx, |held| {
        let error = FmError {
            kind: ErrorKind::Other,
            message: "索引讀不了。".into(),
            code: None,
        };
        held.queries.lock().unwrap()[1]
            .1
            .try_send(Err(error))
            .unwrap();
    });
}

#[gpui_kit::test]
fn a_search_that_never_answers_ends_too(cx: &mut TestAppContext) {
    fails_then_recovers(cx, |held| {
        // 把回覆的那一端丟掉。
        let (dead, _) = async_channel::unbounded();
        held.queries.lock().unwrap()[1].1 = dead;
    });
}

#[gpui_kit::test]
fn open_containing_uses_the_right_clicked_result(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, ACTIONS);
    app.find(".txt");
    app.keys("enter");
    let names = app.names();
    assert!(names.len() > 1, "{names:?}");
    let target = app.read(|m| m.ws.pane().listing.entry(0).unwrap().location.clone());
    app.pick(&names[0]);
    app.click_item(&names[1], ctrl());
    app.right_click_item(&names[0]);
    app.click("開啟所在資料夾");
    assert_eq!(Path::new(&app.location()), target.parent().unwrap());
    assert_eq!(app.selected_names(), [names[0].clone()]);
}

#[gpui_kit::test]
fn a_check_with_nothing_to_do_leaves_the_search_box_alone(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, ACTIONS);
    app.ops.hold_prepare.store(true, Ordering::SeqCst);
    app.pick("超大影片.mp4");
    app.keys("delete");
    app.find(".txt");
    app.ops.release_prepare();
    app.settle();
    app.keys("home delete");
    assert_eq!(app.filter_text(), "txt");
    assert_eq!(app.ops.prepared().len(), 1);
}
