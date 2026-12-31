//! 跟別的程式互相拖檔案：系統的拖放換成直接呼叫畫面的接口與假的拖出去。

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fm_core::api::{ErrorKind, FmError};
use fm_core::drag::Keys;
use fm_core::external::{Arrival, DropSink, Effect, Exchange, Incoming, Offer, Receiving, Step};
use fm_core::ops::{Progress, Request};
use gpui_kit::{Modifiers, point, px};

use super::*;

const ACTIONS: &str = r"D:\動作測試";

pub(super) type Outgoing = Arc<Mutex<Vec<(Vec<PathBuf>, bool)>>>;

/// 假的系統拖放：記下拖了什麼出去，回報設定好的結果。
struct Fake {
    sent: Outgoing,
    answer: Effect,
    /// 當作已經不在的路徑。
    gone: Gone,
}

pub(super) type Gone = Arc<Mutex<Vec<PathBuf>>>;

impl Exchange for Fake {
    fn register(&self, _: isize, _: Rc<dyn DropSink>) {}

    fn drag_out(&self, _: isize, paths: &[PathBuf], copy_only: bool) -> Effect {
        self.sent.lock().unwrap().push((paths.to_vec(), copy_only));
        self.answer
    }

    // 示範資料不在磁碟上：不能用預設的查法。
    fn missing(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let gone = self.gone.lock().unwrap();
        paths.iter().filter(|p| gone.contains(p)).cloned().collect()
    }
}

fn outside_files() -> Offer {
    let paths = vec![PathBuf::from(r"E:\別處\甲.txt")];
    Offer {
        count: 1,
        paths,
        copy_only: false,
    }
}

fn files(offer: &Offer) -> Incoming {
    Incoming {
        paths: offer.paths.clone(),
        staging: None,
        sequence: 0,
    }
}

fn shift() -> Keys {
    Keys {
        shift: true,
        ctrl: false,
    }
}

impl App {
    /// 停在上面；第二次問時這一格畫面的範圍已經登記好了。
    fn over(&mut self, offer: &Offer, at: Point<Pixels>, keys: Keys) -> Effect {
        let main = self.main.clone();
        let mut answer = Effect::None;
        for _ in 0..2 {
            answer = self.cx.update(|window, cx| {
                main.update(cx, |m, cx| m.external_over(offer, at, keys, window, cx))
            });
            self.settle();
        }
        answer
    }

    fn let_go(
        &mut self,
        offer: &Offer,
        at: Point<Pixels>,
        keys: Keys,
        content: Result<Incoming, FmError>,
    ) -> Effect {
        self.arrive(offer, at, keys, content.map(Arrival::Ready))
    }

    /// 內容還在背景讀的那種放下：回傳餵進度的那一端與取消旗標。
    fn let_go_coming(
        &mut self,
        offer: &Offer,
        at: Point<Pixels>,
    ) -> (Effect, async_channel::Sender<Step>, Arc<AtomicBool>) {
        let (send, steps) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let receiving = Receiving {
            steps,
            cancel: cancel.clone(),
        };
        let done = self.arrive(offer, at, Keys::default(), Ok(Arrival::Coming(receiving)));
        (done, send, cancel)
    }

    fn arrive(
        &mut self,
        offer: &Offer,
        at: Point<Pixels>,
        keys: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect {
        let main = self.main.clone();
        let answer = self.cx.update(|window, cx| {
            main.update(cx, |m, cx| {
                m.external_drop(offer, at, keys, content, window, cx)
            })
        });
        self.settle();
        answer
    }
}

#[gpui_kit::test]
fn files_from_another_program_copy_and_shift_moves(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = outside_files();
    let at = app.blank(0);
    assert_eq!(app.over(&offer, at, Keys::default()), Effect::Copy);
    assert!(app.read(|m| m.dragging()));
    assert!(app.drag_text().unwrap().starts_with("複製 1 個項目到"));
    assert_eq!(app.over(&offer, at, shift()), Effect::Move);
    assert!(app.drag_text().unwrap().starts_with("搬移"));

    let done = app.let_go(&offer, at, Keys::default(), Ok(files(&offer)));
    assert_eq!(done, Effect::Copy);
    assert!(!app.read(|m| m.dragging()));
    let Some(Request::Copy { items, into }) = app.requests().pop() else {
        panic!("應該是複製");
    };
    assert_eq!(into, Path::new(ACTIONS));
    assert_eq!(items[0].path, offer.paths[0]);

    // 上一件的對話框（示範資料裡沒有那個檔）先關掉。
    app.keys("escape");
    // 做完的訊息會讓清單矮一點，空白處重新量。
    let at = app.blank(0);
    assert_eq!(app.over(&offer, at, shift()), Effect::Move);
    assert_eq!(
        app.let_go(&offer, at, shift(), Ok(files(&offer))),
        Effect::Move
    );
    assert!(matches!(app.requests().pop(), Some(Request::Move { .. })));
}

#[gpui_kit::test]
fn a_folder_row_takes_the_drop_and_leaving_forgets_it(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = outside_files();
    let folder = app.at(0, "目的地");
    assert_eq!(app.over(&offer, folder, Keys::default()), Effect::Copy);
    assert!(app.drag_text().unwrap().ends_with("目的地"));
    app.cx.update(|_, cx| {
        app.main.update(cx, |m, cx| m.external_leave(cx));
    });
    app.settle();
    assert!(!app.read(|m| m.dragging()));
    // 視窗上沒有地方可放（標題列）。
    let title = point(px(200.), px(8.));
    assert_eq!(app.over(&offer, title, Keys::default()), Effect::None);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn attachments_are_copied_and_the_staging_is_given_back(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = Offer {
        paths: Vec::new(),
        count: 1,
        copy_only: true,
    };
    let at = app.blank(0);
    // 還不是檔案的東西按 Shift 也只是複製。
    assert_eq!(app.over(&offer, at, shift()), Effect::Copy);
    let staging = PathBuf::from(r"E:\暫存\一");
    let content = Incoming {
        paths: vec![staging.join("附件.pdf")],
        staging: Some(staging.clone()),
        sequence: 0,
    };
    assert_eq!(app.let_go(&offer, at, shift(), Ok(content)), Effect::Copy);
    assert!(matches!(app.requests().pop(), Some(Request::Copy { .. })));
    app.advance(5_000);
    assert_eq!(app.ops.discarded(), [staging]);
}

#[gpui_kit::test]
fn content_that_could_not_be_read_is_reported(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = Offer {
        paths: Vec::new(),
        count: 1,
        copy_only: true,
    };
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let failed = Err(FmError {
        kind: ErrorKind::Other,
        message: "內容不完整。".into(),
        code: None,
    });
    assert_eq!(
        app.let_go(&offer, at, Keys::default(), failed),
        Effect::None
    );
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn pasting_an_attachment_copies_it_and_cleans_up(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let staging = PathBuf::from(r"E:\暫存\二");
    app.ops.offer_virtual(Incoming {
        paths: vec![staging.join("附件.pdf")],
        staging: Some(staging.clone()),
        sequence: 7,
    });
    app.keys("ctrl-v");
    let Some(Request::Copy { items, into }) = app.requests().pop() else {
        panic!("應該是複製");
    };
    assert_eq!(into, Path::new(ACTIONS));
    assert_eq!(items[0].path, staging.join("附件.pdf"));
    app.advance(5_000);
    assert_eq!(app.ops.discarded(), [staging]);
}

pub(super) fn with_outgoing(cx: &mut TestAppContext, answer: Effect) -> (App, Outgoing) {
    let (app, sent, _) = with_vanishing(cx, answer);
    (app, sent)
}

pub(super) fn with_vanishing(cx: &mut TestAppContext, answer: Effect) -> (App, Outgoing, Gone) {
    let sent = Outgoing::default();
    let gone = Gone::default();
    let exchange = Arc::new(Fake {
        sent: sent.clone(),
        answer,
        gone: gone.clone(),
    });
    let demo = fake();
    let ops = Arc::new(files::FakeOps::new(demo.demo.file_ops()));
    let app = open_tuned(cx, demo, ops, true, Some(ACTIONS), None, move |_, o| {
        o.exchange = Some(exchange);
    });
    (app, sent, gone)
}

#[gpui_kit::test]
fn leaving_the_window_hands_the_files_to_windows(cx: &mut TestAppContext) {
    let (mut app, sent) = with_outgoing(cx, Effect::Copy);
    let from = app.at(0, "目的地");
    app.hold_drag(from, point(px(-40.), px(200.)), Modifiers::default());
    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, [Path::new(ACTIONS).join("目的地")]);
    assert!(!sent[0].1);
    // 交出去以後視窗內的拖曳就結束，也沒有對自己的檔案做任何動作。
    assert!(!app.read(|m| m.dragging()));
    assert!(app.requests().is_empty());
}

fn attachment_offer() -> Offer {
    Offer {
        paths: Vec::new(),
        count: 1,
        copy_only: true,
    }
}

fn halfway() -> Step {
    Step::Progress(Progress {
        bytes_done: 50,
        bytes_total: 100,
        items_total: 1,
        ..Progress::default()
    })
}

#[gpui_kit::test]
fn content_read_in_the_background_is_copied_when_it_is_all_there(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = attachment_offer();
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let (done, send, _) = app.let_go_coming(&offer, at);
    assert_eq!(done, Effect::Copy);
    assert!(app.requests().is_empty(), "還沒讀完，什麼都不做");
    send.try_send(halfway()).unwrap();
    app.settle();
    app.advance(1_100);
    app.click("jobs-toggle");
    assert!(app.has("job-list"));

    let staging = PathBuf::from(r"E:\暫存\三");
    send.try_send(Step::Done(Ok(Incoming {
        paths: vec![staging.join("大附件.pdf")],
        staging: Some(staging.clone()),
        sequence: 0,
    })))
    .unwrap();
    app.settle();
    let Some(Request::Copy { items, into }) = app.requests().pop() else {
        panic!("應該是複製");
    };
    assert_eq!(into, Path::new(ACTIONS));
    assert_eq!(items[0].path, staging.join("大附件.pdf"));
    app.advance(5_000);
    assert_eq!(app.ops.discarded(), [staging]);
}

#[gpui_kit::test]
fn receiving_can_be_cancelled_from_the_work_list(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = attachment_offer();
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let (_, send, cancel) = app.let_go_coming(&offer, at);
    app.advance(1_100);
    app.click("jobs-toggle");
    let key = app.read(|m| m.files.receiving[0].key);
    app.cx
        .update(|window, cx| window.click(("cancel-receive", key as usize), cx));
    app.settle();
    assert!(cancel.load(Ordering::Relaxed));
    // 畫面上收起來了；背景清完（通道關掉）之前還不能放下一個。
    assert!(!app.has("jobs-toggle"));
    assert_eq!(app.over(&offer, at, Keys::default()), Effect::None);
    assert!(send.try_send(halfway()).is_ok(), "清完之前收的那一端還在");
    drop(send);
    app.settle();
    assert!(app.read(|m| m.files.receiving.is_empty()));
    assert!(app.requests().is_empty());
    assert!(app.read(|m| m.notice.is_none()), "自己取消的不報錯");
    assert_eq!(app.over(&offer, at, Keys::default()), Effect::Copy);
}

#[gpui_kit::test]
fn a_second_drop_is_refused_while_one_is_coming_in(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = attachment_offer();
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let (_, _send, _) = app.let_go_coming(&offer, at);
    assert_eq!(app.over(&offer, at, Keys::default()), Effect::None);
    let (done, _second, _) = app.let_go_coming(&offer, at);
    assert_eq!(done, Effect::None);
    assert_eq!(app.read(|m| m.files.receiving.len()), 1);
}

#[gpui_kit::test]
fn closing_waits_for_the_cleanup_but_not_for_ever(cx: &mut TestAppContext) {
    for cleans_up in [true, false] {
        let mut app = open(cx, ACTIONS);
        let offer = attachment_offer();
        let at = app.blank(0);
        app.over(&offer, at, Keys::default());
        let (_, send, cancel) = app.let_go_coming(&offer, at);
        let main = app.main.clone();
        assert!(!app.cx.simulate_close(), "正在接收：先問");
        app.cx
            .update(|window, cx| main.update(cx, |m, cx| m.close_when_done(true, window, cx)));
        app.settle();
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(app.cx.windows().len(), 1, "還在清，不關");
        // 視窗關掉之後不能再畫：只推時鐘與背景。
        let wait = |app: &mut App, millis| {
            app.cx
                .executor()
                .advance_clock(std::time::Duration::from_millis(millis));
            app.cx.run_until_parked();
        };
        let _send = if cleans_up {
            drop(send);
            None
        } else {
            wait(&mut app, 4_000);
            assert_eq!(app.cx.windows().len(), 1);
            wait(&mut app, 1_100);
            Some(send)
        };
        wait(&mut app, 3_000);
        assert!(app.cx.windows().is_empty(), "cleans_up={cleans_up}");
    }
}

#[gpui_kit::test]
fn a_background_read_that_fails_is_reported(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = attachment_offer();
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let (_, send, _) = app.let_go_coming(&offer, at);
    send.try_send(Step::Done(Err(FmError {
        kind: ErrorKind::Other,
        message: "內容不完整。".into(),
        code: None,
    })))
    .unwrap();
    app.settle();
    assert!(app.has("toast") || app.read(|m| m.notice.is_some()));
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn files_from_another_program_can_be_dropped_on_the_recycle_bin(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = outside_files();
    let bin = app.bounds_of("recycle-bin").center();
    // `Take`：來源准許搬走才收得下，Ctrl 與 Shift 都一樣。
    assert_eq!(app.over(&offer, bin, Keys::default()), Effect::Take);
    assert_eq!(
        app.drag_text().as_deref(),
        Some("把 1 個項目丟進資源回收筒")
    );
    assert_eq!(app.over(&offer, bin, shift()), Effect::Take);
    let done = app.let_go(&offer, bin, Keys::default(), Ok(files(&offer)));
    assert_eq!(done, Effect::Take);
    let Some(Request::Recycle { items }) = app.requests().pop() else {
        panic!("應該是丟進回收筒");
    };
    assert_eq!(items[0].path, offer.paths[0]);
}

#[gpui_kit::test]
fn the_recycle_bin_refuses_what_is_not_a_local_file_to_take(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let bin = app.bounds_of("recycle-bin").center();
    let attachment = Offer {
        paths: Vec::new(),
        count: 1,
        copy_only: true,
    };
    let copy_only = Offer {
        copy_only: true,
        ..outside_files()
    };
    let binned = Offer {
        paths: vec![PathBuf::from(r"E:\$Recycle.Bin\S-1\$RAB.txt")],
        count: 1,
        copy_only: false,
    };
    for offer in [attachment, copy_only, binned] {
        assert_eq!(app.over(&offer, bin, Keys::default()), Effect::None);
        assert_eq!(app.drag_text().as_deref(), Some("不能放到這裡"));
        let done = app.let_go(&offer, bin, Keys::default(), Ok(files(&offer)));
        assert_eq!(done, Effect::None);
    }
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn a_drop_from_outside_that_fails_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx, ACTIONS);
    let offer = outside_files();
    let folder = app.at(0, "目的地");
    app.over(&offer, folder, Keys::default());
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(750));
    app.settle();
    assert_eq!(app.location(), r"D:\動作測試\目的地");
    let at = app.blank(0);
    app.over(&offer, at, Keys::default());
    let failed = fm_core::api::FmError {
        kind: fm_core::api::ErrorKind::Other,
        message: "讀不到".into(),
        code: None,
    };
    app.let_go(&offer, at, Keys::default(), Err(failed));
    assert_eq!(app.location(), ACTIONS);
}
