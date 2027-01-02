//! `Servers` 的實作：啟動同資料夾的 `fm-net.exe`，用標準輸入輸出傳 JSON。
//!
//! - 引擎意外結束：等著的檢查回 `Failed`、動作回 `Finished`；使用者下一次下指令才重新啟動。
//! - 引擎閒著（`Event::Idle`）就收掉。
//! - 重新啟動後先把連線設定（`Command::Site`）再送一次。
//! - 回答裡有密碼：寫完就把那一行抹掉，不留任何副本。

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;

use async_channel::{Receiver, Sender};
use fm_core::net::{
    Answer, Command, Event, FailKind, ItemReport, ItemState, Question, Servers, Site,
};
use serde_json::Value;
use zeroize::Zeroize;

use crate::child::{Child, Watch};

const PROGRAM: &str = "fm-net.exe";

enum Request {
    Send(Box<Command>),
    /// 畫面換了語言。
    Language,
    /// 引擎說了接受指紋或改了 TLS 版本。
    Changed(Box<Event>),
    /// 引擎問了可以記住的密碼：回答時要知道是哪個連線。
    Asked(u64, String),
    ShutDown(Sender<()>),
    Idle {
        generation: u64,
        commands: u64,
    },
    Quit,
}

/// 等著回覆的指令。
#[derive(Clone, Copy, PartialEq)]
enum Waiting {
    /// `List` 或 `Prepare`。
    Check,
    Work,
}

#[derive(Default)]
struct Pending(HashMap<u64, Waiting>);

impl Pending {
    fn note(&mut self, event: &Event) {
        match event {
            Event::Listed { id, .. }
            | Event::Prepared { id, .. }
            | Event::Previewed { id, .. }
            | Event::Failed { id, .. }
            | Event::Searched { id, .. }
            | Event::Sized { id, done: true, .. }
            | Event::Finished { id, .. } => {
                self.0.remove(id);
            }
            _ => {}
        }
    }
}

struct Shared {
    events: Sender<Event>,
    pending: Mutex<Pending>,
    /// 目前引擎的行程代號；0 是沒有。
    pid: AtomicU32,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// 引擎不在或死掉時，替它回覆。
fn gone(id: u64, waiting: Waiting, message: &str) -> Event {
    match waiting {
        Waiting::Check => Event::Failed {
            id,
            kind: FailKind::Other,
            message: message.to_owned(),
        },
        Waiting::Work => Event::Finished {
            id,
            items: vec![ItemReport {
                brief: None,
                source: String::new(),
                state: ItemState::Uncertain {
                    message: message.to_owned(),
                },
            }],
            cancelled: false,
            resumable: true,
            left: Vec::new(),
            from_start: false,
        },
    }
}

impl Shared {
    fn emit(&self, event: Event) {
        let _ = self.events.try_send(event);
    }

    fn trouble(&self, message: impl Into<String>) {
        self.emit(Event::Trouble {
            message: message.into(),
        });
    }

    fn give_up(&self, message: &str) {
        let waiting: Vec<_> = lock(&self.pending).0.drain().collect();
        for (id, waiting) in waiting {
            self.emit(gone(id, waiting, message));
        }
    }
}

pub struct WindowsServers {
    edits: Arc<crate::ops::edit::EditFolder>,
    requests: mpsc::Sender<Request>,
    events: Mutex<Option<Receiver<Event>>>,
    shared: Arc<Shared>,
}

impl WindowsServers {
    /// 執行檔旁邊有 `fm-net.exe` 才有遠端連線。
    pub fn find(config_dir: PathBuf) -> Option<Self> {
        let program = std::env::current_exe().ok()?.parent()?.join(PROGRAM);
        program
            .is_file()
            .then(|| Self::with_program(program, config_dir))
    }

    #[doc(hidden)]
    pub fn with_program(program: PathBuf, config_dir: PathBuf) -> Self {
        let edits = Arc::new(crate::ops::edit::EditFolder::new(&config_dir));
        let (events, receiver) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            events,
            pending: Mutex::default(),
            pid: AtomicU32::new(0),
        });
        let (requests, incoming) = mpsc::channel();
        let owner = Owner {
            program,
            state_dir: config_dir,
            shared: shared.clone(),
            requests: requests.clone(),
            engine: None,
            generation: 0,
            sites: BTreeMap::new(),
            asks: HashMap::new(),
        };
        let spawned = thread::Builder::new()
            .name("fm-servers".into())
            .spawn(move || owner.run(&incoming));
        if let Err(error) = spawned {
            shared.trouble(fm_core::t!(win_net::remote_failed_start(&error)));
        }
        Self {
            edits,
            requests,
            events: Mutex::new(Some(receiver)),
            shared,
        }
    }

    /// 目前引擎的行程代號（測試用）。
    #[doc(hidden)]
    pub fn engine_pid(&self) -> Option<u32> {
        Some(self.shared.pid.load(Ordering::SeqCst)).filter(|&p| p != 0)
    }
}

impl Drop for WindowsServers {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Quit);
    }
}

impl Servers for WindowsServers {
    fn send(&self, command: Command) {
        match &command {
            Command::List { id, .. }
            | Command::Search { id, .. }
            | Command::Size { id, .. }
            | Command::Prepare { id, .. }
            | Command::Preview { id, .. } => {
                lock(&self.shared.pending).0.insert(*id, Waiting::Check);
            }
            Command::Start { id, .. } => {
                lock(&self.shared.pending).0.insert(*id, Waiting::Work);
            }
            _ => {}
        }
        let _ = self.requests.send(Request::Send(Box::new(command)));
    }

    fn language_changed(&self) {
        let _ = self.requests.send(Request::Language);
    }

    fn edits(&self) -> Option<Arc<dyn fm_core::edit::Edits>> {
        Some(self.edits.clone())
    }

    fn events(&self) -> Receiver<Event> {
        let taken = lock(&self.events).take();
        // 第二次拿到的是已經關閉的通道。
        taken.unwrap_or_else(|| async_channel::bounded(1).1)
    }

    fn active(&self) -> usize {
        let pending = lock(&self.shared.pending);
        pending.0.values().filter(|w| **w == Waiting::Work).count()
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

struct Engine {
    child: Child,
    generation: u64,
}

struct Owner {
    program: PathBuf,
    state_dir: PathBuf,
    shared: Arc<Shared>,
    requests: mpsc::Sender<Request>,
    engine: Option<Engine>,
    generation: u64,
    /// 引擎重新啟動後要再告訴它一次。
    sites: BTreeMap<String, Site>,
    /// 等著回答、可以記住的詢問 → 連線。
    asks: HashMap<u64, String>,
}

impl Owner {
    fn run(mut self, incoming: &mpsc::Receiver<Request>) {
        while let Ok(request) = incoming.recv() {
            match request {
                Request::Send(command) => self.send(*command),
                Request::Language if self.running() => self.write(Command::Language {
                    lang: fm_core::i18n::screen(),
                }),
                Request::Language => {}
                Request::Changed(event) => self.changed(*event),
                Request::Asked(ask, site) => {
                    self.asks.insert(ask, site);
                }
                Request::ShutDown(done) => {
                    self.shut_down();
                    let _ = done.try_send(());
                }
                Request::Idle {
                    generation,
                    commands,
                } => {
                    // 回報之後又送過指令的話不動它。
                    let current = self.engine.as_ref().is_some_and(|e| {
                        e.generation == generation && e.child.written() == commands
                    });
                    if current {
                        self.shut_down();
                    }
                }
                Request::Quit => break,
            }
        }
        self.shut_down();
    }

    /// 引擎改了連線設定：重新啟動時要告訴它新的。
    fn changed(&mut self, event: Event) {
        if let Event::NoRename { site, host } = &event {
            if let Some(site) = self.sites.get_mut(site).filter(|s| s.host == *host) {
                site.direct = true;
            }
            return;
        }
        let Event::SiteChanged {
            site,
            host,
            protocol,
            port,
            trusted,
            tls,
            plain_accepted,
        } = event
        else {
            return;
        };
        // 晚到的結果：這筆連線已經改到別的主機。
        if let Some(site) = self.sites.get_mut(&site).filter(|s| s.host == host) {
            (site.protocol, site.port) = (protocol, port);
            (site.trusted, site.tls) = (trusted, tls);
            site.plain_accepted = plain_accepted;
        }
    }

    fn running(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.child.running())
    }

    /// 引擎沒開著時不必為它啟動的指令。
    fn needless(&self, command: &Command) -> bool {
        match command {
            // 之後啟動時會一起送。
            Command::Site { .. }
            | Command::Cancel { .. }
            | Command::Pause { .. }
            | Command::Answer { .. } => true,
            Command::Disconnect { site } => {
                self.shared.emit(Event::Disconnected {
                    site: site.clone(),
                    kind: FailKind::Other,
                    message: None,
                });
                true
            }
            // 檢查結果在舊的引擎裡，已經沒有了。
            Command::Start { id, .. } => {
                if lock(&self.shared.pending).0.remove(id).is_some() {
                    self.shared.emit(Event::Finished {
                        id: *id,
                        items: vec![ItemReport {
                            brief: None,
                            source: String::new(),
                            state: ItemState::Failed {
                                message: fm_core::t!(win_net::check_expired).into(),
                                kind: FailKind::Other,
                            },
                        }],
                        cancelled: false,
                        resumable: false,
                        left: Vec::new(),
                        from_start: false,
                    });
                }
                true
            }
            _ => false,
        }
    }

    fn send(&mut self, command: Command) {
        self.note_sites(&command);
        if !self.running() {
            if self.needless(&command) {
                return;
            }
            if let Err(error) = self.start() {
                self.shared
                    .trouble(fm_core::t!(win_net::connector_launch_failed(&error)));
                self.shared
                    .give_up(fm_core::t!(win_net::connector_not_started));
                return;
            }
        }
        self.write(command);
    }

    /// 存著的連線設定要跟引擎知道的一樣，重新啟動時才不會又問一次密碼。
    fn note_sites(&mut self, command: &Command) {
        match command {
            Command::Site { site } => {
                self.sites.insert(site.id.clone(), (**site).clone());
            }
            Command::Answer { ask, answer } => {
                if let Some(id) = self.asks.remove(ask)
                    && let Answer::Secrets { remember, .. } = answer
                    && let Some(site) = self.sites.get_mut(&id)
                {
                    site.remember = *remember;
                }
            }
            Command::Forget { site } => {
                if let Some(site) = self.sites.get_mut(site) {
                    site.remember = false;
                }
            }
            _ => {}
        }
    }

    fn start(&mut self) -> io::Result<()> {
        // 上一個意外結束的：等它的讀取端收完尾。
        self.shut_down();
        self.generation += 1;
        let reader = Reader {
            shared: self.shared.clone(),
            requests: self.requests.clone(),
            generation: self.generation,
        };
        let child = Child::spawn(
            &self.program,
            &self.state_dir,
            "fm-servers-read",
            move |output, watch| reader.run(output, &watch),
        )?;
        self.shared.pid.store(child.pid(), Ordering::SeqCst);
        if !child.running() {
            self.shared.pid.store(0, Ordering::SeqCst);
        }
        self.engine = Some(Engine {
            child,
            generation: self.generation,
        });
        let sites: Vec<Site> = self.sites.values().cloned().collect();
        for site in sites {
            self.write(Command::Site {
                site: Box::new(site),
            });
        }
        Ok(())
    }

    fn write(&mut self, mut command: Command) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        let line = serde_json::to_vec(&command);
        if let Command::Answer {
            answer: Answer::Secrets { values, .. },
            ..
        } = &mut command
        {
            values.iter_mut().for_each(|v| v.0.zeroize());
        }
        let Ok(mut line) = line else {
            return;
        };
        line.push(b'\n');
        let sent = engine.child.write_line(&line);
        line.zeroize();
        if !sent {
            self.shared
                .trouble(fm_core::t!(win_net::connector_send_failed));
            self.shared.give_up(fm_core::t!(win_net::connector_died));
        }
    }

    fn shut_down(&mut self) {
        let Some(engine) = self.engine.take() else {
            return;
        };
        // 引擎收完「取代」最多要 18 秒。在 `fm-servers` 執行緒上等，不卡畫面。
        if !engine.child.stop(20_000) {
            self.shared
                .trouble(fm_core::t!(win_net::connector_slow_exit));
        }
        self.shared.pid.store(0, Ordering::SeqCst);
    }
}

/// 認不得的一行（引擎比這個視窗新）：只讓它指到的那一個工作或連線收掉，
/// 第二個值是要回給引擎的指令。
fn stale(line: &str, pending: &mut Pending) -> (Vec<Event>, Option<Command>) {
    let value: Value = serde_json::from_str(line).unwrap_or_default();
    let trouble = Event::Trouble {
        message: fm_core::stale().to_owned(),
    };
    let lost = |site: &str| Event::Disconnected {
        site: site.to_owned(),
        kind: FailKind::Other,
        message: Some(fm_core::stale().to_owned()),
    };
    let site = value["site"].as_str();
    // 認不得的詢問：沒人能回答，取消它。
    if let Some(ask) = value["ask"].as_u64() {
        let answer = Answer::Cancel;
        return (
            vec![site.map_or(trouble, lost)],
            Some(Command::Answer { ask, answer }),
        );
    }
    let Some(id) = value["id"].as_u64() else {
        let event = match site {
            Some(site) if value["event"] == "disconnected" => lost(site),
            _ => trouble,
        };
        return (vec![event], None);
    };
    // 結果裡只有某幾項認不得：其他項照常列出。
    if let Some(finished) = repaired(value) {
        pending.0.remove(&id);
        return (vec![finished], None);
    }
    let Some(waiting) = pending.0.remove(&id) else {
        return (vec![trouble], None);
    };
    let event = match gone(id, waiting, fm_core::stale()) {
        Event::Finished {
            id,
            items,
            cancelled,
            left,
            from_start,
            ..
        } => Event::Finished {
            id,
            items,
            cancelled,
            resumable: false,
            left,
            from_start,
        },
        failed => failed,
    };
    (vec![event], Some(Command::Cancel { id }))
}

/// `Finished` 裡認不得的項目換成「不確定」；其他地方認不得就是 `None`。
fn repaired(mut value: Value) -> Option<Event> {
    if value["event"] != "finished" {
        return None;
    }
    for item in value.get_mut("items")?.as_array_mut()? {
        if serde_json::from_value::<ItemReport>(item.clone()).is_err() {
            let report = ItemReport {
                brief: None,
                source: item["source"].as_str().unwrap_or_default().to_owned(),
                state: ItemState::Uncertain {
                    message: fm_core::stale().to_owned(),
                },
            };
            *item = serde_json::to_value(report).ok()?;
        }
    }
    serde_json::from_value(value).ok()
}

/// 讀一個引擎輸出的執行緒要帶的東西。
struct Reader {
    shared: Arc<Shared>,
    requests: mpsc::Sender<Request>,
    generation: u64,
}

impl Reader {
    /// 把引擎的事件轉給畫面；管道關閉表示它結束了。
    fn run(self, output: File, watch: &Watch) {
        let shared = &self.shared;
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else {
                break;
            };
            let Ok(event) = serde_json::from_str::<Event>(&line) else {
                let (events, reply) = stale(&line, &mut lock(&shared.pending));
                if let Some(command) = reply {
                    let _ = self.requests.send(Request::Send(Box::new(command)));
                }
                events.into_iter().for_each(|event| shared.emit(event));
                continue;
            };
            match &event {
                Event::Idle { commands } => {
                    let _ = self.requests.send(Request::Idle {
                        generation: self.generation,
                        commands: *commands,
                    });
                    continue;
                }
                Event::Ask {
                    ask,
                    site,
                    question:
                        Question::Secrets {
                            can_remember: true, ..
                        },
                } => {
                    let _ = self.requests.send(Request::Asked(*ask, site.clone()));
                }
                Event::SiteChanged { .. } | Event::NoRename { .. } => {
                    let _ = self
                        .requests
                        .send(Request::Changed(Box::new(event.clone())));
                }
                _ => {}
            }
            lock(&shared.pending).note(&event);
            shared.emit(event);
        }
        watch.alive.store(false, Ordering::SeqCst);
        let _ = shared
            .pid
            .compare_exchange(watch.pid, 0, Ordering::SeqCst, Ordering::SeqCst);
        if !watch.closing.load(Ordering::SeqCst) {
            shared.give_up(fm_core::t!(win_net::connector_died_unsure));
            shared.trouble(fm_core::t!(win_net::connector_died));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fm_core::net::{Login, Protocol, Secret};

    #[test]
    fn an_unknown_event_or_state_only_ends_its_own_row() {
        let mut pending = Pending::default();
        pending.0.insert(1, Waiting::Work);
        pending.0.insert(2, Waiting::Work);
        pending.0.insert(3, Waiting::Check);
        let uncertain = |source: &str| ItemReport {
            brief: None,
            source: source.to_owned(),
            state: ItemState::Uncertain {
                message: fm_core::stale().to_owned(),
            },
        };

        // 不認得的事件：那一個工作收掉並要引擎停，別的照舊。
        let (events, reply) = stale(r#"{"event":"new_thing","id":1}"#, &mut pending);
        assert!(
            matches!(&events[..], [Event::Finished { id: 1, items, resumable: false, .. }]
                if items == &[uncertain("")]),
            "{events:?}"
        );
        assert!(
            matches!(reply, Some(Command::Cancel { id: 1 })),
            "{reply:?}"
        );
        assert_eq!(pending.0.len(), 2);

        // 結果裡一項的狀態不認得：只有那一項改寫。
        let line = r#"{"event":"finished","id":2,"cancelled":false,"resumable":false,"from_start":false,
            "items":[{"source":"a","state":{"state":"done"}},{"source":"b","state":{"state":"new"}}]}"#;
        let (events, reply) = stale(line, &mut pending);
        let [Event::Finished { items, .. }] = &events[..] else {
            panic!("{events:?}");
        };
        assert!(matches!(items[0].state, ItemState::Done { .. }));
        assert_eq!(items[1], uncertain("b"));
        assert!(reply.is_none());

        // 列清單認不得：回失敗。
        let line = r#"{"event":"failed","id":3,"kind":"new","message":"x"}"#;
        let (events, _) = stale(line, &mut pending);
        assert!(
            matches!(&events[..], [Event::Failed { id: 3, message, .. }] if fm_core::is_stale(message)),
            "{events:?}"
        );
        assert!(pending.0.is_empty());

        // 不認得的詢問：取消它，那條連線寫請重新開啟。
        let line = r#"{"event":"ask","ask":9,"site":"s","question":{"new":{}}}"#;
        let (events, reply) = stale(line, &mut pending);
        assert!(
            matches!(&events[..], [Event::Disconnected { site, .. }] if site == "s"),
            "{events:?}"
        );
        assert!(matches!(reply, Some(Command::Answer { ask: 9, .. })));
    }

    #[test]
    fn a_restarted_engine_is_told_that_the_password_was_remembered() {
        let (events, _receiver) = async_channel::unbounded();
        let (requests, _incoming) = mpsc::channel();
        let mut owner = Owner {
            program: PathBuf::new(),
            state_dir: PathBuf::new(),
            shared: Arc::new(Shared {
                events,
                pending: Mutex::default(),
                pid: AtomicU32::new(0),
            }),
            requests,
            engine: None,
            generation: 0,
            sites: BTreeMap::new(),
            asks: HashMap::new(),
        };
        let site = Site {
            id: "a".into(),
            name: "n".into(),
            protocol: Protocol::Sftp,
            host: "h".into(),
            port: 22,
            user: "u".into(),
            login: Login::Password,
            start: String::new(),
            remember: false,
            encoding: Default::default(),
            tls: Default::default(),
            trusted: None,
            plain_accepted: false,
            direct: false,
            detected: false,
            ai_added: false,
            ai_uploaded: false,
            ai: Default::default(),
        };
        owner.note_sites(&Command::Site {
            site: Box::new(site),
        });
        owner.asks.insert(1, "a".into());
        owner.note_sites(&Command::Answer {
            ask: 1,
            answer: Answer::Secrets {
                values: vec![Secret("x".into())],
                remember: true,
            },
        });
        assert!(owner.sites["a"].remember);
        // 驗證碼之類不在 `asks` 裡的回答不影響。
        owner.note_sites(&Command::Answer {
            ask: 2,
            answer: Answer::Secrets {
                values: Vec::new(),
                remember: false,
            },
        });
        assert!(owner.sites["a"].remember);
        owner.note_sites(&Command::Forget { site: "a".into() });
        assert!(!owner.sites["a"].remember);

        // 晚到的判斷結果：主機不同就不套。
        let found = |host: &str| Event::SiteChanged {
            site: "a".into(),
            host: host.into(),
            protocol: Protocol::FtpsExplicit,
            port: 21,
            trusted: Some("SHA256:x".into()),
            tls: Default::default(),
            plain_accepted: false,
        };
        owner.changed(found("old-host"));
        let site = &owner.sites["a"];
        assert_eq!(
            (site.protocol, site.port, &site.trusted),
            (Protocol::Sftp, 22, &None)
        );
        owner.changed(found("h"));
        let site = &owner.sites["a"];
        assert_eq!((site.protocol, site.port), (Protocol::FtpsExplicit, 21));

        // 不能改名：重新啟動的引擎不用再試。
        let no_rename = |host: &str| Event::NoRename {
            site: "a".into(),
            host: host.into(),
        };
        owner.changed(no_rename("old-host"));
        assert!(!owner.sites["a"].direct);
        owner.changed(no_rename("h"));
        assert!(owner.sites["a"].direct);
    }
}
