//! 工作排程：本機與每台伺服器各自一組執行緒與佇列，一台卡住不影響別台。
//!
//! 每台伺服器最多 4 個工作同時跑、排隊 64 個。列目錄（High）排在縮圖與預覽（Low）前面，
//! Low 最多佔 3 個名額，留一個給列目錄。卡在 Windows 呼叫裡的執行緒不強制結束。

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::reply::Deadlines;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Local,
    /// 小寫的伺服器名稱。
    Server(String),
    /// 逐檔圖示：一個磁碟或伺服器一組，卡住不影響列目錄、縮圖與別的磁碟。
    Icons(String),
}

impl Key {
    pub(crate) fn server(name: &OsStr) -> Key {
        Key::Server(name.to_string_lossy().to_lowercase())
    }

    pub(crate) fn is_network(&self) -> bool {
        matches!(self, Key::Server(_))
    }

    fn limits(&self) -> Limits {
        match self {
            Key::Local => Limits {
                running: 8,
                queued: 4096,
                fail_when_stuck: false,
            },
            Key::Server(_) => Limits {
                running: 4,
                queued: 64,
                fail_when_stuck: true,
            },
            Key::Icons(_) => Limits {
                running: 4,
                queued: 4096,
                fail_when_stuck: true,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Limits {
    running: usize,
    queued: usize,
    fail_when_stuck: bool,
}

impl Limits {
    /// 低優先工作最多佔幾個名額。
    fn low_slots(self) -> usize {
        self.running - 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Priority {
    High,
    Low,
}

/// 排程器給工作的指示。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Run,
    /// 沒有名額，回報 `Busy`。
    Busy,
}

pub(crate) struct Job {
    pub(crate) run: Box<dyn FnOnce(Verdict) + Send>,
    /// 呼叫端已經不要結果了。
    pub(crate) cancelled: Box<dyn Fn() -> bool + Send>,
}

#[derive(Default)]
struct State {
    high: VecDeque<Job>,
    low: VecDeque<Job>,
    /// 執行中工作的（編號、開始時間、優先順序）。
    running: Vec<(u64, Instant, Priority)>,
    threads: usize,
    idle: usize,
    next_id: u64,
}

impl State {
    fn drop_cancelled(&mut self) {
        self.high.retain(|job| !(job.cancelled)());
        self.low.retain(|job| !(job.cancelled)());
    }

    fn low_running(&self) -> usize {
        let low = |r: &&(u64, Instant, Priority)| r.2 == Priority::Low;
        self.running.iter().filter(low).count()
    }

    /// 再收一個工作是否超過排隊上限。馬上能開始的不算排隊。
    fn over_queue(&self, limits: Limits, new: Priority) -> bool {
        let high = self.high.len() + usize::from(new == Priority::High);
        let low = self.low.len() + usize::from(new == Priority::Low);
        let free = limits.running.saturating_sub(self.running.len());
        let low_free = limits.low_slots().saturating_sub(self.low_running());
        let startable = (high + low.min(low_free)).min(free);
        high + low - startable > limits.queued
    }

    fn take(&mut self, limits: Limits) -> Option<(Job, Priority)> {
        if let Some(job) = self.high.pop_front() {
            return Some((job, Priority::High));
        }
        if self.low_running() >= limits.low_slots() {
            return None;
        }
        self.low.pop_front().map(|job| (job, Priority::Low))
    }

    /// 這個優先順序能用的名額是否全部卡住超過 `after`。
    fn stuck(&self, limits: Limits, priority: Priority, after: Duration) -> bool {
        if !limits.fail_when_stuck {
            return false;
        }
        let now = Instant::now();
        let old = self
            .running
            .iter()
            .filter(|r| now.duration_since(r.1) >= after);
        let old_low = old.clone().filter(|r| r.2 == Priority::Low).count();
        old.count() >= limits.running
            || (priority == Priority::Low && old_low >= limits.low_slots())
    }
}

struct Pool {
    limits: Limits,
    state: Mutex<State>,
    wake: Condvar,
    stuck_after: Duration,
    deadlines: Arc<Deadlines>,
}

impl Pool {
    /// 名額已經卡住時，排隊中的工作不再等，直接以 `Busy` 結束。
    fn fail_waiting_if_stuck(&self) {
        let mut state = lock(&self.state);
        let mut dropped = Vec::new();
        if state.stuck(self.limits, Priority::High, self.stuck_after) {
            dropped.extend(state.high.drain(..));
        }
        if state.stuck(self.limits, Priority::Low, self.stuck_after) {
            dropped.extend(state.low.drain(..));
        }
        drop(state);
        for job in dropped {
            (job.run)(Verdict::Busy);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Scheduler {
    pools: Mutex<HashMap<Key, Arc<Pool>>>,
    /// 名額被佔了這麼久，就當成卡住，新要求與排隊中的工作直接失敗。
    stuck_after: Duration,
    pub(crate) deadlines: Arc<Deadlines>,
}

impl Scheduler {
    pub(crate) fn new(stuck_after: Duration) -> Self {
        Self {
            pools: Mutex::default(),
            stuck_after,
            deadlines: Arc::new(Deadlines::start()),
        }
    }

    /// 這台伺服器的全部名額是否已經卡住。
    pub(crate) fn is_stuck(&self, key: &Key) -> bool {
        lock(&self.pools).get(key).is_some_and(|pool| {
            lock(&pool.state).stuck(pool.limits, Priority::High, self.stuck_after)
        })
    }

    fn pool(&self, key: &Key) -> Arc<Pool> {
        lock(&self.pools)
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(Pool {
                    limits: key.limits(),
                    state: Mutex::default(),
                    wake: Condvar::new(),
                    stuck_after: self.stuck_after,
                    deadlines: self.deadlines.clone(),
                })
            })
            .clone()
    }

    /// 立刻返回。被拒絕的工作會在這裡以 `Verdict::Busy` 呼叫（只做送訊息的事）。
    pub(crate) fn submit(&self, key: &Key, priority: Priority, job: Job) {
        let pool = self.pool(key);
        let limits = pool.limits;
        let mut state = lock(&pool.state);
        state.drop_cancelled();

        let stuck = state.stuck(limits, priority, self.stuck_after);
        let full = state.over_queue(limits, priority);
        let rejected = if stuck {
            Some(job)
        } else if full {
            // 列目錄擠掉最後排進來的縮圖或預覽。
            match (priority, state.low.pop_back()) {
                (Priority::High, Some(evicted)) => {
                    state.high.push_back(job);
                    Some(evicted)
                }
                (_, evicted) => {
                    state.low.extend(evicted);
                    Some(job)
                }
            }
        } else {
            match priority {
                Priority::High => state.high.push_back(job),
                Priority::Low => state.low.push_back(job),
            }
            None
        };

        let waiting = state.high.len() + state.low.len();
        if waiting > state.idle && state.threads < limits.running {
            state.threads += 1;
            let worker = pool.clone();
            let spawned = thread::Builder::new()
                .name(format!("fm-{key:?}"))
                .spawn(move || work(&worker));
            if spawned.is_err() {
                state.threads -= 1;
            }
        }
        drop(state);
        pool.wake.notify_one();
        if let Some(job) = rejected {
            (job.run)(Verdict::Busy);
        }
    }
}

fn work(pool: &Arc<Pool>) {
    let _com = crate::com::init_sta();
    let mut state = lock(&pool.state);
    loop {
        let Some((job, priority)) = state.take(pool.limits) else {
            state.idle += 1;
            state = pool
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            state.idle -= 1;
            continue;
        };
        if (job.cancelled)() {
            continue;
        }
        let id = state.next_id;
        state.next_id += 1;
        state.running.push((id, Instant::now(), priority));
        drop(state);
        if pool.limits.fail_when_stuck {
            // 到了判定時間再看一次，排隊中的工作才不會無限等。
            let watched = pool.clone();
            pool.deadlines
                .after(pool.stuck_after, move || watched.fail_waiting_if_stuck());
        }
        // 一個工作 panic 不可以讓名額永遠被佔住。
        let _ = catch_unwind(AssertUnwindSafe(|| (job.run)(Verdict::Run)));
        state = lock(&pool.state);
        state.running.retain(|r| r.0 != id);
        pool.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    use super::*;

    /// 假工作：開始時回報，然後一直卡到閘門打開。
    #[derive(Clone)]
    struct Fake {
        gate: Arc<(Mutex<bool>, Condvar)>,
        started: mpsc::Sender<&'static str>,
        busy: mpsc::Sender<&'static str>,
        running: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
    }

    struct Rig {
        fake: Fake,
        started: mpsc::Receiver<&'static str>,
        busy: mpsc::Receiver<&'static str>,
    }

    fn rig() -> Rig {
        let (started_tx, started) = mpsc::channel();
        let (busy_tx, busy) = mpsc::channel();
        let fake = Fake {
            gate: Arc::default(),
            started: started_tx,
            busy: busy_tx,
            running: Arc::default(),
            peak: Arc::default(),
        };
        Rig {
            fake,
            started,
            busy,
        }
    }

    impl Fake {
        fn job(&self, name: &'static str) -> Job {
            self.cancellable(name, Arc::default())
        }

        fn cancellable(&self, name: &'static str, cancel: Arc<AtomicBool>) -> Job {
            let fake = self.clone();
            Job {
                run: Box::new(move |verdict| {
                    if verdict == Verdict::Busy {
                        let _ = fake.busy.send(name);
                        return;
                    }
                    let now = fake.running.fetch_add(1, Ordering::SeqCst) + 1;
                    fake.peak.fetch_max(now, Ordering::SeqCst);
                    let _ = fake.started.send(name);
                    let (open, wake) = &*fake.gate;
                    let mut open = lock(open);
                    while !*open {
                        open = wake.wait(open).unwrap();
                    }
                    fake.running.fetch_sub(1, Ordering::SeqCst);
                }),
                cancelled: Box::new(move || cancel.load(Ordering::SeqCst)),
            }
        }

        fn release(&self) {
            *lock(&self.gate.0) = true;
            self.gate.1.notify_all();
        }
    }

    const WAIT: Duration = Duration::from_secs(5);
    const QUIET: Duration = Duration::from_millis(200);

    fn server(name: &str) -> Key {
        Key::server(OsStr::new(name))
    }

    #[test]
    fn four_at_a_time_queue_64_then_busy() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_secs(60));
        for _ in 0..4 {
            scheduler.submit(&server("a"), Priority::High, fake.job("list"));
        }
        for _ in 0..4 {
            started.recv_timeout(WAIT).unwrap();
        }
        for _ in 0..64 {
            scheduler.submit(&server("a"), Priority::High, fake.job("queued"));
        }
        assert!(busy.try_recv().is_err());
        scheduler.submit(&server("a"), Priority::High, fake.job("extra"));
        assert_eq!(busy.recv_timeout(WAIT).unwrap(), "extra");
        assert!(started.recv_timeout(QUIET).is_err());

        // 別台伺服器與本機不受影響。
        scheduler.submit(&server("b"), Priority::High, fake.job("other"));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "other");
        scheduler.submit(&Key::Local, Priority::High, fake.job("local"));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "local");

        fake.release();
        for _ in 0..64 {
            assert_eq!(started.recv_timeout(WAIT).unwrap(), "queued");
        }
        // a 最多 4，加上 b 與本機。
        assert_eq!(fake.peak.load(Ordering::SeqCst), 6);
    }

    #[test]
    fn listing_goes_before_thumbnails_and_keeps_a_slot() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_secs(60));
        for _ in 0..67 {
            scheduler.submit(&server("a"), Priority::Low, fake.job("thumb"));
        }
        for _ in 0..3 {
            assert_eq!(started.recv_timeout(WAIT).unwrap(), "thumb");
        }
        assert!(started.recv_timeout(QUIET).is_err());
        // 第 4 個名額留給列目錄。它有自己的閘門，之後只放掉它一個。
        let first = Fake {
            gate: Arc::default(),
            ..fake.clone()
        };
        scheduler.submit(&server("a"), Priority::High, first.job("list"));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "list");
        // 佇列滿了，列目錄擠掉一個縮圖。
        assert!(busy.try_recv().is_err());
        scheduler.submit(&server("a"), Priority::High, fake.job("list2"));
        assert_eq!(busy.recv_timeout(WAIT).unwrap(), "thumb");
        // 只空出一個名額，下一個開始的一定要是列目錄。全部一起放掉的話，
        // 別的執行緒拿到的縮圖可能比較早回報開始。
        first.release();
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "list2");
        fake.release();
    }

    #[test]
    fn stuck_server_fails_fast() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_millis(100));
        for _ in 0..4 {
            scheduler.submit(&server("a"), Priority::High, fake.job("list"));
        }
        for _ in 0..4 {
            started.recv_timeout(WAIT).unwrap();
        }
        thread::sleep(Duration::from_millis(150));
        scheduler.submit(&server("a"), Priority::High, fake.job("late"));
        assert_eq!(busy.try_recv().unwrap(), "late");
        fake.release();
    }

    #[test]
    fn stuck_low_slots_fail_waiting_and_new_thumbnails() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_millis(300));
        for _ in 0..3 {
            scheduler.submit(&server("a"), Priority::Low, fake.job("thumb"));
        }
        for _ in 0..3 {
            started.recv_timeout(WAIT).unwrap();
        }
        scheduler.submit(&server("a"), Priority::Low, fake.job("waiting"));
        assert!(busy.try_recv().is_err());
        // 排隊中的不用等別的要求進來就會失敗。
        assert_eq!(busy.recv_timeout(WAIT).unwrap(), "waiting");
        scheduler.submit(&server("a"), Priority::Low, fake.job("late"));
        assert_eq!(busy.try_recv().unwrap(), "late");
        // 剩下的名額仍給列目錄用。
        assert!(!scheduler.is_stuck(&server("a")));
        scheduler.submit(&server("a"), Priority::High, fake.job("list"));
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "list");
        thread::sleep(Duration::from_millis(350));
        assert!(scheduler.is_stuck(&server("a")));
        assert!(!scheduler.is_stuck(&server("b")));
        fake.release();
    }

    #[test]
    fn timeout_counts_from_start_not_from_queueing() {
        let scheduler = Scheduler::new(Duration::from_secs(60));
        let replies: Vec<_> = (0..6)
            .map(|i| {
                let (once, receiver) = crate::reply::channel();
                let timeout = Some(Duration::from_millis(800));
                scheduler.submit_reply(&server("a"), Priority::Low, once, timeout, move || {
                    thread::sleep(Duration::from_millis(500));
                    Ok(i)
                });
                receiver
            })
            .collect();
        // 第二批排隊 500 毫秒才開始，總共約 1 秒，仍然要成功。
        for (i, receiver) in replies.into_iter().enumerate() {
            assert_eq!(receiver.recv_blocking().unwrap().unwrap(), i);
        }
    }

    #[test]
    fn a_running_job_still_times_out() {
        let scheduler = Scheduler::new(Duration::from_secs(60));
        let (once, receiver) = crate::reply::channel::<()>();
        let (release, hold) = mpsc::channel::<()>();
        let timeout = Some(Duration::from_millis(100));
        scheduler.submit_reply(&server("a"), Priority::Low, once, timeout, move || {
            let _ = hold.recv();
            Ok(())
        });
        let failure = receiver.recv_blocking().unwrap().unwrap_err();
        assert_eq!(failure.kind, fm_core::api::ErrorKind::Unreachable);
        drop(release);
    }

    #[test]
    fn cancelled_jobs_free_the_queue() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_secs(60));
        for _ in 0..4 {
            scheduler.submit(&server("a"), Priority::High, fake.job("list"));
        }
        for _ in 0..4 {
            started.recv_timeout(WAIT).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        for _ in 0..64 {
            let job = fake.cancellable("dropped", cancel.clone());
            scheduler.submit(&server("a"), Priority::Low, job);
        }
        cancel.store(true, Ordering::SeqCst);
        scheduler.submit(&server("a"), Priority::Low, fake.job("kept"));
        assert!(busy.try_recv().is_err());
        fake.release();
        assert_eq!(started.recv_timeout(WAIT).unwrap(), "kept");
    }

    #[test]
    fn thumbnails_alone_are_limited_too() {
        let Rig {
            fake,
            started,
            busy,
        } = rig();
        let scheduler = Scheduler::new(Duration::from_secs(60));
        for _ in 0..3 {
            scheduler.submit(&server("a"), Priority::Low, fake.job("thumb"));
        }
        for _ in 0..3 {
            started.recv_timeout(WAIT).unwrap();
        }
        for _ in 0..64 {
            scheduler.submit(&server("a"), Priority::Low, fake.job("queued"));
        }
        assert!(busy.try_recv().is_err());
        scheduler.submit(&server("a"), Priority::Low, fake.job("extra"));
        assert_eq!(busy.recv_timeout(WAIT).unwrap(), "extra");
        fake.release();
    }
}
