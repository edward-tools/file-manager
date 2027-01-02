//! 檔案總管的 Windows 層：實作 `fm_core::api::Backend` 與 `fm_core::ops::FileOps`。
//!
//! 會改動使用者檔案的呼叫只在 `ops`（`tests/no_write_calls.rs` 會掃原始碼）。
#![cfg(windows)]

mod appearance;
mod archive_worker;
mod archives;
mod bitmap;
mod child;
mod com;
mod companion;
mod content;
mod custom;
mod devices;
mod disc;
mod disk;
mod downloads;
mod drive;
mod eject;
mod eject_card;
mod error;
mod far;
mod file_icon;
mod handoff;
mod hash;
mod holders;
mod html_preview;
mod icons;
mod index;
pub mod keep_out;
mod link;
mod link_target;
mod list;
mod locale;
mod media;
mod meta;
mod netdrive;
mod notify;
mod open;
mod ops;
mod path;
mod places;
mod preview;
mod preview_cleanup;
mod preview_session;
mod preview_worker;
mod quiet;
mod recycled;
mod remote;
mod reply;
mod sched;
mod seal;
mod servers;
mod shell;
mod shell_menu;
mod shell_new;
mod sizes;
mod system_dlls;
mod taken;
mod thumbnail;
mod under;
mod walk;
mod watch;

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fm_core::api::{
    Backend, Bitmap, DiskSpace, Document, DocumentRequest, IconKey, ListEvent, Location, NameNow,
    NewFileType, Place, Preview, Receiver, Reply, WatchEvent,
};
use fm_core::drive::{DriveInfo, Health};
use fm_core::search::{UnderEvent, UnderQuery};

pub use crate::appearance::{LookWatcher, SystemLook, system_look, watch_look};
pub use crate::archives::{WindowsArchives, unpacked};
#[doc(hidden)]
pub use crate::companion::{running as running_programs, usable as usable_task_manager};
pub use crate::disc::WindowsDiscs;
pub use crate::downloads::WindowsDownloads;
pub use crate::handoff::{Listener, forward, identity, listen, select_target};
pub use crate::index::WindowsSearch;
pub use crate::ops::{WindowsFileOps, no_replace_in};
#[doc(hidden)]
pub use crate::ops::{pretend_recycle_bin, stand_in_bin};
pub use crate::quiet::keep_windows_off_screen;
pub use crate::remote::WindowsRemote;
use crate::sched::{Priority, Scheduler};
pub use crate::servers::WindowsServers;
pub use crate::shell::WindowsShell;
#[doc(hidden)]
pub use crate::shell_menu::{Provider as MenuProvider, run_with as run_shell_menu_worker_with};
pub use crate::shell_menu::{WORKER_ARG as SHELL_MENU_WORKER_ARG, WindowsShellMenu};
pub use locale::{
    first_day_of_week, installed, installer_language, startup_language, windows_language,
};
pub use system_dlls::system_dlls_only;

/// `fm.exe --shell-menu-worker` 的本體：讀並執行其他程式的右鍵項目。
pub fn run_shell_menu_worker() -> i32 {
    shell_menu::worker::run()
}
pub use crate::sizes::WindowsSizes;

/// `fm.exe --archive-worker` 的本體：解壓、壓縮、列清單（見 `fm_archive::protocol`）。
pub fn run_archive_worker() -> i32 {
    fm_archive::worker::run()
}

/// `fm.exe --preview-worker` 的本體：PDF、Office、網頁的預覽（見 `fm_preview::protocol`）。
pub fn run_preview_worker() -> i32 {
    preview_worker::run()
}
pub use fm_preview::protocol::WORKER_ARG as PREVIEW_WORKER_ARG;

/// `fm.exe --search-worker` 的本體（搜尋檔案內容時讀 Office 檔）。
pub fn run_search_worker() -> i32 {
    preview_worker::search()
}
pub use fm_preview::protocol::SEARCH_ARG as SEARCH_WORKER_ARG;

/// 等多久算慢、網路位置等多久放棄。
#[derive(Clone, Copy)]
struct Timing {
    slow: Duration,
    network_timeout: Duration,
}

const TIMING: Timing = Timing {
    slow: Duration::from_secs(1),
    network_timeout: Duration::from_secs(20),
};

pub struct WindowsBackend {
    scheduler: Arc<Scheduler>,
    types: Arc<meta::TypeNames>,
    icons: icons::Icons,
    file_icons: file_icon::FileIcons,
    watchers: watch::Watchers,
    preview: preview_session::Setup,
}

impl WindowsBackend {
    pub fn new() -> Self {
        let scheduler = Arc::new(Scheduler::new(TIMING.network_timeout));
        Self {
            file_icons: file_icon::FileIcons::new(scheduler.clone(), TIMING.network_timeout),
            scheduler,
            types: Arc::new(meta::TypeNames::default()),
            icons: icons::Icons::start(),
            watchers: watch::Watchers::default(),
            preview: preview_session::Setup::default(),
        }
    }

    /// 網頁預覽的 WebView2 資料放在這個資料夾底下；沒給就只看得到原始碼。
    pub fn preview_data(mut self, dir: Option<std::path::PathBuf>) -> Self {
        // 上次沒清到的（當掉、被強制結束）這次清。
        if let Some(dir) = dir.clone() {
            std::thread::spawn(move || preview_session::clean(&dir));
        }
        self.preview.data_dir = dir;
        self
    }

    /// 測試用：指定預覽工作行程的執行檔（平常是自己）。
    #[doc(hidden)]
    pub fn preview_program(mut self, program: std::path::PathBuf) -> Self {
        self.preview.program = Some(program);
        self
    }

    /// 測試用：把每個檔案都當成在網路磁碟上。
    #[doc(hidden)]
    pub fn pretend_network_preview(mut self) -> Self {
        self.preview.pretend_network = true;
        self
    }

    /// 送一個讀檔工作到該路徑所屬的佇列；網路位置另有逾時（開始執行才計時）。
    fn file_job<T: Send + 'static>(
        &self,
        file: &Path,
        job: impl FnOnce(&sched::Key) -> Result<T, fm_core::api::FmError> + Send + 'static,
    ) -> Reply<T> {
        let key = path::server_key(file);
        let deadline = key.is_network().then_some(TIMING.network_timeout);
        let (once, receiver) = reply::channel();
        let job_key = key.clone();
        self.scheduler
            .submit_reply(&key, Priority::Low, once, deadline, move || job(&job_key));
        receiver
    }
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for WindowsBackend {
    fn list(&self, location: &Location) -> Receiver<ListEvent> {
        list::start(&self.scheduler, &self.types, location.clone(), TIMING)
    }

    fn watch(&self, folder: &Path) -> Receiver<WatchEvent> {
        let key = path::server_key(folder);
        let stuck = self.scheduler.is_stuck(&key);
        let folder = folder.to_path_buf();
        self.watchers
            .start(&key, stuck, move |events| watch::watch(&folder, events))
    }

    fn stat_names(&self, folder: &Path, names: Vec<OsString>) -> Reply<Vec<NameNow>> {
        let folder = folder.to_path_buf();
        let types = self.types.clone();
        self.file_job(&folder.clone(), move |_| {
            list::stat_names(&folder, names, &types)
        })
    }

    fn icon(&self, key: &IconKey, pixels: u32) -> Reply<Bitmap> {
        // 會碰磁碟的兩種走有逾時的背景佇列，結果不留在這一層。
        let pixels = pixels.clamp(8, 256);
        match key {
            IconKey::File { path, .. } => return self.file_icons.file(path.clone(), pixels),
            // 網路上的資料夾不問。
            IconKey::CustomFolder(folder) if path::server_key(folder).is_network() => {
                return reply::channel().1;
            }
            IconKey::CustomFolder(folder) => {
                return self.file_icons.folder(folder.clone(), pixels);
            }
            _ => {}
        }
        self.icons.get(key.clone(), pixels)
    }

    fn thumbnail(&self, file: &Path, pixels: u32) -> Reply<Bitmap> {
        let file = file.to_path_buf();
        self.file_job(&file.clone(), move |key| {
            thumbnail::load(&file, pixels, key.is_network())
        })
    }

    fn preview(&self, file: &Path, max_pixels: u32) -> Reply<Preview> {
        let file = file.to_path_buf();
        self.file_job(&file.clone(), move |_| preview::load(&file, max_pixels))
    }

    fn preview_bytes(
        &self,
        name: &Path,
        data: Vec<u8>,
        truncated: bool,
        max_pixels: u32,
    ) -> Reply<Preview> {
        let name = name.to_path_buf();
        // 只在記憶體裡解碼：排在本機的那一組執行緒。
        self.file_job(Path::new(r"C:\"), move |_| {
            preview::load_data(&name, &data, truncated, max_pixels)
        })
    }

    fn document(&self, file: &Path, request: DocumentRequest) -> Reply<Document> {
        match fm_core::preview::rich_kind(file) {
            Some(kind) => preview_session::start(&self.preview, file, kind, request),
            None => async_channel::bounded(1).1,
        }
    }

    fn close_document(&self) {
        self.preview.forget();
    }

    fn shutdown(&self) {
        self.preview.shutdown();
    }

    fn open(&self, file: &Path) -> Reply<()> {
        open::start(file.to_path_buf())
    }

    fn open_text(&self, file: &Path) -> Reply<()> {
        open::notepad(file.to_path_buf())
    }

    fn open_at(&self, page: &Path, section: &str) -> Reply<()> {
        // 寫不了暫存檔：至少打開說明本身（要看的那一段就在最前面）。
        let jump = ops::jump_page(&std::env::temp_dir(), page, section);
        open::start(jump.unwrap_or_else(|_| page.to_path_buf()))
    }

    fn shortcut_target(&self, file: &Path) -> Reply<Option<(std::path::PathBuf, Option<bool>)>> {
        link_target::target(file.to_path_buf())
    }

    fn shortcut_find(&self, file: &Path) -> Reply<Option<(std::path::PathBuf, bool)>> {
        link_target::find(file.to_path_buf())
    }

    fn search_under(&self, query: UnderQuery) -> Receiver<UnderEvent> {
        under::start(self.types.clone(), query, self.preview.program.clone())
    }

    fn media(
        &self,
        files: Vec<std::path::PathBuf>,
    ) -> async_channel::Receiver<(std::path::PathBuf, fm_core::columns::Media)> {
        media::start(files)
    }

    fn taken_times(&self, files: Vec<std::path::PathBuf>) -> Reply<Vec<Option<String>>> {
        taken::start(files)
    }

    fn connect_drive(&self) -> Reply<bool> {
        netdrive::connect()
    }

    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        seal::protect(plain)
    }

    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        seal::unprotect(sealed)
    }

    fn eject_drive(&self, root: &Path) -> Reply<()> {
        eject::start(root)
    }

    fn drive_group(&self, root: &Path) -> Reply<Vec<std::path::PathBuf>> {
        eject::drive_group(root)
    }

    fn new_file_types(&self) -> Reply<Vec<NewFileType>> {
        shell_new::start()
    }

    fn places(&self, reread: u32) -> Reply<Vec<Place>> {
        places::start(reread)
    }

    fn disk_space(&self, root: &Path) -> Reply<DiskSpace> {
        disk::start(root.to_path_buf())
    }

    fn drive_info(&self, root: &Path) -> Reply<DriveInfo> {
        drive::start(root.to_path_buf())
    }

    fn drive_health(&self, disks: Vec<u32>) -> Reply<Vec<Health>> {
        drive::health(disks)
    }

    fn drive_changes(&self) -> Receiver<u32> {
        devices::watch()
    }

    fn mapped_target(&self, root: &Path) -> Option<std::path::PathBuf> {
        match root.as_os_str().as_encoded_bytes() {
            [letter, b':', ..] => path::mapped_target(*letter).map(Into::into),
            _ => None,
        }
    }

    fn disconnect(&self, root: &Path, force: bool) -> Reply<()> {
        netdrive::disconnect(root.to_path_buf(), force)
    }
}
