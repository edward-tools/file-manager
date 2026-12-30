//! 主控傳輸：開幾條連線、重試、減速、存進度、回報。

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Connections, ItemState};

use super::worker::{self, Context, Outcome, Shared, Whole};
use super::{Job, OFFLINE_TRIES, Open, Stop, TICK, failed};
use crate::headers::Validator;
use crate::net::Response;
use crate::plan::{Plan, Range};
use crate::progress::{self, Progress};
use crate::scale::Scale;
use crate::url::Url;

const TRIES: u32 = 5;
const MOST_THROTTLES: u32 = 10;
const LONGEST_WAIT: u64 = 600;
const SAVE_EVERY: Duration = Duration::from_secs(1);

/// 第一個要求的結果。
pub(super) struct Stream {
    pub response: Response,
    pub url: Url,
    pub total: Option<u64>,
    /// 有才分段與續傳。
    pub validator: Option<Validator>,
    pub done: Vec<Range>,
    /// 串流結束能不能確認是完整的（有大小或分塊結尾）。
    pub clean_end: bool,
    /// 內容是邊收邊解壓的網頁。
    pub unpacked: bool,
}

pub(super) enum Ended {
    Complete,
    /// 沒有大小也沒有分塊結尾。
    Unverifiable,
}

struct Transfer {
    context: Arc<Context>,
    progress: std::fs::File,
    seq: u64,
    scale: Scale,
    sender: Sender<(usize, Outcome)>,
    results: Receiver<(usize, Outcome)>,
    active: u8,
    /// 等著重試的段。
    retries: Vec<(Instant, usize)>,
    /// 最近一次是連不上。
    offline: bool,
    /// 連不上時是第幾次重試。
    attempt: u32,
    not_before: Instant,
    throttles: u32,
    /// 上次被要求放慢時已經收到多少。
    throttled_at: u64,
    /// 上次有連線被 403 擋下時已經收到多少。
    refused_at: u64,
    first: Option<Response>,
    /// 大小不明的串流已經正常結束。
    stream_ended: bool,
    saved_at: Instant,
    measured_at: (Instant, u64),
}

fn new_plan(total: Option<u64>, validator: bool, done: &[Range], min: u64) -> Plan {
    // 不能分段時整份是一段，永遠不對半切。能切的話，切到四分之一（256 KB）：大段切完之後，
    // 剩下的小段也要有人分擔，不然最後只剩一條慢的。
    let min = if validator { min / 4 } else { u64::MAX };
    Plan::new(total.unwrap_or(u64::MAX), done, min)
}

pub(super) fn run(job: &mut Job, open: Open, stream: Stream) -> Result<(Open, Ended), Stop> {
    let ranged = stream.validator.is_some();
    let plan = new_plan(
        stream.total,
        ranged,
        &stream.done,
        job.env.tuning.min_segment,
    );
    let shared = Arc::new(Shared::new(open.temp, plan));
    let context = Arc::new(Context {
        env: job.env.clone(),
        shared: shared.clone(),
        control: job.control.clone(),
        url: stream.url,
        original: job.url.clone(),
        total: stream.total,
        max_file: job.volume.max_file,
        validator: stream.validator,
        first: Whole::with(&stream.response, stream.total, stream.clean_end),
        want_page: worker::is_page(&stream.response),
        unpacked: stream.unpacked,
        folder: job.real.clone(),
        receiving: AtomicUsize::new(0),
    });
    let (sender, results) = mpsc::channel();
    let mut transfer = Transfer {
        context,
        progress: open.progress,
        seq: progress_seq(&open.saved),
        // 一條連線就不會對半切，段照位置順序一段接一段寫。
        scale: Scale::new(if job.volume.sequential {
            Connections::Fixed(1)
        } else {
            job.record.connections
        }),
        sender,
        results,
        active: 0,
        retries: Vec::new(),
        offline: false,
        attempt: 0,
        not_before: Instant::now(),
        throttles: 0,
        throttled_at: 0,
        refused_at: job.record.done,
        first: Some(stream.response),
        stream_ended: false,
        saved_at: Instant::now(),
        measured_at: (Instant::now(), job.record.done),
    };
    let result = transfer.drive(job);
    // 停下來的順序：先把檔案收回（之後誰都寫不進去），再存進度。
    let file = shared.lock().file.take();
    let saved = transfer.save(file.as_ref());
    result?;
    saved.map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))?;
    let temp = file.ok_or_else(|| Stop::Failed(fm_core::download::Note::TempClosed.code()))?;
    let ended = if stream.clean_end {
        Ended::Complete
    } else {
        Ended::Unverifiable
    };
    let open = Open {
        temp,
        progress: transfer.progress,
        saved: Progress {
            seq: transfer.seq,
            ..open.saved
        },
    };
    Ok((open, ended))
}

/// `probe` 可能已經寫過兩次（seq+1、seq+2）。
fn progress_seq(saved: &Progress) -> u64 {
    saved.seq + 2
}

impl Transfer {
    fn drive(&mut self, job: &mut Job) -> Result<(), Stop> {
        loop {
            job.check_stop()?;
            if let Ok((index, outcome)) = self.results.recv_timeout(TICK) {
                self.settle(job, index, outcome)?;
                while let Ok((index, outcome)) = self.results.try_recv() {
                    self.settle(job, index, outcome)?;
                }
            }
            job.record.done = self.context.shared.lock().plan.done_bytes();
            if self.complete() {
                return Ok(());
            }
            self.release_retries();
            self.spawn();
            self.measure(job.record.done);
            self.autosave()?;
            self.announce(job);
        }
    }

    fn complete(&self) -> bool {
        match self.context.total {
            Some(_) => self.context.shared.lock().plan.complete(),
            None => self.stream_ended,
        }
    }

    fn spawn(&mut self) {
        // 等著重試的段也占一條連線的名額，才不會一直切出新段、重試次數永遠歸零。
        while usize::from(self.active) + self.retries.len() < usize::from(self.scale.target())
            && Instant::now() >= self.not_before
        {
            let Some(index) = self.context.shared.lock().plan.take() else {
                return;
            };
            let ready = self.first.take();
            let context = self.context.clone();
            let sender = self.sender.clone();
            self.active += 1;
            thread::spawn(move || {
                let outcome = worker::run(&context, index, ready);
                let _ = sender.send((index, outcome));
            });
        }
    }

    fn settle(&mut self, job: &mut Job, index: usize, outcome: Outcome) -> Result<(), Stop> {
        self.active -= 1;
        match outcome {
            Outcome::Offline {
                message,
                progressed,
            } => self.no_network(index, message, progressed)?,
            Outcome::WebPage => return Err(Stop::WebPage),
            Outcome::Finished => {
                self.stream_ended = true;
                self.throttles = 0;
                self.context.shared.lock().plan.release(index);
            }
            Outcome::Failed {
                message,
                progressed,
            } => self.failed(index, message, progressed)?,
            Outcome::Fatal(message) => return Err(Stop::Failed(message)),
            Outcome::Throttled(seconds) => {
                let done = self.done_now();
                self.throttled(index, seconds, done)?;
            }
            Outcome::Refused { message, dropped } => {
                let done = self.done_now();
                self.refused(index, message, dropped, done)?;
            }
            Outcome::Changed => return Err(Stop::Changed),
            Outcome::Disk(error) => return Err(failed(fm_core::download::Note::WriteDisk, &error)),
            Outcome::Discard(message) => return Err(Stop::Discard(message)),
            Outcome::Stopped => job.check_stop()?,
        }
        Ok(())
    }

    /// 到現在收了多少。`job.record.done` 一輪才更新一次：同一輪裡剛好有別段收完時會是舊的，
    /// 會把「伺服器限制連線數」看成「整個拒絕」。
    fn done_now(&self) -> u64 {
        self.context.shared.lock().plan.done_bytes()
    }

    fn failed(&mut self, index: usize, message: String, progressed: bool) -> Result<(), Stop> {
        self.offline = false;
        // 不能續傳的下載斷線就整份重來，收到再多也不算進展。
        let progressed = progressed && self.context.validator.is_some();
        let count = self.context.shared.lock().plan.failed(index, progressed);
        if count > TRIES {
            return Err(Stop::Failed(
                fm_core::download::Note::Retried {
                    times: TRIES,
                    message,
                }
                .code(),
            ));
        }
        self.retry_later(index, count);
        Ok(())
    }

    fn retry_later(&mut self, index: usize, count: u32) {
        let delay = self.context.env.tuning.backoff(count);
        self.retries.push((Instant::now() + delay, index));
    }

    /// 網路斷了（例如電腦剛睡醒）：多等幾輪，回來就接著下載。
    fn no_network(&mut self, index: usize, message: String, progressed: bool) -> Result<(), Stop> {
        // 不能續傳的下載斷線就整份重來，收到再多也不算進展。
        let progressed = progressed && self.context.validator.is_some();
        let count = self.context.shared.lock().plan.offline(index, progressed);
        if count > OFFLINE_TRIES {
            return Err(Stop::Failed(
                fm_core::download::Note::Retried {
                    times: OFFLINE_TRIES,
                    message,
                }
                .code(),
            ));
        }
        self.offline = true;
        self.attempt = count;
        self.retry_later(index, count);
        Ok(())
    }

    fn throttled(&mut self, index: usize, seconds: u64, done: u64) -> Result<(), Stop> {
        self.context.shared.lock().plan.release(index);
        if seconds > LONGEST_WAIT {
            return Err(Stop::Failed(
                fm_core::download::Note::RetryLater { seconds }.code(),
            ));
        }
        let now = Instant::now();
        // 中間有實質進展就重新計次。
        if done >= self.throttled_at + self.context.env.tuning.min_segment {
            self.throttles = 0;
        }
        self.throttled_at = done;
        // 同一波一起被拒的只算一次。
        if now >= self.not_before {
            self.scale.slow_down();
            self.throttles += 1;
        }
        if self.throttles > MOST_THROTTLES {
            return Err(Stop::Failed(fm_core::download::Note::KeptSlowing.code()));
        }
        let base = self.context.env.tuning.retry_base;
        let wait = Duration::from_secs(seconds).max(base);
        self.not_before = self.not_before.max(now + wait);
        Ok(())
    }

    /// 別的連線正在收內容，只有這條被擋：伺服器在限制連線數，跟 429／503 一樣放慢。
    fn refused(
        &mut self,
        index: usize,
        message: String,
        dropped: bool,
        done: u64,
    ) -> Result<(), Stop> {
        let others = self.context.receiving.load(Ordering::SeqCst) > 0;
        if dropped {
            return if others {
                self.throttled(index, 0, done)
            } else {
                self.no_network(index, message, false)
            };
        }
        // 沒有別條在收或在等回應，上次被擋之後也沒有進展：就是拒絕（例如網址過期）。
        if !others && self.active == 0 && done <= self.refused_at {
            return Err(Stop::Failed(message));
        }
        self.refused_at = done;
        self.throttled(index, 0, done)
    }

    fn release_retries(&mut self) {
        let now = Instant::now();
        let shared = &self.context.shared;
        self.retries.retain(|&(at, index)| {
            if at <= now {
                shared.lock().plan.release(index);
            }
            at > now
        });
    }

    fn measure(&mut self, done: u64) {
        let (since, before) = self.measured_at;
        let span = since.elapsed();
        if span < self.context.env.tuning.measure {
            return;
        }
        let speed = done.saturating_sub(before) as f64 / span.as_secs_f64();
        self.scale.measured(speed as u64);
        self.measured_at = (Instant::now(), done);
    }

    fn announce(&mut self, job: &mut Job) {
        job.connections = self.active;
        let left = self.not_before.saturating_duration_since(Instant::now());
        let offline = self.offline && !self.retries.is_empty();
        let left = if offline {
            let next = self.retries.iter().map(|r| r.0).min();
            next.map_or(Duration::ZERO, |at| {
                at.saturating_duration_since(Instant::now())
            })
        } else {
            left
        };
        if self.active == 0 && !left.is_zero() {
            let seconds = left.as_secs_f64().ceil() as u64;
            let attempt = if offline { self.attempt } else { 0 };
            job.set_state(ItemState::Waiting {
                seconds,
                offline,
                attempt,
            });
        } else {
            job.set_state(ItemState::Running);
        }
        job.report();
    }

    fn autosave(&mut self) -> Result<(), Stop> {
        if self.saved_at.elapsed() < SAVE_EVERY {
            return Ok(());
        }
        // 複製一個控制代碼來刷磁碟，刷的時候不擋住下載。
        let (done, file) = {
            let sink = self.context.shared.lock();
            let file = sink.file.as_ref().map(std::fs::File::try_clone);
            (sink.plan.done(), file)
        };
        let file = file
            .transpose()
            .map_err(|e| failed(fm_core::download::Note::OpenTemp, &e))?;
        self.store(file.as_ref(), done)
            .map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))
    }

    fn save(&mut self, file: Option<&std::fs::File>) -> io::Result<()> {
        let done = self.context.shared.lock().plan.done();
        self.store(file, done)
    }

    /// 先把資料刷到磁碟，再把那些區間記成完成。
    fn store(&mut self, file: Option<&std::fs::File>, done: Vec<Range>) -> io::Result<()> {
        self.saved_at = Instant::now();
        let Some(file) = file else {
            return Ok(());
        };
        file.sync_data()?;
        self.seq += 1;
        let progress = Progress {
            seq: self.seq,
            temp: Some(crate::disk::file_id(file)?),
            total: self.context.total,
            validator: self.context.validator.clone(),
            done,
        };
        progress::save(self.context.env.disk.as_ref(), &self.progress, &progress)
    }
}
