//! 用真的 `WindowsBackend`＋`WindowsFileOps` 經畫面做檔案操作，前後比對清單與 SHA-256。
//!
//! 只動 worktree 的 `target/testdata/` 底下自己建的資料夾。丟進資源回收筒的，結束時只清原路徑
//! 在自己資料夾裡的那幾個。系統剪貼簿完全不碰。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use fm_app::main_view::Dialog;
use fm_app::main_view::archive::BrowseState;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::api::*;
use fm_core::archive::{Discs as _, Release};
use fm_core::ops::*;
use fm_core::pane::LoadState;
use fm_win::{WindowsArchives, WindowsBackend, WindowsDiscs, WindowsFileOps};
use gpui_kit::test::{ClickOptions, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};
use sha2::{Digest as _, Sha256};

type PlanSender = async_channel::Sender<Result<Plan, FmError>>;

/// 轉給真的 `WindowsFileOps`；可以扣住檢查結果，好在「還在檢查」時按鍵。
struct Gate {
    /// 收尾時拿掉，後端才會放開操作紀錄。
    real: RwLock<Option<WindowsFileOps>>,
    hold: AtomicBool,
    held: Mutex<Vec<(Reply<Plan>, PlanSender)>>,
    prepared: AtomicUsize,
}

impl Gate {
    fn real<R>(&self, call: impl FnOnce(&WindowsFileOps) -> R) -> R {
        call(self.real.read().unwrap().as_ref().unwrap())
    }

    fn release(&self) {
        self.hold.store(false, SeqCst);
        for (real, sender) in self.held.lock().unwrap().drain(..) {
            let _ = sender.try_send(real.recv_blocking().unwrap());
        }
    }
}

impl FileOps for Gate {
    fn prepare(&self, request: Request) -> Reply<Plan> {
        self.prepared.fetch_add(1, SeqCst);
        let real = self.real(|r| r.prepare(request));
        if !self.hold.load(SeqCst) {
            return real;
        }
        let (sender, receiver) = async_channel::unbounded();
        self.held.lock().unwrap().push((real, sender));
        receiver
    }
    fn start(&self, plan: Plan, choices: Vec<Choice>) -> Job {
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

/// `$I` 檔裡記的原路徑。
fn original_path(meta: &Path) -> Option<String> {
    let bytes = fs::read(meta).ok()?;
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
}

/// 清掉回收筒裡原路徑在 `root` 底下的項目（只有自己丟的）。
fn purge_bin(root: &Path) {
    let drive: PathBuf = root.components().take(2).collect();
    let Ok(users) = fs::read_dir(drive.join("$Recycle.Bin")) else {
        return;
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
            if !original_path(&entry.path()).is_some_and(|p| p.starts_with(&mine)) {
                continue;
            }
            let data = entry.path().with_file_name(format!("$R{tail}"));
            if data.is_dir() {
                let _ = fs::remove_dir_all(&data);
            } else {
                let _ = fs::remove_file(&data);
            }
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 一個測試自己的資料夾：左欄、右欄、設定。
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
            .join(format!("realops-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("left")).unwrap();
        fs::create_dir_all(root.join("right")).unwrap();
        Self { root }
    }

    fn left(&self) -> PathBuf {
        self.root.join("left")
    }

    fn right(&self) -> PathBuf {
        self.root.join("right")
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// 左右兩欄的清單與 SHA-256。
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut pending = vec![self.left(), self.right()];
        while let Some(folder) = pending.pop() {
            for item in fs::read_dir(&folder).unwrap() {
                let path = item.unwrap().path();
                let hash = if path.is_dir() {
                    pending.push(path.clone());
                    Vec::new()
                } else {
                    Sha256::digest(fs::read(&path).unwrap()).to_vec()
                };
                found.insert(path, hash);
            }
        }
        found
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.root.join(relative)).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        purge_bin(&self.root);
        for _ in 0..50 {
            if fs::remove_dir_all(&self.root).is_ok() || !self.root.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

struct App {
    main: Entity<Main>,
    ops: Arc<Gate>,
    cx: VisualTestContext,
}

impl App {
    /// 雙欄開好：左欄作用中。
    fn open(cx: &mut TestAppContext, sandbox: &Sandbox) -> Self {
        // 解壓工作行程用正式的 fm.exe（測試程式本身不是）。
        let fm = PathBuf::from(env!("CARGO_BIN_EXE_fm"));
        let real = WindowsFileOps::new(sandbox.root.join(".config"));
        real.set_archive_tools(Some(fm.clone()), None, None);
        let ops = Arc::new(Gate {
            real: RwLock::new(Some(real)),
            hold: AtomicBool::new(false),
            held: Mutex::default(),
            prepared: AtomicUsize::new(0),
        });
        let options = Options {
            ops: Some(ops.clone()),
            exchange: None,
            backend: Arc::new(WindowsBackend::new()),
            config_dir: Some(sandbox.root.join(".config")),
            start: Some(Location::Folder(sandbox.left())),
            theme: ThemeChoice::Light,
            bench: false,
            shell: None,
            shell_menu: None,
            tools: None,
            secondary: false,
            search: None,
            sizes: None,
            remote: None,
            downloads: None,
            servers: None,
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
            ops,
            cx: VisualTestContext::from_window(window.into(), cx),
        };
        app.cx.update(|window, _| window.activate_window());
        app.idle();
        app.keys("f9");
        app.click_id(("pane", 1usize));
        app.keys("ctrl-l");
        app.cx.simulate_input(&sandbox.right().to_string_lossy());
        app.keys("enter");
        app.idle();
        app.click_id(("pane", 0usize));
        app
    }

    /// 收掉視窗與後端，操作紀錄才放得開、測試資料夾才刪得掉。
    fn close(self) {
        let App { main, ops, mut cx } = self;
        cx.update(|window, _| window.remove_window());
        drop(ops.real.write().unwrap().take());
        drop(main);
        cx.run_until_parked();
    }

    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.frame();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.frame();
    }

    fn click_id(&mut self, id: (&'static str, usize)) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.frame();
    }

    fn click(&mut self, id: &str) {
        let id = id.to_owned();
        self.cx.update(|window, cx| window.click(id, cx));
        self.frame();
    }

    fn read<R>(&mut self, read: impl FnOnce(&Main) -> R) -> R {
        self.main.read_with(&self.cx, |main, _| read(main))
    }

    fn wait(&mut self, what: &str, done: impl Fn(&Main) -> bool) {
        let start = Instant::now();
        loop {
            self.frame();
            if self.read(&done) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "等不到{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// 沒有在檢查、沒有在做、清單都列完。
    fn idle(&mut self) {
        self.wait("做完", |m| {
            m.files.preparing.is_empty()
                && m.files.running.is_empty()
                && m.ws
                    .tab()
                    .visible()
                    .iter()
                    .all(|p| matches!(p.state, LoadState::Done))
        });
    }

    fn row(&mut self, name: &str) -> usize {
        let wanted = name.to_owned();
        self.wait("清單裡的項目", |m| {
            let listing = &m.ws.pane().listing;
            (0..listing.len()).any(|r| *listing.entry(r).unwrap().name == *wanted)
        });
        self.read(|m| {
            let listing = &m.ws.pane().listing;
            (0..listing.len())
                .position(|r| *listing.entry(r).unwrap().name == *name)
                .unwrap()
        })
    }

    fn pick(&mut self, name: &str) {
        let id = format!("item-0-{}", self.row(name));
        self.cx
            .update(|window, cx| window.click_with_options(id, ClickOptions::new(), cx));
        self.frame();
    }

    fn right_click(&mut self, name: &str) {
        let id = format!("item-0-{}", self.row(name));
        self.cx.update(|window, cx| {
            let position = window.find(id).bounds().center();
            let down = MouseDownEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            };
            window.dispatch_event(up.to_platform_input(), cx);
        });
        self.frame();
    }

    /// 衝突清單往下捲，直到那顆按鈕整個在清單裡。
    fn scroll_to(&mut self, id: &str) {
        for _ in 0..40 {
            let wanted = id.to_owned();
            // 清單夾在「全部套用」與「繼續」兩排按鈕之間。
            let (visible, middle) = self.cx.update(|window, _| {
                let above = window.find("all-skip").bounds();
                let below = window.find("dialog-continue").bounds();
                let visible = window.try_find(wanted).is_some_and(|button| {
                    let bounds = button.bounds();
                    bounds.top() >= above.bottom() && bounds.bottom() <= below.top()
                });
                let middle = (above.bottom() + below.top()) / 2.;
                (visible, point(above.left() + px(20.), middle))
            });
            if visible {
                return;
            }
            self.cx.update(|window, cx| {
                let wheel = ScrollEvent {
                    position: middle,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
                    ..Default::default()
                };
                window.dispatch_event(wheel.to_platform_input(), cx);
            });
            self.frame();
        }
        panic!("捲不到 {id}");
    }

    fn renaming(&mut self) -> bool {
        self.read(|m| m.files.rename.is_some())
    }

    fn toast(&mut self) -> String {
        self.read(|m| {
            m.files
                .toast
                .as_ref()
                .map_or_else(String::new, |t| t.text.to_string())
        })
    }

    fn undo(&mut self) {
        self.keys("ctrl-z");
        self.idle();
    }
}

#[gpui_kit::test]
fn every_action_undoes_back_to_the_same_files(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("round");
    sandbox.write(r"left\中文 😀.txt", "內容一");
    sandbox.write(r"left\b.txt", "two");
    sandbox.write(r"left\d\inner\c.log", "three");
    sandbox.write(r"right\keep.txt", "right side");
    let before = sandbox.snapshot();
    let mut app = App::open(cx, &sandbox);

    // 新增資料夾：直接進入改名，Esc 保留預設名稱。
    app.keys("ctrl-shift-n");
    app.wait("改名框", |m| m.files.rename.is_some());
    app.keys("escape");
    assert!(!app.renaming());
    assert!(sandbox.left().join("新增資料夾").is_dir());
    app.undo();
    assert_eq!(sandbox.snapshot(), before, "新增資料夾");

    app.pick("b.txt");
    app.keys("f2");
    app.type_text("改好的");
    app.keys("enter");
    app.idle();
    assert_eq!(sandbox.read(r"left\改好的.txt"), "two");
    app.undo();
    assert_eq!(sandbox.snapshot(), before, "改名");

    for (command, moved) in [("複製到另一欄", false), ("搬移到另一欄", true)] {
        app.pick("d");
        app.right_click("d");
        app.click(command);
        app.idle();
        assert_eq!(sandbox.read(r"right\d\inner\c.log"), "three");
        assert_eq!(sandbox.left().join("d").exists(), !moved);
        app.undo();
        assert_eq!(sandbox.snapshot(), before, "{command}");
    }

    app.pick("中文 😀.txt");
    app.keys("delete");
    app.idle();
    assert!(!sandbox.left().join("中文 😀.txt").exists());
    app.undo();
    assert_eq!(sandbox.snapshot(), before, "丟回收筒");
    app.close();
}

#[gpui_kit::test]
fn five_conflicts_keep_their_own_choice(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("five");
    for n in 1..=5 {
        sandbox.write(&format!(r"left\{n}.txt"), &format!("new {n}"));
        sandbox.write(&format!(r"right\{n}.txt"), &format!("old {n}"));
    }
    let before = sandbox.snapshot();
    let mut app = App::open(cx, &sandbox);
    app.pick("1.txt");
    app.keys("ctrl-a");
    app.right_click("1.txt");
    app.click("複製到另一欄");
    app.wait("衝突視窗", |m| {
        matches!(m.files.dialog, Some(Dialog::Conflicts { .. }))
    });
    app.frame();
    for button in ["keep-1", "replace-2", "keep-3", "replace-4"] {
        app.scroll_to(button);
        app.click(button);
    }
    app.click("dialog-continue");
    app.idle();

    let right = |name: &str| sandbox.read(&format!(r"right\{name}"));
    assert_eq!(right("1.txt"), "old 1");
    assert!(!sandbox.right().join("1 (2).txt").exists());
    assert_eq!(
        (right("2.txt"), right("2 (2).txt")),
        ("old 2".into(), "new 2".into())
    );
    assert_eq!(right("3.txt"), "new 3");
    assert_eq!(
        (right("4.txt"), right("4 (2).txt")),
        ("old 4".into(), "new 4".into())
    );
    assert_eq!(right("5.txt"), "new 5");
    assert_eq!(app.toast(), "已複製 4 個，略過 1 個");
    app.undo();
    assert_eq!(sandbox.snapshot(), before);
    app.close();
}

/// 有事還沒做完時按 Ctrl+Z 不可以拿掉更早的；連按 Delete 不重送。
#[gpui_kit::test]
fn keys_pressed_while_busy_do_not_reach_older_things(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("busy");
    sandbox.write(r"left\a.txt", "a");
    sandbox.write(r"left\b.txt", "b");
    sandbox.write(r"left\c.txt", "c");
    let before = sandbox.snapshot();
    let mut app = App::open(cx, &sandbox);
    for name in ["a.txt", "b.txt"] {
        app.pick(name);
        app.keys("delete");
        app.idle();
    }

    // 第三件還在檢查：Ctrl+Z 不復原 b。
    app.ops.hold.store(true, SeqCst);
    app.pick("c.txt");
    app.keys("delete delete delete");
    let sent = app.ops.prepared.load(SeqCst);
    assert_eq!(sent, 3, "同一個不重送");
    app.keys("ctrl-z");
    assert_eq!(app.ops.prepared.load(SeqCst), sent);
    app.ops.release();
    app.idle();
    assert_eq!(app.read(|m| m.files.reports.len()), 0, "不可以多出不確定");
    assert!(!sandbox.left().join("b.txt").exists());

    // 前一個復原還沒做完：第二下 Ctrl+Z 不動。
    app.ops.hold.store(true, SeqCst);
    app.keys("ctrl-z ctrl-z");
    assert_eq!(app.ops.prepared.load(SeqCst), sent + 1);
    app.ops.release();
    app.idle();
    assert_eq!(sandbox.read(r"left\c.txt"), "c");
    assert!(!sandbox.left().join("b.txt").exists());
    app.undo();
    app.undo();
    assert_eq!(sandbox.snapshot(), before);
    app.close();
}

/// 復原被擋下的留著，畫面上的復原標記跟後端一致。
#[gpui_kit::test]
fn a_blocked_undo_can_be_pressed_again(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("again");
    sandbox.write(r"left\a.txt", "a");
    sandbox.write(r"left\b.txt", "b");
    let before = sandbox.snapshot();
    let mut app = App::open(cx, &sandbox);
    app.pick("a.txt");
    app.keys("ctrl-a");
    app.right_click("a.txt");
    app.click("搬移到另一欄");
    app.idle();
    sandbox.write(r"left\a.txt", "in the way");
    sandbox.write(r"left\b.txt", "in the way");

    // 全部被擋。
    app.undo();
    assert!(app.read(|m| m.next_undo().is_some()));
    // 一個可以了：先復原它，另一個留著。
    fs::remove_file(sandbox.left().join("b.txt")).unwrap();
    app.keys("ctrl-z");
    app.wait("先看一下", |m| {
        matches!(m.files.dialog, Some(Dialog::Confirm { .. }))
    });
    app.click("dialog-continue");
    app.idle();
    assert_eq!(sandbox.read(r"left\b.txt"), "b");
    assert!(app.read(|m| m.next_undo().is_some()));
    fs::remove_file(sandbox.left().join("a.txt")).unwrap();
    app.undo();
    assert_eq!(sandbox.snapshot(), before);
    assert!(app.read(|m| m.next_undo().is_none()));
    app.close();
}

// ---- 壓縮、解壓、ISO ----

/// 測試中途失敗也要把光碟退掉。
struct Ejected(PathBuf);

impl Drop for Ejected {
    fn drop(&mut self) {
        let discs = WindowsDiscs;
        let mounted = discs.mounted(&self.0).recv_blocking();
        if matches!(mounted, Ok(Ok(Some(_)))) {
            let release: Release = Box::new(|_| {
                let (done, wait) = async_channel::bounded(1);
                let _ = done.try_send(());
                wait
            });
            let _ = discs.eject(&self.0, release).recv_blocking();
        }
    }
}

fn make_iso(source: &Path, image: &Path) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(r"fm-win\tests\fixtures\mkiso.ps1");
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .arg("-Src")
        .arg(source)
        .arg("-Out")
        .arg(image)
        .status()
        .unwrap();
    assert!(status.success());
}

impl App {
    /// 右鍵後按一項；第一層沒有就到子選單找。
    fn menu_item(&mut self, name: &str, sub: &str, label: &str) {
        self.pick(name);
        self.right_click(name);
        let wanted = label.to_owned();
        let shown = self
            .cx
            .update(|window, _| window.try_find(wanted).is_some());
        if !shown {
            self.click(&format!("sub-{sub}"));
        }
        self.click(label);
    }

    fn dialog(&mut self, what: &str, is: impl Fn(&Dialog) -> bool) {
        self.wait(what, |m| m.files.dialog.as_ref().is_some_and(&is));
        self.frame();
    }

    fn settled(&mut self) {
        self.wait("視窗收掉", |m| m.files.dialog.is_none());
        self.idle();
    }

    fn notice(&mut self) -> String {
        self.read(|m| m.notice.clone().unwrap_or_default().to_string())
    }

    fn browse_ready(&mut self) {
        self.wait(
            "看內容",
            |m| matches!(&m.files.dialog, Some(Dialog::Browse(f)) if f.state == BrowseState::Ready),
        );
        self.frame();
    }

    fn select_tab(&mut self, tab: usize) {
        self.main
            .update_in(&mut self.cx, |m, w, cx| m.select_tab(tab, w, cx));
        self.frame();
        self.idle();
    }

    fn keep_both(&mut self) {
        self.dialog("衝突視窗", |d| matches!(d, Dialog::Conflicts { .. }));
        self.click("all-keep");
        self.click("dialog-continue");
        self.settled();
    }
}

#[gpui_kit::test]
fn archives_and_discs_go_the_whole_way(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("archive");
    sandbox.write(r"left\資料\a.txt", "內容一");
    sandbox.write(r"left\資料\中文 😀.txt", "內容二");
    sandbox.write(r"left\資料\深\大.bin", &"abcdefgh".repeat(1 << 19));
    sandbox.write(r"left\b.txt", "two");
    let left = sandbox.left();
    let right = sandbox.right();
    let image = left.join("disc.iso");
    make_iso(&left.join("資料"), &image);
    let _guard = Ejected(image.clone());
    let before = sandbox.snapshot();
    let mut app = App::open(cx, &sandbox);

    // 壓成 ZIP。
    app.menu_item("資料", "壓縮", "壓縮成「資料.zip」");
    app.idle();
    app.row("資料.zip");
    let with_zip = sandbox.snapshot();

    // 解到另一欄；再解一次遇到同名，保留兩份；各自復原。
    app.menu_item("資料.zip", "解壓縮到", "到另一欄");
    app.settled();
    let big = fs::read(left.join(r"資料\深\大.bin")).unwrap();
    assert!(fs::read(right.join(r"資料\深\大.bin")).unwrap() == big);
    assert_eq!(sandbox.read(r"right\資料\中文 😀.txt"), "內容二");
    app.menu_item("資料.zip", "解壓縮到", "到另一欄");
    app.keep_both();
    assert!(right.join(r"資料 (2)\a.txt").is_file());
    app.undo();
    app.undo();
    assert_eq!(sandbox.snapshot(), with_zip, "解壓的復原");

    // 加密的 7z：壓、打錯密碼、打對、同名保留兩份。
    app.menu_item("b.txt", "壓縮", "壓縮…");
    app.dialog("壓縮視窗", |d| matches!(d, Dialog::Pack(_)));
    app.click("format-7z");
    let (password, confirm) = app.read(|m| match &m.files.dialog {
        Some(Dialog::Pack(form)) => (form.password.clone(), form.confirm.clone()),
        _ => panic!("沒有壓縮視窗"),
    });
    for input in [password, confirm] {
        app.cx.update(|window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        app.frame();
        app.type_text("abc123");
    }
    app.keys("enter");
    app.settled();
    app.row("b.7z");
    app.menu_item("b.7z", "", "解壓縮");
    app.dialog("密碼視窗", |d| matches!(d, Dialog::Password(_)));
    app.type_text("wrong");
    app.keys("enter");
    app.dialog(
        "再問一次",
        |d| matches!(d, Dialog::Password(form) if form.wrong),
    );
    app.type_text("abc123");
    app.keys("enter");
    app.keep_both();
    assert_eq!(sandbox.read(r"left\b (2).txt"), "two");
    app.undo();
    assert!(!left.join("b (2).txt").exists());

    // 看內容：進資料夾、全選、解出來（不帶上層）。
    app.menu_item("資料.zip", "解壓縮到", "看內容");
    app.browse_ready();
    app.keys("enter");
    app.keys("ctrl-a");
    app.click("browse-extract");
    app.settled();
    assert_eq!(sandbox.read(r"left\a.txt"), "內容一");
    assert_eq!(sandbox.read(r"left\中文 😀.txt"), "內容二");
    app.undo();
    assert!(!left.join("a.txt").exists());

    // ISO：掛載開分頁、讀得到、退出時分頁先離開。
    app.menu_item("disc.iso", "", "掛載");
    app.wait("掛載", |m| m.ws.tabs().len() == 2);
    app.idle();
    let root = WindowsDiscs
        .mounted(&image)
        .recv_blocking()
        .unwrap()
        .unwrap()
        .expect("掛著");
    app.row("a.txt");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "內容一");
    app.select_tab(0);
    app.menu_item("disc.iso", "", "退出");
    app.wait("退出的結果", |m| {
        m.notice
            .as_ref()
            .is_some_and(|n| n.contains("退出") && !n.starts_with("正在"))
    });
    let notice = app.notice();
    println!("退出：{notice}");
    assert!(notice.contains("已退出"), "{notice}");
    assert_eq!(
        WindowsDiscs
            .mounted(&image)
            .recv_blocking()
            .unwrap()
            .unwrap(),
        None
    );

    // 不掛載直接解開。
    app.menu_item("disc.iso", "", "解開到「disc」資料夾");
    app.settled();
    assert!(fs::read(left.join(r"disc\深\大.bin")).unwrap() == big);
    app.undo();
    assert!(!left.join("disc").exists());
    assert!(before.keys().all(|p| p.exists()));
    app.close();
}

/// 只有資料夾、完全沒有東西的壓縮檔：真的引擎也要有交代。
#[gpui_kit::test]
fn empty_things_still_get_an_answer(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("empty");
    fs::create_dir_all(sandbox.left().join("空殼").join("裡面")).unwrap();
    let mut nothing = b"PK\x05\x06".to_vec();
    nothing.resize(22, 0);
    fs::write(sandbox.left().join("nothing.zip"), nothing).unwrap();
    let mut app = App::open(cx, &sandbox);
    app.menu_item("空殼", "壓縮", "壓縮成「空殼.zip」");
    app.idle();
    app.row("空殼.zip");
    app.menu_item("空殼.zip", "解壓縮到", "到另一欄");
    app.settled();
    assert!(sandbox.right().join(r"空殼\裡面").is_dir());
    app.menu_item("nothing.zip", "", "解壓縮");
    app.settled();
    assert!(app.toast().contains("沒有可以解的項目"), "{}", app.toast());
    app.close();
}
