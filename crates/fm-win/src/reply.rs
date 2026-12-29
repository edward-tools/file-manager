//! 只回一次的回覆通道與網路逾時。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use fm_core::api::{FmError, Reply};

use crate::sched::{Job, Key, Priority, Scheduler, Verdict};

pub(crate) struct Once<T> {
    sender: Sender<Result<T, FmError>>,
    sent: Arc<AtomicBool>,
}

impl<T> Clone for Once<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            sent: self.sent.clone(),
        }
    }
}

impl<T> Once<T> {
    /// 第一個回覆算數，之後的（逾時後晚到的結果）丟掉。
    pub(crate) fn send(&self, result: Result<T, FmError>) {
        if !self.sent.swap(true, Ordering::SeqCst) {
            let _ = self.sender.try_send(result);
        }
    }

    /// 呼叫端丟掉了 Receiver，或已經回覆過。
    pub(crate) fn finished(&self) -> bool {
        self.sent.load(Ordering::SeqCst) || self.sender.is_closed()
    }
}

pub(crate) fn channel<T>() -> (Once<T>, Receiver<Result<T, FmError>>) {
    let (sender, receiver) = async_channel::bounded(1);
    let once = Once {
        sender,
        sent: Arc::default(),
    };
    (once, receiver)
}

/// 在自己的 STA 執行緒做一件事（開啟檔案、常用位置）。
pub(crate) fn on_own_thread<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, FmError> + Send + 'static,
) -> Reply<T> {
    let (once, receiver) = channel();
    let worker = once.clone();
    let spawned = thread::Builder::new()
        .name("fm-once".into())
        .spawn(move || {
            let _com = crate::com::init_sta();
            worker.send(job());
        });
    if let Err(error) = spawned {
        once.send(Err(crate::error::from_io(&error)));
    }
    receiver
}

impl Scheduler {
    /// `timeout` 從工作開始執行起算，排隊時間不算。
    pub(crate) fn submit_reply<T: Send + 'static>(
        &self,
        key: &Key,
        priority: Priority,
        once: Once<T>,
        timeout: Option<Duration>,
        job: impl FnOnce() -> Result<T, FmError> + Send + 'static,
    ) {
        let watcher = once.clone();
        let deadlines = self.deadlines.clone();
        let job = Job {
            run: Box::new(move |verdict| match verdict {
                Verdict::Run => {
                    if let Some(limit) = timeout {
                        deadlines.fail_after(limit, once.clone());
                    }
                    once.send(job());
                }
                Verdict::Busy => once.send(Err(crate::error::busy())),
            }),
            cancelled: Box::new(move || watcher.finished()),
        };
        self.submit(key, priority, job);
    }
}

type Expire = Box<dyn FnOnce() + Send>;

/// 一條執行緒管所有逾時。
pub(crate) struct Deadlines {
    sender: mpsc::Sender<(Instant, Expire)>,
}

impl Deadlines {
    pub(crate) fn start() -> Self {
        let (sender, incoming) = mpsc::channel::<(Instant, Expire)>();
        // 開不了執行緒時 incoming 會被丟掉，只是沒有逾時。
        let _ = thread::Builder::new()
            .name("fm-deadlines".into())
            .spawn(move || run(&incoming));
        Self { sender }
    }

    pub(crate) fn fail_after<T: Send + 'static>(&self, after: Duration, once: Once<T>) {
        self.after(after, move || once.send(Err(crate::error::timed_out())));
    }

    /// 過了 `delay` 之後在計時執行緒上呼叫；`then` 只能做很快的事。
    pub(crate) fn after(&self, delay: Duration, then: impl FnOnce() + Send + 'static) {
        let _ = self.sender.send((Instant::now() + delay, Box::new(then)));
    }
}

fn run(incoming: &mpsc::Receiver<(Instant, Expire)>) {
    let mut pending: Vec<(Instant, Expire)> = Vec::new();
    loop {
        let next = pending.iter().map(|p| p.0).min();
        let received = match next {
            Some(at) => incoming.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => incoming
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(item) => pending.push(item),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        let mut index = 0;
        while index < pending.len() {
            if pending[index].0 <= now {
                (pending.swap_remove(index).1)();
            } else {
                index += 1;
            }
        }
    }
}
