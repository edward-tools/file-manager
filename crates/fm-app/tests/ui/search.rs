//! 整機搜尋的畫面。

use fm_app::demo::{DemoBackend, DemoSearch};
use fm_app::main_view::PreviewBody;
use fm_app::main_view::search::{SearchScope, no_changes_here};
use fm_core::ops::Request;
use fm_core::search::{ContentHit, ContentSkips, Found, IndexStatus, Place, Query, Search};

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
        created: None,
        media: None,
        drive: None,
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
        assert_eq!(app.notice(), no_changes_here(), "{keys}");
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

impl App {
    /// 切到「含子資料夾」再打字。
    fn find_under(&mut self, text: &str) {
        self.click("scope-under");
        self.type_text(text);
        self.advance(PAUSE);
    }

    fn scope(&mut self) -> SearchScope {
        self.read(|m| m.search_scope(m.active_id()))
    }

    fn status(&mut self) -> String {
        self.read(|m| {
            let results = m.finder.results.get(&m.active_id()).unwrap();
            let under = results.under.as_ref().unwrap();
            format!("{} {} {}", results.total, under.running, under.stopped)
        })
    }

    /// 欄裡的元件（id 帶欄的編號）。
    fn part(&mut self, name: &'static str) -> bool {
        let found = |w: &mut gpui_kit::Window| w.try_find((name, 0usize)).is_some();
        self.cx.update(|window, _| found(window))
    }

    fn click_part(&mut self, name: &'static str) {
        self.cx
            .update(|window, cx| window.click((name, 0usize), cx));
        self.settle();
    }

    fn held_under(&self) -> usize {
        self.fake.held_under.lock().unwrap().len()
    }

    fn answer_under(&mut self, index: usize, event: UnderEvent) -> bool {
        let sent = self.fake.held_under.lock().unwrap()[index]
            .1
            .try_send(event)
            .is_ok();
        self.advance(PAUSE);
        sent
    }
}

#[gpui_kit::test]
fn subfolder_search_finds_deep_files_and_shows_where(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("README.md");
    let before = app.names();
    app.find_under("規格");
    assert_eq!(app.scope(), SearchScope::Under);
    assert!(app.showing_results());
    let found = app.read(|m| {
        let entry = m.ws.pane().listing.entry(0).unwrap();
        (entry.name.clone(), entry.type_name.to_string())
    });
    assert_eq!(found.0, "M1-唯讀版規格.md");
    assert_eq!(found.1, r"D:\專案\網站\spec");
    // 結果只能看與開啟。
    app.keys("enter f2");
    assert!(!app.read(|m| m.files.dialog.is_some()));
    app.keys("escape");
    assert_eq!(app.scope(), SearchScope::Folder);
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.names(), before);
}

#[gpui_kit::test]
fn content_search_shows_the_line_and_the_preview_jumps_to_it(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("README.md");
    let before = app.names();
    app.click("scope-content");
    app.type_text("快速鍵");
    app.advance(PAUSE);
    assert_eq!(app.scope(), SearchScope::Content);
    assert!(app.showing_results());
    let names = app.names();
    assert!(names.contains(&"README.md".to_owned()), "{names:?}");
    // 名稱裡沒有這個字，是內容符合的。
    assert!(names.iter().all(|n| !n.contains("快速鍵")));
    let line = app.read(|m| {
        let entry = m.ws.pane().listing.entry(0).unwrap();
        let hit = m.content_hit(m.active_id(), &entry.location).unwrap();
        (hit.place.clone(), hit.text.clone())
    });
    assert_eq!(line, (Place::Line(7), "## 快速鍵".to_owned()));
    // Markdown 改看原始的行，才跳得過去。
    app.pick("README.md");
    app.keys("space");
    app.advance(PAUSE);
    let shown = app.read(|m| {
        let preview = m.preview.as_ref().unwrap();
        let numbered = match &preview.body {
            PreviewBody::Lines { numbered, .. } => *numbered,
            _ => false,
        };
        (preview.mark.clone(), numbered)
    });
    assert_eq!(shown, (Some(Place::Line(7)), true));
    app.keys("escape escape");
    assert_eq!(app.scope(), SearchScope::Folder);
    assert_eq!(app.names(), before);
}

#[gpui_kit::test]
fn content_search_counts_what_it_skipped_and_can_be_stopped(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.fake
        .hold_under
        .store(true, std::sync::atomic::Ordering::SeqCst);
    app.click("scope-content");
    app.type_text("預算");
    app.advance(PAUSE);
    assert!(app.part("stop-search"));
    app.answer_under(
        0,
        UnderEvent::Hits(vec![(
            found("a.txt"),
            ContentHit {
                place: Place::Line(3),
                text: "本週預算".into(),
            },
        )]),
    );
    app.answer_under(
        0,
        UnderEvent::Skipped(ContentSkips {
            too_large: 2,
            cloud: 1,
            unreadable: 0,
            no_text: 1,
        }),
    );
    app.answer_under(
        0,
        UnderEvent::Done {
            folders: 4,
            skipped: 0,
            truncated: false,
        },
    );
    let text = app.read(|m| m.results_text(m.active_id(), 1).unwrap());
    assert!(text.contains("略過 2 個太大的檔案"), "{text}");
    assert!(text.contains("1 個雲端檔案"), "{text}");
    assert!(text.contains("1 個 PDF 沒有文字"), "{text}");
    assert!(!app.part("stop-search"));
}

#[gpui_kit::test]
fn subfolder_filters_by_kind_and_size(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.find_under("m");
    let all = app.names().len();
    assert!(app.part("search-bar"));
    app.click_part("filter-kind");
    assert!(app.has("popup"));
    // 「資料夾」是第二個。
    app.keys("down enter");
    assert!(!app.has("popup"));
    app.advance(PAUSE);
    assert!(app.names().len() < all);
    assert!(app.read(|m| {
        m.ws.pane()
            .listing
            .all_entries()
            .iter()
            .all(|e| e.kind == EntryKind::Folder)
    }));
    // 鍵盤開下拉，Esc 只收下拉。
    app.click_part("filter-size");
    assert!(app.has("popup"));
    app.keys("escape");
    assert!(!app.has("popup"));
    assert!(app.showing_results());
}

#[gpui_kit::test]
fn subfolder_search_streams_stops_and_drops_old_answers(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.fake.hold_under.store(true, Ordering::SeqCst);
    app.find_under("a");
    assert_eq!(app.held_under(), 1);
    assert_eq!(app.status(), "0 true false");
    app.answer_under(0, UnderEvent::Found(vec![found("a1.txt")]));
    app.answer_under(0, UnderEvent::Found(vec![found("a2.txt")]));
    assert_eq!(app.names(), ["a1.txt", "a2.txt"]);
    assert_eq!(app.status(), "2 true false");
    app.pick("a2.txt");
    app.click_part("stop-search");
    assert_eq!(app.status(), "2 false true");
    assert!(!app.part("stop-search"));
    // 停了之後，走訪那一頭沒人收。
    assert!(!app.answer_under(0, UnderEvent::Found(vec![found("a3.txt")])));
    assert_eq!(app.names(), ["a1.txt", "a2.txt"]);
    // 再打一個字重新找，舊的結果等新的第一批到才換掉。
    app.keys("ctrl-shift-f");
    app.click("scope-under");
    app.type_text("ab");
    app.advance(PAUSE);
    app.answer_under(
        app.held_under() - 1,
        UnderEvent::Found(vec![found("ab.txt")]),
    );
    assert_eq!(app.names(), ["ab.txt"]);
    // 離開就取消。
    let last = app.held_under() - 1;
    app.keys("escape");
    assert!(!app.showing_results());
    assert!(!app.answer_under(last, UnderEvent::Progress(1)));
}

#[gpui_kit::test]
fn subfolder_search_needs_a_local_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.submit("本機");
    app.click("scope-under");
    assert_eq!(app.scope(), SearchScope::Folder);
    assert!(app.notice().contains("子資料夾"));
}

#[gpui_kit::test]
fn escape_on_a_search_button_goes_to_the_results(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.find("main");
    app.keys("enter");
    let listed = |app: &mut App| {
        app.cx
            .update(|window, cx| app.main.read(cx).list_focused(window))
    };
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.focus_pane(w, cx));
    app.settle();
    app.keys("tab");
    while listed(&mut app) {
        app.keys("tab");
    }
    app.keys("backspace");
    assert!(app.showing_results());
    app.keys("escape");
    assert!(app.showing_results(), "按鈕上的 Esc 不退出搜尋");
}

#[gpui_kit::test]
fn select_menu_and_a_late_patch_in_results(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.fake.hold_stat.store(true, Ordering::SeqCst);
    app.fake
        .demo
        .write_outside(Path::new(PROJECT), &[("舊的.txt", Some(1))]);
    app.settle();
    app.find("Cargo");
    let before = app.names();
    assert!(before.len() > 1, "{before:?}");
    app.answer_stat();
    assert_eq!(app.names(), before);
    super::fixes17::select_from_menu(&mut app, &before[0]);
}

#[gpui_kit::test]
fn same_type_in_results_goes_by_extension(cx: &mut TestAppContext) {
    let (mut app, _) = open_search(cx, PROJECT);
    app.find("a");
    super::fixes17::same_type_goes_by_extension(&mut app);
}
