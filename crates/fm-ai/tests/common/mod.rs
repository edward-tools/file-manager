//! AI 介面測試共用：真的檔案系統＋真的管道伺服器，假的搜尋與假的畫面。
//!
//! 只動自己在系統暫存資料夾底下建的子資料夾；不丟回收筒、不碰剪貼簿、不開視窗。
#![allow(dead_code)]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fm_ai::client::Client;
use fm_core::ai_job::AiTicket;
use fm_core::api::{Entry, EntryFlags, EntryKind, Reply};
use fm_core::remote::{
    Answer, AppCall, Ask, Items, Refusal, Remote, RemoteSettings, State, StatePane, StateTab,
};
use fm_core::search::{Found, IndexStatus, Query, Search};
use fm_win::{WindowsBackend, WindowsRemote};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// 假的索引：不管範圍，什麼都回，用來確認伺服器自己會濾。
#[derive(Default)]
pub struct FakeSearch {
    pub hits: Mutex<Vec<PathBuf>>,
    pub queries: Mutex<Vec<Query>>,
    pub woken: AtomicU32,
    /// 清單還沒建完。
    pub indexing: AtomicBool,
}

fn entry(path: &Path) -> Entry {
    let name = path.file_name().unwrap().to_os_string();
    let folder = path.is_dir();
    Entry {
        display: Arc::from(name.to_string_lossy().as_ref()),
        name,
        location: path.to_path_buf(),
        kind: if folder {
            EntryKind::Folder
        } else {
            EntryKind::File
        },
        size: (!folder).then_some(1),
        modified: None,
        type_name: Arc::from(""),
        flags: EntryFlags::default(),
        sort_key: Arc::from([].as_slice()),
        id: None,
        remote: None,
        created: None,
        media: None,
        drive: None,
    }
}

impl Search for FakeSearch {
    fn wake(&self) {
        self.woken.fetch_add(1, Ordering::SeqCst);
    }

    fn status(&self) -> async_channel::Receiver<IndexStatus> {
        async_channel::bounded(1).1
    }

    fn find(&self, query: Query) -> Reply<Found> {
        let entries: Vec<Entry> = self.hits.lock().unwrap().iter().map(|p| entry(p)).collect();
        self.queries.lock().unwrap().push(query);
        let (send, receive) = async_channel::bounded(1);
        let total = entries.len();
        let _ = send.try_send(Ok(Found {
            entries,
            total,
            partial: self.indexing.load(Ordering::SeqCst),
        }));
        receive
    }

    fn forget(&self, _: &Path) {}
}

/// 假的畫面收到的東西與要回的內容。
#[derive(Default)]
pub struct App {
    pub state: Mutex<State>,
    pub opened: Mutex<Vec<(PathBuf, Option<PathBuf>)>>,
    pub refuse: Mutex<Option<String>>,
    /// 回 `open` 之前做一次：模擬「回答途中別的視窗改了設定」。
    pub before_open: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// 要交給畫面做的工作：`hold` 時收在 `held`（不做），否則丟掉（＝取消）。
    pub hold: AtomicBool,
    pub held: Mutex<Vec<AiTicket>>,
    /// 伺服器自己做的工作掛的工具名稱。
    pub watched: Mutex<Vec<&'static str>>,
    /// 工作列上看到的標題。
    pub titles: Mutex<Vec<String>>,
    /// `hold` 時把工作標成在問使用者。
    pub ask_user: AtomicBool,
    /// 畫面記著的、AI 做的可復原動作。
    pub undos: Mutex<Vec<fm_core::remote::UndoEntry>>,
}

pub struct Fixture {
    pub root: PathBuf,
    pub pipe: String,
    pub remote: WindowsRemote,
    pub search: Arc<FakeSearch>,
    pub app: Arc<App>,
}

impl Fixture {
    /// 建好資料但還沒開功能。
    pub fn new(name: &str) -> Self {
        let unique = format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = std::env::temp_dir().join(format!("fm-ai-test-{unique}"));
        fs::create_dir_all(&root).unwrap();
        // 暫存資料夾本身可能是短檔名寫法；比對要用真正的。
        let real = fs::canonicalize(&root).unwrap();
        let root = PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"));
        let pipe = format!(r"\\.\pipe\FileManager.AI.test-{unique}");
        let search = Arc::new(FakeSearch::default());
        let remote = WindowsRemote::new(
            Arc::new(WindowsBackend::new()),
            search.clone(),
            Some(pipe.clone()),
        );
        let app = Arc::new(App::default());
        serve_app(&remote, app.clone());
        Self {
            root,
            pipe,
            remote,
            search,
            app,
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative.replace('/', "\\"))
    }

    pub fn text(&self, relative: &str) -> String {
        self.path(relative).to_str().unwrap().to_string()
    }

    pub fn file(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    pub fn folder(&self, relative: &str) -> PathBuf {
        let path = self.path(relative);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn junction(&self, link: &str, to: &str) {
        let status = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(self.path(link))
            .arg(self.path(to))
            // CREATE_NO_WINDOW
            .creation_flags(0x0800_0000)
            .output()
            .unwrap()
            .status;
        assert!(status.success());
    }

    pub fn apply(&self, enabled: bool, folders: &[&str]) -> Result<(), String> {
        let settings = RemoteSettings {
            enabled,
            folders: folders.iter().map(|f| self.path(f)).collect(),
            allow: Default::default(),
        };
        self.remote
            .apply(settings)
            .recv_blocking()
            .expect("沒有回覆")
            .map_err(|e| e.message)
    }

    pub fn allow(&self, folders: &[&str]) {
        self.apply(true, folders).unwrap();
    }

    pub fn client(&self) -> Client {
        Client::new(Some(self.pipe.clone())).unwrap()
    }

    pub fn ask(&self, ask: Ask) -> Answer {
        self.client().ask(&ask)
    }

    pub fn list(&self, folder: &str) -> Answer {
        self.ask(Ask::List {
            folder: folder.to_string(),
        })
    }

    pub fn open(&self, path: &str) -> Answer {
        self.ask(Ask::Open {
            path: path.to_string(),
        })
    }

    pub fn search(&self, under: Option<&str>) -> Answer {
        self.ask(Ask::Search {
            text: "x".into(),
            under: under.map(str::to_string),
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.apply(false, &[]);
        // 遞迴刪除不會跟著掛接點走出去。
        for _ in 0..50 {
            if fs::remove_dir_all(&self.root).is_ok() || !self.root.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn serve_app(remote: &WindowsRemote, app: Arc<App>) {
    let calls = remote.calls();
    thread::spawn(move || {
        while let Ok(call) = calls.recv_blocking() {
            match call {
                AppCall::UndoList(reply) => {
                    let _ = reply.try_send(app.undos.lock().unwrap().clone());
                }
                AppCall::State(reply) => {
                    let _ = reply.try_send(app.state.lock().unwrap().clone());
                }
                AppCall::Open {
                    folder,
                    select,
                    done,
                } => {
                    if let Some(then) = app.before_open.lock().unwrap().take() {
                        then();
                    }
                    let refused = app.refuse.lock().unwrap().clone();
                    if refused.is_none() {
                        app.opened.lock().unwrap().push((folder, select));
                    }
                    let _ = done.try_send(refused.map_or(Ok(()), Err));
                }
                // 做事的部分在檔案總管的畫面裡，另有測試。
                AppCall::Run(ticket, _) => {
                    app.titles.lock().unwrap().push(ticket.title.clone());
                    if app.hold.load(Ordering::SeqCst) {
                        if app.ask_user.load(Ordering::SeqCst) {
                            ticket.set_status(fm_core::ai_job::JobStatus::WaitingUser);
                        }
                        app.held.lock().unwrap().push(ticket);
                    }
                }
                AppCall::Watch(job) => {
                    app.titles.lock().unwrap().push(job.title.clone());
                    app.watched.lock().unwrap().push(job.tool);
                }
                AppCall::Password { .. } => {}
                // 遠端連線清單在畫面那一側，另有測試。
                AppCall::Sites(_) | AppCall::AddSite(..) => {}
            }
        }
    });
}

pub fn pane(folder: Option<String>, selected: Vec<String>) -> State {
    State {
        tabs: vec![StateTab {
            panes: vec![StatePane {
                folder,
                selected,
                selected_outside: 0,
                selected_partial: false,
                remote: None,
            }],
            active_pane: 0,
        }],
        active_tab: 0,
        allowed: Vec::new(),
        drives: Vec::new(),
    }
}

pub fn items(answer: Answer) -> Items {
    match answer {
        Answer::Items(items) => items,
        other => panic!("應該是清單：{other:?}"),
    }
}

pub fn refusal(answer: &Answer) -> Refusal {
    match answer {
        Answer::Error { code, .. } => *code,
        other => panic!("應該被擋：{other:?}"),
    }
}

/// 清單裡的名稱。
pub fn names(items: &Items) -> Vec<String> {
    items
        .items
        .iter()
        .map(|i| {
            Path::new(&i.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

pub fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(5), "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}
