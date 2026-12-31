//! 假的 AI 管道與下載引擎：只在記憶體裡。

use super::words::d;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use fm_core::ai_job::AiTicket;
use fm_core::api::{Receiver, Reply};
use fm_core::download::{
    Command, Connections, Downloads, Event, Item, ItemExtra, ItemState, NewDownload, When,
};
use fm_core::net::RemotePath;
use fm_core::remote::{AiWork, AppCall, LogLine, Remote, RemoteEvent, RemoteSettings, State};

use crate::main_view::download_url::{host, is_plain};

pub struct DemoRemote {
    instant: bool,
    calls: (async_channel::Sender<AppCall>, Receiver<AppCall>),
    events: (async_channel::Sender<RemoteEvent>, Receiver<RemoteEvent>),
    /// 收到過的設定（測試用）。
    pub applied: Mutex<Vec<RemoteSettings>>,
}

impl DemoRemote {
    pub fn new(instant: bool) -> Self {
        Self {
            instant,
            calls: async_channel::unbounded(),
            events: async_channel::unbounded(),
            applied: Mutex::default(),
        }
    }

    /// 假裝 AI 要求切到某個資料夾。
    pub fn ask_open(
        &self,
        folder: PathBuf,
        select: Option<PathBuf>,
    ) -> Receiver<Result<(), String>> {
        let (done, result) = async_channel::unbounded();
        let _ = self.calls.0.try_send(AppCall::Open {
            folder,
            select,
            done,
        });
        result
    }

    /// 假裝 AI 要求做一件會改東西的事。
    pub fn ask_run(&self, ticket: AiTicket, work: AiWork) {
        let _ = self.calls.0.try_send(AppCall::Run(ticket, work));
    }

    pub fn ask_state(&self) -> Receiver<State> {
        let (sender, receiver) = async_channel::unbounded();
        let _ = self.calls.0.try_send(AppCall::State(sender));
        receiver
    }

    pub fn emit(&self, event: RemoteEvent) {
        let _ = self.events.0.try_send(event);
    }

    fn sample_log(&self) {
        let lines = [
            (d("目前狀態", "Current status"), None),
            (
                d(r"列出 D:\專案\網站", r"List D:\Projects\Storefront"),
                None,
            ),
            (d("搜尋：報價單", "Search: quote"), None),
            (
                d(
                    r"列出 C:\Users\demo\Documents",
                    r"List C:\Users\demo\Documents",
                ),
                Some(d("不在允許的資料夾", "Not in an allowed folder")),
            ),
            (
                d(
                    r"開啟 D:\專案\網站\README.md",
                    r"Open D:\Projects\Storefront\README.md",
                ),
                None,
            ),
        ];
        for (what, refused) in lines {
            self.emit(RemoteEvent::Log(LogLine {
                at: SystemTime::now(),
                what: what.into(),
                refused: refused.map(str::to_owned),
            }));
        }
        self.emit(RemoteEvent::Clients(1));
    }
}

impl Remote for DemoRemote {
    fn now(&self) -> SystemTime {
        // 2026-12-31 21:35（台北）。
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_724_100)
    }

    fn apply(&self, settings: RemoteSettings) -> Reply<()> {
        let mut applied = self.applied.lock().unwrap();
        // 示範視窗：打開時放幾筆要求，看得到紀錄長什麼樣。
        if !self.instant && settings.enabled && !applied.iter().any(|a| a.enabled) {
            self.sample_log();
            // 截圖用：清單裡有 `ai-first` 那筆 AI 新增的連線時，會跳第一次使用的視窗。
            let job = fm_core::ai_job::AiJob::new(1, "remote_list", String::new(), Vec::new());
            let want = AiWork::RemoteList {
                connection: "ai-first".into(),
                folder: None,
                offset: 0,
            };
            self.ask_run(AiTicket(job), want);
            // 截圖用：清單裡有 `ai-upload` 這筆連線時，AI 傳一個檔上去，看得到提醒那一列。
            // 來源要是真的存在的檔，用自己這支程式。
            if let (Ok(source), Some(into)) =
                (std::env::current_exe(), RemotePath::parse("/backup"))
            {
                let job =
                    fm_core::ai_job::AiJob::new(2, "remote_upload", String::new(), Vec::new());
                let want = AiWork::RemoteUpload {
                    connection: "ai-upload".into(),
                    sources: vec![source],
                    into,
                    replace: false,
                };
                self.ask_run(AiTicket(job), want);
            }
        }
        applied.push(settings);
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(Ok(()));
        receiver
    }

    fn calls(&self) -> Receiver<AppCall> {
        self.calls.1.clone()
    }

    fn events(&self) -> Receiver<RemoteEvent> {
        self.events.1.clone()
    }
}

#[derive(Default)]
struct Queue {
    blocked: Option<String>,
    items: Vec<Item>,
    commands: Vec<Command>,
}

pub struct DemoDownloads {
    instant: bool,
    queue: Arc<Mutex<Queue>>,
    events: (async_channel::Sender<Event>, Receiver<Event>),
    /// 發過的通知（測試用）。
    notices: Mutex<Vec<(String, String)>>,
}

fn new_item(new: &NewDownload) -> Item {
    let name = new.url.split(['?', '#']).next().unwrap_or(&new.url);
    let name = name.rsplit('/').next().filter(|n| !n.is_empty());
    Item {
        id: new.id.clone(),
        name: name.unwrap_or("download").to_owned(),
        host: host(&new.url).to_owned(),
        folder: new.folder.clone(),
        file: None,
        state: ItemState::Running,
        done: 0,
        total: Some(40 << 20),
        bytes_per_second: 2 << 20,
        connections: match new.connections {
            Connections::Auto => 4,
            Connections::Fixed(n) => n,
        },
        single: false,
        plain: is_plain(&new.url),
        note: None,
        retryable: true,
        extra: ItemExtra {
            extract: new.options.extract,
            when: new.options.when,
            login: !new.options.secrets.is_empty(),
            missing_login: false,
        },
    }
}

fn sample(id: &str, name: &str, state: ItemState, done: u64) -> Item {
    let finished = matches!(state, ItemState::Done);
    let folder = PathBuf::from(r"C:\Users\demo\Downloads");
    Item {
        id: id.into(),
        name: name.into(),
        host: "files.example.com".into(),
        file: finished.then(|| folder.join(name)),
        folder,
        state,
        done,
        total: Some(734_003_200),
        bytes_per_second: 0,
        connections: 0,
        single: false,
        plain: false,
        note: None,
        retryable: true,
        extra: ItemExtra::default(),
    }
}

/// 示範視窗一開始就有的幾種狀況。
fn samples() -> Vec<Item> {
    let mut running = sample(
        "demo-1",
        d("作業系統安裝映像-24.04.iso", "OS install image-24.04.iso"),
        ItemState::Running,
        210 << 20,
    );
    running.bytes_per_second = 18 << 20;
    running.connections = 8;
    let mut single = sample(
        "demo-2",
        d("舊版工具.zip", "Legacy tools.zip"),
        ItemState::Paused,
        90 << 20,
    );
    single.plain = true;
    single.single = true;
    let changed = sample(
        "demo-3",
        d("每日資料.csv", "Daily data.csv"),
        ItemState::Changed,
        3 << 20,
    );
    let failed = sample(
        "demo-4",
        d("找不到的檔案.bin", "Missing file.bin"),
        ItemState::Failed {
            message: d(
                "伺服器說沒有這個檔案（404）。",
                "The server says this file doesn't exist (404).",
            )
            .into(),
        },
        0,
    );
    let done = sample(
        "demo-5",
        d("說明手冊.pdf", "User manual.pdf"),
        ItemState::Done,
        734_003_200,
    );
    let mut later = sample(
        "demo-6",
        d("訓練影片.mp4", "Training video.mp4"),
        ItemState::Queued,
        0,
    );
    later.extra.when = Some(When {
        start: Some(23 * 60),
        at: None,
        window: None,
    });
    let mut signed = sample(
        "demo-7",
        d("會員教材.zip", "Members pack.zip"),
        ItemState::Paused,
        12 << 20,
    );
    signed.extra.login = true;
    signed.extra.missing_login = true;
    vec![running, single, changed, failed, done, later, signed]
}

impl DemoDownloads {
    pub fn new(instant: bool) -> Self {
        let queue = Queue {
            items: if instant { Vec::new() } else { samples() },
            commands: Vec::new(),
            blocked: None,
        };
        Self {
            instant,
            queue: Arc::new(Mutex::new(queue)),
            events: async_channel::unbounded(),
            notices: Mutex::default(),
        }
    }

    /// 發過的通知（測試用）。
    pub fn notices(&self) -> Vec<(String, String)> {
        self.notices.lock().unwrap().clone()
    }

    /// 收到過的指令（測試用）。
    pub fn commands(&self) -> Vec<Command> {
        self.queue.lock().unwrap().commands.clone()
    }

    /// 假裝另一個視窗正在下載（測試用）。
    pub fn set_blocked(&self, why: Option<&str>) {
        self.queue.lock().unwrap().blocked = why.map(str::to_owned);
    }

    /// 直接改一項的狀況（測試用）。
    pub fn set(&self, item: Item) {
        let mut queue = self.queue.lock().unwrap();
        match queue.items.iter_mut().find(|i| i.id == item.id) {
            Some(old) => *old = item.clone(),
            None => queue.items.push(item.clone()),
        }
        let _ = self.events.0.try_send(Event::Item(item));
    }

    /// 紀錄裡多了（或改了）一項，但畫面還不知道：像是別的視窗做的（測試用）。
    pub fn set_quietly(&self, item: Item) {
        let mut queue = self.queue.lock().unwrap();
        match queue.items.iter_mut().find(|i| i.id == item.id) {
            Some(old) => *old = item,
            None => queue.items.push(item),
        }
    }

    /// 紀錄裡少了一項，但畫面還不知道（測試用）。
    pub fn drop_quietly(&self, id: &str) {
        self.queue.lock().unwrap().items.retain(|i| i.id != id);
    }

    pub fn emit(&self, event: Event) {
        let _ = self.events.0.try_send(event);
    }

    fn change(&self, id: &str, change: impl FnOnce(&mut Item)) {
        let mut queue = self.queue.lock().unwrap();
        if let Some(item) = queue.items.iter_mut().find(|i| i.id == id) {
            change(item);
            let _ = self.events.0.try_send(Event::Item(item.clone()));
        }
    }

    fn remove(&self, id: &str) {
        self.queue.lock().unwrap().items.retain(|i| i.id != id);
        self.emit(Event::Removed { id: id.to_owned() });
    }

    /// 讓下載中的那一項慢慢往前。
    fn tick(&self, id: String) {
        let (queue, events) = (self.queue.clone(), self.events.0.clone());
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(500));
                let mut queue = queue.lock().unwrap();
                let Some(item) = queue.items.iter_mut().find(|i| i.id == id) else {
                    return;
                };
                if item.state != ItemState::Running {
                    return;
                }
                let total = item.total.unwrap_or(0);
                item.done = (item.done + item.bytes_per_second / 2).min(total);
                if item.done == total {
                    item.state = ItemState::Done;
                    item.file = Some(item.folder.join(&item.name));
                }
                let _ = events.try_send(Event::Item(item.clone()));
            }
        });
    }

    fn run(&self, id: &str) {
        self.change(id, |i| i.state = ItemState::Running);
        if !self.instant {
            self.tick(id.to_owned());
        }
    }
}

impl Downloads for DemoDownloads {
    fn blocked(&self) -> Option<String> {
        self.queue.lock().unwrap().blocked.clone()
    }

    fn send(&self, command: Command) {
        self.queue.lock().unwrap().commands.push(command.clone());
        match command {
            Command::Start(new) => {
                let id = new.id.clone();
                let mut item = new_item(&new);
                if new.options.when.is_some() {
                    item.state = ItemState::Queued;
                    self.set(item);
                } else {
                    self.set(item);
                    self.run(&id);
                }
            }
            Command::Pause { id } => self.change(&id, |i| i.state = ItemState::Paused),
            Command::Resume { id } | Command::Restart { id } | Command::Accept { id } => {
                self.change(&id, |i| i.extra.when = None);
                self.run(&id);
            }
            Command::Retarget { id, url } => {
                self.change(&id, |i| i.host = host(&url).to_owned());
                self.run(&id);
            }
            Command::SignIn { id, .. } => {
                self.change(&id, |i| i.extra.missing_login = false);
                self.run(&id);
            }
            Command::Move { id, before } => {
                let mut queue = self.queue.lock().unwrap();
                let items = &mut queue.items;
                if let Some(at) = items.iter().position(|i| i.id == id) {
                    let item = items.remove(at);
                    let to = items.iter().position(|i| Some(&i.id) == before.as_ref());
                    items.insert(to.unwrap_or(items.len()), item);
                }
            }
            Command::Cancel { id } | Command::Remove { id } => self.remove(&id),
            Command::Limits { .. } | Command::Language { .. } => {}
            Command::List => {
                let items = self.queue.lock().unwrap().items.clone();
                let ids = items.iter().map(|i| i.id.clone()).collect();
                items.into_iter().for_each(|i| self.emit(Event::Item(i)));
                self.emit(Event::Listed { ids: Some(ids) });
            }
        }
    }

    fn events(&self) -> Receiver<Event> {
        self.events.1.clone()
    }

    fn copied_text(&self) -> Option<Option<String>> {
        // 示範視窗用假的剪貼簿內容；測試（instant）走 GPUI 的測試剪貼簿。
        (!self.instant).then(|| Some(crate::main_view::download_url::DEMO_URL.into()))
    }

    fn notify(&self, title: &str, text: &str) {
        let notice = (title.to_owned(), text.to_owned());
        self.notices.lock().unwrap().push(notice);
    }

    fn active(&self) -> usize {
        let queue = self.queue.lock().unwrap();
        let running = |s: &ItemState| {
            matches!(
                s,
                ItemState::Running
                    | ItemState::Queued
                    | ItemState::Waiting { .. }
                    | ItemState::Checking
            )
        };
        queue.items.iter().filter(|i| running(&i.state)).count()
    }

    fn shut_down(&self) -> Receiver<()> {
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(());
        receiver
    }
}
