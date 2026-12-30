//! 按 Shift 從暫存資料夾搬移、背景讀取的每一條退出路徑、不支援背景讀取的來源。

// 清回收筒要刪檔，放在程式碼掃描（`no_write_calls`）不看的 `tests/` 底下。
#[path = "../../../../tests/support/recycle_bin.rs"]
mod recycle_bin;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::ops::{FileOps, ItemResult, Outcome, Request, Target as Item};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::background::{source, wait_for};
use super::*;
use crate::ops::arrive;
use recycle_bin::purge_own_bin_items;

/// 放下的內容原封不動留著，回「搬移」或「複製」。
struct Keeper {
    effect: Effect,
    got: RefCell<Option<Arrival>>,
}

impl DropSink for Keeper {
    fn over(&self, _: &Offer, _: i32, _: i32, _: Keys) -> Effect {
        self.effect
    }
    fn leave(&self) {}
    fn dropped(
        &self,
        _: &Offer,
        _: i32,
        _: i32,
        _: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect {
        *self.got.borrow_mut() = Some(content.unwrap());
        self.effect
    }
}

/// 按住 Shift 放下這些檔案，拿到另存好的那一份。
fn shift_drop(ops: &WindowsFileOps, paths: &[PathBuf]) -> Incoming {
    let data = data_object(paths).unwrap();
    let sink = Rc::new(Keeper {
        effect: Effect::Move,
        got: RefCell::default(),
    });
    let target: IDropTarget = Target::new(ops.shared.clone(), HWND::default(), sink.clone()).into();
    let at = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(1 | MK_SHIFT);
    let allowed = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
    let (mut over, mut done) = (allowed, allowed);
    // SAFETY: 指標都是本地變數。
    unsafe {
        target.DragEnter(&data, keys, at, &mut over).unwrap();
        target.Drop(&data, keys, at, &mut done).unwrap();
    }
    // 搬移由自己做：回「沒做」。
    assert_eq!(done, DROPEFFECT_NONE);
    let arrival = sink.got.borrow_mut().take().unwrap();
    arrived(arrival).unwrap()
}

fn run(ops: &WindowsFileOps, request: Request) -> Outcome {
    let plan = ops.prepare(request).recv_blocking().unwrap().unwrap();
    assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
    let job = ops.start(plan, Vec::new());
    loop {
        if let fm_core::ops::OpEvent::Finished(outcome) = job.events.recv_blocking().unwrap() {
            return outcome;
        }
    }
}

fn move_in(ops: &WindowsFileOps, got: &Incoming, into: &Path) -> Outcome {
    let items = got
        .paths
        .iter()
        .map(|path| Item {
            path: path.clone(),
            id: None,
        })
        .collect();
    let outcome = run(
        ops,
        Request::Move {
            items,
            into: into.to_path_buf(),
        },
    );
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());
    outcome
}

fn all_done(outcome: &Outcome) {
    for item in &outcome.items {
        assert!(
            matches!(item.result, ItemResult::Done { .. }),
            "{:?}",
            item.result
        );
    }
}

/// 一個暫存裡的來源（一個檔、一個有內容的資料夾）與一個目的地。
fn scene(name: &str) -> (TempDir, TempDir, WindowsFileOps, TempDir, Vec<PathBuf>) {
    let config = scratch(name);
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let from = scratch("from");
    let file = from.path().join("單檔.txt");
    fs::write(&file, b"one").unwrap();
    let folder = from.path().join("夾");
    fs::create_dir_all(folder.join("內層")).unwrap();
    fs::write(folder.join("內層").join("二.txt"), b"two").unwrap();
    let into = scratch("into");
    (config, from, ops, into, vec![file, folder])
}

#[test]
fn shift_from_temp_deletes_the_originals_only_after_the_copy_is_in_place() {
    let _ole = ole();
    let (_config, from, ops, into, paths) = scene("shift-move");
    let got = shift_drop(&ops, &paths);
    // 放下時原檔一個都沒動。
    assert!(paths[0].exists() && paths[1].join("內層").join("二.txt").exists());
    let outcome = move_in(&ops, &got, into.path());
    all_done(&outcome);
    assert_eq!(fs::read(into.path().join("單檔.txt")).unwrap(), b"one");
    let inner = into.path().join("夾").join("內層").join("二.txt");
    assert_eq!(fs::read(&inner).unwrap(), b"two");
    assert!(!paths[0].exists() && !paths[1].exists());
    // 原資料夾還在：復原就放回去。
    let back = run(&ops, Request::Undo(outcome.undo.unwrap()));
    all_done(&back);
    assert!(back.notes.is_empty());
    assert_eq!(fs::read(&paths[0]).unwrap(), b"one");
    assert!(paths[1].join("內層").join("二.txt").exists());
    assert!(!into.path().join("單檔.txt").exists());
    // 原檔是丟回收筒不是永久刪除；清掉這個測試自己的那幾份。
    purge_own_bin_items(from.path());
}

#[test]
fn originals_the_source_already_removed_count_as_moved() {
    let _ole = ole();
    let (_config, from, ops, into, paths) = scene("shift-gone");
    let got = shift_drop(&ops, &paths);
    from.close().unwrap();
    let outcome = move_in(&ops, &got, into.path());
    all_done(&outcome);
    assert_eq!(fs::read(into.path().join("單檔.txt")).unwrap(), b"one");

    // 原資料夾不在了：照「複製」的復原，丟到資源回收筒，訊息講清楚。
    let back = run(&ops, Request::Undo(outcome.undo.unwrap()));
    all_done(&back);
    assert!(!into.path().join("單檔.txt").exists());
    assert!(!paths[0].exists());
    assert_eq!(back.notes.len(), 2);
    assert!(back.notes[0].contains("資源回收筒"), "{:?}", back.notes);
    purge_own_bin_items(into.path());
}

#[test]
fn shift_from_temp_into_a_very_long_path_also_takes_the_originals() {
    let _ole = ole();
    let (_config, from, ops, into, paths) = scene("shift-long");
    let mut deep = into.path().to_path_buf();
    for _ in 0..3 {
        deep.push("很長的資料夾名稱".repeat(12));
    }
    fs::create_dir_all(&deep).unwrap();
    let got = shift_drop(&ops, &paths);
    let outcome = move_in(&ops, &got, &deep);
    all_done(&outcome);
    assert!(!paths[0].exists() && !paths[1].exists());
    assert_eq!(fs::read(deep.join("單檔.txt")).unwrap(), b"one");
    // 復原回到原本的位置，不是回到清掉的暫存資料夾。
    let back = run(&ops, Request::Undo(outcome.undo.unwrap()));
    all_done(&back);
    assert_eq!(fs::read(&paths[0]).unwrap(), b"one");
    assert!(paths[1].join("內層").join("二.txt").exists());
    purge_own_bin_items(from.path());
}

#[test]
fn an_original_changed_after_the_drop_is_kept() {
    let _ole = ole();
    let (_config, from, ops, into, paths) = scene("shift-changed");
    let got = shift_drop(&ops, &paths);
    fs::write(&paths[0], b"changed after the drop").unwrap();
    let late = paths[1].join("放下後才多的.txt");
    fs::write(&late, b"late").unwrap();
    let outcome = move_in(&ops, &got, into.path());
    let ItemResult::Failed(failure) = &outcome.items[0].result else {
        panic!("{:?}", outcome.items[0].result);
    };
    assert!(
        failure.message.contains("沒有刪乾淨"),
        "{}",
        failure.message
    );
    assert_eq!(fs::read(&paths[0]).unwrap(), b"changed after the drop");
    assert_eq!(fs::read(into.path().join("單檔.txt")).unwrap(), b"one");
    // 資料夾只丟掉一部分：講清楚丟了哪些、留了哪些，而且不給復原。
    let ItemResult::Failed(partly) = &outcome.items[1].result else {
        panic!("{:?}", outcome.items[1].result);
    };
    for said in ["資源回收筒", "二.txt 已經在", "夾 還留著", "不能復原"] {
        assert!(partly.message.contains(said), "{}", partly.message);
    }
    // 一個都沒丟掉的那一項照樣能復原；丟了一部分的那一項，放好的那一份留著。
    let back = run(&ops, Request::Undo(outcome.undo.unwrap()));
    all_done(&back);
    assert!(!into.path().join("單檔.txt").exists());
    assert!(into.path().join("夾").join("內層").join("二.txt").exists());
    purge_own_bin_items(into.path());
    // 資料夾裡後來多出來的留著，原本那一個拿掉。
    assert_eq!(fs::read(&late).unwrap(), b"late");
    assert!(!paths[1].join("內層").join("二.txt").exists());
    purge_own_bin_items(from.path());
}

#[test]
fn end_operation_is_called_even_when_the_reader_cannot_start() {
    let _ole = ole();
    let config = scratch("nothread");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let (_program, data, seen) = source(Duration::ZERO, true);
    arrive::NO_THREADS.set(true);
    let failed = arrive::arrive(&ops.shared, &data, true).is_err();
    arrive::NO_THREADS.set(false);
    assert!(failed);
    assert!(seen.started.load(Ordering::SeqCst));
    wait_for(|| seen.ended.load(Ordering::SeqCst));
    assert_ne!(seen.status.load(Ordering::SeqCst), S_OK.0);
}

static TICKS: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    TICKS.fetch_add(1, Ordering::SeqCst);
}

/// 開始讀之後，從別的執行緒按取消。
#[derive(Default)]
struct Canceller(Cell<bool>);

impl DropSink for Canceller {
    fn over(&self, _: &Offer, _: i32, _: i32, _: Keys) -> Effect {
        Effect::Copy
    }
    fn leave(&self) {}
    fn dropped(
        &self,
        _: &Offer,
        _: i32,
        _: i32,
        _: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect {
        let Ok(Arrival::Coming(receiving)) = content else {
            panic!("應該在背景讀");
        };
        self.0.set(true);
        thread::spawn(move || {
            while let Ok(step) = receiving.steps.recv_blocking() {
                match step {
                    Step::Progress(p) if p.bytes_done > 0 => {
                        // 讓畫面那條多跑幾圈訊息再取消。
                        thread::sleep(Duration::from_millis(300));
                        receiving.cancel.store(true, Ordering::SeqCst);
                    }
                    Step::Progress(_) => {}
                    Step::Done(_) => panic!("取消了就不交結果"),
                }
            }
        });
        Effect::Copy
    }
}

#[test]
fn a_source_without_background_support_keeps_messages_flowing_and_can_be_cancelled() {
    let _ole = ole();
    let config = scratch("syncsource");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    // 800 塊、每塊 20 毫秒：讀完要 16 秒以上。
    let (_program, data, seen) = source(Duration::from_millis(20), false);
    let sink = Rc::new(Canceller::default());
    let target: IDropTarget = Target::new(ops.shared.clone(), HWND::default(), sink.clone()).into();
    let at = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(1);
    let (mut over, mut done) = (DROPEFFECT_COPY, DROPEFFECT_COPY);
    // SAFETY: 不綁視窗的計時器，回呼是上面那個函式。
    let timer = unsafe { SetTimer(None, 0, 10, Some(tick)) };
    let began = Instant::now();
    // SAFETY: 指標都是本地變數。
    unsafe {
        target.DragEnter(&data, keys, at, &mut over).unwrap();
        target.Drop(&data, keys, at, &mut done).unwrap();
    }
    let took = began.elapsed();
    // SAFETY: 剛建立的那一個。
    let _ = unsafe { KillTimer(None, timer) };
    assert!(sink.0.get());
    println!("不支援背景讀取的來源：取消後 Drop 在 {took:?} 返回");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(TICKS.load(Ordering::SeqCst) > 5, "Drop 期間沒有處理訊息");
    // 沒有叫過 StartOperation，也就不可以叫 EndOperation。
    assert!(!seen.started.load(Ordering::SeqCst) && !seen.ended.load(Ordering::SeqCst));
}

#[test]
fn pasting_attachments_reports_progress_and_can_be_cancelled() {
    let _ole = ole();
    let config = scratch("paste");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let data = attachments(&[("貼上.txt", Some(b"hello"))]);
    let items = incoming::described(&data).unwrap().unwrap();
    let mut held = None;
    arrive::paste_from(&ops.shared, &data, 7, &items, |receiving| {
        held = Some(receiving);
    });
    let got = arrived(Arrival::Coming(held.unwrap())).unwrap();
    assert_eq!(got.sequence, 7);
    assert_eq!(fs::read(&got.paths[0]).unwrap(), b"hello");
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());

    let mut held = None;
    arrive::paste_from(&ops.shared, &data, 8, &items, |receiving| {
        receiving.cancel.store(true, Ordering::SeqCst);
        held = Some(receiving);
    });
    let steps = held.unwrap().steps;
    while let Ok(step) = steps.try_recv() {
        assert!(matches!(step, Step::Progress(_)), "取消了就不交結果");
    }
}
