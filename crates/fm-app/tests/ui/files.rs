//! 檔案操作的畫面規則。假的 `FileOps` 包住示範用的那一個，記下呼叫，需要時由測試送事件。

use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use fm_app::demo::DemoOps;
use fm_app::main_view::{Dialog, JobState, MenuCommand, unavailable};
use fm_core::api::Reply;
use fm_core::external::{Arrival, Incoming};
use fm_core::ops::*;
use gpui_kit::MouseButton;

use super::*;

const ACTIONS: &str = r"D:\動作測試";
const DEST: &str = r"D:\動作測試\目的地";

type PlanSender = async_channel::Sender<Result<Plan, FmError>>;

struct HeldJob {
    events: async_channel::Sender<OpEvent>,
    cancel: Arc<AtomicBool>,
    answers: async_channel::Receiver<bool>,
    gate: Arc<Gate>,
}

#[derive(Default)]
pub(super) struct Log {
    pub(super) prepared: Vec<Request>,
    pub(super) started: Vec<(Request, Vec<Choice>)>,
    pub(super) clipboard: usize,
    cleared: Vec<u32>,
    dismissed: Vec<String>,
}

type ClipSender = async_channel::Sender<Result<Option<Clip>, FmError>>;

pub(super) struct FakeOps {
    demo: DemoOps,
    pub(super) log: Mutex<Log>,
    pub(super) hold_prepare: AtomicBool,
    prepares: Mutex<Vec<(Request, PlanSender)>>,
    /// 動手後什麼都不送，由測試決定。
    pub(super) hold_jobs: AtomicBool,
    jobs: Mutex<Vec<HeldJob>>,
    /// 剪貼簿的內容先不回（模擬它晚到）。
    pub(super) hold_clipboard: AtomicBool,
    clipboards: Mutex<Vec<ClipSender>>,
    /// 剪貼簿裡「還不是檔案」的內容。
    attachment: Mutex<Option<Incoming>>,
    discarded: Mutex<Vec<PathBuf>>,
}

impl FakeOps {
    pub(super) fn new(demo: DemoOps) -> Self {
        Self {
            demo,
            log: Mutex::default(),
            hold_prepare: AtomicBool::new(false),
            prepares: Mutex::default(),
            hold_jobs: AtomicBool::new(false),
            jobs: Mutex::default(),
            hold_clipboard: AtomicBool::new(false),
            clipboards: Mutex::default(),
            attachment: Mutex::default(),
            discarded: Mutex::default(),
        }
    }

    pub(super) fn offer_virtual(&self, content: Incoming) {
        *self.attachment.lock().unwrap() = Some(content);
    }

    pub(super) fn discarded(&self) -> Vec<PathBuf> {
        self.discarded.lock().unwrap().clone()
    }

    pub(super) fn prepared(&self) -> Vec<Request> {
        self.log.lock().unwrap().prepared.clone()
    }

    fn started(&self) -> Vec<(Request, Vec<Choice>)> {
        self.log.lock().unwrap().started.clone()
    }

    pub(super) fn started_count(&self) -> usize {
        self.log.lock().unwrap().started.len()
    }

    pub(super) fn release_prepare(&self) {
        for (request, sender) in self.prepares.lock().unwrap().drain(..) {
            let result = self.demo.prepare(request).try_recv().unwrap();
            let _ = sender.try_send(result);
        }
    }

    pub(super) fn send(&self, job: usize, event: OpEvent) {
        self.jobs.lock().unwrap()[job]
            .events
            .try_send(event)
            .unwrap();
    }

    /// 畫面回給這件工作的答案。
    pub(super) fn answers(&self, job: usize) -> Vec<bool> {
        let held = &self.jobs.lock().unwrap()[job].answers;
        std::iter::from_fn(|| held.try_recv().ok()).collect()
    }

    fn cancelled(&self, job: usize) -> bool {
        self.jobs.lock().unwrap()[job]
            .cancel
            .load(Ordering::Acquire)
    }
}

impl FileOps for FakeOps {
    fn prepare(&self, request: Request) -> Reply<Plan> {
        self.log.lock().unwrap().prepared.push(request.clone());
        if self.hold_prepare.load(SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            self.prepares.lock().unwrap().push((request, sender));
            return receiver;
        }
        self.demo.prepare(request)
    }

    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job {
        let request = plan.request.clone();
        self.log
            .lock()
            .unwrap()
            .started
            .push((request, choices.clone()));
        if !self.hold_jobs.load(SeqCst) {
            return self.demo.start(plan, choices);
        }
        let (events, receiver) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let (answer, answers) = async_channel::unbounded();
        let job = Job::new(receiver, cancel.clone()).asking(answer);
        self.jobs.lock().unwrap().push(HeldJob {
            events,
            cancel,
            answers,
            gate: job.gate.clone(),
        });
        job
    }

    fn unfinished(&self) -> Reply<Vec<Unfinished>> {
        self.demo.unfinished()
    }

    fn dismiss(&self, id: &str) -> Reply<()> {
        self.log.lock().unwrap().dismissed.push(id.into());
        self.demo.dismiss(id)
    }

    fn has_clipboard(&self) -> bool {
        self.demo.has_clipboard()
    }

    fn virtual_clipboard(&self) -> Reply<Option<Arrival>> {
        let (send, receive) = async_channel::unbounded();
        let found = self.attachment.lock().unwrap().clone();
        let _ = send.try_send(Ok(found.map(Arrival::Ready)));
        receive
    }

    fn discard_staging(&self, staging: &std::path::Path) {
        self.discarded.lock().unwrap().push(staging.to_path_buf());
    }

    fn clipboard(&self) -> Reply<Option<Clip>> {
        if self.hold_clipboard.load(SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            self.clipboards.lock().unwrap().push(sender);
            return receiver;
        }
        self.demo.clipboard()
    }

    fn set_clipboard(&self, items: Vec<Target>, cut: bool) -> Reply<Clip> {
        self.log.lock().unwrap().clipboard += 1;
        self.demo.set_clipboard(items, cut)
    }

    fn clear_clipboard(&self, sequence: u32) -> Reply<()> {
        self.log.lock().unwrap().cleared.push(sequence);
        self.demo.clear_clipboard(sequence)
    }
}

fn names_of(targets: &[Target]) -> Vec<String> {
    targets
        .iter()
        .map(|t| t.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn recycled(request: &Request) -> Vec<String> {
    match request {
        Request::Recycle { items } => names_of(items),
        other => panic!("不是丟回收筒：{other:?}"),
    }
}

fn finished(source: &str, result: ItemResult) -> OpEvent {
    OpEvent::Finished(Outcome {
        items: vec![ItemOutcome {
            source: source.into(),
            result,
        }],
        cancelled: false,
        undo: None,
        notes: Vec::new(),
    })
}

impl App {
    pub(super) fn pick(&mut self, name: &str) {
        self.click_item(name, ClickOptions::new());
    }

    pub(super) fn advance(&mut self, millis: u64) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(millis));
        self.settle();
    }

    pub(super) fn has(&mut self, id: &str) -> bool {
        let id = id.to_owned();
        self.cx.update(|window, _| window.try_find(id).is_some())
    }

    fn read_list_focused(&mut self) -> bool {
        let main = self.main.clone();
        self.cx.update(|window, cx| {
            let main = main.read(cx);
            main.panes[&main.active_id()].focus.is_focused(window)
        })
    }

    fn rename_text(&mut self) -> String {
        self.main.read_with(&self.cx, |m, cx| {
            m.rename_input.read(cx).value().to_string()
        })
    }

    fn renaming(&mut self) -> Option<String> {
        self.read(|m| {
            m.files
                .rename
                .as_ref()
                .map(|r| names_of(std::slice::from_ref(&r.target))[0].clone())
        })
    }

    pub(super) fn right_click_item(&mut self, name: &str) {
        let at = self.center(name);
        self.press(at, MouseButton::Right, 1);
    }

    fn reports(&mut self) -> String {
        self.read(|m| format!("{:?}", m.files.reports))
    }

    pub(super) fn toast(&mut self) -> String {
        self.read(|m| {
            m.files
                .toast
                .as_ref()
                .map_or_else(String::new, |t| t.text.to_string())
        })
    }

    /// 外面的程式做了一件事（不經過畫面）。
    pub(super) fn outside(&mut self, request: Request) {
        let plan = self.ops.demo.prepare(request).try_recv().unwrap().unwrap();
        drop(self.ops.demo.start(plan, Vec::new()));
        self.settle();
    }

    fn target(&mut self, name: &str) -> Target {
        let row = self.row(name);
        self.read(|m| {
            let entry = m.ws.pane().listing.entry(row).unwrap();
            Target {
                path: entry.location.clone(),
                id: entry.id,
            }
        })
    }
}

#[gpui_kit::test]
fn delete_key_fixes_targets_when_pressed(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("main.rs");
    app.keys("delete");
    // 檢查還沒回來：使用者改選別的、排序倒過來。
    app.pick("README.md");
    app.cx
        .update(|window, cx| window.click(("sort", 0usize), cx));
    app.settle();
    app.ops.release_prepare();
    app.settle();
    let started = app.ops.started();
    assert_eq!(recycled(&started[0].0), ["main.rs"]);
    assert!(!app.names().contains(&"main.rs".to_owned()));
    assert!(app.names().contains(&"README.md".to_owned()));
    assert_eq!(app.toast(), "已丟到資源回收筒 1 個");
}

#[gpui_kit::test]
fn the_menu_acts_on_what_was_selected_when_it_opened(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.right_click_item("main.rs");
    assert!(app.has("context-menu"));
    // 沒選取的項目按右鍵會先選它。
    assert_eq!(app.selected_names(), ["main.rs"]);
    app.change_behind_the_screen(|l| {
        let row = l.row_of_path(&Path::new(PROJECT).join("README.md"));
        l.click(row.unwrap());
    });
    app.click("丟到資源回收筒");
    assert_eq!(recycled(&app.ops.prepared()[0]), ["main.rs"]);
}

#[gpui_kit::test]
fn a_replaced_file_is_left_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("main.rs");
    app.keys("delete");
    // 同一個名稱換成另一個檔。
    let old = app.target("main.rs");
    let readme = app.target("README.md");
    app.outside(Request::Recycle { items: vec![old] });
    app.outside(Request::Rename {
        item: readme,
        name: "main.rs".into(),
    });
    app.ops.release_prepare();
    app.settle();
    assert!(app.ops.started().is_empty());
    assert!(app.names().contains(&"main.rs".to_owned()));
    assert!(app.reports().contains("已經不是畫面上看到的那一個"));
}

#[gpui_kit::test]
fn renaming_stays_on_its_item_when_the_list_changes(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2");
    assert_eq!(app.renaming().as_deref(), Some("main.rs"));
    assert!(app.has("rename-box"));
    let before = app.row("main.rs");
    app.outside(Request::CreateFolder {
        parent: PROJECT.into(),
        name: "aaa".into(),
    });
    assert_eq!(app.row("main.rs"), before + 1);
    assert_eq!(app.renaming().as_deref(), Some("main.rs"));
    // 主檔名已選取，直接打字只換主檔名。
    app.type_text("app");
    assert_eq!(app.rename_text(), "app.rs");
    app.keys("enter");
    assert!(app.names().contains(&"app.rs".to_owned()));
    assert_eq!(app.selected_names(), ["app.rs"]);
    assert_eq!(app.renaming(), None);
}

#[gpui_kit::test]
fn renaming_is_cancelled_when_the_item_disappears(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2");
    let item = app.target("main.rs");
    app.outside(Request::Recycle { items: vec![item] });
    assert_eq!(app.renaming(), None);
    assert!(app.notice().contains("不在了"));
    assert_eq!(app.ops.prepared().len(), 0);
}

#[gpui_kit::test]
fn rename_errors_stay_beside_the_box_with_the_typed_text(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("Cargo.toml");
    app.keys("enter");
    // 換了副檔名先問。
    assert!(app.has("extension-no"));
    app.click("extension-yes");
    assert!(app.has("rename-note"));
    assert_eq!(app.rename_text(), "Cargo.toml");
    assert!(app.ops.started().is_empty());
    app.keys("ctrl-a");
    app.type_text("a?b.rs");
    app.keys("enter");
    assert!(app.has("rename-note"));
    assert_eq!(app.rename_text(), "a?b.rs");
    app.keys("escape");
    assert_eq!(app.renaming(), None);
    assert!(app.ops.started().is_empty());
}

#[gpui_kit::test]
fn changing_the_extension_asks_and_clicking_elsewhere_confirms(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("main.txt");
    app.keys("enter");
    app.keys("escape");
    assert!(!app.has("extension-no"));
    assert_eq!(app.rename_text(), "main.txt");
    assert!(app.ops.prepared().is_empty());
    app.keys("escape");
    app.keys("f2");
    app.type_text("改好的");
    app.pick("README.md");
    app.pick("README.md");
    assert!(app.names().contains(&"改好的.rs".to_owned()));
    // 使用者已經點了別的，不把他拉回去。
    assert_eq!(app.selected_names(), ["README.md"]);
    // 名稱沒變就不做。
    app.keys("f2 enter");
    assert_eq!(app.ops.prepared().len(), 1);
}

#[gpui_kit::test]
fn escape_and_cancel_never_start_and_conflicts_default_to_skip(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    app.submit(DEST);
    app.keys("ctrl-v");
    assert!(app.has("dialog"));
    app.keys("escape");
    assert!(!app.has("dialog"));
    app.keys("ctrl-v");
    app.click("dialog-cancel");
    assert!(app.ops.started().is_empty());
    app.keys("ctrl-v");
    app.click("dialog-continue");
    let started = app.ops.started();
    assert_eq!(started[0].1, [Choice::Skip]);
    // 自己選的略過不算出問題，不留面板。
    assert_eq!(app.toast(), "已複製 0 個，略過 1 個");
    assert_eq!(app.read(|m| m.files.reports.len()), 0);
    // 全部套用。
    app.keys("ctrl-v");
    app.click("all-keep");
    app.click("dialog-continue");
    assert_eq!(app.ops.started()[1].1, [Choice::KeepBoth]);
    assert_eq!(app.selected_names(), ["會取代的 (2).txt"]);
}

#[gpui_kit::test]
fn blocked_items_are_listed_before_continuing(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("超大影片.mp4");
    app.click_item("使用中.docx", ctrl());
    app.keys("delete");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Confirm { .. }))));
    app.keys("escape");
    assert!(app.ops.started().is_empty());
    app.keys("delete");
    app.click("dialog-continue");
    let reports = app.reports();
    assert!(reports.contains("上限大"), "{reports}");
    assert!(reports.contains("正在使用"), "{reports}");
    app.advance(9_000);
    assert_eq!(app.read(|m| m.files.reports.len()), 1, "沒成功的面板要留著");
    app.cx
        .update(|window, cx| window.click(("report-close", 0usize), cx));
    app.settle();
    assert_eq!(app.read(|m| m.files.reports.len()), 0);
}

#[gpui_kit::test]
fn uncertain_is_said_as_uncertain(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("不確定.dat");
    app.keys("delete");
    let title = app.read(|m| m.files.reports[0].title.clone());
    assert!(title.contains("不確定有沒有做完"), "{title}");
    assert!(!app.reports().contains("失敗"));
    assert_eq!(app.toast(), "");
}

#[gpui_kit::test]
fn success_line_goes_away_but_ctrl_z_still_works(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("delete");
    assert!(app.has("toast") && app.has("toast-undo"));
    app.advance(8_100);
    assert!(!app.has("toast"));
    app.keys("ctrl-z");
    assert!(app.names().contains(&"main.rs".to_owned()));
    assert!(app.toast().starts_with("已復原"), "{}", app.toast());
    app.keys("ctrl-z");
    assert_eq!(app.ops.prepared().len(), 2, "沒有可以復原的就什麼都不做");
}

#[gpui_kit::test]
fn input_boxes_keep_delete_cut_paste_and_undo(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("delete");
    app.pick("README.md");
    let keys = "delete ctrl-a ctrl-x ctrl-v ctrl-z shift-delete ctrl-c ctrl-shift-n";
    let before = app.ops.prepared().len();
    for open_box in ["ctrl-f", "ctrl-l", "f2"] {
        app.pick("README.md");
        app.keys(open_box);
        app.keys(keys);
        assert_eq!(app.ops.prepared().len(), before, "{open_box}");
        assert_eq!(app.ops.log.lock().unwrap().clipboard, 0, "{open_box}");
        app.keys("escape");
    }
}

#[gpui_kit::test]
fn composing_in_the_rename_box_ignores_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2");
    let input = app.read(|m| m.rename_input.clone());
    input.update_in(&mut app.cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, "ㄓ", None, window, cx);
    });
    app.settle();
    app.keys("enter escape delete f2");
    assert_eq!(app.renaming().as_deref(), Some("main.rs"));
    assert!(input.read_with(&app.cx, |input, _| input.is_composing()));
    assert!(app.ops.prepared().is_empty());
}

#[gpui_kit::test]
fn shift_delete_only_explains(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("shift-delete");
    assert_eq!(app.notice(), "這個程式不會永久刪除檔案");
    assert!(app.ops.prepared().is_empty());
}

#[gpui_kit::test]
fn without_file_operations_nothing_is_pretended(cx: &mut TestAppContext) {
    let fake = fake();
    let ops = Arc::new(FakeOps::new(fake.demo.file_ops()));
    let mut app = open_app(cx, fake, ops, false, Some(PROJECT), None);
    app.pick("main.rs");
    for keys in ["delete", "ctrl-c", "ctrl-x", "ctrl-v", "f2", "ctrl-shift-n"] {
        app.keys(keys);
        assert_eq!(app.notice(), unavailable(), "{keys}");
    }
    app.right_click_item("main.rs");
    assert!(!app.has("改名"), "不能用的項目不顯示");
    assert!(app.ops.prepared().is_empty());
    assert!(app.names().contains(&"main.rs".to_owned()));
}

#[gpui_kit::test]
fn cut_is_dimmed_until_pasted_and_cleared_only_when_all_done(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("大型備份.zip");
    app.keys("ctrl-x");
    assert!(app.read(|m| m.files.cut.is_some()));
    app.submit(DEST);
    app.keys("ctrl-v");
    assert!(app.read(|m| m.files.cut.is_none()));
    assert_eq!(app.ops.log.lock().unwrap().cleared.len(), 1);
    assert_eq!(app.selected_names(), ["大型備份.zip"]);
    // 有一項沒成功就不清剪貼簿。
    app.submit(ACTIONS);
    app.pick("使用中.docx");
    app.keys("ctrl-x");
    app.submit(DEST);
    app.keys("ctrl-v");
    assert_eq!(app.ops.log.lock().unwrap().cleared.len(), 1);
}

#[gpui_kit::test]
fn new_folder_is_selected_unless_the_user_moved_on(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-shift-n");
    assert_eq!(app.selected_names(), ["新增資料夾"]);
    // 直接進入改名、全選；Esc 保留預設名稱。
    assert_eq!(app.renaming().as_deref(), Some("新增資料夾"));
    app.keys("escape");
    assert_eq!(app.renaming(), None);
    assert!(app.names().contains(&"新增資料夾".to_owned()));
    app.keys("ctrl-shift-n");
    assert_eq!(app.renaming().as_deref(), Some("新增資料夾 (2)"));
    app.type_text("整個換掉");
    assert_eq!(app.rename_text(), "整個換掉");
    app.keys("escape ctrl-z");
    app.ops.hold_jobs.store(true, SeqCst);
    app.keys("ctrl-shift-n");
    app.pick("README.md");
    let path = Path::new(PROJECT).join("新增資料夾 (2)");
    let done = ItemResult::Done {
        now: Some(path.clone()),
    };
    app.outside(Request::CreateFolder {
        parent: PROJECT.into(),
        name: "新增資料夾 (2)".into(),
    });
    app.ops.send(0, finished(path.to_str().unwrap(), done));
    app.settle();
    assert_eq!(app.selected_names(), ["README.md"]);
    assert_eq!(app.renaming(), None);
}

#[gpui_kit::test]
fn pasting_a_cut_waits_while_one_of_its_items_is_busy(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    app.click_item("大型備份.zip", ctrl());
    app.keys("ctrl-x");
    let cut = app.read(|m| m.files.cut.clone());
    app.submit(DEST);
    app.keys("ctrl-v");
    assert_eq!(app.notice(), "有項目還在處理中，等它做完再貼上。");
    assert_eq!(app.ops.prepared().len(), 1, "整批不做");
    assert_eq!(app.ops.started().len(), 1);
    assert_eq!(app.read(|m| m.files.cut.clone()), cut);
    assert!(app.ops.log.lock().unwrap().cleared.is_empty());
}

#[gpui_kit::test]
fn an_undo_that_can_never_work_does_not_block_older_ones(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("delete");
    app.keys("ctrl-shift-n");
    app.keys("escape");
    // 新資料夾被別人拿掉了。
    let folder = app.target("新增資料夾");
    app.outside(Request::Recycle {
        items: vec![folder],
    });
    app.keys("ctrl-z");
    let reports = app.reports();
    assert!(reports.contains("這一步不能復原了"), "{reports}");
    app.keys("ctrl-z");
    assert!(app.names().contains(&"main.rs".to_owned()));
}

#[gpui_kit::test]
fn closing_waits_for_what_is_still_being_checked(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    assert!(!app.cx.simulate_close(), "還在檢查");
    app.settle();
    app.click("close-wait");
    assert_eq!(app.cx.windows().len(), 1);
    // 關閉流程開始後不再接新的動作。
    app.pick("大型備份.zip");
    app.keys("delete");
    assert_eq!(app.ops.prepared().len(), 1);
    app.ops.release_prepare();
    app.settle();
    assert_eq!(app.ops.started().len(), 1, "先前要求的照做");
    assert_eq!(app.cx.windows().len(), 1, "做完才關");
    app.ops.send(0, nothing_done());
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn closing_waits_for_a_question_and_then_closes(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    app.submit(DEST);
    app.keys("ctrl-v");
    assert!(!app.cx.simulate_close(), "正在問的也算");
    app.settle();
    app.click("close-wait");
    assert_eq!(app.cx.windows().len(), 1);
    app.cx
        .update(|window, cx| window.click("dialog-cancel", cx));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn stop_and_close_starts_nothing_more(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    // 第二件還在檢查。
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("大型備份.zip");
    app.keys("delete");
    assert!(!app.cx.simulate_close());
    app.settle();
    app.click("close-stop");
    app.ops.release_prepare();
    app.settle();
    assert_eq!(app.ops.started().len(), 1, "還在檢查的不可以再開始");
    let prepared = app.ops.prepared().len();
    app.pick("超大影片.mp4");
    app.keys("delete");
    assert_eq!(app.ops.prepared().len(), prepared);
    assert!(app.ops.cancelled(0));
}

pub(super) fn nothing_done() -> OpEvent {
    OpEvent::Finished(Outcome {
        items: Vec::new(),
        cancelled: false,
        undo: None,
        notes: Vec::new(),
    })
}

#[gpui_kit::test]
fn a_stalled_job_can_be_left_behind(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    assert!(!app.cx.simulate_close());
    app.settle();
    assert!(!app.has("close-now"), "還在做的不可以直接關");
    app.click("close-stop");
    // 停不下來：再問一次，這時才可以直接關。
    app.ops.send(0, OpEvent::Stalled);
    app.settle();
    assert!(app.has("close-now"));
    app.cx.update(|window, cx| window.click("close-now", cx));
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn a_copy_can_be_paused_resumed_and_a_queued_one_started_now(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    app.keys("ctrl-v");
    app.keys("ctrl-v");
    let [first, second] = app.read(|m| [m.files.running[0].key, m.files.running[1].key]);
    app.ops.send(0, OpEvent::Progress(Default::default()));
    app.ops.send(1, OpEvent::Queued);
    app.advance(1_500);
    app.click("jobs-toggle");
    let gate = |app: &App, job: usize| app.ops.jobs.lock().unwrap()[job].gate.clone();
    let tap = |app: &mut App, id: (&'static str, u64)| {
        app.cx
            .update(|window, cx| window.click((id.0, id.1 as usize), cx));
        app.settle();
    };
    let shown = |app: &mut App, id: (&'static str, u64)| {
        app.cx
            .update(|window, _| window.try_find((id.0, id.1 as usize)).is_some())
    };
    assert!(shown(&mut app, ("start-job", second)) && !shown(&mut app, ("start-job", first)));
    assert!(!shown(&mut app, ("pause-job", second)));
    tap(&mut app, ("pause-job", first));
    assert!(gate(&app, 0).paused());
    let status = app.read(|m| fm_app::job_status(&m.files.running[0]));
    assert!(status.starts_with("已暫停"), "{status}");
    tap(&mut app, ("pause-job", first));
    assert!(!gate(&app, 0).paused());
    tap(&mut app, ("start-job", second));
    assert!(gate(&app, 1).starts_now());
    assert!(shown(&mut app, ("pause-job", second)));
    // 暫停中照樣能取消。
    tap(&mut app, ("pause-job", second));
    tap(&mut app, ("cancel-job", second));
    assert!(app.ops.cancelled(1));
}

#[gpui_kit::test]
fn waiting_to_close_resumes_what_was_paused(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    app.keys("ctrl-v");
    let gate = app.ops.jobs.lock().unwrap()[0].gate.clone();
    gate.pause(true);
    let closed = app
        .main
        .update_in(&mut app.cx, |m, w, cx| m.request_close(w, cx));
    assert!(!closed);
    app.settle();
    app.click("close-wait");
    assert!(!gate.paused());
}

#[gpui_kit::test]
fn cancelling_a_slow_check_gives_things_back(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("other.rs");
    app.keys("enter");
    let cancel = |app: &mut App| {
        app.advance(1_100);
        app.click("jobs-toggle");
        let key = app.read(|m| m.files.preparing[0].key);
        app.cx
            .update(|window, cx| window.click(("cancel-check", key as usize), cx));
        app.settle();
    };
    cancel(&mut app);
    assert_eq!(app.renaming(), None);
    app.keys("f2");
    assert_eq!(app.renaming().as_deref(), Some("main.rs"), "之後還能改名");
    app.keys("escape");
    // 取消復原的檢查，標記要留著。
    app.ops.hold_prepare.store(false, SeqCst);
    app.keys("delete");
    app.ops.hold_prepare.store(true, SeqCst);
    app.keys("ctrl-z");
    cancel(&mut app);
    assert!(app.read(|m| m.next_undo().is_some()));
}

#[gpui_kit::test]
fn each_conflict_says_which_folder_it_comes_from(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.pick("會取代的.txt");
    app.keys("ctrl-c");
    app.submit(DEST);
    app.keys("ctrl-v");
    assert!(app.has("from-folder-0") && app.has("at-folder-0"));
}

#[gpui_kit::test]
fn watching_is_released_before_a_folder_is_moved_and_the_pane_follows(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let sub = Path::new(ACTIONS).join("子資料夾");
    // 右欄正在看要搬走的資料夾。
    app.keys("f9");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.submit(sub.to_str().unwrap());
    assert_eq!(app.fake.demo.watching(&sub), 1);
    app.cx
        .update(|window, cx| window.click(("pane", 0usize), cx));
    app.settle();
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("子資料夾");
    app.keys("ctrl-x");
    app.submit(DEST);
    app.keys("ctrl-v");
    app.click("all-keep");
    app.click("dialog-continue");
    assert_eq!(app.ops.started().len(), 1);
    assert_eq!(app.fake.demo.watching(&sub), 0, "動手前要放開監看");
    let moved = Path::new(DEST).join("子資料夾 (2)");
    let done = ItemResult::Done {
        now: Some(moved.clone()),
    };
    app.ops.send(0, finished(sub.to_str().unwrap(), done));
    app.settle();
    let right = app.read(|m| m.ws.tab().panes[1].location.clone());
    assert_eq!(right, Location::Folder(moved.clone()));
    assert_eq!(app.fake.demo.watching(&moved), 1);
}

#[gpui_kit::test]
fn a_recycled_folder_sends_its_viewer_up(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.keys("ctrl-t");
    let sub = Path::new(ACTIONS).join("子資料夾");
    app.submit(sub.to_str().unwrap());
    app.keys("ctrl-shift-tab");
    app.pick("子資料夾");
    app.keys("delete");
    app.keys("ctrl-tab");
    assert_eq!(app.location(), ACTIONS);
}

#[gpui_kit::test]
fn slow_jobs_show_progress_queue_and_cancel(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    assert!(!app.has("jobs-toggle"), "一秒內不顯示進度");
    app.advance(1_100);
    app.click("jobs-toggle");
    assert!(app.has("job-list"));
    app.ops.send(0, OpEvent::Queued);
    app.settle();
    assert_eq!(app.read(|m| m.files.running[0].state), JobState::Queued);
    app.ops.send(0, OpEvent::Stalled);
    app.settle();
    let text = app.read(|m| fm_app::job_status(&m.files.running[0]));
    assert_eq!(text, "沒有回應，還不確定有沒有做完");
    let key = app.read(|m| m.files.running[0].key);
    app.cx
        .update(|window, cx| window.click(("cancel-job", key as usize), cx));
    app.settle();
    assert!(app.ops.cancelled(0));
}

#[gpui_kit::test]
fn closing_with_work_left_asks_three_ways(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    app.ops.hold_jobs.store(true, SeqCst);
    app.pick("會取代的.txt");
    app.keys("delete");
    assert!(!app.cx.simulate_close());
    app.settle();
    assert!(app.has("close-wait") && app.has("close-stop"));
    app.click("close-cancel");
    assert!(!app.ops.cancelled(0));
    assert!(!app.cx.simulate_close());
    app.settle();
    app.click("close-wait");
    assert!(!app.ops.cancelled(0));
    assert!(app.read(|m| m.files.closing));
    app.main.update(&mut app.cx, |m, _| m.files.closing = false);
    assert!(!app.cx.simulate_close());
    app.settle();
    app.click("close-stop");
    assert!(app.ops.cancelled(0));
    assert!(app.read(|m| m.files.closing));
}

#[gpui_kit::test]
fn unfinished_work_is_listed_and_dismissed(cx: &mut TestAppContext) {
    let fake = fake();
    let left = Unfinished {
        id: "old-1".into(),
        started: SystemTime::UNIX_EPOCH,
        label: r"複製 2 個項目到 D:\備份".into(),
        items: vec![(r"C:\a".into(), Some(r"D:\備份\a".into()))],
        notes: vec!["舊的在資源回收筒".into()],
    };
    let demo = fake.demo.file_ops().with_unfinished(vec![left]);
    let ops = Arc::new(FakeOps::new(demo));
    let mut app = open_app(cx, fake, ops, true, Some(PROJECT), None);
    assert!(app.has("unfinished-ok"));
    app.click("unfinished-ok");
    assert_eq!(app.ops.log.lock().unwrap().dismissed, ["old-1"]);
    assert!(app.ops.started().is_empty());
}

#[gpui_kit::test]
fn the_menu_opens_the_item_that_was_right_clicked(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("Cargo.toml");
    app.click_item("main.rs", ctrl());
    app.right_click_item("Cargo.toml");
    app.click("開啟");
    let opened = app.fake.demo.opened.lock().unwrap().clone();
    assert_eq!(opened, [Path::new(PROJECT).join("Cargo.toml")]);
    // 選取與游標沒有被右鍵改掉。
    assert_eq!(app.selected(), 2);
    // 整批的命令仍是整個選取。
    app.right_click_item("Cargo.toml");
    app.click("複製");
    assert_eq!(app.notice(), "已複製 2 個");
    app.right_click_item("Cargo.toml");
    app.click("改名");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::RenameMany(_)))));
    app.keys("escape");
    app.right_click_item("Cargo.toml");
    app.click("丟到資源回收筒");
    let mut names = recycled(&app.ops.prepared()[0]);
    names.sort();
    assert_eq!(names, ["Cargo.toml", "main.rs"]);
}

#[gpui_kit::test]
fn the_menu_on_empty_space_has_nothing_to_open(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let first = app.names()[0].clone();
    let blank = app.center(&first);
    app.pick("README.md");
    // 過濾到一個都不剩：畫面中間是說明文字，選取還記著。
    app.keys("ctrl-f");
    app.type_text("沒有這個名字");
    assert!(app.names().is_empty());
    app.press(blank, MouseButton::Right, 1);
    assert!(app.has("context-menu"));
    let can_open = app.read(|m| {
        let menu = m.files.menu.as_ref().unwrap();
        m.menu_enabled(menu, MenuCommand::Open)
    });
    assert!(!can_open);
}

fn address_focused(app: &mut App) -> bool {
    let address = app.read(|m| m.address.clone());
    app.cx
        .update(|window, cx| address.focus_handle(cx).is_focused(window))
}

fn filter_focused(app: &mut App) -> bool {
    let filter = app.read(|m| m.filter.clone());
    app.cx
        .update(|window, cx| filter.focus_handle(cx).is_focused(window))
}

fn address_text(app: &mut App) -> String {
    app.main
        .read_with(&app.cx, |m, cx| m.address.read(cx).value().to_string())
}

/// 送出一個會被整個擋下的丟棄，檢查停住。
fn hold_a_blocked_delete(app: &mut App) {
    app.ops.hold_prepare.store(true, SeqCst);
    app.pick("超大影片.mp4");
    app.keys("delete");
}

#[gpui_kit::test]
fn a_check_with_nothing_to_do_leaves_the_address_box_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    hold_a_blocked_delete(&mut app);
    app.keys("ctrl-l");
    app.type_text("abc");
    app.ops.release_prepare();
    app.settle();
    assert!(app.reports().contains("上限大"), "{}", app.reports());
    assert!(app.ops.started().is_empty());
    assert!(address_focused(&mut app));
    assert!(app.read(|m| m.address_editing));
    app.keys("home delete");
    assert_eq!(address_text(&mut app), "bc");
    assert_eq!(app.ops.prepared().len(), 1);
    assert!(app.names().contains(&"超大影片.mp4".to_owned()));
}

#[gpui_kit::test]
fn a_check_with_nothing_to_do_leaves_the_filter_box_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    hold_a_blocked_delete(&mut app);
    app.keys("ctrl-f");
    app.type_text("超大");
    app.ops.release_prepare();
    app.settle();
    assert!(filter_focused(&mut app));
    app.keys("home delete");
    assert_eq!(app.filter_text(), "大");
    assert_eq!(app.ops.prepared().len(), 1);
}

#[gpui_kit::test]
fn a_question_from_the_background_gives_the_box_back(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    for keys in ["ctrl-l", "ctrl-f"] {
        app.ops.hold_prepare.store(true, SeqCst);
        app.pick("超大影片.mp4");
        app.click_item("使用中.docx", ctrl());
        app.keys("delete");
        app.keys(keys);
        app.type_text("abc");
        app.ops.release_prepare();
        app.settle();
        assert!(app.has("dialog"));
        app.keys("escape");
        assert!(!app.has("dialog"));
        let prepared = app.ops.prepared().len();
        app.keys("home delete");
        if keys == "ctrl-l" {
            assert!(address_focused(&mut app));
            assert_eq!(address_text(&mut app), "bc");
            app.keys("escape");
        } else {
            assert!(filter_focused(&mut app));
            assert_eq!(app.filter_text(), "bc");
        }
        assert_eq!(app.ops.prepared().len(), prepared);
    }
    // 在清單上按出來的照舊回到清單。
    app.ops.hold_prepare.store(false, SeqCst);
    app.keys("escape");
    app.pick("超大影片.mp4");
    app.click_item("使用中.docx", ctrl());
    app.keys("delete");
    assert!(app.has("dialog"));
    app.keys("escape");
    assert!(app.read_list_focused());
}

#[gpui_kit::test]
fn a_rename_that_vanishes_elsewhere_does_not_take_the_focus(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("a?b.rs");
    app.keys("enter");
    assert!(app.has("rename-note"));
    app.keys("ctrl-f");
    app.type_text("main");
    let item = app.target("main.rs");
    app.outside(Request::Recycle { items: vec![item] });
    assert_eq!(app.renaming(), None);
    assert!(filter_focused(&mut app));
    app.keys("home delete");
    assert_eq!(app.filter_text(), "ain");
    // 只有改名那一次，Delete 沒有丟任何東西。
    assert_eq!(app.ops.prepared().len(), 1);
}

/// 改了副檔名、還沒按 Enter 就點了別的地方，跳出「改副檔名？」。
fn leave_while_renaming(app: &mut App, elsewhere: &str) {
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("main.txt");
    match elsewhere {
        "close-tab" => app
            .cx
            .update(|window, cx| window.click(("close-tab", 1usize), cx)),
        "tab" => app
            .cx
            .update(|window, cx| window.click(("tab", 0usize), cx)),
        id => {
            let id = id.to_owned();
            app.cx.update(|window, cx| window.click(id, cx))
        }
    }
    app.settle();
    assert!(app.has("extension-no"), "{elsewhere}");
}

#[gpui_kit::test]
fn going_back_to_a_rename_that_left_the_screen_drops_it(cx: &mut TestAppContext) {
    for elsewhere in ["this-pc", "tab", "close-tab"] {
        for answer in ["extension-no", "escape"] {
            let mut app = open(cx, PROJECT);
            if elsewhere != "this-pc" {
                app.click("new-tab");
            }
            leave_while_renaming(&mut app, elsewhere);
            if answer == "escape" {
                app.keys("escape");
            } else {
                app.click(answer);
            }
            let case = format!("{elsewhere} {answer}");
            assert!(!app.has("dialog"), "{case}");
            assert_eq!(app.renaming(), None, "{case}");
            assert!(app.read_list_focused(), "{case}");
            // 之後點哪裡都不再問，Delete 作用在清單上看得到的東西。
            app.click("this-pc");
            assert!(!app.has("dialog"), "{case}");
            app.keys("delete");
            assert!(app.ops.prepared().is_empty(), "{case}");
        }
    }
}

#[gpui_kit::test]
fn a_dialog_closing_does_not_focus_a_rename_box_out_of_sight(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click("new-tab");
    app.pick("main.rs");
    app.keys("f2 ctrl-a");
    app.type_text("a?b.rs");
    app.keys("enter");
    assert!(app.has("rename-note"));
    // 改不成的框留在右邊那個分頁，切走之後開一個對話框再關掉。
    app.cx
        .update(|window, cx| window.click(("tab", 0usize), cx));
    app.settle();
    // 看不到又閒著的框收掉了，不會鎖住這一頁的拖放。
    assert_eq!(app.renaming(), None);
    app.pick("README.md");
    app.click_item("main.rs", ctrl());
    app.keys("f2");
    assert!(app.has("dialog"));
    app.keys("escape");
    assert!(app.read_list_focused());
}

#[gpui_kit::test]
fn a_check_with_nothing_to_do_redraws_without_any_input(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    hold_a_blocked_delete(&mut app);
    app.advance(1_100);
    app.ops.release_prepare();
    // 不按鍵、不點滑鼠、不代為重畫。
    app.cx.run_until_parked();
    let shown = app
        .cx
        .update(|window, _| window.try_find(("report", 0usize)).is_some());
    assert!(shown);
}

#[gpui_kit::test]
fn going_back_to_a_rename_scrolled_out_of_view_brings_the_row_back(cx: &mut TestAppContext) {
    for answer in ["extension-no", "escape"] {
        let mut app = open(cx, r"D:\相片");
        app.pick("IMG_0001.jpg");
        app.keys("f2 ctrl-a");
        app.type_text("改.txt");
        app.keys("ctrl-f");
        assert!(app.has("extension-no"), "{answer}");
        // 問題還開著的時候清單被捲走（例如外面多了檔案、重新排序）。
        app.main.update(&mut app.cx, |m, cx| {
            let ui = &m.panes[&m.active_id()];
            ui.scroll.scroll_to_item(200, ScrollStrategy::Top);
            cx.notify();
        });
        app.settle();
        assert!(!app.has("rename-box"), "{answer}");
        if answer == "escape" {
            app.keys("escape");
        } else {
            app.click(answer);
        }
        assert!(app.has("rename-box"), "{answer}");
        assert_eq!(app.rename_text(), "改.txt");
        app.keys("escape");
        assert_eq!(app.renaming(), None, "{answer}");
        assert!(app.read_list_focused(), "{answer}");
    }
}

#[gpui_kit::test]
fn tab_renames_this_one_and_moves_to_the_next(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let names = app.names();
    let at = names.iter().position(|n| n == "main.rs").unwrap();
    let next = names[at + 1].clone();
    app.pick("main.rs");
    app.keys("f2");
    // 沒改就按 Tab：直接換下一個，再按 Shift+Tab 回來。
    app.keys("tab");
    assert_eq!(app.renaming().as_deref(), Some(next.as_str()));
    app.keys("shift-tab");
    assert_eq!(app.renaming().as_deref(), Some("main.rs"));
    app.type_text("app");
    app.keys("tab");
    assert!(app.names().contains(&"app.rs".to_owned()));
    assert_eq!(app.renaming().as_deref(), Some(next.as_str()));
    app.keys("escape");
    assert_eq!(app.renaming(), None);
}

/// AI 提議的搬移排隊中、暫停中：AI 查得到狀態，關視窗選「等它做完」會繼續，做完照樣回覆。
#[gpui_kit::test]
fn an_ai_proposed_move_waits_in_line_and_survives_pause_and_waiting_to_close(
    cx: &mut TestAppContext,
) {
    use fm_core::ai_job::{AiJob, AiTicket, JobStatus};
    use fm_core::remote::{AiWork, Propose};

    let remote = Arc::new(fm_app::demo::DemoRemote::new(true));
    let backend = remote.clone();
    let mut app = open_extra(cx, ACTIONS, None, move |_, options| {
        options.remote = Some(backend);
    });
    app.ops.hold_jobs.store(true, SeqCst);
    // AI 視窗按確定前會看磁碟上的檔還在不在：用真的暫時檔（動作仍是假的）。
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-ai-move-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let base = std::fs::canonicalize(&base).unwrap();
    let base = PathBuf::from(base.to_str().unwrap().trim_start_matches(r"\\?\"));
    let from = base.join("會取代的.txt");
    std::fs::write(&from, b"x").unwrap();
    let into = base.join("到這裡");
    std::fs::create_dir_all(&into).unwrap();
    app.main.update(&mut app.cx, |m, cx| {
        m.settings.remote.enabled = true;
        m.settings
            .remote
            .allow
            .set(fm_core::remote::AiSwitch::Propose, true);
        m.settings.remote.folders = vec![base.clone()];
        cx.notify();
    });
    let job = AiJob::new(7, "propose_move", String::new(), vec![from.clone()]);
    remote.ask_run(
        AiTicket(job.clone()),
        AiWork::Propose(Propose::Move {
            paths: vec![from.clone()],
            into: into.clone(),
            replace: false,
        }),
    );
    app.settle();
    app.advance(1_500);
    app.ops.hold_prepare.store(true, SeqCst);
    app.click("ai-ask-ok");
    // 假的檔案操作認不得暫時資料夾：計畫改用示範檔案的同一種搬移。
    let (_, reply) = app
        .ops
        .prepares
        .lock()
        .unwrap()
        .pop()
        .expect("沒有送去準備");
    let demo = Request::Move {
        items: vec![Target {
            path: Path::new(ACTIONS).join("會取代的.txt"),
            id: None,
        }],
        into: PathBuf::from(PROJECT),
    };
    let mut plan = app.ops.demo.prepare(demo).try_recv().unwrap().unwrap();
    // 開工前還會核對位置：換回磁碟上真的那兩個。
    plan.request = Request::Move {
        items: vec![Target {
            path: from.clone(),
            id: None,
        }],
        into: into.clone(),
    };
    reply.try_send(Ok(plan)).unwrap();
    app.settle();
    assert_eq!(app.ops.jobs.lock().unwrap().len(), 1, "{:?}", job.status());

    app.ops.send(0, OpEvent::Queued);
    app.advance(1_500);
    assert_eq!(job.status(), JobStatus::Queued);

    let gate = app.ops.jobs.lock().unwrap()[0].gate.clone();
    gate.pause(true);
    let closed = app
        .main
        .update_in(&mut app.cx, |m, w, cx| m.request_close(w, cx));
    assert!(!closed);
    app.settle();
    app.click("close-wait");
    assert!(!gate.paused());

    // 做完：AI 拿得到結果，視窗照使用者說的關掉。
    app.ops
        .send(0, finished(&from.to_string_lossy(), ItemResult::Skipped));
    app.cx.run_until_parked();
    assert!(job.status().finished(), "{:?}", job.status());
    assert!(app.cx.windows().is_empty());
}
