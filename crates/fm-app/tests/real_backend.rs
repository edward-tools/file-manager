//! 用真的 `WindowsBackend` 走一輪瀏覽，使用者的檔案一個位元組都不能變。
//! 資料只建在 worktree 的 `target/testdata/`；不呼叫 `open`（那會啟動別的程式）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fm_app::main_view::PreviewBody;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::api::*;
use fm_core::pane::LoadState;
use fm_win::WindowsBackend;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use sha2::{Digest as _, Sha256};

/// 轉給真的後端，順便數成功送回來的縮圖與預覽。
struct Counting {
    real: WindowsBackend,
    thumbs: Arc<AtomicUsize>,
    previews: Arc<AtomicUsize>,
}

fn counted<T: Send + 'static>(inner: Reply<T>, count: Arc<AtomicUsize>) -> Reply<T> {
    let (sender, receiver) = async_channel::unbounded();
    thread::spawn(move || {
        let Ok(result) = inner.recv_blocking() else {
            return;
        };
        if result.is_ok() {
            count.fetch_add(1, Ordering::SeqCst);
        }
        let _ = sender.send_blocking(result);
    });
    receiver
}

impl Backend for Counting {
    fn list(&self, location: &Location) -> Receiver<ListEvent> {
        self.real.list(location)
    }
    fn watch(&self, folder: &Path) -> Receiver<WatchEvent> {
        self.real.watch(folder)
    }
    fn icon(&self, key: &IconKey, pixels: u32) -> Reply<Bitmap> {
        self.real.icon(key, pixels)
    }
    fn thumbnail(&self, file: &Path, pixels: u32) -> Reply<Bitmap> {
        counted(self.real.thumbnail(file, pixels), self.thumbs.clone())
    }
    fn preview(&self, file: &Path, max_pixels: u32) -> Reply<Preview> {
        counted(self.real.preview(file, max_pixels), self.previews.clone())
    }
    fn open(&self, _: &Path) -> Reply<()> {
        unreachable!("這個測試不開啟檔案")
    }
    fn open_text(&self, _: &Path) -> Reply<()> {
        unreachable!("這個測試不開啟檔案")
    }
    fn places(&self, reread: u32) -> Reply<Vec<Place>> {
        self.real.places(reread)
    }
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// 整棵樹的清單、大小、修改時間、SHA-256。
fn snapshot(root: &Path) -> Snapshot {
    let mut found = Snapshot::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for item in fs::read_dir(&folder).unwrap() {
            let path = item.unwrap().path();
            let meta = fs::metadata(&path).unwrap();
            let hash = if meta.is_dir() {
                pending.push(path.clone());
                Vec::new()
            } else {
                Sha256::digest(fs::read(&path).unwrap()).to_vec()
            };
            found.insert(path, (meta.len(), meta.modified().unwrap(), hash));
        }
    }
    found
}

/// 24 位元、單一顏色的 BMP。
fn bmp(side: u32) -> Vec<u8> {
    let row = (side * 3).div_ceil(4) * 4;
    let mut data = b"BM".to_vec();
    for value in [54 + row * side, 0, 54, 40, side, side] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    data.extend_from_slice(&[1, 0, 24, 0]);
    data.resize(54, 0);
    data.resize((54 + row * side) as usize, 128);
    data
}

struct App {
    main: Entity<Main>,
    cx: VisualTestContext,
}

impl App {
    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    /// 真的後端在自己的執行緒回覆，要輪詢著等。
    fn wait(&mut self, what: &str, done: impl Fn(&Main) -> bool) {
        let start = Instant::now();
        loop {
            self.frame();
            if self.main.read_with(&self.cx, |m, _| done(m)) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "等不到{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.frame();
    }

    fn listed(&mut self, folder: &Path) {
        let folder = Location::Folder(folder.into());
        self.wait("清單", |m| {
            let pane = m.ws.pane();
            pane.location == folder
                && matches!(pane.state, LoadState::Done)
                && !pane.listing.is_empty()
        });
    }

    fn click(&mut self, id: (&'static str, usize)) {
        self.cx.update(|window, cx| window.click(id, cx));
        self.frame();
    }
}

#[gpui_kit::test]
fn browsing_with_the_real_backend_changes_nothing(cx: &mut TestAppContext) {
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("target")
        .join("testdata");
    let root = testdata.join(format!("real-{}", std::process::id()));
    let config = testdata.join(format!("real-config-{}", std::process::id()));
    let data = root.join("data");
    fs::create_dir_all(data.join("sub")).unwrap();
    fs::write(data.join("a.txt"), "文字內容\n").unwrap();
    fs::write(data.join("b.md"), "# 標題\n").unwrap();
    fs::write(data.join("c.csv"), "a,b\n1,2\n").unwrap();
    for n in 0..6 {
        fs::write(data.join(format!("p{n}.bmp")), bmp(64 + n)).unwrap();
    }
    fs::write(data.join("sub").join("inner.log"), "one\ntwo\n").unwrap();
    let before = snapshot(&root);

    let thumbs = Arc::new(AtomicUsize::new(0));
    let previews = Arc::new(AtomicUsize::new(0));
    let options = Options {
        ops: None,
        exchange: None,
        backend: Arc::new(Counting {
            real: WindowsBackend::new(),
            thumbs: thumbs.clone(),
            previews: previews.clone(),
        }),
        config_dir: Some(config),
        start: Some(Location::Folder(data.clone())),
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
        archives: None,
        discs: None,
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
        cx: VisualTestContext::from_window(window.into(), cx),
    };

    // 開啟、排序、過濾。
    app.listed(&data);
    for column in 0..4 {
        app.click(("sort", column));
    }
    app.click(("sort", 0));
    app.keys("ctrl-f");
    app.cx.simulate_input("bmp");
    app.wait("過濾", |m| m.ws.pane().listing.len() == 6);
    app.keys("escape");

    // 逐一預覽。
    // 沒有游標時 Home 會到最後一列，先按一下 ↓。
    app.keys("down home space");
    let count = app
        .main
        .read_with(&app.cx, |m, _| m.ws.pane().listing.len());
    for _ in 0..count {
        app.wait("預覽", |m| {
            m.preview
                .as_ref()
                .is_some_and(|p| !matches!(p.body, PreviewBody::Loading))
        });
        app.keys("down");
    }
    app.keys("escape");
    assert!(previews.load(Ordering::SeqCst) >= 9, "文字與圖片都要讀到");

    // 進子資料夾再回來。
    app.keys("down home enter");
    app.listed(&data.join("sub"));
    app.keys("backspace");
    app.listed(&data);

    // 縮圖。
    app.cx.update(|window, cx| window.click("view-thumbs", cx));
    let start = Instant::now();
    while thumbs.load(Ordering::SeqCst) < 6 {
        app.frame();
        assert!(start.elapsed() < Duration::from_secs(30), "等不到縮圖");
        thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(snapshot(&root), before);
    fs::remove_dir_all(&root).unwrap();
}
