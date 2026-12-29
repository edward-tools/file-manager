//! 主控傳輸：開幾條連線、重試、減速、存進度、回報。

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Connections, ItemState};

use super::worker::{self, Context, Outcome, Shared, Whole};
use super::{Job, Open, Stop, TICK, failed};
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
    not_before: Instant,
    throttles: u32,
    /// 上次被要求放慢時已經收到多少。
    throttled_at: u64,
    first: Option<Response>,
    /// 大小不明的串流已經正常結束。
    stream_ended: bool,
    saved_at: Instant,
    measured_at: (Instant, u64),
}

fn new_plan(total: Option<u64>, validator: bool, done: &[Range], min: u64) -> Plan {
    // 不能分段時整份是一段，永遠不對半切。
    let min = if validator { min } else { u64::MAX };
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
        not_before: Instant::now(),
        throttles: 0,
        throttled_at: 0,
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
    saved.map_err(|e| failed("寫不了進度檔", &e))?;
    let temp = file.ok_or_else(|| Stop::Failed("暫存檔已關閉。".into()))?;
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
            Outcome::Finished => {
                self.stream_ended = true;
                self.throttles = 0;
                self.context.shared.lock().plan.release(index);
            }
            Outcome::Failed {
                message,
                progressed,
            } => self.failed(job, index, message, progressed)?,
            Outcome::Fatal(message) => return Err(Stop::Failed(message)),
            Outcome::Throttled(seconds) => self.throttled(index, seconds, job.record.done)?,
            Outcome::Changed => return Err(Stop::Changed),
            Outcome::Disk(error) => return Err(failed("寫不進磁碟", &error)),
            Outcome::Stopped => job.check_stop()?,
        }
        Ok(())
    }

    fn failed(
        &mut self,
        job: &mut Job,
        index: usize,
        message: String,
        progressed: bool,
    ) -> Result<(), Stop> {
        // 不能續傳的下載斷線就整份重來，收到再多也不算進展。
        let progressed = progressed && self.context.validator.is_some();
        let count = self.context.shared.lock().plan.failed(index, progressed);
        if count > TRIES {
            return Err(Stop::Failed(format!("重試 {TRIES} 次仍然失敗：{message}")));
        }
        if self.context.validator.is_none() {
            self.start_over(job)?;
        }
        let delay = self.context.env.tuning.retry_base * (1 << (count - 1));
        self.retries.push((Instant::now() + delay, index));
        Ok(())
    }

    /// 不能續傳的下載斷掉了：清空自己的暫存檔，從頭來。
    fn start_over(&mut self, job: &mut Job) -> Result<(), Stop> {
        let mut sink = self.context.shared.lock();
        sink.plan.rewind(0, 0);
        if let Some(file) = &sink.file {
            file.set_len(0).map_err(|e| failed("清不掉暫存檔", &e))?;
        }
        job.record.done = 0;
        job.samples.clear();
        Ok(())
    }

    fn throttled(&mut self, index: usize, seconds: u64, done: u64) -> Result<(), Stop> {
        self.context.shared.lock().plan.release(index);
        if seconds > LONGEST_WAIT {
            return Err(Stop::Failed(format!(
                "伺服器要求 {seconds} 秒後再試，請晚點按「繼續」。"
            )));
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
            return Err(Stop::Failed("伺服器一直要求放慢，先停下來。".into()));
        }
        let base = self.context.env.tuning.retry_base;
        let wait = Duration::from_secs(seconds).max(base);
        self.not_before = self.not_before.max(now + wait);
        Ok(())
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
        if self.active == 0 && !left.is_zero() {
            let seconds = left.as_secs_f64().ceil() as u64;
            job.set_state(ItemState::Waiting { seconds });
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
        let file = file.transpose().map_err(|e| failed("開不了暫存檔", &e))?;
        self.store(file.as_ref(), done)
            .map_err(|e| failed("寫不了進度檔", &e))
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
