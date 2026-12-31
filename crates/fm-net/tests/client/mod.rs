//! 像檔案總管那樣用 `fm-net.exe`：`WindowsServers` 啟動它、收事件。

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use async_channel::Receiver;
use fm_core::net::{
    Answer, Command, Decision, Event, FailKind, ItemReport, ItemState, Login, Protocol, Question,
    RemoteEntry, RemotePath, RemoteTarget, Secret, Servers, Site, Work, WorkProgress,
};
use fm_win::WindowsServers;

pub const ENGINE: &str = env!("CARGO_BIN_EXE_fm-net");

pub fn temp(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("fmnet-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// 測試永遠不讀使用者自己的 `.ssh`：把家目錄指到假的。
pub fn fake_home() -> PathBuf {
    let home = temp("home");
    // SAFETY: 這些測試用 `--test-threads=1` 跑，設定時沒有別的執行緒在讀環境變數。
    unsafe { std::env::set_var("USERPROFILE", &home) };
    home
}

pub fn site(id: &str, port: u16, user: &str) -> Site {
    Site {
        id: id.into(),
        name: "測試".into(),
        protocol: Protocol::Sftp,
        host: "127.0.0.1".into(),
        port,
        user: user.into(),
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
    }
}

pub struct Client {
    pub servers: WindowsServers,
    events: Receiver<Event>,
    pub site: Site,
    /// 依序回答 `Secrets`；沒有了就取消。
    pub secrets: Vec<String>,
    pub remember: bool,
    /// 「沒有加密」那一題按取消。
    pub refuse_plain: bool,
    pub state: PathBuf,
    /// 被問過什麼。
    pub asked: Vec<Question>,
    /// 收到的所有事件（文字），檢查裡面沒有密碼。
    pub log: Vec<String>,
    next: u64,
    /// 收到幾次「這台不能改名」。
    pub no_rename: usize,
}

#[derive(Debug)]
pub struct Finished {
    pub items: Vec<ItemReport>,
    pub resumable: bool,
    pub cancelled: bool,
    pub from_start: bool,
    pub last: WorkProgress,
    pub took: Duration,
}

impl Finished {
    pub fn all_done(&self) -> bool {
        self.items
            .iter()
            .all(|i| matches!(i.state, ItemState::Done { .. }))
    }
}

impl Client {
    pub fn new(site: Site) -> Self {
        let state = temp("state");
        let servers = WindowsServers::with_program(ENGINE.into(), state.clone());
        let events = servers.events();
        servers.send(Command::Site {
            site: Box::new(site.clone()),
        });
        Self {
            servers,
            events,
            site,
            secrets: Vec::new(),
            remember: false,
            refuse_plain: false,
            state,
            asked: Vec::new(),
            log: Vec::new(),
            next: 0,
            no_rename: 0,
        }
    }

    pub fn event(&mut self, wait: Duration) -> Option<Event> {
        let until = Instant::now() + wait;
        loop {
            if let Ok(event) = self.events.try_recv() {
                self.log.push(format!("{event:?}"));
                return Some(event);
            }
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// 下一個事件；詢問與設定變更自己處理掉。
    pub fn next(&mut self) -> Event {
        loop {
            let event = self
                .event(Duration::from_secs(600))
                .unwrap_or_else(|| panic!("等不到事件：{:?}", self.log.last()));
            match event {
                Event::Ask { ask, question, .. } => {
                    let answer = match &question {
                        Question::PlainOnly { .. } if self.refuse_plain => Answer::Cancel,
                        Question::HostKey { .. }
                        | Question::Certificate { .. }
                        | Question::PlainOnly { .. } => Answer::Trust,
                        Question::Secrets { .. } if !self.secrets.is_empty() => Answer::Secrets {
                            values: vec![Secret(self.secrets.remove(0))],
                            remember: self.remember,
                        },
                        Question::Secrets { .. } => Answer::Cancel,
                    };
                    self.asked.push(question);
                    self.servers.send(Command::Answer { ask, answer });
                }
                Event::SiteChanged {
                    protocol,
                    port,
                    trusted,
                    tls,
                    plain_accepted,
                    ..
                } => {
                    (self.site.protocol, self.site.port) = (protocol, port);
                    (self.site.trusted, self.site.tls) = (trusted, tls);
                    self.site.plain_accepted = plain_accepted;
                }
                Event::NoRename { .. } => {
                    self.site.direct = true;
                    self.no_rename += 1;
                }
                other => return other,
            }
        }
    }

    pub fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn list(&mut self, path: Option<&str>) -> Result<Vec<RemoteEntry>, (FailKind, String)> {
        let id = self.id();
        self.servers.send(Command::List {
            id,
            site: self.site.id.clone(),
            path: path.map(|p| RemotePath::parse(p).unwrap()),
        });
        let mut all = Vec::new();
        loop {
            match self.next() {
                Event::Entries { id: i, entries, .. } if i == id => all.extend(entries),
                Event::Listed { id: i, .. } if i == id => return Ok(all),
                Event::Failed {
                    id: i,
                    kind,
                    message,
                } if i == id => return Err((kind, message)),
                _ => {}
            }
        }
    }

    pub fn target(&mut self, folder: &str, name: &str) -> RemoteTarget {
        let entry = self
            .list(Some(folder))
            .unwrap()
            .into_iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("{folder} 裡沒有 {name}"));
        RemoteTarget {
            path: entry.path.unwrap(),
            kind: entry.kind,
            size: entry.size,
            modified: entry.modified.filter(|_| !entry.approximate_time),
        }
    }

    pub fn prepare(&mut self, work: Work) -> (u64, usize, usize) {
        let id = self.id();
        self.servers.send(Command::Prepare {
            id,
            site: self.site.id.clone(),
            work,
            by_ai: false,
            grant: Vec::new(),
            exact: Vec::new(),
        });
        loop {
            match self.next() {
                Event::Prepared {
                    id: i,
                    ready,
                    clashes,
                    ..
                } if i == id => return (id, ready, clashes.len()),
                Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
                _ => {}
            }
        }
    }

    pub fn start(&mut self, id: u64, decision: Decision, clashes: usize) {
        self.servers.send(Command::Start {
            id,
            decisions: vec![decision; clashes],
        });
    }

    pub fn finish(&mut self, id: u64, started: Instant) -> Finished {
        let mut last = WorkProgress::default();
        loop {
            match self.next() {
                Event::Progress { id: i, progress } if i == id => last = progress,
                Event::Finished {
                    id: i,
                    items,
                    cancelled,
                    resumable,
                    from_start,
                    ..
                } if i == id => {
                    return Finished {
                        items,
                        cancelled,
                        resumable,
                        from_start,
                        last,
                        took: started.elapsed(),
                    };
                }
                _ => {}
            }
        }
    }

    pub fn work(&mut self, work: Work, decision: Decision) -> Finished {
        let (id, _, clashes) = self.prepare(work);
        let started = Instant::now();
        self.start(id, decision, clashes);
        self.finish(id, started)
    }

    pub fn upload(&mut self, items: &[&Path], into: &str) -> Finished {
        self.work(
            Work::Upload {
                items: items.iter().map(|p| p.to_path_buf()).collect(),
                into: RemotePath::parse(into).unwrap(),
            },
            Decision::Replace,
        )
    }

    pub fn download(&mut self, folder: &str, name: &str, into: &Path) -> Finished {
        let item = self.target(folder, name);
        self.work(
            Work::Download {
                items: vec![item],
                into: into.to_path_buf(),
            },
            Decision::Replace,
        )
    }

    pub fn shut_down(&self) {
        let done = self.servers.shut_down();
        let _ = done.recv_blocking();
    }
}
