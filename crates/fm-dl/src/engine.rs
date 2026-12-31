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

use fm_core::download::{
    Command, DEFAULT_PARALLEL, Event, Item, ItemExtra, ItemState, MAX_PARALLEL, NewDownload, Note,
    Secrets, busy_elsewhere,
};

use crate::job::{self, CANCEL, Env, PAUSE, RUN, SHUTDOWN};
use crate::login::SignedIn;
use crate::store::{self, Record};
use crate::system::{Quiet, System};
use crate::url::Url;

const SAVE_EVERY: Duration = Duration::from_secs(1);
const LAST_WAIT: Duration = Duration::from_secs(3);
/// 沒事做這麼久就回報 `Event::Idle`。
const IDLE_AFTER: Duration = Duration::from_secs(2);
/// 有定時的下載時多久看一次時間。
const CLOCK_EVERY: Duration = Duration::from_millis(500);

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
    /// 要登入的下載貼的資料：只在記憶體。
    secrets: HashMap<String, Secrets>,
    system: Box<dyn System>,
    awake: bool,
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
            parallel: usize::from(DEFAULT_PARALLEL),
            sender,
            output,
            saved_at: Instant::now(),
            _lock: lock,
            secrets: HashMap::new(),
            system: Box::new(Quiet),
            awake: false,
        };
        if let Some(message) = trouble {
            (engine.output)(Event::Trouble { message });
        }
        Ok(engine)
    }

    pub fn with_system(mut self, system: Box<dyn System>) -> Engine {
        self.system = system;
        self
    }

    /// 有下載在跑才要求不睡眠，停了立刻放掉。
    fn stay_awake(&mut self) {
        let want = !self.running.is_empty();
        if want != self.awake {
            self.awake = want;
            self.system.keep_awake(want);
        }
    }

    /// 有定時或限時段、還沒做完的。
    fn watching_clock(&self) -> bool {
        self.records.iter().any(|r| {
            r.extra.when.is_some()
                && (r.state == ItemState::Queued || self.running.contains_key(&r.id))
        })
    }

    /// 時間到的開始；出了時段的停下來、回去排隊（不能續傳的讓它做完）。
    fn tick(&mut self) {
        let (now, minute) = self.system.now();
        for record in &self.records {
            let outside = record
                .extra
                .when
                .is_some_and(|w| w.window.is_some() && !w.due(now, minute));
            if outside
                && !record.single
                && let Some(running) = self.running.get_mut(&record.id)
                && running
                    .control
                    .compare_exchange(RUN, PAUSE, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                running.again = true;
            }
        }
        self.schedule();
    }

    /// 上次留下的定時下載：時間沒到、只限時段的繼續等；關著的時候錯過開始時間的、
    /// 缺登入資料的改成暫停並說明。
    fn restore(&mut self) {
        let (now, _) = self.system.now();
        let mut changed = false;
        for at in 0..self.records.len() {
            let missing = self.missing_login(&self.records[at]);
            let record = &mut self.records[at];
            if record.state != ItemState::Queued {
                continue;
            }
            let missed = record
                .extra
                .when
                .and_then(|w| w.at)
                .is_some_and(|start| start <= now);
            if missing {
                record.note = Some(Note::NeedLogin.code());
            } else if missed {
                record.note = Some(Note::MissedSchedule.code());
                if let Some(when) = &mut record.extra.when {
                    when.at = None;
                    when.start = None;
                }
                record.extra.when.take_if(|w| w.window.is_none());
            } else {
                continue;
            }
            record.state = ItemState::Paused;
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    /// 跑到標準輸入關閉為止。
    pub fn run(mut self, messages: &Receiver<Message>) {
        let mut commands = 0;
        let mut told = false;
        let mut ticked = Instant::now();
        self.restore();
        self.schedule();
        self.stay_awake();
        loop {
            let clock = self.watching_clock();
            // 下載中的進度訊息一直來、等不到逾時：時間到了照樣看。
            if clock && ticked.elapsed() >= CLOCK_EVERY {
                ticked = Instant::now();
                self.tick();
                self.stay_awake();
            }
            let message = if clock {
                messages.recv_timeout(CLOCK_EVERY)
            } else if told || !self.idle() {
                messages.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                messages.recv_timeout(IDLE_AFTER)
            };
            let message = match message {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) if clock => continue,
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
            self.stay_awake();
        }
        self.shut_down(messages);
    }

    /// 沒有進行中（含等待重試、核對中）與排隊中的下載。手上還有登入資料時不算閒著：
    /// 收掉引擎那些資料就沒了。
    fn idle(&self) -> bool {
        self.running.is_empty()
            && self.secrets.is_empty()
            && self.records.iter().all(|r| r.state != ItemState::Queued)
    }

    /// 要各下載停止寫入、存好進度；不等網路。
    fn shut_down(&mut self, messages: &Receiver<Message>) {
        // 因為關閉而停下來的時段下載，下次照樣等時段；使用者按了暫停的不算。
        let waiting: Vec<String> = self
            .running
            .iter()
            .filter(|(_, r)| match r.control.load(Ordering::SeqCst) {
                RUN => true,
                PAUSE => r.again,
                _ => false,
            })
            .map(|(id, _)| id.clone())
            .collect();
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
        for record in &mut self.records {
            if waiting.contains(&record.id)
                && record.state == ItemState::Paused
                && record.extra.when.is_some()
                && !record.single
            {
                record.state = ItemState::Queued;
            }
        }
        self.stay_awake();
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

    fn missing_login(&self, record: &Record) -> bool {
        record.extra.login
            && record.state != ItemState::Done
            && !self.secrets.contains_key(&record.id)
    }

    fn view(&self, record: &Record, speed: u64, connections: u8) -> Item {
        let mut item = record.item(speed, connections);
        item.extra.missing_login = self.missing_login(record);
        item
    }

    fn emit(&mut self, at: usize) {
        let item = self.view(&self.records[at], 0, 0);
        (self.output)(Event::Item(item));
    }

    fn update(&mut self, record: Record, speed: u64, connections: u8) {
        let Some(at) = self.position(&record.id) else {
            return;
        };
        let changed = self.records[at].files != record.files;
        let item = self.view(&record, speed, connections);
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
            if self.records[at].state == ItemState::Done {
                self.secrets.remove(&id);
                self.records[at].extra.login = false;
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
                self.parallel = usize::from(parallel.clamp(1, MAX_PARALLEL));
                self.fit_parallel();
            }
            Command::Retarget { id, url } => self.retarget(&id, &url),
            Command::Accept { id } => self.accept(&id),
            Command::Move { id, before } => self.move_before(&id, before.as_deref()),
            Command::SignIn { id, secrets } => self.sign_in(&id, secrets),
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
        let secrets = new.options.secrets.clone();
        let mut record = blank(new);
        if let Some(when) = &mut record.extra.when
            && let Some(start) = when.start
        {
            let (now, minute) = self.system.now();
            let ahead = (u64::from(start) + 1440 - u64::from(minute)) % 1440;
            // 填的就是現在這一分鐘：馬上開始。
            when.at = Some(now + ahead * 60);
        }
        if let Err(message) = validate(&mut record) {
            record.url = String::new();
            record.state = ItemState::Failed { message };
        } else if !secrets.is_empty() && secrets.valid() {
            record.extra.login = true;
            self.secrets.insert(record.id.clone(), secrets);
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
        if self.missing_login(&self.records[at]) {
            self.records[at].note = Some(Note::NeedLogin.code());
            return self.emit(at);
        }
        let record = &mut self.records[at];
        // 排著等時間的按「繼續」＝現在就開始。
        if record.state == ItemState::Queued {
            record.extra.when = None;
        }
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
        // 重來會丟掉已下載的部分：沒有登入資料就先別動。
        if !busy && self.ask_for_login(at) {
            return;
        }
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
        record.retarget = false;
        record.accept = false;
        record.state = ItemState::Queued;
        self.emit(at);
    }

    /// 換網址：停著的才能換。協定、主機、埠不是全部一樣時，原本貼的登入資料
    /// 不跟過去，要使用者重貼。
    fn retarget(&mut self, id: &str, url: &str) {
        let Some(at) = self.position(id) else {
            return self.unknown(id);
        };
        if self.running.contains_key(id) || self.records[at].state == ItemState::Done {
            return self.emit(at);
        }
        let new = match Url::parse(url.trim()) {
            Ok(new) => new,
            Err(message) => {
                self.records[at].note = Some(message);
                return self.emit(at);
            }
        };
        let record = &mut self.records[at];
        let same = Url::parse(&record.url).is_ok_and(|old| {
            old.secure == new.secure
                && old.port == new.port
                && old.host.eq_ignore_ascii_case(&new.host)
        });
        if !same {
            self.secrets.remove(id);
        }
        record.url = url.trim().to_owned();
        record.host.clone_from(&new.host);
        record.plain = !new.secure;
        record.retarget = record.files.is_some();
        record.accept = false;
        record.note = None;
        record.state = ItemState::Queued;
        if self.missing_login(&self.records[at]) {
            self.records[at].state = ItemState::Paused;
            self.records[at].note = Some(Note::NeedLogin.code());
        }
        self.emit(at);
    }

    fn accept(&mut self, id: &str) {
        let Some(at) = self.position(id) else {
            return self.unknown(id);
        };
        if self.records[at].state == ItemState::Unsure && !self.running.contains_key(id) {
            if self.ask_for_login(at) {
                return;
            }
            self.records[at].accept = true;
            self.records[at].retarget = true;
            self.records[at].note = None;
            self.records[at].state = ItemState::Queued;
        }
        self.emit(at);
    }

    /// 缺登入資料：說明要重貼，回傳 `true`（這次什麼都不做）。
    fn ask_for_login(&mut self, at: usize) -> bool {
        let missing = self.missing_login(&self.records[at]);
        if missing {
            self.records[at].note = Some(Note::NeedLogin.code());
            self.emit(at);
        }
        missing
    }

    fn move_before(&mut self, id: &str, before: Option<&str>) {
        let Some(at) = self.position(id) else {
            return;
        };
        if before == Some(id) {
            return;
        }
        let record = self.records.remove(at);
        let to = before.and_then(|other| self.position(other));
        self.records
            .insert(to.unwrap_or(self.records.len()), record);
    }

    fn sign_in(&mut self, id: &str, secrets: Secrets) {
        let Some(at) = self.position(id) else {
            return self.unknown(id);
        };
        if secrets.is_empty() || !secrets.valid() || self.running.contains_key(id) {
            return self.emit(at);
        }
        self.secrets.insert(id.to_owned(), secrets);
        let record = &mut self.records[at];
        record.extra.login = true;
        if record.note == Some(Note::NeedLogin.code()) {
            record.note = None;
        }
        // 重貼登入資料不等於答應「照樣存網頁」。
        if record.state == ItemState::WebPage {
            record.state = ItemState::Paused;
        }
        self.resume(id);
    }

    /// 同時下載幾個調小了：多出來、能續傳的停下來回去排隊（清單後面的先停）。
    fn fit_parallel(&mut self) {
        let mut keep = self.parallel;
        for record in &self.records {
            let Some(running) = self.running.get_mut(&record.id) else {
                continue;
            };
            if running.control.load(Ordering::SeqCst) != RUN {
                continue;
            }
            if keep > 0 {
                keep -= 1;
            } else if !record.single {
                running.again = true;
                running.control.store(PAUSE, Ordering::SeqCst);
            }
        }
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
                ItemState::Done | ItemState::Failed { .. } | ItemState::Changed | ItemState::Unsure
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
        self.secrets.remove(&record.id);
        if let Some(files) = &record.files {
            files.discard(&record.folder);
        }
        (self.output)(Event::Removed { id: record.id });
    }

    fn schedule(&mut self) {
        let (now, minute) = self.system.now();
        while self.running.len() < self.parallel {
            let waiting = self.records.iter().position(|r| {
                r.state == ItemState::Queued
                    && !self.running.contains_key(&r.id)
                    && r.extra.when.is_none_or(|w| w.due(now, minute))
            });
            let Some(at) = waiting else {
                return;
            };
            self.launch(at);
        }
    }

    fn launch(&mut self, at: usize) {
        self.records[at].state = ItemState::Running;
        // 指定的開始時間只算一次；時段限制照舊。
        if let Some(when) = &mut self.records[at].extra.when {
            when.at = None;
            when.start = None;
        }
        self.records[at].extra.when.take_if(|w| w.window.is_none());
        self.emit(at);
        let record = self.records[at].clone();
        let control = Arc::new(AtomicU8::new(RUN));
        let running = Running {
            control: control.clone(),
            again: false,
        };
        self.running.insert(record.id.clone(), running);
        let env = match (self.secrets.get(&record.id), Url::parse(&record.url)) {
            (Some(secrets), Ok(to)) => Arc::new(Env {
                transport: Arc::new(SignedIn {
                    inner: self.env.transport.clone(),
                    to,
                    secrets: secrets.clone(),
                }),
                disk: self.env.disk.clone(),
                limiter: self.env.limiter.clone(),
                tuning: self.env.tuning,
            }),
            _ => self.env.clone(),
        };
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
        ai: new.ai,
        web_ok: false,
        extra: ItemExtra {
            extract: new.options.extract,
            when: new.options.when,
            ..ItemExtra::default()
        },
        sort: new.options.sort,
        retarget: false,
        accept: false,
    }
}

fn validate(record: &mut Record) -> Result<(), String> {
    let url = Url::parse(&record.url)?;
    record.host.clone_from(&url.host);
    // 還不知道伺服器給的檔名之前，用網址裡的；網址沒有才用主機名稱。
    record.name = crate::name::clean(&url.last_segment()).unwrap_or(url.host);
    record.plain = !url.secure;
    let good = |s: &String| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if record.sha256.as_ref().is_some_and(|s| !good(s)) {
        return Err(fm_core::download::Note::BadSha.code());
    }
    Ok(())
}
