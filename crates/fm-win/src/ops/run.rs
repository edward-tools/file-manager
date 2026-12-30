//! 一個動作的執行：排隊、進度、「沒有回應」、紀錄、結果。

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender;
use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Choice, ItemOutcome, ItemResult, OpEvent, Outcome, Progress, UndoToken};

use super::Shared;
use super::act::{self, Context, Did};
use super::shell::Control;
use super::step::{Draft, Step};
use super::undo::Undo;
use crate::error;

const REPORT_EVERY: Duration = Duration::from_millis(100);
const QUEUE_POLL: Duration = Duration::from_millis(50);

/// 要搬資料的一次做一件，照順序。
#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<VecDeque<u64>>,
    moved: Condvar,
    next: AtomicU64,
}

/// 輪到自己；丟掉時讓出。
struct Turn<'a> {
    queue: &'a Queue,
    ticket: u64,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut waiting = self.queue.lock();
        waiting.retain(|&t| t != self.ticket);
        self.queue.moved.notify_all();
    }
}

impl Queue {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<u64>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 排到了或被取消才返回。
    fn wait(&self, cancel: &AtomicBool, queued: impl FnOnce()) -> Turn<'_> {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        let turn = Turn {
            queue: self,
            ticket,
        };
        let mut waiting = self.lock();
        waiting.push_back(ticket);
        let mut queued = Some(queued);
        while waiting.front() != Some(&ticket) && !cancel.load(Ordering::Acquire) {
            if let Some(tell) = queued.take() {
                tell();
            }
            waiting = self
                .moved
                .wait_timeout(waiting, QUEUE_POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        turn
    }
}

/// 最後一次有動靜的時間，以及是否已經說過「沒有回應」。
type Pulse = Arc<Mutex<(Instant, bool)>>;

pub(crate) struct Live {
    cancel: Arc<AtomicBool>,
    events: Sender<OpEvent>,
    pulse: Pulse,
    progress: RefCell<Progress>,
    /// 做完的項目累計的量，與目前這一項的量。
    base: Cell<u64>,
    step: Cell<u64>,
    sent: Cell<Instant>,
}

impl Live {
    pub(crate) fn beat(&self) {
        *self.pulse.lock().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), false);
    }

    fn send(&self) {
        self.sent.set(Instant::now());
        let _ = self
            .events
            .try_send(OpEvent::Progress(self.progress.borrow().clone()));
    }

    fn send_sometimes(&self) {
        if self.sent.get().elapsed() >= REPORT_EVERY {
            self.send();
        }
    }
}

impl Live {
    pub(crate) fn ask(&self, need: fm_core::archive::Need) {
        let _ = self.events.try_send(OpEvent::Ask(need));
    }

    /// 解壓、壓縮的進度直接給總量。
    pub(crate) fn amounts(&self, bytes: u64, total: Option<u64>, items: usize) {
        self.beat();
        {
            let mut progress = self.progress.borrow_mut();
            progress.bytes_done = bytes;
            progress.items_done = items;
            if let Some(total) = total {
                progress.bytes_total = total;
            }
        }
        self.send_sometimes();
    }
}

impl Control for Live {
    fn cancelled(&self) -> &AtomicBool {
        &self.cancel
    }

    fn progress(&self, bytes: u64, _total: u64) {
        self.beat();
        self.progress.borrow_mut().bytes_done = self.base.get() + bytes.min(self.step.get());
        self.send_sometimes();
    }

    fn current(&self, path: &Path) {
        self.beat();
        self.progress.borrow_mut().current = path.to_path_buf();
        self.send_sometimes();
    }
}

/// 太久沒動靜就說一次；之後有進度會重新計時。
fn watch_stall(pulse: &Pulse, done: &Arc<AtomicBool>, events: Sender<OpEvent>, limit: Duration) {
    let (pulse, done) = (pulse.clone(), done.clone());
    // 開不了執行緒只是少了這個提示。
    let _ = thread::Builder::new()
        .name("fm-stall".into())
        .spawn(move || {
            while !done.load(Ordering::Acquire) {
                thread::sleep((limit / 10).min(Duration::from_millis(500)));
                let mut pulse = pulse.lock().unwrap_or_else(PoisonError::into_inner);
                if !done.load(Ordering::Acquire) && !pulse.1 && pulse.0.elapsed() >= limit {
                    pulse.1 = true;
                    let _ = events.try_send(OpEvent::Stalled);
                }
            }
        });
}

fn act_on(step: &Step, choices: &[Choice], context: &Context) -> Did {
    match step {
        Step::CreateFolder { parent, name } => act::create_folder(parent, name),
        Step::CreateFile {
            parent,
            name,
            template,
        } => act::create_file(parent, name, template),
        Step::Rename { source, name } => act::rename(source, name),
        Step::Recycle { source } => act::recycle_item(source, context),
        Step::Restore {
            source,
            original,
            conflict,
        } => {
            let choice = conflict
                .as_ref()
                .and_then(|(index, _)| choices.get(*index).copied())
                .unwrap_or_default();
            act::restore(source, original, conflict.as_ref(), choice, context)
        }
        Step::Purge { source, .. } => act::purge(source, context),
        Step::Transfer(item) => {
            let choice = item
                .conflict
                .as_ref()
                .and_then(|(index, _)| choices.get(*index).copied())
                .unwrap_or_default();
            act::transfer(item, choice, context)
        }
        Step::Undo { undo, .. } => undo.run(context),
    }
}

fn summary(result: &ItemResult) -> String {
    match result {
        ItemResult::Done { now } => match now {
            Some(path) => fm_core::t!(win::summary::done_at(&path.display())),
            None => fm_core::t!(win::summary::done).to_string(),
        },
        ItemResult::Skipped => fm_core::t!(win::summary::skipped).to_string(),
        ItemResult::Failed(failure) => fm_core::t!(win::summary::failed(&failure.message)),
        ItemResult::Uncertain(text) => fm_core::t!(win::summary::uncertain(&text)),
    }
}

fn not_done() -> FmError {
    error::new(ErrorKind::Other, fm_core::t!(win::ops::not_touched))
}

/// 批次改名停下來之後，後面每一項的說明。
fn stopped_at(path: &Path, done: usize) -> FmError {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    error::new(
        ErrorKind::Other,
        fm_core::t!(win::ops::stopped(&name, done)),
    )
}

struct Ran {
    items: Vec<ItemOutcome>,
    undos: Vec<Undo>,
    /// 復原時：（步驟，`None`＝做完了可以拿掉，`Some`＝只剩這些沒做）。沒列到的原樣留著。
    settled: Vec<(u64, Option<Undo>)>,
    done: usize,
}

/// 先寫下要做什麼，寫不進去就整件不做。
fn run_steps(shared: &Shared, draft: &Draft, choices: &[Choice], live: &Rc<Live>) -> Ran {
    let planned: Vec<_> = draft.steps.iter().map(Step::planned).collect();
    let op = shared.journal.begin(draft.said(), &planned);
    let mut ran = Ran {
        items: Vec::new(),
        undos: Vec::new(),
        settled: Vec::new(),
        done: 0,
    };
    let mut broken: Option<FmError> = op.as_ref().err().cloned();
    let binned = RefCell::default();
    let mut halted: Option<FmError> = None;
    let mut olds = draft.olds.clone();
    for (index, step) in draft.steps.iter().enumerate() {
        live.step.set(step.bytes());
        live.current(&planned[index].0);
        let did = match (&broken, &op) {
            (Some(failure), _) => Did::failed(failure.clone()),
            _ if live.cancel.load(Ordering::Acquire) => Did::of(ItemResult::Skipped),
            _ if halted.is_some() => Did::failed(halted.clone().unwrap_or_else(not_done)),
            (None, Ok(op)) => {
                let context = Context {
                    control: live.clone(),
                    journal: &shared.journal,
                    op: *op,
                    index,
                    binned: &binned,
                    warned: &draft.warned,
                    keep_old: !olds.is_empty(),
                };
                act_on(step, choices, &context)
            }
            (None, Err(failure)) => Did::failed(failure.clone()),
        };
        if let Ok(op) = &op
            && broken.is_none()
        {
            // 結果寫不進去：這一項已經做了，後面的不再動手。
            broken = shared.journal.item(*op, index, &summary(&did.result)).err();
        }
        if matches!(did.result, ItemResult::Done { .. }) {
            ran.done += 1;
        } else if draft.stop_on_failure && matches!(did.result, ItemResult::Failed(_)) {
            halted.get_or_insert_with(|| stopped_at(&planned[index].0, ran.done));
        }
        match step {
            Step::Undo { id, .. } if matches!(did.result, ItemResult::Done { .. }) => {
                ran.settled.push((*id, None));
                olds.retain(|old| old != id);
            }
            Step::Undo { id, .. } => {
                ran.settled.extend(did.undo.map(|rest| (*id, Some(rest))));
            }
            _ => ran.undos.extend(did.undo),
        }
        ran.items.push(ItemOutcome {
            source: planned[index].0.clone(),
            result: did.result,
        });
        live.base.set(live.base.get() + step.bytes());
        let mut progress = live.progress.borrow_mut();
        progress.items_done = index + 1;
        progress.bytes_done = live.base.get();
        drop(progress);
        live.send_sometimes();
    }
    if let Ok(op) = op
        && broken.is_none()
    {
        let _ = shared.journal.end(op);
    }
    ran
}

fn label(draft: &Draft, done: usize) -> String {
    match draft.steps.first() {
        Some(Step::CreateFolder { .. }) => fm_core::t!(win::undo::new_folder(done)),
        Some(Step::CreateFile { .. }) => fm_core::t!(win::undo::new_file(done)),
        Some(Step::Rename { .. }) => fm_core::t!(win::undo::rename(done)),
        Some(Step::Recycle { .. }) => fm_core::t!(win::undo::recycle(done)),
        Some(Step::Restore { .. }) => fm_core::t!(win::undo::restore(done)),
        Some(Step::Purge { .. }) => fm_core::t!(win::undo::purge(done)),
        Some(Step::Transfer(t)) if t.moving => fm_core::t!(win::undo::moving(done)),
        _ => fm_core::t!(win::undo::copying(done)),
    }
}

pub(crate) fn run(
    shared: &Shared,
    draft: Draft,
    choices: &[Choice],
    events: Sender<OpEvent>,
    cancel: Arc<AtomicBool>,
    answers: async_channel::Receiver<bool>,
) {
    let heavy =
        draft.archive.is_some() || draft.make.is_some() || draft.steps.iter().any(Step::heavy);
    let _turn = heavy.then(|| {
        shared.queue.wait(&cancel, || {
            let _ = events.try_send(OpEvent::Queued);
        })
    });
    let progress = Progress {
        items_total: draft.ready(),
        bytes_total: draft.bytes(),
        ..Progress::default()
    };
    let pulse: Pulse = Arc::new(Mutex::new((Instant::now(), false)));
    let done = Arc::new(AtomicBool::new(false));
    watch_stall(&pulse, &done, events.clone(), shared.stall);
    let live = Rc::new(Live {
        cancel: cancel.clone(),
        events: events.clone(),
        pulse,
        progress: RefCell::new(progress),
        base: Cell::new(0),
        step: Cell::new(0),
        sent: Cell::new(Instant::now()),
    });
    live.send();
    if let Some(task) = &draft.archive {
        let ended = super::archive::run(shared, task, &draft, choices, &live, &answers);
        done.store(true, Ordering::Release);
        live.send();
        let _ = events.try_send(OpEvent::Finished(ended));
        return;
    }
    if let Some(what) = &draft.make {
        let mut ended = super::make::run(shared, what, &draft, &live);
        ended
            .items
            .extend(draft.blocked.iter().map(|blocked| ItemOutcome {
                source: blocked.path.clone(),
                result: ItemResult::Failed(blocked.error.clone()),
            }));
        done.store(true, Ordering::Release);
        live.send();
        let _ = events.try_send(OpEvent::Finished(ended));
        return;
    }
    // 要在動手前看：復原之後原位置的樣子就變了。
    let remarks: Vec<_> = draft
        .steps
        .iter()
        .map(|step| match step {
            Step::Undo { undo, .. } => undo.remark(),
            _ => None,
        })
        .collect();
    let mut ran = run_steps(shared, &draft, choices, &live);
    let notes = remarks
        .into_iter()
        .zip(&ran.items)
        .filter(|(_, item)| matches!(item.result, ItemResult::Done { .. }))
        .filter_map(|(remark, _)| remark)
        .collect();
    done.store(true, Ordering::Release);
    live.send();
    ran.items
        .extend(draft.blocked.iter().map(|blocked| ItemOutcome {
            source: blocked.path.clone(),
            result: ItemResult::Failed(blocked.error.clone()),
        }));
    // 復原回傳原本的標記＝還有沒復原掉的，可以再按一次。
    let undo = match &draft.undoing {
        Some(token) => shared.undo.settle(token, ran.settled),
        None => shared
            .undo
            .add(label(&draft, ran.done), ran.undos, draft.by_ai),
    };
    let _ = events.try_send(OpEvent::Finished(Outcome {
        items: ran.items,
        cancelled: cancel.load(Ordering::Acquire),
        undo,
        notes,
    }));
}

/// 開不了執行緒時：什麼都沒做。
pub(crate) fn not_started(events: &Sender<OpEvent>, undo: Option<UndoToken>) {
    let _ = events.try_send(OpEvent::Finished(Outcome {
        items: vec![ItemOutcome {
            source: Default::default(),
            result: ItemResult::Failed(error::new(
                ErrorKind::Other,
                fm_core::t!(win::ops::not_started),
            )),
        }],
        cancelled: false,
        undo,
        notes: Vec::new(),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stall_is_reported_once_and_again_after_progress() {
        let (events, received) = async_channel::unbounded();
        let pulse: Pulse = Arc::new(Mutex::new((Instant::now(), false)));
        let done = Arc::new(AtomicBool::new(false));
        let limit = Duration::from_millis(100);
        watch_stall(&pulse, &done, events, limit);
        let start = Instant::now();
        assert!(matches!(received.recv_blocking(), Ok(OpEvent::Stalled)));
        assert!(start.elapsed() >= limit);
        thread::sleep(limit * 3);
        assert!(received.try_recv().is_err(), "只說一次");
        *pulse.lock().unwrap() = (Instant::now(), false);
        assert!(matches!(received.recv_blocking(), Ok(OpEvent::Stalled)));
        done.store(true, Ordering::Release);
    }

    #[test]
    fn heavy_jobs_take_turns_and_a_waiting_one_can_be_cancelled() {
        let queue = Arc::new(Queue::default());
        let cancel = AtomicBool::new(false);
        let first = queue.wait(&cancel, || panic!("不用排隊"));
        let (told, waiting) = std::sync::mpsc::channel();
        let (finished, order) = std::sync::mpsc::channel();
        let second = {
            let queue = queue.clone();
            thread::spawn(move || {
                let cancel = AtomicBool::new(false);
                let _turn = queue.wait(&cancel, || told.send(()).unwrap());
                finished.send(()).unwrap();
            })
        };
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(order.recv_timeout(Duration::from_millis(200)).is_err());
        let cancelled = AtomicBool::new(true);
        drop(queue.wait(&cancelled, || panic!("取消的不用說在排隊")));
        drop(first);
        order.recv_timeout(Duration::from_secs(5)).unwrap();
        second.join().unwrap();
    }
}
