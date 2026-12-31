//! `Downloads` 的實作：啟動同資料夾的 `fm-dl.exe`，用標準輸入輸出傳 JSON。
//!
//! - 用完整路徑啟動、不經過 shell，子行程只拿到它那兩個管道控制代碼。
//! - 檔案總管不管怎麼結束，寫入端都會跟著關閉，`fm-dl.exe` 就自己存檔結束。
//! - 引擎意外結束：沒做完的改報「已暫停」；使用者下一次下指令才重新啟動。
//! - 引擎閒著（`Event::Idle`）就收掉，放開紀錄的鎖；列清單直接讀紀錄（壞掉的也是），不為它啟動。

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use fm_core::download::{
    Command, Downloads, Event, Item, ItemState, NewDownload, Unknown, busy_elsewhere,
};

use crate::child::{Child, Watch};

const PROGRAM: &str = "fm-dl.exe";
const SHARING_VIOLATION: i32 = 32;

/// 多久看一次別的視窗是不是放掉了下載引擎。
const TAKE_OVER_CHECK: Duration = Duration::from_secs(60);

// 一次一則、很少：大小差異不影響。
#[allow(clippy::large_enum_variant)]
enum Request {
    Send(Command),
    /// 畫面換了語言。
    Language,
    ShutDown(Sender<()>),
    /// 第 `generation` 個引擎收過 `commands` 個指令後一直沒事做。
    Idle {
        generation: u64,
        commands: u64,
    },
    Quit,
}

fn busy(state: &ItemState) -> bool {
    matches!(
        state,
        ItemState::Queued | ItemState::Running | ItemState::Waiting { .. } | ItemState::Checking
    )
}

/// 兩條背景執行緒共用的狀態。
struct Shared {
    events: Sender<Event>,
    /// 還沒完成的下載。
    active: Mutex<HashSet<String>>,
    /// 目前引擎的行程代號；0 是沒有。
    pid: AtomicU32,
}

impl Shared {
    fn active(&self) -> MutexGuard<'_, HashSet<String>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn trouble(&self, message: impl Into<String>) {
        let message = message.into();
        let _ = self.events.try_send(Event::Trouble { message });
    }

    fn note(&self, event: &Event) {
        match event {
            Event::Item(item) => {
                if busy(&item.state) {
                    self.active().insert(item.id.clone());
                } else {
                    self.active().remove(&item.id);
                }
            }
            Event::Removed { id } => {
                self.active().remove(id);
            }
            Event::Listed { .. } | Event::Trouble { .. } | Event::Idle { .. } => {}
        }
    }
}

pub struct WindowsDownloads {
    requests: mpsc::Sender<Request>,
    events: Mutex<Option<Receiver<Event>>>,
    shared: Arc<Shared>,
    state_dir: PathBuf,
}

/// 別的引擎正握著這個資料夾的鎖。只用讀取開一下，不建立、不寫。
fn locked(state_dir: &Path) -> bool {
    matches!(File::open(state_dir.join("downloads.lock")),
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// 紀錄裡有沒做完的定時下載：要有引擎在才會照時間開始。
fn scheduled(state_dir: &Path) -> bool {
    let Ok(text) = std::fs::read(state_dir.join("downloads.json")) else {
        return false;
    };
    let all: Vec<serde_json::Value> = serde_json::from_slice(&text).unwrap_or_default();
    all.into_iter().any(|mut record| {
        fm_core::download::coded(&mut record);
        let when = record.pointer("/extra/when");
        let state = record.get("state").cloned().unwrap_or_default();
        when.is_some_and(|w| !w.is_null())
            && serde_json::from_value::<ItemState>(state).is_ok_and(|s| busy(&s))
    })
}

/// 紀錄裡的一筆，照引擎重新開啟時的看法：上次沒做完的是暫停。
fn listed(mut record: serde_json::Value) -> Option<Item> {
    fm_core::download::coded(&mut record);
    let fields = record.as_object_mut()?;
    fields.insert("bytes_per_second".into(), 0.into());
    fields.insert("connections".into(), 0.into());
    let url = fields.get("url").and_then(|u| u.as_str());
    let retryable = url.is_some_and(|u| !u.is_empty());
    fields.insert("retryable".into(), retryable.into());
    let Ok(mut item) = serde_json::from_value::<Item>(record.clone()) else {
        return unknown(&record);
    };
    // 登入資料只在引擎的記憶體，引擎沒開著就沒有了。
    item.extra.missing_login = item.extra.login && item.state != ItemState::Done;
    if busy(&item.state) {
        item.state = ItemState::Paused;
    }
    Some(item.render())
}

/// 比較新版寫的、這一版讀不懂的一項：只要認得出是哪一個，就留一列請使用者重開。
fn unknown(value: &serde_json::Value) -> Option<Item> {
    let text = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    let number = |key: &str| value.get(key).and_then(|v| v.as_u64());
    let id = text("id")?;
    Some(Item {
        name: text("name").unwrap_or_else(|| id.clone()),
        id,
        host: text("host").unwrap_or_default(),
        folder: text("folder").map(PathBuf::from).unwrap_or_default(),
        file: None,
        state: ItemState::Unknown(Unknown),
        done: number("done").unwrap_or(0),
        total: number("total"),
        bytes_per_second: 0,
        connections: 0,
        single: false,
        plain: false,
        note: None,
        retryable: false,
        extra: Default::default(),
    })
}

/// 引擎送來的一行。讀不懂但指得出是哪個下載的，那一列標成不認得。
fn parse(line: &str, known: &HashMap<String, Item>) -> Option<Event> {
    if let Ok(event) = serde_json::from_str(line) {
        return Some(event);
    }
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let mut item = unknown(&value)?;
    if let Some(old) = known.get(&item.id) {
        item = old.clone();
        item.state = ItemState::Unknown(Unknown);
        item.bytes_per_second = 0;
    }
    Some(Event::Item(item))
}

impl Drop for WindowsDownloads {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Quit);
    }
}

impl WindowsDownloads {
    /// 執行檔旁邊有 `fm-dl.exe` 才有下載功能。
    pub fn find(config_dir: PathBuf) -> Option<Self> {
        let program = std::env::current_exe().ok()?.parent()?.join(PROGRAM);
        program
            .is_file()
            .then(|| Self::with_program(program, config_dir))
    }

    #[doc(hidden)]
    pub fn with_program(program: PathBuf, config_dir: PathBuf) -> Self {
        Self::watching(program, config_dir, TAKE_OVER_CHECK)
    }

    /// `every`：多久看一次別的視窗是不是放掉了鎖（測試用短的）。
    #[doc(hidden)]
    pub fn watching(program: PathBuf, config_dir: PathBuf, every: Duration) -> Self {
        let (events, receiver) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            events,
            active: Mutex::default(),
            pid: AtomicU32::new(0),
        });
        let (requests, incoming) = mpsc::channel();
        let owner = Owner {
            program,
            state_dir: config_dir.clone(),
            shared: shared.clone(),
            requests: requests.clone(),
            engine: None,
            generation: 0,
            limits: None,
            every,
            others: false,
            closed: false,
        };
        let spawned = thread::Builder::new()
            .name("fm-downloads".into())
            .spawn(move || owner.run(&incoming));
        if let Err(error) = spawned {
            shared.trouble(fm_core::t!(win_net::downloads_failed_start(&error)));
        }
        Self {
            requests,
            events: Mutex::new(Some(receiver)),
            shared,
            state_dir: config_dir,
        }
    }

    /// 目前引擎的行程代號（測試用）。
    #[doc(hidden)]
    pub fn engine_pid(&self) -> Option<u32> {
        Some(self.shared.pid.load(Ordering::SeqCst)).filter(|&p| p != 0)
    }
}

impl Downloads for WindowsDownloads {
    fn blocked(&self) -> Option<String> {
        let ours = self.engine_pid().is_some();
        (!ours && locked(&self.state_dir)).then(|| busy_elsewhere().to_owned())
    }

    fn send(&self, command: Command) {
        match &command {
            Command::Start(new) => {
                self.shared.active().insert(new.id.clone());
            }
            Command::Resume { id }
            | Command::Restart { id }
            | Command::Retarget { id, .. }
            | Command::Accept { id }
            | Command::SignIn { id, .. } => {
                self.shared.active().insert(id.clone());
            }
            _ => {}
        }
        let _ = self.requests.send(Request::Send(command));
    }

    fn notify(&self, title: &str, text: &str) {
        crate::notify::show(title, text);
    }

    fn language_changed(&self) {
        let _ = self.requests.send(Request::Language);
    }

    fn events(&self) -> Receiver<Event> {
        let taken = self.events.lock().unwrap_or_else(|e| e.into_inner()).take();
        // 第二次拿到的是已經關閉的通道。
        taken.unwrap_or_else(|| async_channel::bounded(1).1)
    }

    fn active(&self) -> usize {
        self.shared.active().len()
    }

    fn shut_down(&self) -> Receiver<()> {
        let (done, receiver) = async_channel::bounded(1);
        if let Err(mpsc::SendError(Request::ShutDown(done))) =
            self.requests.send(Request::ShutDown(done))
        {
            let _ = done.try_send(());
        }
        receiver
    }
}

/// 一個跑著的引擎。
struct Engine {
    child: Child,
    /// 叫它開始或繼續過的代號；它還沒回報就結束時，也不能一直算下載中。
    asked: Arc<Mutex<HashSet<String>>>,
    generation: u64,
}

struct Owner {
    program: PathBuf,
    state_dir: PathBuf,
    shared: Arc<Shared>,
    /// 讀事件的執行緒用它回報閒置。
    requests: mpsc::Sender<Request>,
    engine: Option<Engine>,
    generation: u64,
    /// 引擎重新啟動後要再告訴它一次。
    limits: Option<Command>,
    every: Duration,
    /// 上次看的時候是別的視窗的引擎握著鎖。
    others: bool,
    /// 這個視窗正在關，不再接手。
    closed: bool,
}

impl Owner {
    fn run(mut self, incoming: &mpsc::Receiver<Request>) {
        let mut next = Instant::now() + self.every;
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            let request = match incoming.recv_timeout(wait) {
                Ok(request) => request,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    next = Instant::now() + self.every;
                    self.take_over();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match request {
                Request::Send(command) => {
                    self.closed = false;
                    self.send(command);
                }
                Request::Language if self.running() => self.write(&Command::Language {
                    lang: fm_core::i18n::screen(),
                }),
                Request::Language => {}
                Request::ShutDown(done) => {
                    self.closed = true;
                    self.shut_down();
                    let _ = done.try_send(());
                }
                Request::Idle {
                    generation,
                    commands,
                } => self.idle(generation, commands),
                Request::Quit => break,
            }
        }
        self.shut_down();
    }

    /// 管引擎的視窗關掉了、紀錄裡有定時下載：換這個視窗啟動引擎。沒有別的視窗
    /// 握著鎖時不讀紀錄；兩個視窗同時接手由鎖擋掉一個。
    fn take_over(&mut self) {
        if self.closed || self.running() {
            return;
        }
        if locked(&self.state_dir) {
            self.others = true;
        } else if std::mem::take(&mut self.others) && scheduled(&self.state_dir) {
            self.send(Command::List);
        }
    }

    fn running(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.child.running())
    }

    /// 不需要引擎就能應付的指令，不為它啟動。
    fn needless(&mut self, command: &Command) -> bool {
        match command {
            Command::Limits { .. } => true,
            // 定時的下載：啟動引擎，清單由它回。
            Command::List if !locked(&self.state_dir) && scheduled(&self.state_dir) => false,
            Command::List => {
                self.list_from_file();
                true
            }
            _ => false,
        }
    }

    /// 直接讀紀錄列出來，最後送 `Listed`。讀不了或壞了就只送 `Listed`：
    /// 真的要下載時引擎自己會另存舊檔並說明。
    fn list_from_file(&mut self) {
        // 別的視窗正在用：沒做完的是它的事，這裡只列完成的，也不提示。
        let busy = locked(&self.state_dir);
        self.others |= busy;
        let items: Option<Vec<Item>> = match std::fs::read(self.state_dir.join("downloads.json")) {
            Ok(text) => serde_json::from_slice::<Vec<serde_json::Value>>(&text)
                .ok()
                // 某一筆認不得不能讓整份清單讀不出來。
                .map(|all| all.into_iter().filter_map(listed).collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        // 這個視窗自己正在下載或剛送出的，紀錄裡是舊的：不蓋掉，也算還在。
        let own = self.shared.active().clone();
        let ids = items.map(|items| {
            let mut ids: Vec<String> = own.iter().cloned().collect();
            for item in items {
                if own.contains(&item.id) {
                    continue;
                }
                ids.push(item.id.clone());
                if !busy || item.state == ItemState::Done {
                    let event = Event::Item(item);
                    self.shared.note(&event);
                    let _ = self.shared.events.try_send(event);
                }
            }
            ids
        });
        let _ = self.shared.events.try_send(Event::Listed { ids });
    }

    /// 收掉閒著的引擎。回報之後又送過指令的話不動它，它做完會再回報。
    fn idle(&mut self, generation: u64, commands: u64) {
        let current = self
            .engine
            .as_ref()
            .is_some_and(|e| e.generation == generation && e.child.written() == commands);
        if current {
            self.shut_down();
        }
    }

    fn send(&mut self, command: Command) {
        if matches!(command, Command::Limits { .. }) {
            self.limits = Some(command.clone());
        }
        if !self.running() {
            if self.needless(&command) {
                return;
            }
            if let Err(error) = self.start() {
                self.shared.active().clear();
                self.shared
                    .trouble(fm_core::t!(win_net::downloader_launch_failed(&error)));
                return;
            }
        }
        self.write(&command);
    }

    fn start(&mut self) -> io::Result<()> {
        // 上一個意外結束的：等它的讀取端收完尾，舊的結束才不會影響新的。
        self.shut_down();
        self.generation += 1;
        let asked: Arc<Mutex<HashSet<String>>> = Arc::default();
        let (shared, requests, generation) =
            (self.shared.clone(), self.requests.clone(), self.generation);
        let theirs = asked.clone();
        let child = Child::spawn(
            &self.program,
            &self.state_dir,
            "fm-downloads-read",
            move |output, watch| {
                // 讀取端可能比下面那行先跑完：它用 compare_exchange 清掉。
                let reader = Reader {
                    asked: theirs,
                    shared,
                    requests,
                    generation,
                    watch,
                };
                reader.run(output);
            },
        )?;
        self.shared.pid.store(child.pid(), Ordering::SeqCst);
        if !child.running() {
            self.shared.pid.store(0, Ordering::SeqCst);
        }
        self.engine = Some(Engine {
            child,
            asked,
            generation,
        });
        if let Some(limits) = self.limits.clone() {
            self.write(&limits);
        }
        Ok(())
    }

    fn write(&mut self, command: &Command) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        let Ok(mut line) = serde_json::to_string(command) else {
            return;
        };
        line.push('\n');
        if let Command::Start(NewDownload { id, .. })
        | Command::Resume { id }
        | Command::Restart { id }
        | Command::Retarget { id, .. }
        | Command::Accept { id }
        | Command::SignIn { id, .. } = command
        {
            let mut asked = engine.asked.lock().unwrap_or_else(|e| e.into_inner());
            asked.insert(id.clone());
        }
        if !engine.child.write_line(line.as_bytes()) {
            self.shared
                .trouble(fm_core::t!(win_net::downloader_send_failed));
        }
    }

    /// 關掉它的標準輸入，等它存好進度結束（最多 5 秒）。
    fn shut_down(&mut self) {
        let Some(engine) = self.engine.take() else {
            return;
        };
        if !engine.child.stop(5_000) {
            self.shared
                .trouble(fm_core::t!(win_net::downloader_slow_exit));
        }
        self.shared.pid.store(0, Ordering::SeqCst);
    }
}

/// 讀一個引擎輸出的執行緒要帶的東西。
struct Reader {
    shared: Arc<Shared>,
    asked: Arc<Mutex<HashSet<String>>>,
    requests: mpsc::Sender<Request>,
    generation: u64,
    watch: Watch,
}

impl Reader {
    /// 把引擎的事件轉給畫面；管道關閉表示它結束了。
    fn run(self, output: File) {
        let shared = &self.shared;
        let mut explained = false;
        // 這個引擎回報過、還沒做完的。
        let mut unfinished: HashMap<String, Item> = HashMap::new();
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else {
                break;
            };
            // 指不出是哪一列的看不懂的話：提示重新開啟。
            let event = parse(&line, &unfinished).unwrap_or_else(|| Event::Trouble {
                message: fm_core::stale().to_owned(),
            });
            if let Event::Idle { commands } = event {
                let generation = self.generation;
                let _ = self.requests.send(Request::Idle {
                    generation,
                    commands,
                });
                continue;
            }
            explained = matches!(event, Event::Trouble { .. });
            match &event {
                Event::Item(item) if busy(&item.state) => {
                    unfinished.insert(item.id.clone(), item.clone());
                }
                Event::Item(Item { id, .. }) | Event::Removed { id } => {
                    unfinished.remove(id);
                }
                _ => {}
            }
            shared.note(&event);
            let _ = shared.events.try_send(event);
        }
        self.watch.alive.store(false, Ordering::SeqCst);
        // 結束了就不算「我們有引擎」：之後的下載要重新看鎖。
        let _ = shared
            .pid
            .compare_exchange(self.watch.pid, 0, Ordering::SeqCst, Ordering::SeqCst);
        if !self.watch.closing.load(Ordering::SeqCst) {
            {
                let asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
                let mut active = shared.active();
                for id in asked.iter().chain(unfinished.keys()) {
                    active.remove(id);
                }
            }
            for mut item in unfinished.into_values() {
                item.state = ItemState::Paused;
                item.bytes_per_second = 0;
                item.connections = 0;
                let _ = shared.events.try_send(Event::Item(item));
            }
            if !explained {
                shared.trouble(fm_core::t!(win_net::downloader_crashed));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自己剛送出「繼續」的那一項，紀錄裡還是舊的狀況。
    #[test]
    fn the_old_record_does_not_override_what_this_window_started() {
        let dir = std::env::temp_dir().join(format!("fm-win-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let record = |id: &str| {
            format!(
                r#"{{"id":"{id}","url":"http://127.0.0.1/f","folder":"C:\\x","name":"f","host":"127.0.0.1",
                "file":null,"state":"paused","done":0,"total":null,"single":false,"plain":true,"note":null}}"#
            )
        };
        let text = format!("[{},{}]", record("mine"), record("other"));
        std::fs::write(dir.join("downloads.json"), text).unwrap();
        let (events, receiver) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            events,
            active: Mutex::new(["mine".to_owned(), "new".to_owned()].into()),
            pid: AtomicU32::new(0),
        });
        let mut owner = Owner {
            program: PathBuf::new(),
            state_dir: dir.clone(),
            shared: shared.clone(),
            requests: mpsc::channel().0,
            engine: None,
            generation: 0,
            limits: None,
            every: TAKE_OVER_CHECK,
            others: false,
            closed: false,
        };
        assert!(owner.needless(&Command::List));
        let got: Vec<Event> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            matches!(&got[0], Event::Item(i) if i.id == "other"),
            "{got:?}"
        );
        let Event::Listed { ids: Some(mut ids) } = got[1].clone() else {
            panic!("{got:?}");
        };
        ids.sort();
        assert_eq!(ids, ["mine", "new", "other"]);
        assert_eq!(shared.active().len(), 2);
    }

    #[test]
    fn only_an_unfinished_timed_download_needs_the_engine_at_start() {
        let dir = std::env::temp_dir().join(format!("fm-win-timed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let check = |state: &str, extra: &str| {
            let text = format!(r#"[{{"id":"a","state":"{state}"{extra}}}]"#);
            std::fs::write(dir.join("downloads.json"), text).unwrap();
            scheduled(&dir)
        };
        let timed = r#","extra":{"when":{"at":5}}"#;
        assert!(check("queued", timed));
        assert!(!check("paused", timed));
        assert!(!check("done", timed));
        assert!(!check("queued", ""));
        assert!(!check("queued", r#","extra":{"when":null}"#));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_newer_version_says_stays_on_its_own_row() {
        let record = |id: &str, state: &str| {
            format!(
                r#"{{"id":"{id}","url":"http://127.0.0.1/f","folder":"C:\\x","name":"f","host":"127.0.0.1",
                "file":null,"state":{state},"done":3,"total":9,"single":false,"plain":true,"note":null}}"#
            )
        };
        let read = |text: String| listed(serde_json::from_str(&text).unwrap()).unwrap();
        let future = ItemState::Unknown(Unknown);
        for state in [r#""mirroring""#, r#"{"scheduled":{"at":5}}"#] {
            assert_eq!(read(record("a", state)).state, future, "{state}");
        }
        // 別的欄位也變了：整份清單還是讀得出來。
        let odd = record("a", r#""paused""#).replace(r#""done":3"#, r#""done":"3""#);
        assert_eq!(read(odd).state, future);
        assert_eq!(read(record("b", r#""done""#)).state, ItemState::Done);

        let mut known = HashMap::new();
        known.insert("a".to_owned(), read(record("a", r#""paused""#)));
        for line in [
            r#"{"event":"progress_v2","id":"a"}"#.to_owned(),
            record("a", r#""mirroring""#).replacen('{', r#"{"event":"item","#, 1),
        ]
        .map(|l| l.replace('\n', " "))
        {
            let Some(Event::Item(item)) = parse(&line, &known) else {
                panic!("{line}");
            };
            assert_eq!((item.id.as_str(), item.name.as_str()), ("a", "f"));
            assert!(matches!(item.state, ItemState::Unknown(_)), "{item:?}");
        }
        assert_eq!(parse(r#"{"event":"something_new"}"#, &known), None);
    }
}
