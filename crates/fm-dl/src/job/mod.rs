//! 一個下載從頭到尾：開舊檔 → 問伺服器 → 建檔 → 傳輸 → 完成。
//! 主控執行緒不做網路，所以暫停、取消、結束都馬上有反應。

mod finish;
mod probe;
mod transfer;
mod worker;

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Connections, ItemState};

use crate::disk::{self, Disk, Volume};
use crate::limit::Limiter;
use crate::name;
use crate::net::Transport;
use crate::progress::{self, Progress};
use crate::store::{Files, Record};
use crate::url::Url;

/// 控制旗標的值。
pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;
pub const CANCEL: u8 = 2;
pub const SHUTDOWN: u8 = 3;

const REPORT_EVERY: Duration = Duration::from_millis(250);
const TICK: Duration = Duration::from_millis(50);
/// 連不上時最多試幾次（之前連得上過的下載）。
const OFFLINE_TRIES: u32 = 20;
/// 重試的間隔最長是第一次的幾倍（平常 30 秒）。
const LONGEST_BACKOFF: u32 = 30;
const ONE_AT_A_TIME: fm_core::download::Note = fm_core::download::Note::OneAtATime;

/// 可以在測試裡調快的數字。
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub min_segment: u64,
    /// 第一次重試等多久，之後加倍。
    pub retry_base: Duration,
    /// 多久量一次總速度決定要不要加連線。
    pub measure: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            min_segment: 1 << 20,
            retry_base: Duration::from_secs(1),
            measure: Duration::from_secs(2),
        }
    }
}

pub struct Env {
    pub transport: Arc<dyn Transport>,
    pub disk: Arc<dyn Disk>,
    pub limiter: Arc<Limiter>,
    pub tuning: Tuning,
}

impl Tuning {
    /// 第 `count` 次重試前等多久：加倍到上限為止。
    fn backoff(&self, count: u32) -> Duration {
        let times = 1u32 << count.clamp(1, 16).saturating_sub(1);
        self.retry_base * times.min(LONGEST_BACKOFF)
    }
}

/// 下載怎麼停下來的。
#[derive(Debug)]
pub enum Stop {
    /// 暫停；磁碟滿時帶說明。
    Paused(Option<String>),
    Cancelled,
    Changed,
    /// 換了網址、核對不出是不是同一個檔。
    Unsure,
    /// 要的是檔案卻拿到網頁，等使用者決定。
    WebPage,
    Failed(String),
    /// 失敗，而且這次寫的暫存檔不留（解壓網頁解到一半）。
    Discard(String),
}

fn failed(step: fn(String) -> fm_core::download::Note, error: &io::Error) -> Stop {
    let full = error
        .raw_os_error()
        .is_some_and(|c| disk::DISK_FULL.contains(&c));
    if full {
        return Stop::Paused(Some(fm_core::download::Note::DiskFull.code()));
    }
    Stop::Failed(step(error.to_string()).code())
}

/// 超過 FAT32 之類單一檔案上限時的說明（上限一律是 4 GB）。
fn too_big(size: Option<u64>) -> String {
    fm_core::download::Note::Fat32 { size }.code()
}

/// 目的資料夾裡開著的暫存檔與進度檔。
pub struct Open {
    pub temp: File,
    pub progress: File,
    pub saved: Progress,
}

/// 回報：目前紀錄、每秒位元組、連線數。
pub type Report = Box<dyn FnMut(&Record, u64, u8) + Send>;

struct Job {
    env: Arc<Env>,
    record: Record,
    control: Arc<AtomicU8>,
    send: Report,
    /// 目的資料夾的真正路徑。
    real: PathBuf,
    /// 目的磁碟的檔案系統能力。
    volume: Volume,
    url: Url,
    last_report: Instant,
    samples: VecDeque<(Instant, u64)>,
    connections: u8,
}

impl Job {
    /// 使用者指定了多條連線、這顆磁碟卻只能依序寫時要講的話。
    fn one_at_a_time(&self) -> Option<String> {
        let many = matches!(self.record.connections, Connections::Fixed(n) if n > 1);
        (many && self.volume.sequential).then(|| ONE_AT_A_TIME.code())
    }

    fn check_stop(&self) -> Result<(), Stop> {
        match self.control.load(Ordering::SeqCst) {
            RUN => Ok(()),
            CANCEL => Err(Stop::Cancelled),
            _ => Err(Stop::Paused(None)),
        }
    }

    fn speed(&mut self) -> u64 {
        let now = Instant::now();
        self.samples.push_back((now, self.record.done));
        while self.samples.len() > 2 && now - self.samples[0].0 > Duration::from_secs(1) {
            self.samples.pop_front();
        }
        let (at, done) = self.samples[0];
        let span = (now - at).as_secs_f64();
        if span < 0.2 {
            return 0;
        }
        (self.record.done.saturating_sub(done) as f64 / span) as u64
    }

    fn report_now(&mut self) {
        self.last_report = Instant::now();
        let speed = self.speed();
        (self.send)(&self.record, speed, self.connections);
    }

    /// 每秒最多 4 次。
    fn report(&mut self) {
        if self.last_report.elapsed() >= REPORT_EVERY {
            self.report_now();
        }
    }

    fn set_state(&mut self, state: ItemState) {
        if self.record.state != state {
            self.record.state = state;
            self.report_now();
        }
    }

    /// 在別的執行緒做會卡住的事（網路），這裡邊等邊看要不要停。
    fn blocking<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Stop> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(work());
        });
        loop {
            self.check_stop()?;
            match receiver.recv_timeout(TICK) {
                Ok(value) => return Ok(value),
                Err(RecvTimeoutError::Timeout) => self.report(),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Stop::Failed(fm_core::download::Note::ThreadDied.code()));
                }
            }
        }
    }

    /// 等一段時間（重試、`Retry-After`），期間可以停。
    fn wait(&mut self, time: Duration) -> Result<(), Stop> {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.check_stop()?;
            thread::sleep(TICK.min(until.saturating_duration_since(Instant::now())));
        }
        self.check_stop()
    }

    /// 開紀錄裡的暫存檔與進度檔；兩個的檔案 ID 都要對得上。
    fn reopen(&self) -> Result<Option<Open>, Stop> {
        let Some(files) = &self.record.files else {
            return Ok(None);
        };
        let gone = |_| Stop::Failed(fm_core::download::Note::TempGone.code());
        let temp = disk::open_same(&self.real.join(&files.temp), files.temp_id).map_err(gone)?;
        let progress = disk::open_same(&self.real.join(files.progress_name()), files.progress_id)
            .map_err(gone)?;
        let length = temp
            .metadata()
            .map_err(|e| failed(fm_core::download::Note::ReadTemp, &e))?
            .len();
        // 暫存檔比進度記的短，表示被別人截掉過：那些區間不能當成完成。
        let saved = progress::load(&progress)
            .filter(|p| p.temp == Some(files.temp_id))
            .filter(|p| p.done.iter().all(|r| r.1 <= length))
            .unwrap_or_default();
        Ok(Some(Open {
            temp,
            progress,
            saved,
        }))
    }

    /// 建一對新的 `名稱.fmdl`、`名稱.fmdl.json`；有同名就換編號。
    fn create(&mut self, wanted: &str) -> Result<Open, Stop> {
        for n in 0..1000 {
            let temp_name = format!("{}.fmdl", name::numbered(wanted, n));
            let Some(temp) = create_if_free(&self.real.join(&temp_name))? else {
                continue;
            };
            let progress_path = self.real.join(format!("{temp_name}.json"));
            let progress = match create_if_free(&progress_path) {
                Ok(Some(file)) => file,
                other => {
                    let _ = disk::delete(temp);
                    other?;
                    continue;
                }
            };
            return self.adopt(wanted, temp_name, temp, progress);
        }
        Err(Stop::Failed(fm_core::download::Note::TooManyTemps.code()))
    }

    /// 把新建的兩個檔記進紀錄。
    fn adopt(
        &mut self,
        wanted: &str,
        temp_name: String,
        temp: File,
        progress: File,
    ) -> Result<Open, Stop> {
        let id =
            |f: &File| disk::file_id(f).map_err(|e| failed(fm_core::download::Note::FileInfo, &e));
        self.record.files = Some(Files {
            temp: temp_name,
            temp_id: id(&temp)?,
            progress_id: id(&progress)?,
            name: wanted.to_string(),
        });
        self.record.name = wanted.to_string();
        self.report_now();
        progress::prepare(&progress)
            .map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))?;
        Ok(Open {
            temp,
            progress,
            saved: Progress::default(),
        })
    }

    fn check_space(&self, need: u64) -> Result<(), Stop> {
        let free = self
            .env
            .disk
            .free_space(&self.real)
            .map_err(|e| failed(fm_core::download::Note::FreeSpace, &e))?;
        if free < need.saturating_add(1 << 20) {
            return Err(Stop::Failed(
                fm_core::download::Note::DiskShort {
                    need: need.div_ceil(1 << 20),
                    free: free >> 20,
                }
                .code(),
            ));
        }
        Ok(())
    }
}

impl Job {
    /// AI 要求的下載：資料夾現在還是使用者允許的那一個嗎（按允許時已經確認那裡
    /// AI 寫得進去，所以只要比位置）。使用者自己的下載不檢查。
    pub(crate) fn still_allowed(&self) -> Result<(), Stop> {
        let Some(ai) = &self.record.ai else {
            return Ok(());
        };
        let plain = |path: &Path| {
            let text = path.to_string_lossy().to_lowercase();
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
        };
        let folder = disk::destination(&self.record.folder).map_err(Stop::Failed)?;
        if plain(&folder) != plain(&ai.folder) {
            return Err(Stop::Failed(fm_core::download::Note::AiPlaceChanged.code()));
        }
        Ok(())
    }
}

fn create_if_free(path: &Path) -> Result<Option<File>, Stop> {
    match disk::create_new(path) {
        Ok(file) => Ok(Some(file)),
        // 同名的是資料夾時 Windows 回「拒絕存取」，一樣換下一個名稱。
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists || path.is_dir() => Ok(None),
        Err(e) => Err(failed(fm_core::download::Note::CreateTemp, &e)),
    }
}

fn drive(job: &mut Job) -> Result<(), Stop> {
    job.real = disk::destination(&job.record.folder).map_err(Stop::Failed)?;
    job.still_allowed()?;
    job.volume = job
        .env
        .disk
        .volume(&job.real)
        .map_err(|_| Stop::Failed(fm_core::download::Note::NoDiskInfo.code()))?;
    job.record.note = job.one_at_a_time();
    let existing = job.reopen()?;
    let (open, stream) = probe::start(job, existing)?;
    let (open, ended) = match stream {
        Some(stream) => transfer::run(job, open, stream)?,
        // 資料早就到齊了（上次在改名前被中斷）。
        None => (open, transfer::Ended::Complete),
    };
    finish::run(job, open, ended)
}

/// 跑完一個下載，回傳最後的紀錄。
pub fn run(env: Arc<Env>, record: Record, control: Arc<AtomicU8>, send: Report) -> Record {
    let url = match Url::parse(&record.url) {
        Ok(url) => url,
        Err(message) => {
            let mut record = record;
            record.state = ItemState::Failed { message };
            return record;
        }
    };
    let mut job = Job {
        env,
        control,
        send,
        real: PathBuf::new(),
        volume: Volume::default(),
        url,
        last_report: Instant::now() - REPORT_EVERY,
        samples: VecDeque::new(),
        connections: 0,
        record,
    };
    job.record.note = None;
    job.set_state(ItemState::Running);
    let result = drive(&mut job);
    job.connections = 0;
    close(&mut job, result);
    job.record
}

/// 走到這裡時所有檔案控制代碼都已經放掉。
fn close(job: &mut Job, result: Result<(), Stop>) {
    job.record.state = match result {
        Ok(()) => ItemState::Done,
        Err(Stop::Paused(note)) => {
            job.record.note = note.or(job.record.note.take());
            ItemState::Paused
        }
        Err(Stop::Changed) => ItemState::Changed,
        Err(Stop::Unsure) => ItemState::Unsure,
        Err(Stop::WebPage) => {
            if job.record.done > 0 {
                job.record.note = Some(fm_core::download::Note::PartKept.code());
            }
            ItemState::WebPage
        }
        Err(Stop::Failed(message)) => ItemState::Failed { message },
        Err(Stop::Discard(message)) => {
            if let Some(files) = job.record.files.take() {
                files.discard(&job.real);
            }
            job.record.done = 0;
            ItemState::Failed { message }
        }
        Err(Stop::Cancelled) => {
            if let Some(files) = job.record.files.take() {
                files.discard(&job.real);
            }
            ItemState::Paused
        }
    };
}
