//! 收指令、排隊、送事件、存紀錄。一條執行緒，其他事交給各下載自己的執行緒。

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Command, Event, ItemState, NewDownload, busy_elsewhere};

use crate::job::{self, CANCEL, Env, PAUSE, RUN, SHUTDOWN};
use crate::store::{self, Record};
use crate::url::Url;

const SAVE_EVERY: Duration = Duration::from_secs(1);
const LAST_WAIT: Duration = Duration::from_secs(3);
/// 沒事做這麼久就回報 `Event::Idle`。
const IDLE_AFTER: Duration = Duration::from_secs(2);

pub enum Message {
    Command(Command),
    /// 標準輸入關閉：存好進度就結束。
    Closed,
    Update(Record, u64, u8),
    Ended(Record),
}

struct Running {
    control: Arc<AtomicU8>,
    /// 停下來的途中又被要求繼續。
    again: bool,
}

pub struct Engine {
    env: Arc<Env>,
    state_dir: PathBuf,
    records: Vec<Record>,
    running: HashMap<String, Running>,
    parallel: usize,
    sender: Sender<Message>,
    output: Box<dyn FnMut(Event)>,
    saved_at: Instant,
    _lock: File,
}

/// 同一個設定資料夾只能有一個引擎在寫紀錄。
fn lock(state_dir: &Path) -> Result<File, String> {
    fs::create_dir_all(state_dir).map_err(|e| fm_core::t!(dl::cant_create_config(e)))?;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(state_dir.join("downloads.lock"))
        .map_err(|_| busy_elsewhere().to_string())
}

impl Engine {
    pub fn new(
        env: Env,
        state_dir: PathBuf,
        sender: Sender<Message>,
        output: Box<dyn FnMut(Event)>,
    ) -> Result<Engine, String> {
        let lock = lock(&state_dir)?;
        let (records, trouble) = store::load(&state_dir);
        let mut engine = Engine {
            env: Arc::new(env),
            state_dir,
            records,
            running: HashMap::new(),
            parallel: 3,
            sender,
            output,
            saved_at: Instant::now(),
            _lock: lock,
        };
        if let Some(message) = trouble {
            (engine.output)(Event::Trouble { message });
        }
        Ok(engine)
    }

    /// 跑到標準輸入關閉為止。
    pub fn run(mut self, messages: &Receiver<Message>) {
        let mut commands = 0;
        let mut told = false;
        loop {
            let message = if told || !self.idle() {
                messages.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                messages.recv_timeout(IDLE_AFTER)
            };
            let message = match message {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => {
                    (self.output)(Event::Idle { commands });
                    told = true;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            told = false;
            match message {
                Message::Command(command) => {
                    commands += 1;
                    self.command(command);
                }
                Message::Closed => break,
                Message::Update(record, speed, connections) => {
                    self.update(record, speed, connections);
                }
                Message::Ended(record) => self.ended(record),
            }
        }
        self.shut_down(messages);
    }

    /// 沒有進行中（含等待重試、核對中）與排隊中的下載。
    fn idle(&self) -> bool {
        self.running.is_empty() && self.records.iter().all(|r| r.state != ItemState::Queued)
    }

    /// 要各下載停止寫入、存好進度；不等網路。
    fn shut_down(&mut self, messages: &Receiver<Message>) {
        for running in self.running.values() {
            running.control.store(SHUTDOWN, Ordering::SeqCst);
        }
        let deadline = Instant::now() + LAST_WAIT;
        while !self.running.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match messages.recv_timeout(left) {
                Ok(Message::Ended(record)) => {
                    self.running.remove(&record.id);
                    self.replace(record);
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        self.save();
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.records.iter().position(|r| r.id == id)
    }

    fn replace(&mut self, record: Record) {
        if let Some(at) = self.position(&record.id) {
            self.records[at] = record;
        }
    }

    fn save(&mut self) {
        self.saved_at = Instant::now();
        if let Err(error) = store::save(&self.state_dir, &self.records) {
            let message = fm_core::t!(dl::cant_save_records(error));
            (self.output)(Event::Trouble { message });
        }
    }

    fn emit(&mut self, at: usize) {
        let item = self.records[at].item(0, 0);
        (self.output)(Event::Item(item));
    }

    fn update(&mut self, record: Record, speed: u64, connections: u8) {
        let Some(at) = self.position(&record.id) else {
            return;
        };
        let changed = self.records[at].files != record.files;
        let item = record.item(speed, connections);
        self.records[at] = record;
        (self.output)(Event::Item(item));
        if changed || self.saved_at.elapsed() >= SAVE_EVERY {
            self.save();
        }
    }

    fn ended(&mut self, record: Record) {
        let Some(running) = self.running.remove(&record.id) else {
            return;
        };
        let id = record.id.clone();
        self.replace(record);
        if running.control.load(Ordering::SeqCst) == CANCEL {
            self.forget(&id);
        } else if let Some(at) = self.position(&id) {
            if running.again && self.records[at].state == ItemState::Paused {
                self.records[at].state = ItemState::Queued;
            }
            self.emit(at);
        }
        self.schedule();
        self.save();
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Start(new) => self.start(new),
            Command::Pause { id } => self.pause(&id),
            Command::Resume { id } => self.resume(&id),
            Command::Restart { id } => self.restart(&id),
            Command::Cancel { id } => self.cancel(&id),
            Command::Remove { id } => self.remove(&id),
            Command::Limits {
                bytes_per_second,
                parallel,
            } => {
                self.env.limiter.set(bytes_per_second);
                self.parallel = usize::from(parallel.clamp(1, 10));
            }
            Command::List => self.list(),
            Command::Language { lang } => fm_core::i18n::set(lang),
        }
        self.schedule();
        self.save();
    }

    /// 下載中的本來就一直在回報，這裡再送一次只會把速度歸零。
    fn list(&mut self) {
        for at in 0..self.records.len() {
            if !self.running.contains_key(&self.records[at].id) {
                self.emit(at);
            }
        }
        let ids = self.records.iter().map(|r| r.id.clone()).collect();
        (self.output)(Event::Listed { ids: Some(ids) });
    }

    fn start(&mut self, new: NewDownload) {
        if self.position(&new.id).is_some() {
            return self.resume(&new.id);
        }
        let mut record = blank(new);
        if let Err(message) = validate(&mut record) {
            record.url = String::new();
            record.state = ItemState::Failed { message };
        }
        self.records.push(record);
        self.emit(self.records.len() - 1);
    }

    fn pause(&mut self, id: &str) {
        if let Some(running) = self.running.get_mut(id) {
            running.again = false;
            let _ =
                running
                    .control
                    .compare_exchange(RUN, PAUSE, Ordering::SeqCst, Ordering::SeqCst);
            return;
        }
        if let Some(at) = self.position(id)
            && self.records[at].state == ItemState::Queued
        {
            self.records[at].state = ItemState::Paused;
            self.emit(at);
        }
    }

    /// 「繼續」「重新下載」一定回一次現況（或 `Removed`），畫面那一端靠它知道還要不要等。
    fn resume(&mut self, id: &str) {
        if let Some(running) = self.running.get_mut(id) {
            running.again = running.control.load(Ordering::SeqCst) == PAUSE;
            if let Some(at) = self.position(id) {
                self.emit(at);
            }
            return;
        }
        let Some(at) = self.position(id) else {
            return self.unknown(id);
        };
        let record = &mut self.records[at];
        // 「照樣存」只有還沒下載任何東西時才算數；下載到一半的「繼續」是再要一次原本的檔案。
        record.web_ok |= record.state == ItemState::WebPage && record.done == 0;
        let can = matches!(
            record.state,
            ItemState::Paused | ItemState::Failed { .. } | ItemState::WebPage
        );
        if can && !record.url.is_empty() {
            record.state = ItemState::Queued;
            record.note = None;
        }
        self.emit(at);
    }

    /// 別的視窗已經把它拿掉了：畫面上也拿掉。
    fn unknown(&mut self, id: &str) {
        (self.output)(Event::Removed { id: id.to_owned() });
    }

    /// 使用者同意重來：丟掉自己的暫存檔，重新排隊。
    fn restart(&mut self, id: &str) {
        let Some(at) = self.position(id) else {
            return self.unknown(id);
        };
        let busy = self.running.contains_key(id);
        let record = &mut self.records[at];
        if busy || record.state == ItemState::Done || record.url.is_empty() {
            return self.emit(at);
        }
        if let Some(files) = record.files.take() {
            files.discard(&record.folder);
        }
        record.done = 0;
        record.total = None;
        record.note = None;
        record.state = ItemState::Queued;
        self.emit(at);
    }

    fn cancel(&mut self, id: &str) {
        match self.running.get_mut(id) {
            Some(running) => {
                running.again = false;
                running.control.store(CANCEL, Ordering::SeqCst);
            }
            None => self.forget(id),
        }
    }

    /// 只清掉已完成或停住的；已完成的檔案不動。
    fn remove(&mut self, id: &str) {
        let removable = self.position(id).is_some_and(|at| {
            matches!(
                self.records[at].state,
                ItemState::Done | ItemState::Failed { .. } | ItemState::Changed
            )
        });
        if removable && !self.running.contains_key(id) {
            self.forget(id);
        }
    }

    /// 刪掉自己的暫存檔並從清單拿掉。
    fn forget(&mut self, id: &str) {
        let Some(at) = self.position(id) else {
            return;
        };
        let record = self.records.remove(at);
        if let Some(files) = &record.files {
            files.discard(&record.folder);
        }
        (self.output)(Event::Removed { id: record.id });
    }

    fn schedule(&mut self) {
        while self.running.len() < self.parallel {
            let waiting = self
                .records
                .iter()
                .position(|r| r.state == ItemState::Queued && !self.running.contains_key(&r.id));
            let Some(at) = waiting else {
                return;
            };
            self.launch(at);
        }
    }

    fn launch(&mut self, at: usize) {
        self.records[at].state = ItemState::Running;
        self.emit(at);
        let record = self.records[at].clone();
        let control = Arc::new(AtomicU8::new(RUN));
        let running = Running {
            control: control.clone(),
            again: false,
        };
        self.running.insert(record.id.clone(), running);
        let env = self.env.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let updates = sender.clone();
            let report = Box::new(move |r: &Record, speed, connections| {
                let _ = updates.send(Message::Update(r.clone(), speed, connections));
            });
            let last = job::run(env, record, control, report);
            let _ = sender.send(Message::Ended(last));
        });
    }
}

fn blank(new: NewDownload) -> Record {
    Record {
        id: new.id,
        url: new.url.trim().to_string(),
        folder: new.folder,
        connections: new.connections,
        sha256: new
            .sha256
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        files: None,
        name: String::new(),
        host: String::new(),
        file: None,
        state: ItemState::Queued,
        done: 0,
        total: None,
        single: false,
        plain: false,
        note: None,
        web_ok: false,
    }
}

fn validate(record: &mut Record) -> Result<(), String> {
    let url = Url::parse(&record.url)?;
    record.host.clone_from(&url.host);
    record.name = url.host;
    record.plain = !url.secure;
    let good = |s: &String| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if record.sha256.as_ref().is_some_and(|s| !good(s)) {
        return Err(fm_core::download::Note::BadSha.code());
    }
    Ok(())
}
