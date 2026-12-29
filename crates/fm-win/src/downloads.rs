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

use async_channel::{Receiver, Sender};
use fm_core::STALE;
use fm_core::download::{BUSY_ELSEWHERE, Command, Downloads, Event, Item, ItemState, NewDownload};
use serde_json::Value;

use crate::child::{Child, Watch};

const PROGRAM: &str = "fm-dl.exe";
const SHARING_VIOLATION: i32 = 32;

enum Request {
    Send(Command),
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

/// 認不得的一筆（引擎比這個視窗新）：那一列照樣在，寫請重新開啟，沒有按鈕。
/// `known` 是這一列原本的樣子。認不出是哪一列的回 `None`。
fn stale(value: &Value, known: Option<Item>) -> Option<Item> {
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    let id = text("id")?;
    let mut item = match known {
        Some(item) => item,
        None => Item {
            id,
            name: text("name")?,
            host: text("host").unwrap_or_default(),
            folder: text("folder").unwrap_or_default().into(),
            file: None,
            state: ItemState::Queued,
            done: value["done"].as_u64().unwrap_or_default(),
            total: value["total"].as_u64(),
            bytes_per_second: 0,
            connections: 0,
            single: false,
            plain: false,
            note: None,
            retryable: false,
        },
    };
    item.state = ItemState::Failed {
        message: STALE.to_owned(),
    };
    (item.bytes_per_second, item.connections, item.retryable) = (0, 0, false);
    Some(item)
}

/// 紀錄裡的一筆，照引擎重新開啟時的看法：上次沒做完的是暫停。
fn listed(mut record: Value) -> Option<Item> {
    let fields = record.as_object_mut()?;
    fields.insert("bytes_per_second".into(), 0.into());
    fields.insert("connections".into(), 0.into());
    let url = fields.get("url").and_then(|u| u.as_str());
    let retryable = url.is_some_and(|u| !u.is_empty());
    fields.insert("retryable".into(), retryable.into());
    let mut item: Item = serde_json::from_value(record).ok()?;
    if busy(&item.state) {
        item.state = ItemState::Paused;
    }
    Some(item)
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
        };
        let spawned = thread::Builder::new()
            .name("fm-downloads".into())
            .spawn(move || owner.run(&incoming));
        if let Err(error) = spawned {
            shared.trouble(format!("下載功能啟動失敗：{error}"));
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
        (!ours && locked(&self.state_dir)).then(|| BUSY_ELSEWHERE.to_owned())
    }

    fn send(&self, command: Command) {
        match &command {
            Command::Start(new) => {
                self.shared.active().insert(new.id.clone());
            }
            Command::Resume { id } | Command::Restart { id } => {
                self.shared.active().insert(id.clone());
            }
            _ => {}
        }
        let _ = self.requests.send(Request::Send(command));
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
}

impl Owner {
    fn run(mut self, incoming: &mpsc::Receiver<Request>) {
        while let Ok(request) = incoming.recv() {
            match request {
                Request::Send(command) => self.send(command),
                Request::ShutDown(done) => {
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

    fn running(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.child.running())
    }

    /// 不需要引擎就能應付的指令，不為它啟動。
    fn needless(&self, command: &Command) -> bool {
        match command {
            Command::Limits { .. } => true,
            Command::List => {
                self.list_from_file();
                true
            }
            _ => false,
        }
    }

    /// 直接讀紀錄列出來，最後送 `Listed`。讀不了或壞了就只送 `Listed`：
    /// 真的要下載時引擎自己會另存舊檔並說明。
    fn list_from_file(&self) {
        // 別的視窗正在用：沒做完的是它的事，這裡只列完成的，也不提示。
        let busy = locked(&self.state_dir);
        let items: Option<Vec<Item>> = match std::fs::read(self.state_dir.join("downloads.json")) {
            Ok(text) => serde_json::from_slice::<Vec<Value>>(&text).ok().map(|all| {
                // 某一筆認不得不能讓整份清單讀不出來。
                let each = |record: Value| {
                    let unknown = stale(&record, None);
                    listed(record).or(unknown)
                };
                all.into_iter().filter_map(each).collect()
            }),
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
                self.shared.trouble(format!("啟動不了下載程式：{error}"));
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
        | Command::Restart { id } = command
        {
            let mut asked = engine.asked.lock().unwrap_or_else(|e| e.into_inner());
            asked.insert(id.clone());
        }
        if !engine.child.write_line(line.as_bytes()) {
            self.shared.trouble("指令送不到下載程式，請再試一次。");
        }
    }

    /// 關掉它的標準輸入，等它存好進度結束（最多 5 秒）。
    fn shut_down(&mut self) {
        let Some(engine) = self.engine.take() else {
            return;
        };
        if !engine.child.stop(5_000) {
            self.shared.trouble("下載程式沒有在時限內結束。");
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
            let event = match serde_json::from_str::<Event>(&line) {
                Ok(event) => event,
                Err(_) => {
                    let value: Value = serde_json::from_str(&line).unwrap_or_default();
                    let known = value["id"].as_str().and_then(|id| unfinished.remove(id));
                    match stale(&value, known) {
                        Some(item) => Event::Item(item),
                        None => Event::Trouble {
                            message: STALE.to_owned(),
                        },
                    }
                }
            };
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
                shared.trouble("下載程式意外結束。沒做完的下載，按「繼續」會接著下載。");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_state_only_marks_its_own_row() {
        let record = |id: &str, state: &str| {
            format!(
                r#"{{"id":"{id}","url":"http://127.0.0.1/f","folder":"C:\\x","name":"f","host":"127.0.0.1",
                "file":null,"state":"{state}","done":0,"total":null,"single":false,"plain":true,"note":null}}"#
            )
        };
        let old: Value = serde_json::from_str(&record("a", "paused")).unwrap();
        let new: Value = serde_json::from_str(&record("b", "new_state")).unwrap();
        assert!(listed(new.clone()).is_none());
        let item = stale(&new, None).unwrap();
        assert_eq!(item.id, "b");
        assert_eq!(
            item.state,
            ItemState::Failed {
                message: STALE.to_owned()
            }
        );
        assert!(!item.retryable);
        // 認得的照舊；只有代號的事件沿用原本那一列的名稱。
        let known = listed(old).unwrap();
        let event: Value = serde_json::from_str(r#"{"event":"new","id":"a"}"#).unwrap();
        assert_eq!(stale(&event, Some(known)).unwrap().name, "f");
        assert!(stale(&event, None).is_none());
    }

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
        let owner = Owner {
            program: PathBuf::new(),
            state_dir: dir.clone(),
            shared: shared.clone(),
            requests: mpsc::channel().0,
            engine: None,
            generation: 0,
            limits: None,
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
}
