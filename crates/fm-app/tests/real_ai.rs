//! AI 的工具從管道進來、經真的畫面與真的引擎做完：真的 `WindowsRemote`（測試用的管道名稱）、
//! `WindowsFileOps`、壓縮工作行程（正式的 `fm.exe`）、ISO 掛載。
//!
//! 只動 worktree 的 `target/testdata/` 底下自己建的資料夾；只退自己掛的光碟；丟進回收筒的
//! 只清原路徑在自己資料夾裡的那幾個。

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use fm_ai::client::Client;
use fm_app::main_view::Dialog;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::ai_job::{JobInfo, JobStatus};
use fm_core::api::{Location, Reply};
use fm_core::archive::{Discs, Release};
use fm_core::ops::{Choice, Clip, FileOps, Job, Plan, Request, Target, Unfinished};
use fm_core::remote::{Answer, Ask, Refusal, Remote};
use fm_win::{
    WindowsArchives, WindowsBackend, WindowsDiscs, WindowsFileOps, WindowsRemote, WindowsSearch,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};

const PASSWORD: &str = "S3cret-Pw-4821";

#[path = "real_ai/compare.rs"]
mod compare;
#[path = "real_ai/propose.rs"]
mod propose;
#[path = "real_ai/remote.rs"]
mod remote;
#[path = "real_ai/startup.rs"]
mod startup;

/// 清掉回收筒裡原路徑在 `root` 底下的項目（只有自己丟的）。回傳清掉的原路徑。
fn purge_bin(root: &Path) -> Vec<String> {
    let drive: PathBuf = root.components().take(2).collect();
    let mut purged = Vec::new();
    let Ok(users) = fs::read_dir(drive.join("$Recycle.Bin")) else {
        return purged;
    };
    let mine = format!("{}\\", root.display());
    for user in users.flatten() {
        let Ok(entries) = fs::read_dir(user.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(tail) = name.strip_prefix("$I") else {
                continue;
            };
            let original = fs::read(entry.path()).ok().and_then(|bytes| {
                let length = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
                let units: Vec<u16> = bytes
                    .get(28..28 + length * 2)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&c| c != 0)
                    .collect();
                Some(String::from_utf16_lossy(&units))
            });
            let Some(original) = original.filter(|p| p.starts_with(&mine)) else {
                continue;
            };
            let data = entry.path().with_file_name(format!("$R{tail}"));
            if data.is_dir() {
                let _ = fs::remove_dir_all(&data);
            } else {
                let _ = fs::remove_file(&data);
            }
            let _ = fs::remove_file(entry.path());
            purged.push(original);
        }
    }
    purged
}

thread_local! {
    /// 這個測試要一個假的系統殼（「誰占用」的視窗要有它才開得出來）。
    static DEMO_SHELL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 轉給真的引擎；收尾時拿掉，操作紀錄才放得開、測試資料夾才刪得掉。
struct Engine(
    RwLock<Option<WindowsFileOps>>,
    /// 每次 `start` 是不是 AI 要求的。
    Mutex<Vec<bool>>,
);

impl Engine {
    fn real<R>(&self, call: impl FnOnce(&WindowsFileOps) -> R) -> R {
        call(self.0.read().unwrap().as_ref().unwrap())
    }
}

impl FileOps for Engine {
    fn still_undoable(&self, token: &fm_core::ops::UndoToken) -> bool {
        let ops = self.0.read().unwrap();
        ops.as_ref().is_none_or(|ops| ops.still_undoable(token))
    }
    fn prepare(&self, request: Request) -> Reply<Plan> {
        self.real(|r| r.prepare(request))
    }
    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job {
        self.1.lock().unwrap().push(plan.by_ai);
        self.real(|r| r.start(plan, choices))
    }
    fn unfinished(&self) -> Reply<Vec<Unfinished>> {
        self.real(|r| r.unfinished())
    }
    fn dismiss(&self, id: &str) -> Reply<()> {
        self.real(|r| r.dismiss(id))
    }
    fn has_clipboard(&self) -> bool {
        false
    }
    fn clipboard(&self) -> Reply<Option<Clip>> {
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(Ok(None));
        receiver
    }
    fn set_clipboard(&self, _: Vec<Target>, _: bool) -> Reply<Clip> {
        unreachable!("這個測試不動系統剪貼簿")
    }
    fn clear_clipboard(&self, _: u32) -> Reply<()> {
        unreachable!("這個測試不動系統剪貼簿")
    }
}

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("target")
            .join("testdata")
            .join(format!("realai-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("work")).unwrap();
        fs::create_dir_all(root.join("outside")).unwrap();
        Self { root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative.replace('/', "\\"))
    }

    fn text(&self, relative: &str) -> String {
        self.path(relative).to_str().unwrap().to_string()
    }

    fn file(&self, relative: &str, content: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    fn zip(&self, relative: &str, password: Option<&str>, entries: &[(&str, &str)]) {
        let file = File::create(self.path(relative)).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, content) in entries {
            let mut options = zip::write::SimpleFileOptions::default();
            if let Some(password) = password {
                options = options.with_aes_encryption(zip::AesMode::Aes256, password);
            }
            zip.start_file(*name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        purge_bin(&self.root);
        for _ in 0..100 {
            if fs::remove_dir_all(&self.root).is_ok() || !self.root.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

struct App {
    main: Entity<Main>,
    engine: Arc<Engine>,
    remote: Arc<WindowsRemote>,
    pipe: String,
    sandbox: Sandbox,
    /// 每一次回給 AI 的內容，最後整批找密碼。
    said: Vec<String>,
    cx: VisualTestContext,
}

impl App {
    fn open(cx: &mut TestAppContext, sandbox: Sandbox) -> Self {
        Self::open_with(cx, sandbox, None)
    }

    fn open_with(
        cx: &mut TestAppContext,
        sandbox: Sandbox,
        servers: Option<Arc<dyn fm_core::net::Servers>>,
    ) -> Self {
        Self::open_full(cx, sandbox, servers, None)
    }

    fn open_full(
        cx: &mut TestAppContext,
        sandbox: Sandbox,
        servers: Option<Arc<dyn fm_core::net::Servers>>,
        downloads: Option<Arc<dyn fm_core::download::Downloads>>,
    ) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let pipe = format!(
            r"\\.\pipe\FileManager.AI.realai-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        );
        let fm = PathBuf::from(env!("CARGO_BIN_EXE_fm"));
        let config = sandbox.root.join(".config");
        let real = WindowsFileOps::new(config.clone());
        real.set_archive_tools(Some(fm.clone()), None, None);
        let ops = Arc::new(Engine(RwLock::new(Some(real)), Mutex::default()));
        let backend = Arc::new(WindowsBackend::new());
        let remote = Arc::new(WindowsRemote::new(
            backend.clone(),
            Arc::new(WindowsSearch::new(config.clone())),
            Some(pipe.clone()),
        ));
        remote.set_archives(Arc::new(WindowsArchives::with_worker(fm.clone())));
        let options = Options {
            ops: Some(ops.clone()),
            exchange: None,
            backend,
            config_dir: Some(config),
            start: Some(Location::Folder(sandbox.path("work"))),
            theme: ThemeChoice::Light,
            bench: false,
            shell: DEMO_SHELL.get().then(|| {
                Arc::new(fm_app::demo::DemoShell::default()) as Arc<dyn fm_core::shell::Shell>
            }),
            shell_menu: None,
            secondary: false,
            search: None,
            sizes: None,
            tools: None,
            remote: Some(remote.clone() as Arc<dyn Remote>),
            downloads,
            servers,
            archives: Some(Arc::new(WindowsArchives::with_worker(fm))),
            discs: Some(Arc::new(WindowsDiscs)),
        };
        cx.executor().allow_parking();
        cx.update(fm_app::init);
        let mut main = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|cx| Main::new(options, window, cx));
            main = Some(view.clone());
            gpui_kit::base::Root::new(view, window, cx)
        });
        let mut app = App {
            main: main.unwrap(),
            engine: ops,
            remote,
            pipe,
            sandbox,
            said: Vec::new(),
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        app.cx.update(|window, _| window.activate_window());
        app.frame();
        app
    }

    /// 等到那個磁碟被擋下來（設定是另一條執行緒套用的）。
    fn drive_refused(&mut self, drive: &str) {
        let start = Instant::now();
        loop {
            let listed = self.ask(Ask::List {
                folder: drive.to_owned(),
            });
            if matches!(
                listed,
                Answer::Error {
                    code: Refusal::NotAllowed,
                    ..
                }
            ) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{listed:?}");
            self.step();
        }
    }

    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    /// 畫面裡的計時器（顯示進度、看取消）跟著走。
    fn step(&mut self) {
        self.frame();
        self.cx.executor().advance_clock(Duration::from_millis(100));
        thread::sleep(Duration::from_millis(10));
    }

    /// 同 `step`，不畫畫面、少等一點：一次做幾百個計畫用。
    fn quick(&mut self) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_millis(100));
        thread::sleep(Duration::from_millis(2));
    }

    /// 剛關掉一個 AI 視窗的話，下一個要等一下才跳出來。
    fn surface(&mut self) {
        let start = Instant::now();
        while self.main.read_with(&self.cx, |m, _| m.ai_window_held()) {
            assert!(start.elapsed() < Duration::from_secs(30), "AI 視窗沒跳出來");
            self.step();
        }
    }

    /// 等 AI 視窗解鎖（剛跳出來的那一下按什麼都不算）。
    fn arm(&mut self) {
        self.surface();
        let start = Instant::now();
        while self.main.read_with(&self.cx, |m, cx| m.ai_unarmed(cx)) {
            assert!(start.elapsed() < Duration::from_secs(30), "AI 視窗沒解鎖");
            self.step();
        }
    }

    /// 在視窗裡開「AI 連線」並允許 `work`。
    fn allow(&mut self) {
        self.main.update(&mut self.cx, |main, cx| {
            main.set_ai_enabled(true, cx);
            main.allow_current_folder(cx);
        });
        // 等管道開好。
        let start = Instant::now();
        while !matches!(self.ask(Ask::State), Answer::State(_)) {
            assert!(start.elapsed() < Duration::from_secs(10));
            self.step();
        }
    }

    fn ask(&mut self, ask: Ask) -> Answer {
        let pipe = self.pipe.clone();
        let asked = thread::spawn(move || {
            let mut client = Client::new(Some(pipe)).unwrap();
            client.assume_running(|| false);
            client.ask(&ask)
        });
        let start = Instant::now();
        while !asked.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(60), "沒有回覆");
            self.step();
        }
        let answer = asked.join().unwrap();
        self.said.push(serde_json::to_string(&answer).unwrap());
        answer
    }

    fn until(&mut self, what: &str, done: impl Fn(&Main) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            if self.main.read_with(&self.cx, |main, _| done(main)) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "等不到{what}");
        }
    }

    fn job(&mut self, id: u64, cancel: bool) -> JobInfo {
        match self.ask(Ask::Job {
            id,
            cancel,
            wait_seconds: None,
            again: false,
        }) {
            Answer::Job(info) => info,
            other => panic!("{other:?}"),
        }
    }

    /// 查到做完為止。
    fn finished(&mut self, id: u64) -> JobInfo {
        let start = Instant::now();
        loop {
            let info = self.job(id, false);
            if info.status.finished() {
                return info;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{info:?}");
            self.step();
        }
    }

    fn dialog(&mut self, is: impl Fn(&Dialog) -> bool) -> bool {
        self.main
            .read_with(&self.cx, |m, _| m.files.dialog.as_ref().is_some_and(is))
    }

    fn extract(&mut self, archive: &str, into: Option<&str>, replace: bool) -> Answer {
        let ask = Ask::Extract {
            archive: self.sandbox.text(archive),
            into: into.map(|i| self.sandbox.text(i)),
            replace,
        };
        self.ask(ask)
    }

    fn compress(&mut self, output: &str, sources: &[&str], replace: bool) -> Answer {
        let ask = Ask::Compress {
            output: self.sandbox.text(output),
            sources: sources.iter().map(|s| self.sandbox.text(s)).collect(),
            replace,
        };
        self.ask(ask)
    }

    /// 密碼不在任何回覆、紀錄、設定檔與操作紀錄裡。
    fn no_password_anywhere(&mut self) {
        for said in &self.said {
            assert!(!said.contains(PASSWORD), "{said}");
        }
        let log: Vec<String> = self.main.read_with(&self.cx, |m, _| {
            m.ai.log
                .iter()
                .map(|l| format!("{} {:?}", l.what, l.refused))
                .collect()
        });
        assert!(!log.is_empty());
        assert!(!log.join("\n").contains(PASSWORD));
        let mut pending = vec![self.sandbox.root.join(".config")];
        while let Some(folder) = pending.pop() {
            for item in fs::read_dir(folder).unwrap().flatten() {
                if item.path().is_dir() {
                    pending.push(item.path());
                    continue;
                }
                let bytes = fs::read(item.path()).unwrap_or_default();
                assert!(
                    !bytes
                        .windows(PASSWORD.len())
                        .any(|w| w == PASSWORD.as_bytes()),
                    "{:?}",
                    item.path()
                );
            }
        }
    }

    fn close(mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.drop_closed();
    }

    /// 視窗已經關掉了：收掉其他的。
    fn drop_closed(self) {
        let App {
            main,
            engine,
            remote,
            cx,
            sandbox,
            ..
        } = self;
        drop(engine.0.write().unwrap().take());
        drop(main);
        drop(remote);
        cx.run_until_parked();
        drop(sandbox);
    }
}

fn refused(answer: &Answer) -> Refusal {
    match answer {
        Answer::Error { code, .. } => *code,
        other => panic!("{other:?}"),
    }
}

fn job_of(answer: &Answer) -> &JobInfo {
    match answer {
        Answer::Job(info) => info,
        other => panic!("{other:?}"),
    }
}

/// 每一個新工具各問一次，對象是 `folder` 裡的東西。
fn every_tool(sandbox: &Sandbox, folder: &str) -> Vec<Ask> {
    let at = |name: &str| sandbox.text(&format!("{folder}/{name}"));
    vec![
        Ask::ArchiveList {
            archive: at("a.zip"),
            offset: 0,
        },
        Ask::Hash { path: at("a.txt") },
        Ask::Compare {
            first: at("a.txt"),
            second: at("a.txt"),
            by_content: false,
            offset: 0,
        },
        Ask::Compare {
            first: sandbox.text(folder),
            second: sandbox.text(folder),
            by_content: true,
            offset: 0,
        },
        Ask::Duplicates {
            folder: sandbox.text(folder),
            offset: 0,
        },
        Ask::GitStatus {
            folder: sandbox.text(folder),
            offset: 0,
        },
        Ask::WhoLocks { file: at("a.txt") },
        Ask::Image {
            sources: vec![at("a.txt")],
            to: Some("png".into()),
            percent: None,
            width: None,
            height: None,
            rotate: None,
            flip: None,
            quality: None,
        },
        Ask::Encode {
            file: at("a.txt"),
            to: "big5".into(),
            from: None,
            newline: None,
        },
        Ask::Split {
            file: at("a.txt"),
            mb: 1,
        },
        Ask::Join { file: at("a.txt") },
        Ask::Extract {
            archive: at("a.zip"),
            into: None,
            replace: true,
        },
        Ask::Compress {
            output: at("new.zip"),
            sources: vec![at("a.txt")],
            replace: true,
        },
        Ask::Mount { iso: at("a.iso") },
        Ask::Unmount { iso: at("a.iso") },
    ]
}

fn listing(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[gpui_kit::test]
fn refused_outside_the_allowed_folders_and_when_off(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("refused");
    for folder in ["work", "outside"] {
        sandbox.file(&format!("{folder}/a.txt"), "hello");
        sandbox.zip(&format!("{folder}/a.zip"), None, &[("x.txt", "x")]);
        sandbox.file(&format!("{folder}/a.iso"), "not really");
    }
    // 範圍內指到範圍外的連接點。
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(sandbox.path("work/link"))
        .arg(sandbox.path("outside"))
        .output()
        .unwrap();
    assert!(made.status.success());
    let before = listing(&sandbox.path("outside"));
    let mut app = App::open(cx, sandbox);

    // 關著：沒有管道，什麼都不能用。
    for ask in every_tool(&app.sandbox, "work") {
        let code = refused(&app.ask(ask));
        assert!(
            matches!(code, Refusal::AiOff | Refusal::NotRunning),
            "{code:?}"
        );
    }
    app.allow();
    let inside = listing(&app.sandbox.path("work"));
    for folder in ["outside", "work/link", "work/../outside", "work/nothing"] {
        for ask in every_tool(&app.sandbox, folder) {
            let answer = app.ask(ask.clone());
            assert_eq!(refused(&answer), Refusal::NotAllowed, "{ask:?}");
        }
    }
    // 來源在範圍內、目的地在範圍外也不行。
    let into_outside = app.extract("work/a.zip", Some("outside"), false);
    assert_eq!(refused(&into_outside), Refusal::NotAllowed);
    let out = app.compress("outside/new.zip", &["work/a.txt"], false);
    assert_eq!(refused(&out), Refusal::NotAllowed);
    let mixed = app.compress("work/new.zip", &["work/a.txt", "work/link/a.txt"], false);
    assert_eq!(refused(&mixed), Refusal::NotAllowed);
    let bad = app.compress("work/new.exe", &["work/a.txt"], false);
    assert_eq!(refused(&bad), Refusal::BadRequest);
    assert_eq!(listing(&app.sandbox.path("work")), inside, "什麼都沒有改");
    assert_eq!(listing(&app.sandbox.path("outside")), before);
    fs::remove_dir(app.sandbox.path("work/link")).unwrap();
    app.close();
}

#[gpui_kit::test]
fn look_extract_compress_and_the_same_name(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("flow");
    sandbox.zip(
        "work/photos.zip",
        None,
        &[("trip/a.txt", "new a"), ("trip/b.txt", "new b")],
    );
    sandbox.file("work/one.txt", "hello\n");
    sandbox.file("work/two.txt", "world\n");
    let mut app = App::open(cx, sandbox);
    app.allow();

    let page = app.ask(Ask::ArchiveList {
        archive: app.sandbox.text("work/photos.zip"),
        offset: 0,
    });
    let Answer::Archive(page) = page else {
        panic!("{page:?}")
    };
    assert_eq!((page.total, page.partial), (2, false));
    assert_eq!(page.entries[0].path, "trip/a.txt");

    let hash = app.ask(Ask::Hash {
        path: app.sandbox.text("work/one.txt"),
    });
    let Answer::Hash(hash) = hash else {
        panic!("{hash:?}")
    };
    assert_eq!(
        hash.sha256,
        "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
    );
    let compared = app.ask(Ask::Compare {
        first: app.sandbox.text("work/one.txt"),
        second: app.sandbox.text("work/two.txt"),
        by_content: false,
        offset: 0,
    });
    let Answer::Compare(compared) = compared else {
        panic!("{compared:?}")
    };
    assert!(!compared.identical);
    assert!(compared.diff.unwrap().contains("-hello\n+world"));

    let extracted = |answer: Answer| match answer {
        Answer::Extracted(done) => done,
        other => panic!("{other:?}"),
    };
    let first = extracted(app.extract("work/photos.zip", None, false));
    assert!(first.complete, "{first:?}");
    assert_eq!(first.outputs, [app.sandbox.text("work/trip")]);
    // 同名：換名字，回實際路徑。
    app.sandbox.file("work/trip/a.txt", "old a");
    app.sandbox.file("work/trip/keep.txt", "keep");
    let second = extracted(app.extract("work/photos.zip", None, false));
    assert!(second.complete, "{second:?}");
    assert_ne!(second.outputs, first.outputs);
    assert_eq!(app.sandbox.read("work/trip/a.txt"), "old a");
    assert_eq!(
        fs::read_to_string(Path::new(&second.outputs[0]).join("a.txt")).unwrap(),
        "new a"
    );
    // --replace：資料夾是合併，只換同名檔，舊檔在回收筒。
    let third = extracted(app.extract("work/photos.zip", None, true));
    assert!(third.complete, "{third:?}");
    assert_eq!(third.outputs, [app.sandbox.text("work/trip")]);
    assert_eq!(app.sandbox.read("work/trip/a.txt"), "new a");
    assert_eq!(app.sandbox.read("work/trip/keep.txt"), "keep");
    let binned = purge_bin(&app.sandbox.root);
    assert!(
        binned.contains(&app.sandbox.text("work/trip/a.txt")),
        "{binned:?}"
    );

    let compressed = |answer: Answer| match answer {
        Answer::Compressed(done) => done,
        other => panic!("{other:?}"),
    };
    let first = compressed(app.compress("work/out.zip", &["work/one.txt"], false));
    assert!(first.complete, "{first:?}");
    assert_eq!(first.output, app.sandbox.text("work/out.zip"));
    let second = compressed(app.compress("work/out.zip", &["work/two.txt"], false));
    assert_eq!(second.output, app.sandbox.text("work/out (2).zip"));
    let third = compressed(app.compress("work/out.zip", &["work/two.txt"], true));
    assert!(third.complete, "{third:?}");
    assert_eq!(third.output, app.sandbox.text("work/out.zip"));
    let binned = purge_bin(&app.sandbox.root);
    assert_eq!(binned, [app.sandbox.text("work/out.zip")]);
    let inside = app.ask(Ask::ArchiveList {
        archive: third.output,
        offset: 0,
    });
    assert!(matches!(inside, Answer::Archive(p) if p.entries[0].path == "two.txt"));
    // 清單分頁：一次最多 200 項。
    let names: Vec<String> = (0..450).map(|n| format!("f{n:03}.txt")).collect();
    let entries: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x")).collect();
    app.sandbox.zip("work/many.zip", None, &entries);
    let mut offset = 0;
    let mut seen = Vec::new();
    loop {
        let page = app.ask(Ask::ArchiveList {
            archive: app.sandbox.text("work/many.zip"),
            offset,
        });
        let Answer::Archive(page) = page else {
            panic!("{page:?}")
        };
        assert!(page.entries.len() <= 200);
        assert_eq!(page.total, 450);
        seen.extend(page.entries.into_iter().map(|e| e.path));
        match page.next_offset {
            Some(next) => offset = next,
            None => break,
        }
    }
    assert_eq!(seen, names);
    // 工作列上標著是 AI 要求的。
    let toast = app.main.read_with(&app.cx, |m, _| {
        m.files.toast.as_ref().map(|t| t.text.clone())
    });
    assert!(toast.unwrap().starts_with("AI 要求："));
    app.close();
}

fn made(answer: Answer) -> fm_core::remote::Made {
    match answer {
        Answer::Made(made) => made,
        other => panic!("{other:?}"),
    }
}

/// 24 位元的 BMP，整張同一個顏色。
fn bmp(width: u32, height: u32) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let mut out = b"BM".to_vec();
    for value in [54 + row * height, 0, 54, 40, width, height] {
        out.extend(value.to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.extend([0; 24]);
    out.resize((54 + row * height) as usize, 0x80);
    out
}

/// PNG 檔頭裡的寬高。
fn png_size(path: &Path) -> (u32, u32) {
    let bytes = fs::read(path).unwrap();
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

#[gpui_kit::test]
fn duplicates_folders_git_and_who_locks(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("look");
    for name in ["work/dup/a.txt", "work/dup/sub/b.txt", "outside/c.txt"] {
        sandbox.file(name, "same content");
    }
    sandbox.file("work/dup/other.txt", "different one");
    for name in ["work/left/same.txt", "work/right/same.txt"] {
        sandbox.file(name, "1234");
    }
    sandbox.file("work/left/only.txt", "x");
    sandbox.file("work/left/changed.txt", "aaaa");
    sandbox.file("work/right/changed.txt", "bbbb");
    sandbox.file("work/plain/a.txt", "x");
    // 沒有提交的儲存庫就夠看未追蹤的檔案。
    sandbox.file("work/repo/.git/HEAD", "ref: refs/heads/main\n");
    for folder in ["work/repo/.git/objects", "work/repo/.git/refs/heads"] {
        fs::create_dir_all(sandbox.path(folder)).unwrap();
    }
    sandbox.file("work/repo/new.txt", "new");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(sandbox.path("work/dup/link"))
        .arg(sandbox.path("outside"))
        .output()
        .unwrap();
    assert!(made.status.success());
    let mut app = App::open(cx, sandbox);
    app.allow();

    // 連接點指到範圍外的那一份不算。
    let folder = app.sandbox.text("work/dup");
    let found = app.ask(Ask::Duplicates {
        folder: folder.clone(),
        offset: 0,
    });
    let Answer::Duplicates(found) = found else {
        panic!("{found:?}")
    };
    assert_eq!((found.total_groups, found.total_files), (1, 2), "{found:?}");
    assert_eq!(found.wasted, 12);
    assert!(
        found.groups[0]
            .files
            .iter()
            .all(|f| !f.path.contains("link"))
    );
    let next = app.ask(Ask::Duplicates { folder, offset: 1 });
    let Answer::Duplicates(next) = next else {
        panic!("{next:?}")
    };
    assert_eq!((next.offset, next.groups[0].files.len()), (1, 1));

    for by_content in [false, true] {
        let compared = app.ask(Ask::Compare {
            first: app.sandbox.text("work/left"),
            second: app.sandbox.text("work/right"),
            by_content,
            offset: 0,
        });
        let Answer::Folders(compared) = compared else {
            panic!("{compared:?}")
        };
        let rows: Vec<(&str, &str)> = compared
            .rows
            .iter()
            .map(|r| (r.path.as_str(), r.state.as_str()))
            .collect();
        assert!(rows.contains(&("only.txt", "only_first")), "{rows:?}");
        // 同大小、時間又近的兩份，只有比內容看得出來。
        assert_eq!(rows.contains(&("changed.txt", "different")), by_content);
        assert!(!compared.identical);
    }
    let mixed = app.ask(Ask::Compare {
        first: app.sandbox.text("work/left"),
        second: app.sandbox.text("work/plain/a.txt"),
        by_content: false,
        offset: 0,
    });
    assert_eq!(refused(&mixed), Refusal::BadRequest);

    let status = app.ask(Ask::GitStatus {
        folder: app.sandbox.text("work/repo"),
        offset: 0,
    });
    let Answer::Git(status) = status else {
        panic!("{status:?}")
    };
    assert!(status.repository, "{status:?}");
    assert_eq!((status.branch.as_str(), status.untracked), ("main", 1));
    assert_eq!(status.entries[0].name, "new.txt");
    // 測試資料夾本身在一個儲存庫裡，但根目錄在允許範圍外。
    let status = app.ask(Ask::GitStatus {
        folder: app.sandbox.text("work/plain"),
        offset: 0,
    });
    let Answer::Git(status) = status else {
        panic!("{status:?}")
    };
    assert!(!status.repository && status.root.is_empty(), "{status:?}");

    let held = File::open(app.sandbox.path("work/plain/a.txt")).unwrap();
    let holders = app.ask(Ask::WhoLocks {
        file: app.sandbox.text("work/plain/a.txt"),
    });
    drop(held);
    let Answer::Holders(holders) = holders else {
        panic!("{holders:?}")
    };
    assert!(
        holders
            .processes
            .iter()
            .any(|p| p.pid == std::process::id()),
        "{holders:?}"
    );
    app.close();
}

#[gpui_kit::test]
fn images_encoding_split_and_join_make_new_files(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("make");
    fs::write(sandbox.path("work/a.bmp"), bmp(4, 2)).unwrap();
    let chinese = "中文內容\r\n第二行\r\n";
    sandbox.file("work/text.txt", chinese);
    let big: Vec<u8> = (0..(5u32 << 19)).map(|i| (i % 251) as u8).collect();
    fs::write(sandbox.path("work/big.bin"), &big).unwrap();
    let mut app = App::open(cx, sandbox);
    app.allow();

    let image = |sources: Vec<String>| Ask::Image {
        sources,
        to: Some("png".into()),
        percent: Some(200),
        width: None,
        height: None,
        rotate: Some(90),
        flip: None,
        quality: None,
    };
    let done = made(app.ask(image(vec![app.sandbox.text("work/a.bmp")])));
    assert!(done.complete, "{done:?}");
    assert_eq!(done.outputs, [app.sandbox.text("work/a.png")]);
    assert_eq!(png_size(&app.sandbox.path("work/a.png")), (4, 8));
    assert_eq!(fs::read(app.sandbox.path("work/a.bmp")).unwrap(), bmp(4, 2));
    // 同名另外取名；太大的說清楚、不做。
    let again = made(app.ask(image(vec![app.sandbox.text("work/a.bmp")])));
    assert_ne!(again.outputs, done.outputs);
    let huge = app.ask(Ask::Image {
        sources: vec![app.sandbox.text("work/a.bmp")],
        to: Some("jpg".into()),
        percent: Some(4_000_000),
        width: None,
        height: None,
        rotate: None,
        flip: None,
        quality: None,
    });
    assert_eq!(refused(&huge), Refusal::Failed);
    let nothing = app.ask(Ask::Image {
        sources: vec![app.sandbox.text("work/a.bmp")],
        to: None,
        percent: None,
        width: None,
        height: None,
        rotate: None,
        flip: None,
        quality: None,
    });
    assert_eq!(refused(&nothing), Refusal::BadRequest);

    let encode = |file: String, to: &str| Ask::Encode {
        file,
        to: to.into(),
        from: None,
        newline: None,
    };
    let big5 = made(app.ask(encode(app.sandbox.text("work/text.txt"), "big5")));
    assert!(big5.complete, "{big5:?}");
    assert_eq!(app.sandbox.read("work/text.txt"), chinese, "原檔不動");
    let bytes = fs::read(&big5.outputs[0]).unwrap();
    assert!(String::from_utf8(bytes).is_err());
    let back = made(app.ask(encode(big5.outputs[0].clone(), "utf-8")));
    assert_eq!(fs::read_to_string(&back.outputs[0]).unwrap(), chinese);

    let split = made(app.ask(Ask::Split {
        file: app.sandbox.text("work/big.bin"),
        mb: 1,
    }));
    assert_eq!(split.outputs_total, 4, "{split:?}");
    let joined = made(app.ask(Ask::Join {
        file: app.sandbox.text("work/big.bin.002"),
    }));
    assert_eq!(fs::read(&joined.outputs[0]).unwrap(), big);
    assert_eq!(joined.notes, ["SHA-256 核對相符"]);
    assert_eq!(serde_json::to_value(&joined).unwrap()["verified"], true);
    // 沒有校驗檔：照樣合併，但要講明沒有核對。
    fs::remove_file(app.sandbox.path("work/big.bin.sha256")).unwrap();
    let unchecked = made(app.ask(Ask::Join {
        file: app.sandbox.text("work/big.bin.001"),
    }));
    assert_eq!(fs::read(&unchecked.outputs[0]).unwrap(), big);
    assert_eq!(serde_json::to_value(&unchecked).unwrap()["verified"], false);
    assert!(
        unchecked.notes.iter().any(|n| n.contains("沒有核對")),
        "{unchecked:?}"
    );
    fs::remove_file(app.sandbox.path("work/big.bin.002")).unwrap();
    let missing = app.ask(Ask::Join {
        file: app.sandbox.text("work/big.bin.001"),
    });
    assert_eq!(refused(&missing), Refusal::Failed);
    app.close();
}

#[gpui_kit::test]
fn passwords_are_asked_in_the_window_and_never_come_back(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("password");
    sandbox.zip("work/locked.zip", Some(PASSWORD), &[("s.txt", "secret")]);
    let mut app = App::open(cx, sandbox);
    app.allow();

    // 檔名沒加密：不用密碼就列得出來，標明有密碼，也不跳視窗。
    let page = app.ask(Ask::ArchiveList {
        archive: app.sandbox.text("work/locked.zip"),
        offset: 0,
    });
    let Answer::Archive(page) = page else {
        panic!("要直接回清單：{page:?}");
    };
    assert_eq!(page.entries.len(), 1);
    assert!(page.entries[0].encrypted);
    assert!(!app.dialog(|_| true));

    let answer = app.extract("work/locked.zip", None, false);
    let info = job_of(&answer).clone();
    assert_eq!(info.status, JobStatus::WaitingUser);
    assert!(info.message.unwrap().contains("檔案總管"));
    assert!(app.dialog(|d| matches!(d, Dialog::Password(_))));
    assert_eq!(app.job(info.id, false).status, JobStatus::WaitingUser);
    // 打錯一次再打對。
    app.arm();
    app.cx.simulate_input("wrong-guess");
    app.cx.simulate_keystrokes("enter");
    app.until("再問一次", |m| {
        matches!(m.files.dialog, Some(Dialog::Password(_)))
    });
    app.arm();
    app.cx.simulate_input(PASSWORD);
    app.cx.simulate_keystrokes("enter");
    let done = app.finished(info.id);
    assert_eq!(done.status, JobStatus::Done, "{done:?}");
    assert_eq!(app.sandbox.read("work/s.txt"), "secret");

    // 使用者在視窗按取消。
    let answer = app.extract("work/locked.zip", None, false);
    let id = job_of(&answer).id;
    app.arm();
    app.cx.simulate_keystrokes("escape");
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    // AI 取消：視窗跟著收掉。
    let answer = app.extract("work/locked.zip", None, false);
    let id = job_of(&answer).id;
    app.job(id, true);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("對話框收掉", |m| m.files.dialog.is_none());
    assert!(!app.sandbox.path("work/s (2).txt").exists());
    app.no_password_anywhere();
    app.close();
}

/// 超過二十秒：回工作編號，查得到進度、取消得掉。用很大的稀疏檔讓雜湊算很久。
#[gpui_kit::test]
fn a_long_job_is_queried_and_cancelled(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("long");
    let big = sandbox.path("work/big.bin");
    let file = File::create(&big).unwrap();
    let sparse = Command::new("fsutil")
        .args(["sparse", "setflag"])
        .arg(&big)
        .output()
        .unwrap();
    assert!(sparse.status.success(), "{sparse:?}");
    file.set_len(256 << 30).unwrap();
    drop(file);
    let mut app = App::open(cx, sandbox);
    app.allow();
    let started = Instant::now();
    let answer = app.ask(Ask::Hash {
        path: app.sandbox.text("work/big.bin"),
    });
    assert!(started.elapsed() >= Duration::from_secs(19), "{answer:?}");
    let info = job_of(&answer);
    assert_eq!(info.status, JobStatus::Running);
    assert!(info.progress.unwrap().bytes_done > 0);
    // 工作列看得到。
    app.until("工作列", |m| m.ai.rows.iter().any(|r| r.shown()));
    let id = info.id;
    // 使用者在工作列按取消。
    app.main
        .update(&mut app.cx, |main, cx| main.cancel_ai_job(id, cx));
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("列收掉", |m| m.ai.rows.is_empty());
    let unknown = app.ask(Ask::Job {
        id: id + 999,
        cancel: false,
        wait_seconds: None,
        again: false,
    });
    assert_eq!(refused(&unknown), Refusal::BadRequest);
    app.close();
}

/// 壓縮這種走檔案引擎的工作：超過二十秒回編號，取消後不留半成品。
#[gpui_kit::test]
fn a_long_compress_is_cancelled(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("longzip");
    let big = sandbox.path("work/big.bin");
    let file = File::create(&big).unwrap();
    let sparse = Command::new("fsutil")
        .args(["sparse", "setflag"])
        .arg(&big)
        .output()
        .unwrap();
    assert!(sparse.status.success(), "{sparse:?}");
    file.set_len(64 << 30).unwrap();
    drop(file);
    let mut app = App::open(cx, sandbox);
    app.allow();
    let answer = app.compress("work/out.zip", &["work/big.bin"], false);
    let info = job_of(&answer);
    assert_eq!(info.status, JobStatus::Running, "{info:?}");
    assert!(info.progress.unwrap().bytes_done > 0, "{info:?}");
    let id = info.id;
    app.job(id, true);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("引擎收工", |m| m.files.running.is_empty());
    assert_eq!(listing(&app.sandbox.path("work")), ["big.bin"]);
    app.close();
}

/// 等密碼的時候目的地被換成指到範圍外的接合點：不解壓。
#[gpui_kit::test]
fn a_destination_swapped_while_waiting_is_not_written(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("swap");
    sandbox.zip("work/locked.zip", Some(PASSWORD), &[("s.txt", "secret")]);
    for folder in ["work/out", "outside"] {
        fs::create_dir_all(sandbox.path(folder)).unwrap();
    }
    let mut app = App::open(cx, sandbox);
    app.allow();
    let answer = app.extract("work/locked.zip", Some("work/out"), false);
    let id = job_of(&answer).id;
    assert!(app.dialog(|d| matches!(d, Dialog::Password(_))));
    let out = app.sandbox.path("work/out");
    fs::remove_dir(&out).unwrap();
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&out)
        .arg(app.sandbox.path("outside"))
        .output()
        .unwrap();
    assert!(made.status.success());
    app.arm();
    app.cx.simulate_input(PASSWORD);
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.finished(id).status, JobStatus::Failed);
    assert!(listing(&app.sandbox.path("outside")).is_empty());
    fs::remove_dir(&out).unwrap();
    app.close();
}

/// 要取代的就是來源自己：新的另外取名，回覆要講清楚沒有取代。
#[gpui_kit::test]
fn a_replace_that_could_not_happen_is_not_complete(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("kept");
    sandbox.zip("work/a.zip", None, &[("x.txt", "x")]);
    let mut app = App::open(cx, sandbox);
    app.allow();
    let answer = app.compress("work/a.zip", &["work/a.zip"], true);
    let Answer::Compressed(done) = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(done.output, app.sandbox.text("work/a (2).zip"));
    assert!(!done.complete, "{done:?}");
    assert_eq!(done.failed_total, 1, "{done:?}");
    assert!(done.failed[0].reason.contains("沒有取代"), "{done:?}");
    app.close();
}

/// 關視窗時 AI 的雜湊、比對、看內容跟著取消。
#[gpui_kit::test]
fn closing_the_window_cancels_the_reading_jobs(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("closing");
    let big = sandbox.path("work/big.bin");
    let file = File::create(&big).unwrap();
    let sparse = Command::new("fsutil")
        .args(["sparse", "setflag"])
        .arg(&big)
        .output()
        .unwrap();
    assert!(sparse.status.success(), "{sparse:?}");
    file.set_len(256 << 30).unwrap();
    drop(file);
    let mut app = App::open(cx, sandbox);
    app.allow();
    let pipe = app.pipe.clone();
    let path = app.sandbox.text("work/big.bin");
    let asked = thread::spawn(move || {
        let mut client = Client::new(Some(pipe)).unwrap();
        client.assume_running(|| false);
        client.ask(&Ask::Hash { path })
    });
    app.until("開始算", |m| !m.ai.rows.is_empty());
    let job = app.main.read_with(&app.cx, |m, _| m.ai.rows[0].job.clone());
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.request_close(window, cx)));
    assert!(job.cancelled());
    let start = Instant::now();
    while !asked.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10), "沒有回覆");
        // 視窗已經在關，不能再畫。
        app.cx.run_until_parked();
        thread::sleep(Duration::from_millis(10));
    }
    asked.join().unwrap();
    assert_eq!(job.status(), JobStatus::Cancelled);
    app.drop_closed();
}

#[gpui_kit::test]
fn mounting_allows_the_disc_until_it_is_ejected(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("iso");
    sandbox.file("work/disc/hello.txt", "from the disc");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fm-win/tests/fixtures/mkiso.ps1");
    let iso = sandbox.path("work/mine.iso");
    let made = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .arg("-Src")
        .arg(sandbox.path("work/disc"))
        .arg("-Out")
        .arg(&iso)
        .output()
        .unwrap();
    assert!(made.status.success() && iso.is_file(), "{made:?}");
    let mut app = App::open(cx, sandbox);
    app.remote.follow(app.sandbox.root.join(".config"));
    app.allow();

    /// 測試中途失敗也把自己掛的退掉。
    struct Eject(PathBuf);
    impl Drop for Eject {
        fn drop(&mut self) {
            if matches!(
                WindowsDiscs.mounted(&self.0).recv_blocking(),
                Ok(Ok(Some(_)))
            ) {
                let release: Release = Box::new(|_| async_channel::bounded(1).1);
                let _ = WindowsDiscs.eject(&self.0, release).recv_blocking();
            }
        }
    }
    let _guard = Eject(iso.clone());
    let iso_text = iso.to_string_lossy().into_owned();
    let mounted = app.ask(Ask::Mount {
        iso: iso_text.clone(),
    });
    let Answer::Mounted(disc) = mounted else {
        panic!("{mounted:?}")
    };
    let inside = format!("{}hello.txt", disc.drive);
    let listed = app.ask(Ask::List {
        folder: disc.drive.clone(),
    });
    assert!(
        matches!(&listed, Answer::Items(i) if i.total == 1),
        "{listed:?}"
    );
    assert!(matches!(
        app.ask(Ask::Hash {
            path: inside.clone()
        }),
        Answer::Hash(_)
    ));
    let state = app.ask(Ask::State);
    assert!(matches!(&state, Answer::State(s) if s.allowed.contains(&disc.drive)));
    // 視窗看得到。
    let shown = app.main.read_with(&app.cx, |m, _| m.ai.discs.clone());
    assert_eq!(shown, [(iso.clone(), PathBuf::from(&disc.drive))]);

    // 移除資料夾：掛上去的也不能再讀，但仍退得掉。
    app.main
        .update(&mut app.cx, |main, cx| main.disallow_folder(0, cx));
    app.drive_refused(&disc.drive);
    let state = app.ask(Ask::State);
    assert!(matches!(&state, Answer::State(s) if !s.allowed.contains(&disc.drive)));
    // 加回來可以讀；關掉「AI 連線」再開就收回了。
    app.allow();
    assert!(matches!(
        app.ask(Ask::List {
            folder: disc.drive.clone()
        }),
        Answer::Items(_)
    ));
    app.main.update(&mut app.cx, |main, cx| {
        main.set_ai_enabled(false, cx);
        main.set_ai_enabled(true, cx);
    });
    app.drive_refused(&disc.drive);
    app.main
        .update(&mut app.cx, |main, cx| main.disallow_folder(0, cx));

    let ejected = app.ask(Ask::Unmount { iso: iso_text });
    assert!(
        matches!(&ejected, Answer::Unmounted(d) if d.drive == disc.drive),
        "{ejected:?}"
    );
    let after = app.ask(Ask::List {
        folder: disc.drive.clone(),
    });
    assert_eq!(refused(&after), Refusal::NotAllowed);
    assert!(app.main.read_with(&app.cx, |m, _| m.ai.discs.is_empty()));
    // 掛載與退出都記在動作紀錄裡。
    let log = app.sandbox.read(".config/ai-log.jsonl");
    for tool in ["\"mount\"", "\"unmount\""] {
        let line = log.lines().find(|l| l.contains(tool));
        assert!(
            line.is_some_and(|l| l.contains("mine.iso")),
            "{tool}: {log}"
        );
    }
    app.close();
}

/// 使用者與 AI 同時處理同一個壓縮檔：後來的那個會說明，不是默默略過；AI 取消時清掉打到一半的密碼。
#[gpui_kit::test]
fn the_same_archive_twice_is_explained_and_a_half_typed_password_is_wiped(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("twice");
    sandbox.zip("work/locked.zip", Some(PASSWORD), &[("s.txt", "secret")]);
    let mut app = App::open(cx, sandbox);
    app.allow();
    let answer = app.extract("work/locked.zip", None, false);
    let id = job_of(&answer).id;
    let Answer::Error { code, message, .. } = app.extract("work/locked.zip", None, false) else {
        panic!("第二次要被擋下來");
    };
    assert_eq!(code, Refusal::Failed);
    assert!(
        message.contains("locked.zip") && message.contains("已經在處理"),
        "{message}"
    );
    app.arm();
    app.cx.simulate_input("half-typed");
    let input = app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
        Some(Dialog::Password(form)) => form.input.clone(),
        _ => panic!("要在問密碼"),
    });
    assert_eq!(
        input.read_with(&app.cx, |i, _| i.value().to_string()),
        "half-typed"
    );
    app.job(id, true);
    assert_eq!(app.finished(id).status, JobStatus::Cancelled);
    app.until("對話框收掉", |m| m.files.dialog.is_none());
    assert_eq!(input.read_with(&app.cx, |i, _| i.value().to_string()), "");
    app.close();
}

/// Ctrl+Z 只復原使用者自己的；AI 做的從完成提示復原。
#[gpui_kit::test]
fn undo_goes_to_the_users_own_action_not_the_ais(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("undo");
    sandbox.file("work/a.txt", "a");
    let mut app = App::open(cx, sandbox);
    app.allow();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.new_folder(window, cx)));
    app.until("建好資料夾", |m| m.next_undo().is_some());
    app.arm();
    app.cx.simulate_keystrokes("escape");
    let mine = app
        .main
        .read_with(&app.cx, |m, _| m.next_undo().unwrap().id);
    let folders = |app: &App| {
        fs::read_dir(app.sandbox.path("work"))
            .unwrap()
            .flatten()
            .filter(|i| i.path().is_dir())
            .count()
    };
    assert_eq!(folders(&app), 1);

    let answer = app.compress("work/out.zip", &["work/a.txt"], false);
    assert!(matches!(answer, Answer::Compressed(_)), "{answer:?}");
    app.until("引擎收工", |m| m.files.running.is_empty());
    let (next, toast) = app.main.read_with(&app.cx, |m, _| {
        (
            m.next_undo().unwrap().id,
            m.files.toast.as_ref().and_then(|t| t.undo),
        )
    });
    assert_eq!(next, mine);
    let ai = toast.expect("提示上要有復原");
    assert_ne!(ai, mine);

    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.undo_last(window, cx)));
    app.until("復原好", |m| {
        m.files.running.is_empty() && m.files.preparing.is_empty()
    });
    assert_eq!(folders(&app), 0);
    assert!(app.sandbox.path("work/out.zip").is_file());
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.undo(ai, window, cx)));
    app.until("復原好", |m| {
        m.files.running.is_empty() && m.files.preparing.is_empty()
    });
    assert!(!app.sandbox.path("work/out.zip").exists());
    // 引擎要知道哪件是 AI 的，復原紀錄才分得開。
    assert_eq!(*app.engine.1.lock().unwrap(), [false, true, false, false]);
    app.close();
}
