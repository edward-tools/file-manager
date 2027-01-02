//! 在 GPUI 測試視窗裡用鍵盤與滑鼠操作整個畫面。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use fm_app::demo::DemoBackend;
use fm_app::main_view::PreviewBody;
use fm_app::theme::ROW_HEIGHT;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::api::*;
use fm_core::drive::{DriveInfo, Health};
use fm_core::listing::{Listing, Sort, SortColumn};
use fm_core::markdown::Block;
use fm_core::pane::{LoadState, ViewMode};
use fm_core::search::{UnderEvent, UnderQuery};
use fm_core::settings::Store;
use gpui_kit::test::{ClickOptions, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Entity, EntityInputHandler as _, Focusable as _, InputEvent as _, Modifiers,
    MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollStrategy, TestAppContext,
    VisualTestContext,
};

#[path = "ui/address.rs"]
mod address;
#[path = "ui/archive.rs"]
mod archive;
#[path = "ui/batch.rs"]
mod batch;
#[path = "ui/bin.rs"]
mod bin;
#[path = "ui/busy.rs"]
mod busy;
#[path = "ui/columns.rs"]
mod columns;
#[path = "ui/companion.rs"]
mod companion;
#[path = "ui/custom.rs"]
mod custom;
#[path = "ui/downloads.rs"]
mod downloads;
#[path = "ui/downloads_more.rs"]
mod downloads_more;
#[path = "ui/drag.rs"]
mod drag;
#[path = "ui/drives.rs"]
mod drives;
#[path = "ui/external.rs"]
mod external;
#[path = "ui/files.rs"]
mod files;
#[path = "ui/fixb.rs"]
mod fixb;
#[path = "ui/fixes17.rs"]
mod fixes17;
#[path = "ui/groups.rs"]
mod groups;
#[path = "ui/help.rs"]
mod help;
#[path = "ui/incremental.rs"]
mod incremental;
#[path = "ui/marquee.rs"]
mod marquee;
#[path = "ui/mass_rename.rs"]
mod mass_rename;
#[path = "ui/menu.rs"]
mod menu;
#[path = "ui/merged.rs"]
mod merged;
#[path = "ui/narrow.rs"]
mod narrow;
#[path = "ui/others.rs"]
mod others;
#[path = "ui/palette.rs"]
mod palette;
#[path = "ui/plan.rs"]
mod plan;
#[path = "ui/polish.rs"]
mod polish;
#[path = "ui/preview_docs.rs"]
mod preview_docs;
#[path = "ui/recent.rs"]
mod recent;
#[path = "ui/remote.rs"]
mod remote;
#[path = "ui/review.rs"]
mod review;
#[path = "ui/safety.rs"]
mod safety;
#[path = "ui/search.rs"]
mod search;
#[path = "ui/servers.rs"]
mod servers;
#[path = "ui/shelf.rs"]
mod shelf;
#[path = "ui/shortcuts.rs"]
mod shortcuts;
#[path = "ui/side.rs"]
mod side;
#[path = "ui/sizes.rs"]
mod sizes;
#[path = "ui/tabs.rs"]
mod tabs;
#[path = "ui/toolbox.rs"]
mod toolbox;
#[path = "ui/tree.rs"]
mod tree;
#[path = "ui/type_ahead.rs"]
mod type_ahead;
#[path = "ui/viewing.rs"]
mod viewing;
#[path = "ui/windows.rs"]
mod windows;

const PROJECT: &str = r"D:\專案\網站";

type ThumbSender = async_channel::Sender<Result<Bitmap, FmError>>;

type Tweak = Box<dyn Fn(&mut Entry) + Send>;

/// 還沒回的查詢：通道與到時候要給的答案。
type Waiting<T> = (async_channel::Sender<Result<T, FmError>>, T);

/// 假後端。預設縮圖永遠不回（看哪些請求還活著），其他故障要測試自己打開。
#[derive(Default)]
struct Fake {
    /// 預覽的檔案內容其實是這個（副檔名看不出來）。
    disguise: Mutex<Option<fm_core::preview::Actual>>,
    demo: DemoBackend,
    thumbs: Mutex<Vec<(PathBuf, ThumbSender)>>,
    answer_thumbs: AtomicBool,
    previews: Mutex<Vec<PathBuf>>,
    /// 預覽的文字改成一行很長的。
    long_line: AtomicBool,
    /// 這些資料夾的清單由測試自己一批一批送。
    hold: Mutex<HashSet<PathBuf>>,
    held: Mutex<Vec<async_channel::Sender<ListEvent>>>,
    /// 下一次列它會回「連不上」。
    fail_once: Mutex<HashSet<PathBuf>>,
    /// 下一次監看它會立刻中斷。
    lose_watch: Mutex<HashSet<PathBuf>>,
    /// 只重讀過哪些名稱。
    statted: Mutex<Vec<Vec<std::ffi::OsString>>>,
    /// 後端問不出單一名稱（畫面要改成整個重列）。
    cannot_stat: AtomicBool,
    /// 只重讀的回覆由測試自己送。
    hold_stat: AtomicBool,
    held_stat: Mutex<Option<Waiting<Vec<NameNow>>>>,
    /// 要過哪些檔的照片資料。
    media_reads: Mutex<Vec<Vec<PathBuf>>>,
    /// 照片資料先不給，由測試自己送。
    hold_media: AtomicBool,
    media_held: Mutex<Option<async_channel::Sender<(PathBuf, fm_core::columns::Media)>>>,
    /// 資源回收筒裡多出來的（模擬別的程式剛丟的）。
    bin_more: Mutex<Vec<Entry>>,
    /// 資源回收筒有一部分讀不到。
    bin_trouble: Mutex<Option<String>>,
    /// 改清單裡的項目（模擬檔案被覆寫、隱藏屬性）。
    tweak: Mutex<Option<Tweak>>,
    no_network: AtomicBool,
    /// D 槽被拔掉：常用位置裡不再列它。
    pulled_drive: AtomicBool,
    /// 常用位置與這些磁碟的用量由測試自己回答。
    hold_places: AtomicBool,
    held_places: Mutex<Vec<Waiting<Vec<Place>>>>,
    places_asked: AtomicU32,
    rereads: Mutex<Vec<u32>>,
    hold_disks: Mutex<HashSet<PathBuf>>,
    held_disks: Mutex<Vec<Waiting<DiskSpace>>>,
    /// 這些磁碟的格式與硬體資訊一直不回。
    hold_info: Mutex<HashSet<PathBuf>>,
    held_info: Mutex<Vec<Sent<DriveInfo>>>,
    /// 問過哪幾顆硬碟的健康狀態。
    health_asked: Mutex<Vec<Vec<u32>>>,
    /// 這些磁碟的硬碟休眠了：只回編號。
    sleeping: Mutex<HashSet<PathBuf>>,
    /// 健康狀態先不回，由測試放行。
    hold_health: std::sync::atomic::AtomicBool,
    held_health: Mutex<Vec<Sent<Vec<Health>>>>,
    /// 要過哪些圖示。
    icons: Mutex<Vec<IconKey>>,
    /// 回的縮圖很大張（邊長），用來撐滿快取。
    thumb_side: AtomicU32,
    /// 磁碟變動通知的另一頭。
    drives: Mutex<Option<async_channel::Sender<u32>>>,
    /// 問過哪些磁碟的剩餘空間。
    spaces: Mutex<Vec<PathBuf>>,
    /// 常用位置多列一個沒有代號的共用。
    unmapped_share: AtomicBool,
    /// 網路上還有檔案開著：不強制就中斷不了。
    busy_share: AtomicBool,
    /// 中斷連線遇到別的錯誤。
    broken_share: AtomicBool,
    /// 掛著的光碟當成實體光碟機（FM 退不掉）。
    real_disc: AtomicBool,
    /// 要求中斷過什麼：（位置, 是否強制）。
    disconnects: Mutex<Vec<(PathBuf, bool)>>,
    /// 讀捷徑、追捷徑的回覆由測試自己送。
    hold_shortcuts: AtomicBool,
    held_targets: Mutex<Vec<Sent<LinkTarget>>>,
    held_finds: Mutex<Vec<Sent<LinkFound>>>,
    /// 捷徑搬走的目標現在在哪。
    moved_to: Mutex<Option<PathBuf>>,
    /// 叫過幾次「連線網路磁碟機」，以及要回什麼。
    connects: AtomicU32,
    connected: AtomicBool,
    /// 含子資料夾的搜尋由測試自己回答。
    hold_under: AtomicBool,
    held_under: Mutex<Vec<(UnderQuery, async_channel::Sender<UnderEvent>)>>,
}

type Sent<T> = async_channel::Sender<Result<T, FmError>>;
type LinkTarget = Option<(PathBuf, Option<bool>)>;
type LinkFound = Option<(PathBuf, bool)>;

impl Fake {
    fn thumbs_of(&self, file: &Path) -> usize {
        let thumbs = self.thumbs.lock().unwrap();
        thumbs.iter().filter(|(path, _)| path == file).count()
    }

    fn previews_of(&self, file: &Path) -> usize {
        let previews = self.previews.lock().unwrap();
        previews.iter().filter(|path| *path == file).count()
    }

    fn sender(&self) -> async_channel::Sender<ListEvent> {
        self.held.lock().unwrap().last().unwrap().clone()
    }

    /// 示範資料夾原本的內容。
    fn entries(&self, folder: &str) -> Vec<Entry> {
        let events = self.demo.list(&Location::Folder(folder.into()));
        let mut entries = Vec::new();
        while let Ok(ListEvent::Batch(batch)) = events.try_recv() {
            entries.extend(batch);
        }
        entries
    }

    fn live_thumbs(&self) -> Vec<PathBuf> {
        self.thumbs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, sender)| !sender.is_closed())
            .map(|(path, _)| path.clone())
            .collect()
    }
}

impl Backend for Fake {
    fn list(&self, location: &Location) -> Receiver<ListEvent> {
        let (sender, receiver) = async_channel::unbounded();
        if let Location::Folder(path) = location {
            if self.hold.lock().unwrap().contains(path) {
                self.held.lock().unwrap().push(sender);
                return receiver;
            }
            if self.fail_once.lock().unwrap().remove(path) {
                let _ = sender.try_send(ListEvent::Failed(FmError {
                    kind: ErrorKind::Unreachable,
                    message: "連不上".into(),
                    code: Some(53),
                }));
                return receiver;
            }
        }
        let events = self.demo.list(location);
        if *location == Location::RecycleBin {
            let more = self.bin_more.lock().unwrap().clone();
            let trouble = self.bin_trouble.lock().unwrap().clone();
            while let Ok(event) = events.try_recv() {
                if matches!(event, ListEvent::Done) {
                    break;
                }
                let _ = sender.try_send(event);
            }
            let _ = sender.try_send(ListEvent::Batch(more));
            let _ = sender.try_send(match trouble {
                None => ListEvent::Done,
                Some(message) => ListEvent::Failed(FmError {
                    kind: ErrorKind::Other,
                    message,
                    code: None,
                }),
            });
            return receiver;
        }
        let tweak = self.tweak.lock().unwrap();
        while let Ok(mut event) = events.try_recv() {
            if let (ListEvent::Batch(batch), Some(tweak)) = (&mut event, tweak.as_ref()) {
                batch.iter_mut().for_each(tweak);
            }
            let _ = sender.try_send(event);
        }
        receiver
    }
    fn search_under(&self, query: UnderQuery) -> Receiver<UnderEvent> {
        if self.hold_under.load(Ordering::SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            self.held_under.lock().unwrap().push((query, sender));
            return receiver;
        }
        self.demo.search_under(query)
    }
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.demo.seal(plain)
    }
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.demo.unseal(sealed)
    }
    fn connect_drive(&self) -> Reply<bool> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(Ok(self.connected.load(Ordering::SeqCst)));
        receiver
    }
    fn watch(&self, folder: &Path) -> Receiver<WatchEvent> {
        if self.lose_watch.lock().unwrap().remove(folder) {
            let (sender, receiver) = async_channel::unbounded();
            let _ = sender.try_send(WatchEvent::Lost);
            return receiver;
        }
        self.demo.watch(folder)
    }
    fn media(&self, files: Vec<PathBuf>) -> Receiver<(PathBuf, fm_core::columns::Media)> {
        self.media_reads.lock().unwrap().push(files.clone());
        if !self.hold_media.load(Ordering::SeqCst) {
            return self.demo.media(files);
        }
        let (sender, receiver) = async_channel::unbounded();
        *self.media_held.lock().unwrap() = Some(sender);
        receiver
    }

    fn stat_names(&self, folder: &Path, names: Vec<std::ffi::OsString>) -> Reply<Vec<NameNow>> {
        if self.cannot_stat.load(Ordering::SeqCst) {
            return async_channel::bounded(1).1;
        }
        self.statted.lock().unwrap().push(names.clone());
        let reply = self.demo.stat_names(folder, names);
        if !self.hold_stat.load(Ordering::SeqCst) {
            return reply;
        }
        let (sender, receiver) = async_channel::unbounded();
        let found = reply.try_recv().unwrap().unwrap();
        *self.held_stat.lock().unwrap() = Some((sender, found));
        receiver
    }
    fn icon(&self, key: &IconKey, pixels: u32) -> Reply<Bitmap> {
        self.icons.lock().unwrap().push(key.clone());
        self.demo.icon(key, pixels)
    }
    fn thumbnail(&self, file: &Path, _: u32) -> Reply<Bitmap> {
        let (sender, receiver) = async_channel::unbounded();
        if self.answer_thumbs.load(Ordering::SeqCst) {
            let side = self.thumb_side.load(Ordering::SeqCst).max(2);
            let _ = sender.try_send(Ok(Bitmap {
                width: side,
                height: side,
                bgra: vec![255; (side * side * 4) as usize].into(),
            }));
        }
        self.thumbs.lock().unwrap().push((file.to_owned(), sender));
        receiver
    }
    fn preview_bytes(
        &self,
        name: &Path,
        data: Vec<u8>,
        truncated: bool,
        max_pixels: u32,
    ) -> Reply<Preview> {
        self.demo.preview_bytes(name, data, truncated, max_pixels)
    }
    fn preview(&self, file: &Path, max_pixels: u32) -> Reply<Preview> {
        self.previews.lock().unwrap().push(file.to_owned());
        if self.long_line.load(Ordering::SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            let _ = sender.try_send(Ok(Preview::Text {
                text: "abcdefghij".repeat(60),
                encoding: "UTF-8",
                truncated: false,
            }));
            return receiver;
        }
        if self.disguise.lock().unwrap().is_some() {
            let (sender, receiver) = async_channel::bounded(1);
            let _ = sender.try_send(Ok(Preview::Text {
                text: "甲\t乙\n1\t2\n".into(),
                encoding: "UTF-8",
                truncated: false,
            }));
            return receiver;
        }
        self.demo.preview(file, max_pixels)
    }
    fn open_at(&self, page: &Path, section: &str) -> Reply<()> {
        self.demo.open_at(page, section)
    }
    fn taken_times(&self, files: Vec<PathBuf>) -> Reply<Vec<Option<String>>> {
        self.demo.taken_times(files)
    }
    fn document(&self, file: &Path, request: DocumentRequest) -> Reply<Document> {
        let disguise = *self.disguise.lock().unwrap();
        if let Some(actual) = disguise.filter(|_| !request.web) {
            let (sender, receiver) = async_channel::bounded(1);
            let _ = sender.try_send(Ok(Document {
                body: DocumentBody::Disguised(actual),
                pictures: Vec::new(),
                page: 0,
                pages: 0,
                sheets: Vec::new(),
                truncated: false,
            }));
            return receiver;
        }
        // 照網頁畫：示範後端只看副檔名。
        let drawn = if request.web {
            Path::new("a.html")
        } else {
            file
        };
        self.demo.document(drawn, request)
    }
    fn open(&self, file: &Path) -> Reply<()> {
        self.demo.open(file)
    }
    fn open_text(&self, file: &Path) -> Reply<()> {
        self.demo.open_text(file)
    }
    fn shortcut_target(&self, file: &Path) -> Reply<Option<(PathBuf, Option<bool>)>> {
        if self.hold_shortcuts.load(Ordering::SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            self.held_targets.lock().unwrap().push(sender);
            return receiver;
        }
        self.demo.shortcut_target(file)
    }
    fn shortcut_find(&self, _: &Path) -> Reply<Option<(PathBuf, bool)>> {
        let (sender, receiver) = async_channel::unbounded();
        if self.hold_shortcuts.load(Ordering::SeqCst) {
            self.held_finds.lock().unwrap().push(sender);
        } else {
            let found = self.moved_to.lock().unwrap().clone();
            let _ = sender.try_send(Ok(found.map(|path| (path, true))));
        }
        receiver
    }
    fn disk_space(&self, root: &Path) -> Reply<DiskSpace> {
        self.spaces.lock().unwrap().push(root.to_owned());
        if self.hold_disks.lock().unwrap().contains(root) {
            let (sender, receiver) = async_channel::unbounded();
            let space = DiskSpace { total: 2, free: 1 };
            self.held_disks.lock().unwrap().push((sender, space));
            return receiver;
        }
        self.demo.disk_space(root)
    }
    fn drive_info(&self, root: &Path) -> Reply<DriveInfo> {
        if self.hold_info.lock().unwrap().contains(root) {
            let (sender, receiver) = async_channel::unbounded();
            self.held_info.lock().unwrap().push(sender);
            return receiver;
        }
        if self.sleeping.lock().unwrap().contains(root) {
            let mut info = self.demo.drive_info(root).recv_blocking().unwrap().unwrap();
            info.format = None;
            for disk in &mut info.disks {
                *disk = fm_core::drive::PhysicalDisk {
                    number: disk.number,
                    asleep: true,
                    ..Default::default()
                };
            }
            let (sender, receiver) = async_channel::unbounded();
            sender.try_send(Ok(info)).unwrap();
            return receiver;
        }
        self.demo.drive_info(root)
    }
    fn drive_health(&self, disks: Vec<u32>) -> Reply<Vec<Health>> {
        self.health_asked.lock().unwrap().push(disks.clone());
        if self.hold_health.load(std::sync::atomic::Ordering::Relaxed) {
            let (sender, receiver) = async_channel::unbounded();
            self.held_health.lock().unwrap().push(sender);
            return receiver;
        }
        self.demo.drive_health(disks)
    }
    /// `Z:` 與 `Y:` 都對應到同一個共用。
    fn mapped_target(&self, root: &Path) -> Option<PathBuf> {
        let mapped = [r"Z:\", r"Y:\"].iter().any(|d| root == Path::new(d));
        mapped.then(|| PathBuf::from(r"\\nas\share"))
    }
    fn disconnect(&self, root: &Path, force: bool) -> Reply<()> {
        self.disconnects
            .lock()
            .unwrap()
            .push((root.to_owned(), force));
        if self.broken_share.load(Ordering::SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            let _ = sender.try_send(Err(FmError {
                kind: ErrorKind::Other,
                message: "網路壞了".into(),
                code: Some(1),
            }));
            return receiver;
        }
        if self.busy_share.load(Ordering::SeqCst) {
            if !force {
                let (sender, receiver) = async_channel::unbounded();
                let _ = sender.try_send(Err(FmError {
                    kind: ErrorKind::InUse,
                    message: "還有檔案開著".into(),
                    code: Some(2401),
                }));
                return receiver;
            }
            self.busy_share.store(false, Ordering::SeqCst);
        }
        self.demo.disconnect(root, force)
    }

    fn eject_drive(&self, root: &Path) -> Reply<()> {
        self.demo.eject_drive(root)
    }
    fn drive_changes(&self) -> Receiver<u32> {
        let (sender, receiver) = async_channel::unbounded();
        *self.drives.lock().unwrap() = Some(sender);
        receiver
    }
    fn places(&self, reread: u32) -> Reply<Vec<Place>> {
        self.rereads.lock().unwrap().push(reread);
        let mut places = self.demo.places(reread).try_recv().unwrap().unwrap();
        if self.no_network.load(Ordering::SeqCst) {
            places.retain(|p| p.kind != PlaceKind::Network);
        }
        if self.pulled_drive.load(Ordering::SeqCst) {
            places.retain(|p| p.location != Location::Folder(r"D:\".into()));
        }
        if self.real_disc.load(Ordering::SeqCst) {
            for place in places.iter_mut().filter(|p| p.kind == PlaceKind::Disc) {
                place.kind = PlaceKind::Drive;
            }
        }
        let gone = |root: &str| {
            let done = self.disconnects.lock().unwrap();
            !self.busy_share.load(Ordering::SeqCst) && done.iter().any(|d| d.0 == Path::new(root))
        };
        if self.unmapped_share.load(Ordering::SeqCst) && !gone(side::SHARE) {
            places.push(Place {
                display: "home (\\\\nas)".into(),
                location: Location::Folder(side::SHARE.into()),
                kind: PlaceKind::Network,
            });
        }
        let (sender, receiver) = async_channel::unbounded();
        self.places_asked.fetch_add(1, Ordering::SeqCst);
        if self.hold_places.load(Ordering::SeqCst) {
            self.held_places.lock().unwrap().push((sender, places));
        } else {
            let _ = sender.try_send(Ok(places));
        }
        receiver
    }
}

struct App {
    main: Entity<Main>,
    fake: Arc<Fake>,
    ops: Arc<files::FakeOps>,
    cx: VisualTestContext,
}

fn fake() -> Fake {
    Fake {
        demo: DemoBackend::instant(),
        ..Fake::default()
    }
}

fn open_with(cx: &mut TestAppContext, start: Option<&str>, config: Option<PathBuf>) -> App {
    open_fake(cx, fake(), start, config)
}

fn open_fake(
    cx: &mut TestAppContext,
    fake: Fake,
    start: Option<&str>,
    config: Option<PathBuf>,
) -> App {
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    open_app(cx, fake, ops, true, start, config)
}

fn open_app(
    cx: &mut TestAppContext,
    fake: Fake,
    ops: Arc<files::FakeOps>,
    can_change: bool,
    start: Option<&str>,
    config: Option<PathBuf>,
) -> App {
    open_tuned(cx, fake, ops, can_change, start, config, |_, _| {})
}

/// `tune` 用來接上搜尋、大小、AI、下載的假後端。
fn open_tuned(
    cx: &mut TestAppContext,
    fake: Fake,
    ops: Arc<files::FakeOps>,
    can_change: bool,
    start: Option<&str>,
    config: Option<PathBuf>,
    tune: impl FnOnce(&Fake, &mut Options),
) -> App {
    let fake = Arc::new(fake);
    cx.update(fm_app::init);
    let mut options = Options {
        backend: fake.clone(),
        ops: can_change.then(|| ops.clone() as Arc<dyn fm_core::ops::FileOps>),
        exchange: None,
        search: None,
        sizes: None,
        remote: None,
        downloads: None,
        servers: None,
        archives: Some(Arc::new(fake.demo.archives())),
        discs: Some(Arc::new(fake.demo.discs())),
        config_dir: config,
        start: start.map(|path| Location::Folder(path.into())),
        theme: ThemeChoice::Light,
        bench: false,
        shell: None,
        shell_menu: None,
        tools: None,
        secondary: false,
    };
    tune(&fake, &mut options);
    let mut main = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|cx| Main::new(options, window, cx));
        main = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let cx = VisualTestContext::from_window(window.into(), cx);
    let mut app = App {
        main: main.unwrap(),
        fake,
        ops,
        cx,
    };
    // 視窗要在前面，輸入框才收得到「失去焦點」。
    app.cx.update(|window, _| window.activate_window());
    app.settle();
    app
}

/// 一般的假後端，加上 `tune` 接上的東西。
fn open_extra(
    cx: &mut TestAppContext,
    start: &str,
    config: Option<PathBuf>,
    tune: impl FnOnce(&DemoBackend, &mut Options),
) -> App {
    let fake = fake();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    open_tuned(cx, fake, ops, true, Some(start), config, |fake, options| {
        tune(&fake.demo, options)
    })
}

fn open(cx: &mut TestAppContext, start: &str) -> App {
    open_with(cx, Some(start), None)
}

impl App {
    fn settle(&mut self) {
        self.cx.run_until_parked();
        // 量到清單大小後要再畫一次。
        self.cx.update(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn read<R>(&mut self, read: impl FnOnce(&Main) -> R) -> R {
        self.main.read_with(&self.cx, |main, _| read(main))
    }

    fn names(&mut self) -> Vec<String> {
        self.read(|m| {
            let listing = &m.ws.pane().listing;
            (0..listing.len())
                .map(|row| listing.entry(row).unwrap().display.to_string())
                .collect()
        })
    }

    fn row(&mut self, name: &str) -> usize {
        self.names()
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("清單裡沒有 {name}"))
    }

    fn selected(&mut self) -> usize {
        self.read(|m| m.ws.pane().listing.selected_count())
    }

    fn location(&mut self) -> String {
        self.read(|m| fm_core::path::text_of(&m.ws.pane().location))
    }

    fn filter_text(&mut self) -> String {
        self.main
            .read_with(&self.cx, |m, cx| m.filter.read(cx).value().to_string())
    }

    fn click(&mut self, id: &str) {
        let id = id.to_owned();
        self.cx.update(|window, cx| window.click(id, cx));
        self.settle();
    }

    fn click_with(&mut self, id: &str, options: ClickOptions) {
        let id = id.to_owned();
        self.cx
            .update(|window, cx| window.click_with_options(id, options, cx));
        self.settle();
    }

    fn center(&mut self, name: &str) -> Point<Pixels> {
        let row = self.row(name);
        let pane = self.read(|m| m.ws.tab().active);
        let id = format!("item-{pane}-{row}");
        self.cx
            .update(|window, _| window.find(id).bounds().center())
    }

    /// 直接送滑鼠事件，不先重畫：點到的是「目前畫面上」的那一列。
    fn press(&mut self, at: Point<Pixels>, button: MouseButton, count: usize) {
        self.cx.update(|window, cx| {
            let down = MouseDownEvent {
                button,
                position: at,
                modifiers: Modifiers::default(),
                click_count: count,
                first_mouse: false,
            };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent {
                button,
                position: at,
                modifiers: Modifiers::default(),
                click_count: count,
            };
            window.dispatch_event(up.to_platform_input(), cx);
        });
        self.settle();
    }

    /// 改清單但不重畫，畫面停在舊的順序。
    fn change_behind_the_screen(&mut self, change: impl FnOnce(&mut Listing)) {
        self.main
            .update(&mut self.cx, |m, _| change(&mut m.ws.pane_mut().listing));
    }

    fn selected_names(&mut self) -> Vec<String> {
        self.read(|m| {
            let paths = m.ws.pane().listing.selected_paths();
            paths
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        })
    }

    fn listed(&self) -> usize {
        self.fake.demo.listed.lock().unwrap().len()
    }

    fn notice(&mut self) -> String {
        self.read(|m| m.notice.clone().unwrap_or_default().to_string())
    }

    fn submit(&mut self, path: &str) {
        self.keys("ctrl-l");
        self.type_text(path);
        self.keys("enter");
    }

    fn scroll_offset(&mut self) -> (f32, f32) {
        self.read(|m| {
            let ui = &m.panes[&m.active_id()];
            let offset = -f32::from(ui.scroll.0.borrow().base_handle.offset().y);
            (offset, f32::from(ui.size.height))
        })
    }

    fn assert_cursor_on_screen(&mut self) {
        let (offset, height) = self.scroll_offset();
        let row = self.read(|m| m.ws.pane().listing.cursor_row()).unwrap() as f32;
        let top = row * ROW_HEIGHT;
        assert!(
            top + ROW_HEIGHT > offset && top < offset + height,
            "游標第 {row} 列不在畫面上（{offset}..{}）",
            offset + height
        );
    }

    fn top_name(&mut self) -> String {
        let (offset, _) = self.scroll_offset();
        let row = (offset / ROW_HEIGHT) as usize;
        self.names()[row].clone()
    }

    fn click_item(&mut self, name: &str, options: ClickOptions) {
        let row = self.row(name);
        let pane = self.read(|m| m.ws.tab().active);
        self.click_with(&format!("item-{pane}-{row}"), options);
    }
}

fn ctrl() -> ClickOptions {
    ClickOptions::new().with_modifiers(Modifiers::control())
}

fn shift() -> ClickOptions {
    ClickOptions::new().with_modifiers(Modifiers::shift())
}

#[gpui_kit::test]
fn keyboard_selection_and_cursor(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("down");
    assert_eq!(app.selected(), 1);
    app.keys("down shift-down shift-down");
    assert_eq!(app.selected(), 3);
    app.keys("end");
    assert_eq!(app.selected(), 1);
    let count = app.names().len();
    assert_eq!(
        app.read(|m| m.ws.pane().listing.cursor_row()),
        Some(count - 1)
    );
    app.keys("home ctrl-a");
    assert_eq!(app.selected(), count);
    app.keys("escape");
    assert_eq!(app.selected(), 0);
}

#[gpui_kit::test]
fn mouse_selection_open_and_blank(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("Cargo.lock", ClickOptions::new());
    app.click_item("README.md", ctrl());
    assert_eq!(app.selected(), 2);
    app.click_item("Cargo.lock", ClickOptions::new());
    app.click_item("main.rs", shift());
    assert!(app.selected() >= 2);
    // 清單下方的空白處。
    app.cx.update(|window, cx| {
        let bounds = window.find(("pane", 0usize)).bounds();
        let at = bounds.bottom_left() + gpui_kit::point(gpui_kit::px(60.), gpui_kit::px(-6.));
        window.drag(at, at, cx);
    });
    app.settle();
    assert_eq!(app.selected(), 0);
    app.click_item("README.md", ClickOptions::new().with_count(2));
    assert_eq!(
        *app.fake.demo.opened.lock().unwrap(),
        [Path::new(PROJECT).join("README.md")]
    );
    app.click_item("spec", ClickOptions::new().with_count(2));
    assert_eq!(app.location(), r"D:\專案\網站\spec");
}

#[gpui_kit::test]
fn escape_closes_preview_before_clearing_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    app.keys("space");
    assert!(app.read(|m| m.preview_open));
    app.keys("escape");
    assert!(!app.read(|m| m.preview_open));
    assert_eq!(app.selected(), 1);
    app.keys("escape");
    assert_eq!(app.selected(), 0);
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn preview_follows_cursor_and_markdown_has_no_targets(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    app.keys("space");
    let dump = app.read(|m| match &m.preview.as_ref().unwrap().body {
        PreviewBody::Markdown(blocks) => {
            assert!(blocks.iter().any(|b| matches!(b, Block::Heading(1, _))));
            format!("{blocks:?}")
        }
        _ => panic!("README.md 應該排成 Markdown"),
    });
    assert!(!dump.contains("server"), "{dump}");
    assert!(!dump.contains("example.invalid"), "{dump}");
    // 上下鍵換檔，預覽跟著換；再按空白鍵關閉。
    let before = app.read(|m| m.preview.as_ref().unwrap().path.clone());
    app.keys("down");
    let after = app.read(|m| m.preview.as_ref().unwrap().path.clone());
    assert_ne!(before, after);
    app.keys("space");
    assert!(!app.read(|m| m.preview_open));
}

#[gpui_kit::test]
fn cloud_only_file_is_never_read(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("雲端文件.docx", ClickOptions::new());
    app.keys("space");
    assert!(app.read(|m| matches!(
        &m.preview.as_ref().unwrap().body,
        PreviewBody::Info(text) if text.contains("雲端")
    )));
}

#[gpui_kit::test]
fn backspace_goes_up_and_reselects_the_folder(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("backspace");
    assert_eq!(app.location(), r"D:\專案");
    let cursor = app.read(|m| {
        m.ws.pane()
            .listing
            .cursor_entry()
            .unwrap()
            .display
            .to_string()
    });
    assert_eq!(cursor, "網站");
    app.keys("alt-left");
    assert_eq!(app.location(), PROJECT);
    app.keys("alt-right alt-up");
    assert_eq!(app.location(), r"D:\");
    app.keys("alt-up");
    assert_eq!(app.location(), "本機");
}

#[gpui_kit::test]
fn filter_box_keeps_its_own_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-f");
    app.type_text("cargo lock");
    assert_eq!(app.names(), ["Cargo.lock"]);
    // 在輸入框裡，Backspace 是刪字，空白鍵不開預覽。
    app.keys("backspace");
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.filter_text(), "cargo loc");
    app.keys("space");
    assert!(!app.read(|m| m.preview_open));
    app.keys("escape");
    assert_eq!(app.filter_text(), "");
    assert!(app.names().len() > 10);
    app.keys("down");
    assert_eq!(app.selected(), 1);
}

#[gpui_kit::test]
fn leaving_the_folder_clears_the_filter(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-f");
    app.type_text("spec");
    app.keys("enter enter");
    assert_eq!(app.location(), r"D:\專案\網站\spec");
    assert_eq!(app.filter_text(), "");
}

/// 遠端桌面可能把原始按鍵送進來：組字中一律不理。
#[gpui_kit::test]
fn composing_ignores_enter_escape_and_shortcuts(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-f");
    app.type_text("cargo");
    let filter = app.read(|m| m.filter.clone());
    filter.update_in(&mut app.cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, "ㄓ", None, window, cx);
    });
    app.settle();
    let rows = app.names();
    app.keys("escape enter down f5 ctrl-l f9");
    assert!(filter.read_with(&app.cx, |input, _| input.is_composing()));
    assert_eq!(app.filter_text(), "cargoㄓ");
    assert_eq!(app.names(), rows);
    assert!(!app.read(|m| m.address_editing || m.ws.tab().dual));
    let focused = app
        .cx
        .update(|window, cx| filter.read(cx).focus_handle(cx).is_focused(window));
    assert!(focused, "焦點還在過濾框");
    // 對照：選字完成後，同一個 Esc 就有作用。
    filter.update_in(&mut app.cx, |input, window, cx| {
        input.replace_text_in_range(None, "中", window, cx);
    });
    app.settle();
    app.keys("escape");
    assert_eq!(app.filter_text(), "");
}

#[gpui_kit::test]
fn composing_in_address_bar_does_not_submit_or_cancel(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-l");
    let address = app.read(|m| m.address.clone());
    address.update_in(&mut app.cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, r"D:\相片", None, window, cx);
    });
    app.settle();
    app.keys("enter escape");
    assert!(app.read(|m| m.address_editing));
    assert_eq!(app.location(), PROJECT);
    address.update_in(&mut app.cx, |input, window, cx| {
        input.unmark_text(window, cx);
    });
    app.settle();
    app.keys("enter");
    assert_eq!(app.location(), r"D:\相片");
}

#[gpui_kit::test]
fn address_bar_opens_paths_and_stays_put_when_missing(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let enter = |app: &mut App, path: &str| {
        app.keys("ctrl-l");
        app.type_text(path);
        app.keys("enter");
    };
    enter(&mut app, r"D:\沒有這個資料夾");
    assert_eq!(app.location(), PROJECT);
    assert!(app.read(|m| m.notice.as_ref().unwrap().contains("開不了")));
    enter(&mut app, r#""D:\相片""#);
    assert_eq!(app.location(), r"D:\相片");
    enter(&mut app, r"\\nas");
    assert_eq!(app.names(), ["backup", "home"]);
    enter(&mut app, r"\\offline");
    assert_eq!(app.location(), r"\\offline");
    assert!(app.read(|m| matches!(
        &m.ws.pane().state,
        LoadState::Failed(e) if e.kind == ErrorKind::Unreachable
    )));
    let before = app.listed();
    app.cx
        .update(|window, cx| window.click(("retry", 0usize), cx));
    app.settle();
    assert_eq!(app.listed(), before + 1, "重試要重新列一次");
    assert_eq!(app.location(), r"\\offline");
}

#[gpui_kit::test]
fn partial_and_denied_folders_say_so(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\沒有權限");
    assert!(app.read(|m| matches!(
        &m.ws.pane().state,
        LoadState::Failed(e) if e.kind == ErrorKind::AccessDenied
    )));
    app.keys("ctrl-l");
    app.type_text(r"D:\讀到一半失敗");
    app.keys("enter");
    assert!(app.read(|m| m.ws.pane().is_partial()));
    assert!(app.read(|m| m.status_text().contains("清單不完整")));
}

#[gpui_kit::test]
fn tabs_keep_their_own_state(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-t");
    assert_eq!(
        app.read(|m| (m.ws.tabs().len(), m.ws.active_index())),
        (2, 1)
    );
    app.keys("backspace ctrl-tab");
    assert_eq!(app.location(), PROJECT);
    app.keys("ctrl-shift-tab");
    assert_eq!(app.location(), r"D:\專案");
    app.keys("ctrl-w");
    assert_eq!(app.location(), PROJECT);
    app.keys("ctrl-w");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 1);
    assert_eq!(app.location(), "本機");
    app.click("new-tab");
    app.cx
        .update(|window, cx| window.click(("close-tab", 1usize), cx));
    app.settle();
    assert_eq!(app.read(|m| m.ws.tabs().len()), 1);
}

#[gpui_kit::test]
fn ctrl_enter_opens_a_folder_in_a_new_tab(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("spec", ClickOptions::new());
    app.keys("ctrl-enter");
    assert_eq!(
        app.read(|m| (m.ws.tabs().len(), m.ws.active_index())),
        (2, 0)
    );
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn dual_panes_act_independently(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("f9");
    assert!(app.read(|m| m.ws.tab().dual));
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    assert_eq!(app.read(|m| m.ws.tab().active), 1);
    app.keys("alt-up");
    assert_eq!(app.location(), r"D:\專案");
    let left = app.read(|m| fm_core::path::text_of(&m.ws.tab().panes[0].location));
    assert_eq!(left, PROJECT);
    app.keys("f9");
    assert!(!app.read(|m| m.ws.tab().dual));
    assert_eq!(app.location(), r"D:\專案");
}

#[gpui_kit::test]
fn hidden_files_toggle(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    assert!(!app.names().contains(&".env".to_owned()));
    app.keys("ctrl-h");
    assert!(app.names().contains(&".env".to_owned()));
    app.keys("ctrl-h");
    assert!(!app.names().contains(&".env".to_owned()));
}

#[gpui_kit::test]
fn header_click_sorts(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let first = app.names();
    app.cx
        .update(|window, cx| window.click(("sort", 0usize), cx));
    app.settle();
    let descending = app.names();
    assert_ne!(first, descending);
    // 資料夾仍然在前。
    assert_eq!(descending[0], "tools");
}

#[gpui_kit::test]
fn outside_change_reloads_and_keeps_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("main.rs", ClickOptions::new());
    let before = app.fake.demo.listed.lock().unwrap().len();
    app.fake.demo.touch(Path::new(PROJECT));
    app.settle();
    assert_eq!(app.fake.demo.listed.lock().unwrap().len(), before + 1);
    assert_eq!(app.selected(), 1);
    let cursor = app.read(|m| {
        m.ws.pane()
            .listing
            .cursor_entry()
            .unwrap()
            .display
            .to_string()
    });
    assert_eq!(cursor, "main.rs");
}

#[gpui_kit::test]
fn copy_path_puts_full_paths_on_the_clipboard(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.click_item("README.md", ClickOptions::new());
    app.keys("ctrl-shift-c");
    let text = app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(text.as_deref(), Some(r"D:\專案\網站\README.md"));
}

#[gpui_kit::test]
fn compact_view_uses_dense_rows(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\專案\網站");
    app.click("view-compact");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Compact);
    app.click_item("README.md", ClickOptions::new());
    assert_eq!(app.read(|m| m.ws.pane().listing.selected_count()), 1);
    app.click("view-details");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Details);
}

#[gpui_kit::test]
fn thumbnails_only_for_visible_and_cancelled_on_scroll(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\相片");
    app.click("view-thumbs");
    assert_eq!(app.read(|m| m.ws.pane().view), ViewMode::Thumbnails);
    let first = app.fake.live_thumbs();
    assert!(!first.is_empty() && first.len() < 200, "{}", first.len());
    app.keys("end");
    // 再畫兩次：上一次畫面沒要的請求在下一次畫面取消。
    app.settle();
    app.settle();
    let last = app.fake.live_thumbs();
    let top = Path::new(r"D:\相片").join("IMG_0012.jpg");
    assert!(first.contains(&top));
    assert!(!last.contains(&top), "捲走的縮圖要取消");
    assert!(last.contains(&Path::new(r"D:\相片").join("IMG_0240.jpg")));
}

#[gpui_kit::test]
fn hundred_thousand_rows_filter_and_scroll(cx: &mut TestAppContext) {
    let mut app = open(cx, r"D:\大量資料");
    assert_eq!(app.read(|m| m.ws.pane().listing.len()), 100_000);
    app.keys("end");
    assert_eq!(app.read(|m| m.ws.pane().listing.cursor_row()), Some(99_999));
    app.keys("ctrl-f");
    app.type_text("_09999");
    assert_eq!(app.read(|m| m.ws.pane().listing.len()), 10);
}

#[gpui_kit::test]
fn settings_are_saved_and_restored(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-settings-{}", std::process::id()));
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.keys("f9 ctrl-t");
    app.click("pin");
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    app.settle();
    let (settings, message) = Store::new(&folder).load().unwrap();
    assert_eq!(message, None);
    assert_eq!(settings.tabs.len(), 2);
    assert!(settings.tabs[0].dual);
    assert_eq!(settings.pins.len(), 1);
    // 重開：分頁與釘選都在。
    let mut again = open_with(cx, None, Some(folder));
    assert_eq!(
        again.read(|m| (m.ws.tabs().len(), m.settings.pins.len())),
        (2, 1)
    );
    assert_eq!(again.location(), PROJECT);
    again.keys("backspace");
    assert_eq!(again.location(), r"D:\專案");
    again.click("pin-0");
    assert_eq!(again.location(), PROJECT);
}

#[gpui_kit::test]
fn a_click_hits_the_item_on_screen_even_if_the_list_moved(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let descending = Sort {
        column: SortColumn::Name,
        descending: true,
    };
    let at = app.center("Cargo.lock");
    app.change_behind_the_screen(|l| l.set_sort(descending));
    app.press(at, MouseButton::Left, 1);
    assert_eq!(app.selected_names(), ["Cargo.lock"]);

    let at = app.center("main.rs");
    app.change_behind_the_screen(|l| l.set_sort(Sort::default()));
    app.press(at, MouseButton::Right, 1);
    assert_eq!(app.selected_names(), ["main.rs"]);
    // 右鍵會打開選單；收起來再繼續。
    app.keys("escape");

    let at = app.center("spec");
    app.change_behind_the_screen(|l| l.set_sort(descending));
    app.press(at, MouseButton::Middle, 1);
    let opened = app.read(|m| m.ws.tabs()[1].pane().location.clone());
    assert_eq!(opened, Location::Folder(Path::new(PROJECT).join("spec")));

    // 按到的項目已經不在清單裡：什麼都不做。
    let at = app.center("README.md");
    app.change_behind_the_screen(|l| l.set_filter("main"));
    app.press(at, MouseButton::Left, 1);
    assert_eq!(app.selected_names(), ["main.rs"]);
}

#[gpui_kit::test]
fn a_double_click_needs_the_same_item_twice(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let at = app.center("Cargo.lock");
    app.press(at, MouseButton::Left, 1);
    app.main.update(&mut app.cx, |m, cx| {
        let listing = &mut m.ws.pane_mut().listing;
        listing.set_sort(listing.sort().clicked(SortColumn::Name));
        cx.notify();
    });
    app.settle();
    app.press(at, MouseButton::Left, 2);
    assert_ne!(app.selected_names(), ["Cargo.lock"], "同一個位置換人了");
    assert!(app.fake.demo.opened.lock().unwrap().is_empty());
    assert_eq!(app.location(), PROJECT);
}

#[gpui_kit::test]
fn a_late_batch_keeps_what_the_user_selected(cx: &mut TestAppContext) {
    let fake = fake();
    fake.hold.lock().unwrap().insert(r"D:\專案".into());
    let (child, others): (Vec<Entry>, Vec<Entry>) = fake
        .entries(r"D:\專案")
        .into_iter()
        .partition(|e| e.name == "網站");
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.keys("backspace");
    let sender = app.fake.sender();
    sender.try_send(ListEvent::Batch(others)).unwrap();
    app.settle();
    app.keys("down");
    let chosen = app.selected_names();
    assert_eq!(chosen.len(), 1);
    sender.try_send(ListEvent::Batch(child)).unwrap();
    sender.try_send(ListEvent::Done).unwrap();
    app.settle();
    assert_eq!(app.selected_names(), chosen);
}

#[gpui_kit::test]
fn watching_resumes_after_a_successful_retry(cx: &mut TestAppContext) {
    let spec = Path::new(PROJECT).join("spec");
    let fake = fake();
    fake.fail_once.lock().unwrap().insert(spec.clone());
    fake.lose_watch.lock().unwrap().insert(spec.clone());
    let mut app = open_fake(cx, fake, spec.to_str(), None);
    assert!(app.read(|m| matches!(m.ws.pane().state, LoadState::Failed(_))));
    app.cx
        .update(|window, cx| window.click(("retry", 0usize), cx));
    app.settle();
    assert!(app.read(|m| matches!(m.ws.pane().state, LoadState::Done)));
    let before = app.listed();
    app.fake.demo.touch(&spec);
    app.settle();
    assert_eq!(app.listed(), before + 1, "重試成功後要繼續自動更新");
}

#[gpui_kit::test]
fn overwritten_files_and_f5_fetch_thumbnail_and_preview_again(cx: &mut TestAppContext) {
    let photos = Path::new(r"D:\相片");
    let file = photos.join("IMG_0001.jpg");
    let fake = fake();
    fake.answer_thumbs.store(true, Ordering::SeqCst);
    let mut app = open_fake(cx, fake, photos.to_str(), None);
    app.click("view-thumbs");
    app.click_item("IMG_0001.jpg", ClickOptions::new());
    app.keys("space");
    let counts = |app: &App| (app.fake.thumbs_of(&file), app.fake.previews_of(&file));
    assert_eq!(counts(&app), (1, 1));

    let target = file.clone();
    *app.fake.tweak.lock().unwrap() = Some(Box::new(move |entry| {
        if entry.location == target {
            entry.size = Some(7);
        }
    }));
    app.fake.demo.touch(photos);
    app.settle();
    app.settle();
    assert_eq!(counts(&app), (2, 2), "被覆寫後要重新取");

    app.keys("f5");
    app.settle();
    assert_eq!(counts(&app), (3, 3), "F5 全部重取");
}

#[gpui_kit::test]
fn hidden_panes_relist_only_when_shown(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.keys("ctrl-t backspace");
    let before = app.listed();
    app.fake.demo.touch(Path::new(PROJECT));
    app.settle();
    assert_eq!(app.listed(), before, "背景分頁不重列");
    app.keys("ctrl-shift-tab");
    assert_eq!(app.listed(), before + 1);

    // 收起來的另一欄也一樣。
    app.keys("f9");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.keys("alt-up");
    app.cx
        .update(|window, cx| window.click(("pane", 0usize), cx));
    app.settle();
    app.keys("f9");
    let before = app.listed();
    app.fake.demo.touch(Path::new(r"D:\專案"));
    app.settle();
    assert_eq!(app.listed(), before);
    app.keys("f9");
    assert_eq!(app.listed(), before + 1);
}

#[gpui_kit::test]
fn a_denied_folder_does_not_also_claim_it_vanished(cx: &mut TestAppContext) {
    let fake = fake();
    fake.lose_watch
        .lock()
        .unwrap()
        .insert(r"D:\沒有權限".into());
    fake.lose_watch.lock().unwrap().insert(r"D:\相片".into());
    let mut app = open_fake(cx, fake, Some(r"D:\沒有權限"), None);
    assert_eq!(app.notice(), "");
    // 對照：列得出來的資料夾監看中斷，仍然要講。
    app.submit(r"D:\相片");
    assert!(app.notice().contains("看不到"), "{}", app.notice());
}

#[gpui_kit::test]
fn waiting_on_a_slow_path_stays_put(cx: &mut TestAppContext) {
    let fake = fake();
    fake.hold.lock().unwrap().insert(r"D:\慢".into());
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.submit(r"D:\慢");
    app.fake.sender().try_send(ListEvent::Slow).unwrap();
    app.settle();
    assert_eq!(app.location(), PROJECT);
    assert!(app.notice().contains("等待回應"));
    app.fake
        .sender()
        .try_send(ListEvent::Failed(FmError {
            kind: ErrorKind::NotFound,
            message: "找不到".into(),
            code: None,
        }))
        .unwrap();
    app.settle();
    assert_eq!(app.location(), PROJECT);
    assert!(app.notice().contains("開不了"));
}

#[gpui_kit::test]
fn a_late_path_does_not_disturb_editing(cx: &mut TestAppContext) {
    let fake = fake();
    fake.hold.lock().unwrap().insert(r"D:\慢".into());
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    let answer = |app: &mut App| {
        let _ = app.fake.sender().try_send(ListEvent::Done);
        app.settle();
    };

    // 之後又輸入了目前的路徑：舊的那次不算了。
    app.submit(r"D:\慢");
    app.submit(PROJECT);
    answer(&mut app);
    assert_eq!(app.location(), PROJECT);

    // 左欄在等，使用者到右欄打路徑。
    app.keys("f9");
    app.submit(r"D:\慢");
    app.cx
        .update(|window, cx| window.click(("pane", 1usize), cx));
    app.settle();
    app.keys("ctrl-l");
    answer(&mut app);
    assert!(app.read(|m| m.address_editing), "右欄的編輯框不能被關掉");
    assert_eq!(app.read(|m| m.ws.tab().active), 1);
    assert_eq!(app.location(), PROJECT);
    let left = app.read(|m| m.ws.tab().panes[0].location.clone());
    assert_eq!(left, Location::Folder(r"D:\慢".into()));
}

#[gpui_kit::test]
fn reordering_keeps_the_cursor_or_top_item_on_screen(cx: &mut TestAppContext) {
    let photos = Path::new(r"D:\相片");
    let fake = fake();
    *fake.tweak.lock().unwrap() = Some(Box::new(|entry| {
        let name = entry.name.to_string_lossy();
        entry.flags.hidden = name.starts_with("IMG_00");
    }));
    let mut app = open_fake(cx, fake, photos.to_str(), None);
    let sort = |app: &mut App| {
        app.cx
            .update(|window, cx| window.click(("sort", 0usize), cx));
        app.settle();
    };

    // 游標在畫面上：排序後跟著它。
    app.keys("down down down down down down");
    sort(&mut app);
    app.assert_cursor_on_screen();
    sort(&mut app);
    app.assert_cursor_on_screen();

    // 顯示隱藏檔：前面多出 99 個，游標仍看得到。
    app.keys("ctrl-h");
    app.assert_cursor_on_screen();
    app.keys("ctrl-h");
    app.assert_cursor_on_screen();

    // 沒有游標：最上面那一項留在最上面。第 54 列在下面每一步之後都還捲得到最上面。
    app.keys("escape");
    app.main.update(&mut app.cx, |m, cx| {
        let scroll = &m.panes[&m.active_id()].scroll;
        scroll.scroll_to_item_strict(54, ScrollStrategy::Top);
        cx.notify();
    });
    app.settle();
    let top = app.top_name();
    app.keys("ctrl-h");
    assert_eq!(app.top_name(), top);
    app.keys("ctrl-h");
    assert_eq!(app.top_name(), top);
    sort(&mut app);
    assert_eq!(app.top_name(), top);
    app.keys("ctrl-f");
    app.type_text("IMG_01");
    assert_eq!(app.top_name(), top);
}

/// 存檔 → 重開時算出來的位置，跟存的時候同一個地方、同一個螢幕。
#[gpui_kit::test]
fn the_window_position_goes_from_saving_to_restoring(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mut app = open_with(cx, Some(PROJECT), Some(folder.clone()));
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(900.), gpui_kit::px(600.)));
    let now = app
        .cx
        .update(|window, _| window.window_bounds().get_bounds());
    app.main
        .update_in(&mut app.cx, |m, w, cx| m.save_now(Some(w), cx));
    app.settle();
    let saved = fm_app::saved_window_size(&folder).unwrap();
    assert!(saved.at.is_some_and(|at| at.area.is_some()), "{saved:?}");
    let (restored, display) = app.cx.update(|_, cx| fm_app::bounds(Some(saved), cx));
    assert_eq!(restored.get_bounds(), now);
    let primary = app.cx.update(|_, cx| cx.primary_display().map(|d| d.id()));
    assert_eq!(display, primary);
}

#[gpui_kit::test]
fn a_broken_settings_file_is_reported_on_screen(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata")
        .join(format!("ui-broken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("settings.json"), b"{ not json").unwrap();
    // `run` 開視窗前先看大小，不可以把壞檔先收走。
    assert_eq!(fm_app::saved_window_size(&folder), None);
    let mut app = open_with(cx, Some(PROJECT), Some(folder));
    let warning = |app: &mut App| app.read(|m| m.warning.clone().unwrap_or_default().to_string());
    app.keys("ctrl-t backspace");
    assert!(warning(&mut app).contains("settings.broken-"));
    app.click("warning-ok");
    assert_eq!(warning(&mut app), "");
}

#[gpui_kit::test]
fn empty_network_section_says_how_to_fill_it(cx: &mut TestAppContext) {
    let fake = fake();
    fake.no_network.store(true, Ordering::SeqCst);
    let mut app = open_fake(cx, fake, Some(PROJECT), None);
    app.cx
        .update(|window, _| window.find("network-hint").bounds());
}

/// 路徑列放不下時收起前面的層級；畫出來的每一層都是完整的寬度。
#[gpui_kit::test]
fn a_narrow_path_bar_keeps_whole_names(cx: &mut TestAppContext) {
    let deep = r"D:\專案\網站\一個名字很長的資料夾\另一個也很長的資料夾\目前所在的資料夾";
    let mut app = open(cx, deep);
    let crumbs = |app: &mut App| -> Vec<Option<Pixels>> {
        app.cx.run_until_parked();
        app.cx.update(|window, _| {
            (0..7)
                .map(|i| {
                    let found = window.try_find(("crumb", i as usize));
                    found.map(|c| c.bounds().size.width)
                })
                .collect()
        })
    };
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(3000.), gpui_kit::px(700.)));
    let whole = crumbs(&mut app);
    assert!(whole.iter().all(Option::is_some), "{whole:?}");
    for width in [1100., 900., 700., 600., 560.] {
        app.cx
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
        let shown = crumbs(&mut app);
        assert_eq!(shown[6], whole[6], "寬 {width}");
        for (index, got) in shown.iter().enumerate() {
            assert!(
                got.is_none() || *got == whole[index],
                "寬 {width} 第 {index} 層"
            );
        }
    }
}
