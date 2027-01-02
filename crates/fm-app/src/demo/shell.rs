//! 假的 `Shell`：什麼都不開、什麼都不改，只記下被要求做什麼。給 `--demo` 與測試用。

use super::words::d;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use fm_core::api::{FmError, Receiver, Reply};
use fm_core::shell::{HashEvent, Holder, SendTarget, Shell};

/// 一次呼叫與它拿到的參數。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellCall {
    Terminal(PathBuf),
    Ssh(Vec<OsString>),
    Window(PathBuf),
    OpenWith(PathBuf),
    Admin(PathBuf),
    Custom {
        program: PathBuf,
        args: Vec<OsString>,
        folder: Option<PathBuf>,
    },
    Properties(Vec<PathBuf>),
    Shortcuts(Vec<PathBuf>),
    Targets,
    SendTo(String, Vec<PathBuf>),
    Wallpaper(PathBuf),
    Hash(PathBuf),
    Holders(PathBuf),
    TaskManager(PathBuf, u32, u64),
}

/// 示範用的 SHA-256（不是任何檔案真正的值）。
pub const DEMO_DIGEST: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

pub type TargetsSender = async_channel::Sender<Result<Vec<SendTarget>, FmError>>;

pub struct DemoShell {
    pub calls: Mutex<Vec<ShellCall>>,
    /// 雜湊不自己算完，由測試從 `hashes` 送事件。
    pub hold_hash: AtomicBool,
    pub hashes: Mutex<Vec<async_channel::Sender<HashEvent>>>,
    pub holders: Mutex<Result<Vec<Holder>, FmError>>,
    /// 測試可先留下查詢的回覆，等測過重查或關閉再送。
    pub holder_reply: Mutex<Option<Reply<Vec<Holder>>>>,
    /// 「傳送到」的清單先不給，由測試從 `targets` 送。
    pub hold_targets: AtomicBool,
    pub targets: Mutex<Vec<TargetsSender>>,
    /// 下一個動作要回的錯誤。
    pub fail: Mutex<Option<FmError>>,
    /// 假裝找到的工作管理員；預設沒有。
    pub task_manager: Mutex<Option<PathBuf>>,
}

impl Default for DemoShell {
    fn default() -> Self {
        Self {
            calls: Mutex::default(),
            hold_hash: AtomicBool::new(false),
            hashes: Mutex::default(),
            holders: Mutex::new(Ok(vec![Holder {
                pid: 4321,
                created: 133_800_000_000_000_000,
                name: d("示範記事本", "Demo Notepad").into(),
            }])),
            holder_reply: Mutex::default(),
            hold_targets: AtomicBool::new(false),
            targets: Mutex::default(),
            fail: Mutex::default(),
            task_manager: Mutex::default(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ready<T>(result: Result<T, FmError>) -> Reply<T> {
    let (sender, receiver) = async_channel::unbounded();
    let _ = sender.try_send(result);
    receiver
}

impl DemoShell {
    pub fn calls(&self) -> Vec<ShellCall> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: ShellCall) {
        lock(&self.calls).push(call);
    }

    fn done<T>(&self, call: ShellCall, value: T) -> Reply<T> {
        self.record(call);
        ready(match lock(&self.fail).take() {
            Some(error) => Err(error),
            None => Ok(value),
        })
    }
}

impl Shell for DemoShell {
    fn open_terminal(&self, folder: &Path) -> Reply<()> {
        self.done(ShellCall::Terminal(folder.into()), ())
    }

    fn open_ssh(&self, args: Vec<OsString>) -> Reply<()> {
        self.done(ShellCall::Ssh(args), ())
    }

    fn open_window(&self, folder: &Path, _: Option<(f32, f32)>) -> Reply<()> {
        self.done(ShellCall::Window(folder.into()), ())
    }

    fn open_with(&self, file: &Path) -> Reply<()> {
        self.done(ShellCall::OpenWith(file.into()), ())
    }

    fn run_custom(&self, program: &Path, args: &[OsString], folder: Option<&Path>) -> Reply<()> {
        let call = ShellCall::Custom {
            program: program.into(),
            args: args.to_vec(),
            folder: folder.map(Path::to_path_buf),
        };
        self.done(call, ())
    }

    fn run_as_admin(&self, file: &Path) -> Reply<()> {
        self.done(ShellCall::Admin(file.into()), ())
    }

    fn properties(&self, items: Vec<PathBuf>) -> Reply<()> {
        self.done(ShellCall::Properties(items), ())
    }

    fn create_shortcuts(&self, items: Vec<PathBuf>) -> Reply<Vec<PathBuf>> {
        let made = items.clone();
        self.done(ShellCall::Shortcuts(items), made)
    }

    fn send_to_targets(&self) -> Reply<Vec<SendTarget>> {
        if self.hold_targets.load(Ordering::SeqCst) {
            self.record(ShellCall::Targets);
            let (sender, receiver) = async_channel::unbounded();
            lock(&self.targets).push(sender);
            return receiver;
        }
        let target = |name: &str| SendTarget {
            name: name.into(),
            path: PathBuf::from(r"C:\demo\SendTo").join(name),
        };
        self.done(
            ShellCall::Targets,
            vec![
                target(d("Bluetooth 裝置", "Bluetooth device")),
                target(d("文件", "Documents")),
                target(d("壓縮的 (zipped) 資料夾", "Compressed (zipped) folder")),
                target(d("桌面 (建立捷徑)", "Desktop (create shortcut)")),
            ],
        )
    }

    fn send_to(&self, target: &SendTarget, items: Vec<PathBuf>) -> Reply<()> {
        self.done(ShellCall::SendTo(target.name.clone(), items), ())
    }

    fn set_wallpaper(&self, image: &Path) -> Reply<()> {
        self.done(ShellCall::Wallpaper(image.into()), ())
    }

    fn hash(&self, file: &Path) -> Receiver<HashEvent> {
        self.record(ShellCall::Hash(file.into()));
        let (sender, receiver) = async_channel::unbounded();
        if self.hold_hash.load(Ordering::SeqCst) {
            lock(&self.hashes).push(sender);
        } else {
            let _ = sender.try_send(HashEvent::Done(DEMO_DIGEST.into()));
        }
        receiver
    }

    fn task_manager(&self) -> Reply<Option<PathBuf>> {
        ready(Ok(lock(&self.task_manager).clone()))
    }

    fn show_in_task_manager(&self, tm: &Path, pid: u32, created: u64) -> Reply<()> {
        self.done(ShellCall::TaskManager(tm.into(), pid, created), ())
    }

    fn holders(&self, file: &Path) -> Reply<Vec<Holder>> {
        self.record(ShellCall::Holders(file.into()));
        lock(&self.holder_reply)
            .take()
            .unwrap_or_else(|| ready(lock(&self.holders).clone()))
    }
}
