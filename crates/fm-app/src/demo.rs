//! 假的 `Backend`：全部在記憶體裡，給 `--demo` 與測試用。
//!
//! `\\offline` 連不上、`\\slow-nas` 每次都慢、`D:\大量資料` 有十萬列。
//! `D:\動作測試` 裡的檔名會讓假的檔案操作（`ops`）出各種狀況。

mod archive;
mod edits;
mod ops;
mod plan;
mod search;
mod servers;
mod services;
mod shell;
mod shell_menu;
mod tools;
mod under;
mod words;
mod world;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::api::*;
use fm_core::columns::{Media, MediaKind, media_kind};
use fm_core::drive::{Bus, DriveInfo, Health, PhysicalDisk};
use fm_core::markdown;
use fm_core::preview::{RichKind, extension, rich_kind};
use fm_core::search::{UnderEvent, UnderQuery};

pub use archive::{DEMO_ARCHIVES, DEMO_PASSWORD, DemoArchives, DemoDiscs};
pub use edits::DemoEdits;
pub use ops::DemoOps;
pub use search::{DemoSearch, DemoSizes};
pub use servers::DemoServers;
pub use services::{DemoDownloads, DemoRemote};
pub use shell::{DEMO_DIGEST, DemoShell, ShellCall};
pub use shell_menu::{DemoShellMenu, EntriesSender, MenuCall, demo_entries};
pub use tools::{DEMO_TOOLS, DemoTools};
use words::d;
use world::{World, demo_id};

pub const HUGE_COUNT: usize = 100_000;

#[derive(Default)]
pub struct DemoBackend {
    /// 不等待、不開執行緒，結果在呼叫當下就排進通道（測試用）。
    instant: bool,
    world: Arc<World>,
    /// 測試要驗的呼叫紀錄。
    pub opened: Mutex<Vec<PathBuf>>,
    /// 用記事本開的。
    pub opened_text: Mutex<Vec<PathBuf>>,
    pub listed: Mutex<Vec<Location>>,
    /// 插著一支隨身碟（`E:\`）；測試用。
    pub usb: AtomicBool,
    /// 下一次退出時，有程式開著隨身碟上的檔案。
    pub usb_busy: AtomicBool,
}

impl DemoBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn instant() -> Self {
        Self {
            instant: true,
            ..Self::default()
        }
    }

    /// 模擬外面的程式改了這個資料夾。
    pub fn touch(&self, folder: &Path) {
        self.world.touch(folder);
    }

    /// 模擬外面的程式在這個資料夾多放了一個檔（拿裡面現有的檔當樣子；測試用）。
    pub fn add_file(&self, folder: &Path, name: &str) {
        let tree = self
            .world
            .entries(folder)
            .and_then(|all| all.into_iter().find(|e| e.kind == EntryKind::File))
            .and_then(|file| self.world.peek(&file.location));
        if let Some(tree) = tree {
            self.world.put(folder, tree, name);
        }
    }

    /// 模擬外面的程式寫檔、刪檔，監看只回報那幾個名稱（測試用）。`size` 是 `None`：刪掉。
    pub fn write_outside(&self, folder: &Path, files: &[(&str, Option<u64>)]) {
        let names: Vec<&str> = files.iter().map(|f| f.0).collect();
        self.world.change(folder, &names, |entries| {
            for &(name, size) in files {
                let found = entries.iter().position(|e| world::same_name(e, name));
                match (found, size) {
                    (Some(at), Some(size)) => entries[at].size = Some(size),
                    (Some(at), None) => {
                        entries.remove(at);
                    }
                    (None, Some(size)) => {
                        let location = folder.join(name);
                        entries.push(Entry {
                            name: name.into(),
                            display: name.into(),
                            id: Some(demo_id(&location)),
                            location,
                            kind: EntryKind::File,
                            size: Some(size),
                            modified: Some(SystemTime::now()),
                            type_name: "TXT".into(),
                            flags: EntryFlags::default(),
                            sort_key: sort_key(name).into(),
                            remote: None,
                            created: None,
                            media: None,
                            drive: None,
                        });
                    }
                    (None, None) => {}
                }
            }
        });
    }

    /// 模擬外面的程式改名（測試用）。
    pub fn rename_outside(&self, folder: &Path, from: &str, to: &str) {
        if let Some(tree) = self.world.take(&folder.join(from)) {
            self.world.put(folder, tree, to);
        }
    }

    /// 截圖用：在 `folder` 放 24 個檔，`after` 之後假裝別的程式把它們改成 `.locked`。
    pub fn lock_later(&self, folder: &Path, after: std::time::Duration) {
        let names: Vec<String> = (1..=24).map(|i| format!("report-{i:02}.docx")).collect();
        for name in &names {
            self.add_file(folder, name);
        }
        let world = self.world.clone();
        let folder = folder.to_path_buf();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            for name in names {
                if let Some(tree) = world.take(&folder.join(&name)) {
                    world.put(&folder, tree, &format!("{name}.locked"));
                }
            }
        });
    }

    /// 這個資料夾現在有幾個還活著的監看（測試用）。
    pub fn watching(&self, folder: &Path) -> usize {
        self.world.watching(folder)
    }

    /// 同一份假資料的整機搜尋。
    pub fn search(&self) -> DemoSearch {
        DemoSearch::new(self.world.clone(), self.instant)
    }

    pub fn sizes(&self) -> DemoSizes {
        DemoSizes::new(self.world.clone(), self.instant)
    }

    pub fn archives(&self) -> DemoArchives {
        DemoArchives { rar: true }
    }

    pub fn discs(&self) -> DemoDiscs {
        DemoDiscs {
            world: self.world.clone(),
            instant: self.instant,
        }
    }

    /// 改得動同一份假資料的檔案操作。
    pub fn tools(&self) -> DemoTools {
        DemoTools::new(self.world.clone())
    }

    pub fn file_ops(&self) -> DemoOps {
        DemoOps::new(self.world.clone(), self.instant)
    }

    fn reply<T: Send + 'static>(&self, delay: u64, result: Result<T, FmError>) -> Reply<T> {
        let (sender, receiver) = async_channel::unbounded();
        if self.instant || delay == 0 {
            let _ = sender.try_send(result);
        } else {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(delay));
                let _ = sender.try_send(result);
            });
        }
        receiver
    }
}

fn error(kind: ErrorKind, message: &str, code: u32) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: Some(code),
    }
}

/// 照數字大小排的排序鍵（真的後端由 Windows 產生）。
pub fn sort_key(name: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(name.len() + 8);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            let mut digits = String::from(c);
            while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                digits.push(*d);
                chars.next();
            }
            let trimmed = digits.trim_start_matches('0');
            key.push(b'0');
            key.extend_from_slice(&(trimmed.len() as u32).to_be_bytes());
            key.extend_from_slice(trimmed.as_bytes());
        } else {
            let mut buffer = [0; 4];
            for lower in c.to_lowercase() {
                key.extend_from_slice(lower.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    key
}

struct Kinds {
    folder: Arc<str>,
    drive: Arc<str>,
    share: Arc<str>,
}

fn type_name(extension: &str) -> Arc<str> {
    match extension {
        "txt" => d("文字文件", "Text Document").into(),
        "md" => d("Markdown 文件", "Markdown file").into(),
        "rs" => d("Rust 原始碼", "Rust source").into(),
        "csv" => d("CSV 檔案", "CSV File").into(),
        "log" => d("記錄檔", "Log file").into(),
        "png" => d("PNG 影像", "PNG image").into(),
        "jpg" => d("JPEG 影像", "JPEG image").into(),
        "pdf" => d("PDF 文件", "PDF Document").into(),
        "xlsx" => d("Excel 活頁簿", "Excel Workbook").into(),
        "docx" => d("Word 文件", "Word Document").into(),
        "zip" => d("壓縮檔", "Compressed folder").into(),
        "mp4" => d("MP4 影片", "MP4 video").into(),
        "" => d("檔案", "File").into(),
        other => format!("{} {}", other.to_uppercase(), d("檔案", "File")).into(),
    }
}

/// 2026-12-20 前後的固定時間，讓畫面每次一樣。
fn time(seed: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_797_700_000 - (seed * 7_919 % 30_000_000))
}

struct Folder {
    parent: PathBuf,
    entries: Vec<Entry>,
    seed: u64,
    kinds: Kinds,
}

impl Folder {
    fn new(parent: &str) -> Self {
        Self {
            parent: parent.into(),
            entries: Vec::new(),
            seed: parent.len() as u64,
            kinds: Kinds {
                folder: d("檔案資料夾", "File folder").into(),
                drive: d("本機磁碟", "Local Disk").into(),
                share: d("共用資料夾", "Shared folder").into(),
            },
        }
    }

    fn push(&mut self, name: &str, kind: EntryKind, size: Option<u64>) -> &mut Entry {
        self.seed += 1;
        let name = words::name(name);
        let name = name.as_str();
        let type_name = match kind {
            EntryKind::File => type_name(&extension(Path::new(name))),
            EntryKind::Folder => self.kinds.folder.clone(),
            EntryKind::Drive => self.kinds.drive.clone(),
            EntryKind::Share => self.kinds.share.clone(),
        };
        self.entries.push(Entry {
            name: OsString::from(name),
            display: name.into(),
            location: self.parent.join(name),
            kind,
            size,
            modified: (kind != EntryKind::Drive && kind != EntryKind::Share)
                .then(|| time(self.seed)),
            type_name,
            flags: EntryFlags::default(),
            sort_key: sort_key(name).into(),
            id: matches!(kind, EntryKind::File | EntryKind::Folder)
                .then(|| demo_id(&self.parent.join(name))),
            remote: None,
            // 建立得比最後修改早一點。
            created: matches!(kind, EntryKind::File | EntryKind::Folder)
                .then(|| time(self.seed) - Duration::from_secs(86_400 * (self.seed % 9 + 1))),
            media: None,
            drive: None,
        });
        self.entries.last_mut().unwrap()
    }

    fn dirs(&mut self, names: &[&str]) {
        for name in names {
            self.push(name, EntryKind::Folder, None);
        }
    }

    fn files(&mut self, files: &[(&str, u64)]) {
        for &(name, size) in files {
            self.push(name, EntryKind::File, Some(size));
        }
    }
}

/// 示範用的照片、影片資料，照檔名算，同一個檔每次一樣。
fn demo_media(file: &Path) -> Media {
    let seed = file.file_name().map_or(0, |n| {
        n.to_string_lossy().bytes().map(u64::from).sum::<u64>()
    });
    match media_kind(file) {
        Some(MediaKind::Picture) => {
            let (w, h) =
                [(4032, 3024), (3024, 4032), (1920, 1080), (6000, 4000)][seed as usize % 4];
            let (day, hour) = (1 + seed % 28, 8 + seed % 12);
            let taken = format!(
                "2026:{:02}:{day:02} {hour:02}:{:02}:00",
                1 + seed % 11,
                seed % 60
            );
            Media {
                taken: Some(taken),
                dimensions: Some((w, h)),
                duration: None,
            }
        }
        Some(MediaKind::Video) => Media {
            duration: Some(Duration::from_secs(12 + seed * 37 % 4000)),
            ..Media::default()
        },
        None => Media::default(),
    }
}

const PROJECT: &str = r"D:\專案\網站";
const PHOTOS: &str = r"D:\相片";
const HUGE: &str = r"D:\大量資料";
const ACTIONS_NAME: &str = "動作測試";
const ACTIONS: &str = r"D:\動作測試";

fn drives() -> Vec<Entry> {
    let mut folder = Folder::new("");
    for (path, label) in [
        (r"C:\", d("系統 (C:)", "System (C:)")),
        (r"D:\", d("資料 (D:)", "Data (D:)")),
        (r"Z:\", "home (\\\\nas) (Z:)"),
    ] {
        let entry = folder.push(label, EntryKind::Drive, None);
        entry.location = path.into();
        entry.name = path.into();
        entry.sort_key = sort_key(path).into();
    }
    folder.entries
}

/// 掛上去的光碟裡有什麼：（資料夾, 內容）。
fn disc_content(root: &Path) -> Vec<(PathBuf, Vec<Entry>)> {
    let top = root.to_string_lossy().into_owned();
    let mut first = Folder::new(&top);
    first.dirs(&["安裝程式"]);
    first.files(&[("readme.txt", 1_204), ("setup.exe", 52_000_000)]);
    let inside = root.join(words::name("安裝程式"));
    let mut second = Folder::new(&inside.to_string_lossy());
    second.files(&[("data.bin", 30_000_000)]);
    vec![(root.to_owned(), first.entries), (inside, second.entries)]
}

/// 「本機」：固定的磁碟加上掛著的光碟。
fn this_pc(world: &World) -> Vec<Entry> {
    let mut entries = drives();
    entries.retain(|e| !world.disconnected(&e.location));
    for root in world.disc_roots() {
        let mut folder = Folder::new("");
        let letter = root.to_string_lossy().trim_end_matches('\\').to_owned();
        let entry = folder.push(&format!("DEMO_DISC ({letter})"), EntryKind::Drive, None);
        entry.sort_key = sort_key(&root.to_string_lossy()).into();
        entry.name = root.as_os_str().to_owned();
        entry.location = root;
        entry.type_name = d("光碟機", "CD Drive").into();
        entries.push(entry.clone());
    }
    entries
}

/// 「安全示範」裡的兩個捷徑寫了什麼。
fn sample_shortcut(name: &str) -> Option<Preview> {
    let (target, arguments, elsewhere) = match name {
        "可疑捷徑.lnk" => (
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            format!("-NoProfile{}-Command \"Write-Output demo\"", " ".repeat(60)),
            false,
        ),
        "公司共用.lnk" => (r"\\nas\share\forms", String::new(), true),
        _ => return None,
    };
    Some(Preview::Shortcut {
        target: Some(target.into()),
        arguments,
        elsewhere,
    })
}

/// 依路徑產生資料夾內容。`None`：不存在。
fn folder(path: &str) -> Option<Vec<Entry>> {
    let mut f = Folder::new(path);
    match words::zh(path).as_str() {
        r"C:\" => f.dirs(&["Program Files", "Users", "Windows"]),
        r"C:\Users" => f.dirs(&["demo", "Public"]),
        r"C:\Users\demo" => f.dirs(&["Desktop", "Documents", "Downloads", "Pictures"]),
        r"C:\Users\demo\Desktop" => f.files(&[
            ("待辦.txt", 812),
            ("捷徑.lnk", 1_204),
            ("專案捷徑.lnk", 1_204),
            ("舊照片捷徑.lnk", 1_204),
        ]),
        r"C:\Users\demo\Documents" => {
            f.dirs(&["報告", "會議紀錄"]);
            f.files(&[("預算 2027.xlsx", 48_213), ("履歷.docx", 91_002)]);
        }
        r"C:\Users\demo\Downloads" => f.files(&[
            ("setup.exe", 84_213_004),
            ("旅遊照片.zip", 1_503_002_113),
            ("簡報 (1).pdf", 3_220_114),
            ("簡報 (2).pdf", 3_220_871),
            ("簡報 (10).pdf", 3_229_002),
        ]),
        r"D:\" => {
            f.dirs(&[
                "專案",
                "大量資料",
                "相片",
                "空資料夾",
                "沒有權限",
                "讀到一半失敗",
                "一萬個檔案",
                ACTIONS_NAME,
                "壓縮示範",
                "工具示範",
            ]);
            f.push("System Volume Information", EntryKind::Folder, None)
                .flags = EntryFlags {
                hidden: true,
                system: true,
                ..Default::default()
            };
            f.push("連結到下載", EntryKind::Folder, None).flags.link = true;
            f.files(&[("pagefile-demo.sys", 1 << 30)]);
        }
        // 名稱上的安全小標與捷徑預覽；只能用路徑打開。
        r"D:\安全示範" => f.files(&[
            ("發票.pdf.exe", 1_204_224),
            ("照片.jpg          .scr", 812_032),
            ("報告.doc.lnk", 1_204),
            ("合約\u{202e}fdp.exe", 402_944),
            ("可疑捷徑.lnk", 2_048),
            ("公司共用.lnk", 1_204),
            ("setup.exe", 84_213_004),
            ("報告.docx", 18_432),
        ]),
        // 只有預覽的畫面測試會用路徑打開。
        r"D:\預覽示範" => f.files(&[
            ("網頁.html", 2_048),
            ("壞網頁.html", 2_048),
            ("新版網頁.html", 2_048),
            ("網路大檔.pdf", 61_865_984),
            ("舊版.doc", 30_208),
            ("表格.xlsx", 9_216),
            ("報告.docx", 18_432),
            ("說明書.pdf", 120_000),
            ("密碼.pdf", 4_096),
            ("簡報.pptx", 80_000),
        ]),
        archive::DEMO_ARCHIVES => {
            f.dirs(&["照片資料"]);
            f.files(&[
                ("旅行照片.zip", 18_400_000),
                ("單一資料夾.7z", 7_300_000),
                ("加密文件.zip", 7_410_000),
                ("加密清單.7z", 7_380_000),
                ("超大.zip", 4_194_304),
                ("邊解邊問.zip", 4_194_304),
                ("部分損壞.zip", 7_500_000),
                ("截斷.zip", 3_100_000),
                ("壞掉.zip", 1_024),
                ("舊編碼.zip", 4_096),
                ("大量項目.zip", 41_000_000),
                ("空的.zip", 22),
                ("安裝光碟.iso", 734_003_200),
                ("使用中光碟.iso", 367_001_600),
                ("壞掉.iso", 2_048),
                ("會議紀錄.txt", 2_310),
                ("使用中的帳本.xlsx", 48_213),
            ]);
        }
        tools::DEMO_TOOLS => {
            f.dirs(&["左邊", "右邊"]);
            f.files(&[
                ("照片 (1).jpg", 2_480_113),
                ("照片 (2).jpg", 2_480_113),
                ("照片的備份.jpg", 2_480_113),
                ("月報.pdf", 512_000),
                ("月報 - 複製.pdf", 512_000),
                ("舊版.txt", 1_180),
                ("新版.txt", 1_242),
                ("舊系統匯出-big5.txt", 5_120),
                ("直拍照片.jpg", 3_101_220),
                ("大影片.mp4", 268_435_456),
                ("備份.iso.001", 104_857_600),
                ("備份.iso.002", 104_857_600),
                ("備份.iso.003", 41_943_040),
                ("備份.iso.sha256", 96),
                ("缺片.bin.001", 10_485_760),
                ("缺片.bin.003", 1_048_576),
            ]);
        }
        r"D:\工具示範\左邊" => {
            f.dirs(&["只有左邊有", "共同"]);
            f.files(&[
                ("一樣.txt", 1_200),
                ("改過.txt", 2_000),
                ("只在左.log", 640),
            ]);
        }
        r"D:\工具示範\右邊" => {
            f.dirs(&["共同"]);
            f.files(&[
                ("一樣.txt", 1_200),
                ("改過.txt", 2_100),
                ("只在右.csv", 320),
            ]);
        }
        r"D:\工具示範\左邊\共同" => f.files(&[("筆記.md", 900)]),
        r"D:\工具示範\右邊\共同" => f.files(&[("筆記.md", 950)]),
        r"D:\工具示範\左邊\只有左邊有" => f.files(&[("草稿.txt", 42)]),
        r"D:\壓縮示範\照片資料" => {
            f.files(&[("海邊.jpg", 2_480_113), ("山上.jpg", 1_902_554)])
        }
        r"D:\專案" => f.dirs(&["網站", "photo-tools", "website"]),
        ACTIONS => {
            f.dirs(&["子資料夾", "目的地"]);
            f.files(&[
                ("會取代的.txt", 1_200),
                ("慢速大檔.bin", 90_000_000),
                ("沒有回應.bin", 4_096),
                ("使用中.docx", 20_480),
                ("不確定.dat", 512),
                ("超大影片.mp4", 838_860_800),
                ("大型備份.zip", 209_715_200),
            ]);
        }
        r"D:\動作測試\目的地" => {
            f.dirs(&["子資料夾"]);
            f.files(&[("會取代的.txt", 900)]);
        }
        r"D:\動作測試\子資料夾" => f.files(&[("裡面的檔案.txt", 30)]),
        r"D:\動作測試\目的地\子資料夾" => {}
        PROJECT => {
            f.dirs(&["crates", "spec", "target", "third_party", "tools"]);
            f.push(".git", EntryKind::Folder, None).flags.hidden = true;
            f.files(&[
                ("README.md", 2_310),
                ("Cargo.toml", 402),
                ("Cargo.lock", 201_332),
                ("main.rs", 3_120),
                ("報價單.csv", 1_842),
                ("service.log", 188_420),
                ("舊系統匯出-big5.txt", 5_120),
                ("架構圖.png", 248_003),
                ("封面照片.jpg", 2_480_113),
                ("安裝檔.zip", 48_221_004),
                ("錄影.mp4", 734_003_200),
                ("這是一個非常非常非常非常非常非常非常非常非常長的檔案名稱用來測試欄位裁切是否正常-final-v2-修正版.docx", 18_220),
                ("🎉 慶祝 🎂.txt", 64),
                ("結尾有點.", 12),
            ]);
            f.push(".env", EntryKind::File, Some(120)).flags.hidden = true;
            f.push("雲端文件.docx", EntryKind::File, Some(40_960))
                .flags
                .cloud_only = true;
        }
        r"D:\專案\網站\crates" => f.dirs(&["fm-app", "fm-core", "fm-win"]),
        r"D:\專案\網站\spec" => f.files(&[("M1-唯讀版規格.md", 6_100)]),
        PHOTOS => {
            f.dirs(&["2025", "2026"]);
            for n in 1..=240u64 {
                let ext = if n % 9 == 0 { "png" } else { "jpg" };
                f.push(
                    &format!("IMG_{n:04}.{ext}"),
                    EntryKind::File,
                    Some(1_200_000 + n * 13_331 % 4_000_000),
                );
            }
        }
        r"D:\一萬個檔案" => numbered(&mut f, 10_000),
        HUGE => numbered(&mut f, HUGE_COUNT),
        r"\\nas\backup" => {
            f.dirs(&["desktop", "laptop"]);
            f.files(&[("manifest.json", 2_211)]);
        }
        r"\\nas\home" | r"Z:\" => f.dirs(&["Drive", "Photos"]),
        r"\\slow-nas\公用" => f.files(&[("終於列出來了.txt", 10)]),
        r"C:\Users\demo\Pictures" | r"D:\空資料夾" | r"D:\專案\網站\target" | r"D:\連結到下載" =>
            {}
        _ => return None,
    }
    Some(f.entries)
}

fn numbered(f: &mut Folder, count: usize) {
    const ZH: [&str; 8] = [
        "report",
        "報告",
        "會議紀錄",
        "photo",
        "invoice",
        "備份",
        "draft",
        "資料",
    ];
    const EN: [&str; 8] = [
        "report", "summary", "minutes", "photo", "invoice", "backup", "draft", "data",
    ];
    const EXTS: [&str; 6] = ["txt", "jpg", "pdf", "xlsx", "log", "rs"];
    f.entries.reserve(count);
    for n in 0..count {
        let name = format!(
            "{}_{n:06}.{}",
            d(ZH[n * 7 % 8], EN[n * 7 % 8]),
            EXTS[n * 5 % 6]
        );
        f.push(&name, EntryKind::File, Some((n as u64 * 7_907) % 9_000_000));
    }
}

fn shares(server: &str) -> Vec<Entry> {
    let mut f = Folder::new(&format!(r"\\{server}"));
    let names: &[&str] = match server {
        "nas" => &["home", "backup"],
        _ => &["公用"],
    };
    for name in names {
        let path = format!(r"\\{server}\{}", words::name(name));
        f.push(name, EntryKind::Share, None).location = path.into();
    }
    f.entries
}

/// 一次列目錄的劇本：（幾毫秒後, 事件）。
fn script(world: &World, location: &Location) -> Vec<(u64, ListEvent)> {
    let not_found = || {
        vec![(
            0,
            ListEvent::Failed(error(
                ErrorKind::NotFound,
                d("找不到這個路徑。", "Can't find this path."),
                3,
            )),
        )]
    };
    let server = match location {
        Location::Server(server) => Some(server.to_lowercase()),
        Location::Folder(path) => path
            .to_str()
            .and_then(|p| p.strip_prefix(r"\\"))
            .and_then(|p| p.split('\\').next())
            .map(str::to_lowercase),
        Location::ThisPc | Location::Site { .. } | Location::Recent | Location::RecycleBin => None,
    };
    let entries = match location {
        Location::ThisPc => Some(this_pc(world)),
        Location::Server(name) if ["nas", "slow-nas", "offline"].contains(&name.as_str()) => {
            Some(shares(name))
        }
        Location::RecycleBin => Some(world.bin_entries()),
        Location::Server(_) | Location::Site { .. } | Location::Recent => None,
        Location::Folder(path) => world.entries(path),
    };
    match server.as_deref() {
        Some("offline") => {
            return vec![
                (1_000, ListEvent::Slow),
                (
                    3_000,
                    ListEvent::Failed(error(
                        ErrorKind::Unreachable,
                        d("連不上這台伺服器。", "Can't connect to this server."),
                        53,
                    )),
                ),
            ];
        }
        Some("slow-nas") => {
            return match entries {
                Some(entries) => vec![
                    (1_000, ListEvent::Slow),
                    (2_500, ListEvent::Batch(entries)),
                    (0, ListEvent::Done),
                ],
                None => not_found(),
            };
        }
        _ => {}
    }
    if let Location::Folder(path) = location {
        match path.to_str().map(words::zh).as_deref() {
            Some(r"D:\沒有權限") => {
                return vec![(
                    0,
                    ListEvent::Failed(error(
                        ErrorKind::AccessDenied,
                        d(
                            "沒有權限開啟這個資料夾。",
                            "You don't have permission to open this folder.",
                        ),
                        5,
                    )),
                )];
            }
            Some(r"D:\讀到一半失敗") => {
                let mut f = Folder::new(&words::path(r"D:\讀到一半失敗"));
                f.files(&[("只讀到這個.txt", 10), ("還有這個.txt", 20)]);
                return vec![
                    (0, ListEvent::Batch(f.entries)),
                    (
                        200,
                        ListEvent::Failed(error(
                            ErrorKind::Other,
                            d(
                                "讀取裝置時發生錯誤。",
                                "An error occurred while reading the device.",
                            ),
                            1117,
                        )),
                    ),
                ];
            }
            _ => {}
        }
    }
    let Some(mut entries) = entries else {
        return not_found();
    };
    let mut events = Vec::new();
    while !entries.is_empty() {
        let size = if events.is_empty() { 200 } else { 5_000 };
        let rest = entries.split_off(size.min(entries.len()));
        events.push((0, ListEvent::Batch(std::mem::replace(&mut entries, rest))));
    }
    events.push((0, ListEvent::Done));
    events
}

impl Backend for DemoBackend {
    fn list(&self, location: &Location) -> Receiver<ListEvent> {
        self.listed.lock().unwrap().push(location.clone());
        let (sender, receiver) = async_channel::unbounded();
        if self.instant {
            for (_, event) in script(&self.world, location) {
                let _ = sender.try_send(event);
            }
        } else {
            let location = location.clone();
            let world = self.world.clone();
            thread::spawn(move || {
                for (delay, event) in script(&world, &location) {
                    thread::sleep(Duration::from_millis(delay));
                    // 沒人要了就停。
                    if sender.try_send(event).is_err() {
                        break;
                    }
                }
            });
        }
        receiver
    }

    fn search_under(&self, query: UnderQuery) -> Receiver<UnderEvent> {
        under::search_under(self, query)
    }

    /// 示範模式沒有 Windows 的視窗：當成按了取消。
    fn connect_drive(&self) -> Reply<bool> {
        self.reply(0, Ok(false))
    }

    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        Some(under::flip(plain))
    }

    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        Some(under::flip(sealed))
    }

    fn watch(&self, folder: &Path) -> Receiver<WatchEvent> {
        self.world.watch(folder)
    }

    fn media(&self, files: Vec<PathBuf>) -> async_channel::Receiver<(PathBuf, Media)> {
        let (sender, receiver) = async_channel::unbounded();
        for file in files {
            let media = demo_media(&file);
            let _ = sender.try_send((file, media));
        }
        receiver
    }

    fn stat_names(&self, folder: &Path, names: Vec<std::ffi::OsString>) -> Reply<Vec<NameNow>> {
        let found = names
            .into_iter()
            .map(|name| {
                let now = self.world.find(&folder.join(&name));
                (name, now)
            })
            .collect();
        self.reply(0, Ok(found))
    }

    fn icon(&self, _: &IconKey, _: u32) -> Reply<Bitmap> {
        // 示範模式用內建圖示。
        self.reply(
            0,
            Err(error(
                ErrorKind::Unsupported,
                d("示範模式沒有系統圖示。", "Demo mode has no system icons."),
                50,
            )),
        )
    }

    fn thumbnail(&self, file: &Path, pixels: u32) -> Reply<Bitmap> {
        match extension(file).as_str() {
            "jpg" | "png" | "mp4" => {
                let seed = file.to_string_lossy().bytes().map(u64::from).sum::<u64>();
                self.reply(40 + seed % 120, Ok(picture(seed, pixels, pixels * 3 / 4)))
            }
            _ => self.reply(
                0,
                Err(error(
                    ErrorKind::Unsupported,
                    d("沒有縮圖。", "No thumbnail."),
                    50,
                )),
            ),
        }
    }

    fn preview_bytes(
        &self,
        name: &Path,
        data: Vec<u8>,
        truncated: bool,
        max_pixels: u32,
    ) -> Reply<Preview> {
        if fm_core::preview::remote(name) == Some(fm_core::preview::Remote::Image) {
            return self.reply(
                0,
                Ok(Preview::Image {
                    bitmap: picture(1, max_pixels.min(96), 64),
                    original: (4032, 2688),
                }),
            );
        }
        let found = Ok(Preview::Text {
            text: String::from_utf8_lossy(&data).into_owned(),
            encoding: "UTF-8",
            truncated,
        });
        self.reply(0, found)
    }

    fn preview(&self, file: &Path, max_pixels: u32) -> Reply<Preview> {
        let text = |text: String, encoding, truncated| {
            Ok(Preview::Text {
                text,
                encoding,
                truncated,
            })
        };
        let name = file.to_string_lossy();
        let shortcut = file
            .file_name()
            .and_then(|n| n.to_str())
            .map(words::zh)
            .and_then(|n| sample_shortcut(&n));
        if let Some(found) = shortcut {
            return self.reply(80, Ok(found));
        }
        let result = match extension(file).as_str() {
            "jpg" | "png" => {
                let width = max_pixels.min(960);
                Ok(Preview::Image {
                    bitmap: picture(name.len() as u64, width, width * 2 / 3),
                    original: (4032, 2688),
                })
            }
            "md" => text(sample_markdown().into(), "UTF-8", false),
            "csv" => text(sample_csv().into(), "UTF-8 BOM", false),
            "log" => text(log_text(), "UTF-8", true),
            "rs" | "toml" | "json" => text(sample_code().into(), "UTF-8", false),
            "html" => text(
                d("<h1>示範網頁</h1>\n", "<h1>Sample page</h1>\n").into(),
                "UTF-8",
                false,
            ),
            "txt" if name.contains("big5") => text(
                d(
                    "這是一份 Big5 編碼的舊文件。\r\n許功蓋三個字常出問題。\r\n",
                    "An old Big5-encoded document.\r\nSome characters often cause trouble.\r\n",
                )
                .into(),
                "Big5",
                false,
            ),
            "txt" => text(
                format!(
                    "{}\n{}\n",
                    name,
                    d("示範用的文字內容。", "Sample text content.")
                ),
                "UTF-8",
                false,
            ),
            _ => Err(error(
                ErrorKind::Unsupported,
                d(
                    "這種檔案不支援預覽。",
                    "This type of file can't be previewed.",
                ),
                50,
            )),
        };
        self.reply(80, result)
    }

    /// 示範的照片有拍攝時間；`png` 沒有。
    fn taken_times(&self, files: Vec<PathBuf>) -> Reply<Vec<Option<String>>> {
        let taken = files
            .iter()
            .enumerate()
            .map(|(n, file)| {
                (extension(file) == "jpg").then(|| format!("2026:11:07 09:{:02}:00", n % 60))
            })
            .collect();
        self.reply(80, Ok(taken))
    }

    fn open_at(&self, page: &Path, section: &str) -> Reply<()> {
        self.open(Path::new(&format!("{}#{section}", page.display())))
    }

    fn document(&self, file: &Path, request: DocumentRequest) -> Reply<Document> {
        let name = words::zh(&file.to_string_lossy());
        let page = |pages: u32| request.page.min(pages - 1);
        let done = |body, pictures, page, pages, sheets: &[&str]| {
            Ok(Document {
                body,
                pictures,
                page,
                pages,
                sheets: sheets.iter().map(|s| (*s).to_owned()).collect(),
                truncated: false,
            })
        };
        let drawn = |seed: u64| {
            let width = request.width.clamp(64, 1600);
            vec![picture(seed, width, width * 7 / 5)]
        };
        let result = match rich_kind(file) {
            _ if name.contains("網路") && !request.load_large => Err(error(
                ErrorKind::TooLarge,
                d("檔案在網路上，比較大", "This large file is on the network"),
                5,
            )),
            _ if name.contains("密碼") => Err(error(
                ErrorKind::Unsupported,
                d("這個 PDF 有密碼", "This PDF is password protected"),
                5,
            )),
            _ if name.contains("壞") => Err(error(
                ErrorKind::Unsupported,
                d("網頁畫不出來", "The web page couldn't be displayed"),
                5,
            )),
            _ if name.contains("新版") => Err(error(ErrorKind::Unsupported, fm_core::stale(), 5)),
            Some(RichKind::Pdf) => {
                let at = page(3);
                done(DocumentBody::Picture, drawn(at.into()), at, 3, &[])
            }
            Some(RichKind::Html) => done(DocumentBody::Picture, drawn(2), 0, 1, &[]),
            Some(RichKind::Word) => {
                let mut blocks = markdown::parse(sample_markdown(), 100).0;
                // 有粗斜體的清單（符號不能套到內文的範圍）。
                let text = d("中文粗體與斜體", "Some bold and italic").to_owned();
                let mark = |start, end, bold| markdown::Mark {
                    start,
                    end,
                    bold,
                    italic: !bold,
                };
                let marks = match fm_core::i18n::lang() {
                    fm_core::i18n::Lang::Zh => vec![mark(6, 12, true), mark(15, 21, false)],
                    fm_core::i18n::Lang::En => vec![mark(5, 9, true), mark(14, 20, false)],
                };
                for marker in ["•", "1."] {
                    let item = markdown::Block::Item(0, marker.into(), text.clone());
                    blocks.insert(0, markdown::Block::Styled(Box::new(item), marks.clone()));
                }
                done(DocumentBody::Blocks(blocks), Vec::new(), 0, 1, &[])
            }
            Some(RichKind::Slides) => {
                let at = page(2);
                let title =
                    markdown::Block::Heading(2, format!("{} {}", d("投影片", "Slide"), at + 1));
                done(DocumentBody::Blocks(vec![title]), Vec::new(), at, 2, &[])
            }
            Some(RichKind::Excel) => {
                let at = page(2);
                let cell = |text: &str| text.to_owned();
                let rows = vec![vec![cell(d("工作表", "Sheet")), (at + 1).to_string()]];
                let sheets = [d("銷售", "Sales"), d("庫存", "Stock")];
                done(DocumentBody::Table(rows), Vec::new(), at, 2, &sheets)
            }
            _ => Err(error(
                ErrorKind::Unsupported,
                d(
                    "這種檔案不支援預覽。",
                    "This type of file can't be previewed.",
                ),
                50,
            )),
        };
        self.reply(80, result)
    }

    fn shortcut_target(&self, file: &Path) -> Reply<Option<(PathBuf, Option<bool>)>> {
        let target = match file
            .file_name()
            .and_then(|n| n.to_str())
            .map(words::zh)
            .as_deref()
        {
            Some("專案捷徑.lnk") => Some(PROJECT),
            Some("舊照片捷徑.lnk") => Some(r"D:\已經搬走的照片"),
            _ => None,
        };
        self.reply(
            0,
            Ok(target.map(|target| (PathBuf::from(words::path(target)), Some(true)))),
        )
    }

    fn open_text(&self, file: &Path) -> Reply<()> {
        self.opened_text.lock().unwrap().push(file.to_owned());
        let (sender, receiver) = async_channel::bounded(1);
        let _ = sender.try_send(Ok(()));
        receiver
    }

    fn open(&self, file: &Path) -> Reply<()> {
        self.opened.lock().unwrap().push(file.to_owned());
        let result = if extension(file) == "zip" {
            Err(error(
                ErrorKind::Other,
                d(
                    "示範：沒有可以開啟這種檔案的程式。",
                    "Demo: no app can open this type of file.",
                ),
                1155,
            ))
        } else {
            Ok(())
        };
        self.reply(0, result)
    }

    fn disk_space(&self, root: &Path) -> Reply<DiskSpace> {
        const GIB: u64 = 1 << 30;
        let (sender, receiver) = async_channel::bounded(1);
        let space = match root.to_str() {
            Some(r"C:\") => Some((931, 354)),
            Some(r"D:\") => Some((1863, 172)),
            Some(r"Z:\") => Some((3726, 1420)),
            _ => None,
        };
        if let Some((total, free)) = space {
            let _ = sender.try_send(Ok(DiskSpace {
                total: total * GIB,
                free: free * GIB,
            }));
        }
        receiver
    }

    fn drive_info(&self, root: &Path) -> Reply<DriveInfo> {
        let disk = |number, model: &str, bus, solid, gib: u64| DriveInfo {
            network: false,
            unreadable: false,
            format: Some("NTFS".into()),
            disks: vec![PhysicalDisk {
                number,
                model: model.into(),
                bus,
                solid_state: Some(solid),
                capacity: Some(gib << 30),
                asleep: false,
            }],
        };
        let info = match root.to_str() {
            Some(r"C:\") => disk(0, "Demo NVMe 1TB", Bus::Nvme, true, 932),
            Some(r"D:\") => disk(1, "Demo HDD 2TB", Bus::Sata, false, 1863),
            Some(r"Z:\") => DriveInfo {
                network: true,
                format: Some("NTFS".into()),
                disks: Vec::new(),
                unreadable: false,
            },
            // 掛上去的光碟。
            _ => DriveInfo {
                format: Some("UDF".into()),
                ..DriveInfo::default()
            },
        };
        self.reply(0, Ok(info))
    }

    fn drive_health(&self, disks: Vec<u32>) -> Reply<Vec<Health>> {
        self.reply(0, Ok(vec![Health::Normal; disks.len()]))
    }

    fn places(&self, _reread: u32) -> Reply<Vec<Place>> {
        let place = |name: &str, path: &str, kind| Place {
            display: name.into(),
            location: match words::path(path).strip_prefix(r"\\") {
                Some(server) if !server.contains('\\') => Location::Server(server.into()),
                _ => Location::Folder(words::path(path).into()),
            },
            kind,
        };
        let mut places = vec![
            place(
                d("桌面", "Desktop"),
                r"C:\Users\demo\Desktop",
                PlaceKind::Known,
            ),
            place(
                d("下載", "Downloads"),
                r"C:\Users\demo\Downloads",
                PlaceKind::Known,
            ),
            place(
                d("文件", "Documents"),
                r"C:\Users\demo\Documents",
                PlaceKind::Known,
            ),
            place(
                d("圖片", "Pictures"),
                r"C:\Users\demo\Pictures",
                PlaceKind::Known,
            ),
            place(d("系統 (C:)", "System (C:)"), r"C:\", PlaceKind::Drive),
            place(d("資料 (D:)", "Data (D:)"), r"D:\", PlaceKind::Drive),
            place("home (Z:)", r"Z:\", PlaceKind::Network),
            place("nas", r"\\nas", PlaceKind::Network),
            place("slow-nas", r"\\slow-nas", PlaceKind::Network),
            place("offline", r"\\offline", PlaceKind::Network),
        ];
        if self.usb.load(SeqCst) {
            places.push(place(
                d("隨身碟 (E:)", "USB drive (E:)"),
                r"E:\",
                PlaceKind::Removable,
            ));
        }
        for root in self.world.disc_roots() {
            let letter = root.to_string_lossy().trim_end_matches('\\').to_owned();
            places.push(place(
                &format!("DEMO_DISC ({letter})"),
                &root.to_string_lossy(),
                PlaceKind::Disc,
            ));
        }
        places.retain(|p| match &p.location {
            Location::Folder(path) => !self.world.disconnected(path),
            _ => true,
        });
        self.reply(0, Ok(places))
    }

    fn eject_drive(&self, root: &Path) -> Reply<()> {
        if self.usb_busy.swap(false, SeqCst) {
            let busy = FmError {
                kind: ErrorKind::InUse,
                message: d(
                    "有程式正在使用這個裝置。",
                    "A program is using this device.",
                )
                .into(),
                code: None,
            };
            return self.reply(0, Err(busy));
        }
        self.world.disconnect(root);
        self.reply(0, Ok(()))
    }

    /// 示範：只是從清單上拿掉。
    fn disconnect(&self, root: &Path, _force: bool) -> Reply<()> {
        self.world.disconnect(root);
        self.reply(0, Ok(()))
    }
}

/// 假照片：漸層的天空、太陽與兩座山。BGRA、不透明。
fn picture(seed: u64, width: u32, height: u32) -> Bitmap {
    let (width, height) = (width.max(8), height.max(8));
    let hue = (seed % 6) as usize;
    let skies: [[u8; 3]; 6] = [
        [236, 180, 120],
        [120, 160, 240],
        [200, 210, 150],
        [180, 140, 200],
        [140, 200, 250],
        [220, 170, 90],
    ];
    let sky = skies[hue];
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let sun = (width * (20 + (seed % 60) as u32) / 100, height / 3);
    for y in 0..height {
        for x in 0..width {
            let fx = x as f32 / width as f32;
            let ridge_back = 0.62 - 0.22 * (1.0 - (fx * 2.6 - 0.9).abs()).max(0.0);
            let ridge_front = 0.80 - 0.28 * (1.0 - (fx * 2.2 - 1.5).abs()).max(0.0);
            let fy = y as f32 / height as f32;
            let (dx, dy) = (x as i64 - sun.0 as i64, y as i64 - sun.1 as i64);
            let radius = (height / 9) as i64;
            let pixel = if fy > ridge_front {
                [60, 90, 50]
            } else if fy > ridge_back {
                [110, 130, 90]
            } else if dx * dx + dy * dy < radius * radius {
                [140, 220, 255]
            } else {
                sky.map(|c| c.saturating_add((fy * 60.0) as u8))
            };
            bgra.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    Bitmap {
        width,
        height,
        bgra: bgra.into(),
    }
}

fn sample_markdown() -> &'static str {
    d(MARKDOWN, MARKDOWN_EN)
}

/// 搜尋檔案內容看到的字（跟預覽顯示的同一份）。
fn searchable(file: &Path) -> Option<String> {
    let name = file.to_string_lossy();
    Some(match extension(file).as_str() {
        "md" | "docx" => sample_markdown().into(),
        "csv" | "xlsx" => sample_csv().into(),
        "log" => log_text(),
        "rs" | "toml" | "json" => sample_code().into(),
        "txt" => format!(
            "{name}\n{}\n",
            d("示範用的文字內容。", "Sample text content.")
        ),
        _ => return None,
    })
}

fn sample_csv() -> &'static str {
    d(CSV, CSV_EN)
}

fn sample_code() -> &'static str {
    d(CODE, CODE_EN)
}

const MARKDOWN_EN: &str = "# File Manager\n\nA read-only **sample document**. Images and links are never loaded.\n\n![diagram](\\\\\\\\server\\share\\x.png)\n\n## Shortcuts\n\n- `Space` preview\n- `Ctrl+L` type a path\n- `Ctrl+F` filter\n  - every space-separated word must match\n\n> This version does not change any file.\n\n| Feature | Status |\n|---|---|\n| Tabs | Yes |\n| Dual pane | Yes |\n\n```\ncargo test -p fm-core\n```\n\nSee the [project page](https://example.invalid).\n";

const CSV_EN: &str = "Item,Qty,Price,Note\n\"Apples, Fuji\",12,35,\nBananas,6,18,\"Ripeness \"\"just right\"\"\"\nMilk,2,95,Chilled\nEggs,1,88,\n";

const CODE_EN: &str = "//! Sample program.\n\nuse std::collections::HashMap;\n\nfn main() {\n    let mut counts = HashMap::new();\n    for word in \"a b c a\".split_whitespace() {\n\t\t*counts.entry(word).or_insert(0) += 1;\n    }\n    println!(\"{counts:?}\");\n}\n";

const MARKDOWN: &str = "# 檔案總管\n\n唯讀版的**示範說明**。圖片與網址一律不載入。\n\n![架構圖](\\\\\\\\server\\share\\x.png)\n\n## 快速鍵\n\n- `空白鍵` 預覽\n- `Ctrl+L` 輸入路徑\n- `Ctrl+F` 過濾\n  - 空白隔開的詞都要符合\n\n> 這一版不會改動任何檔案。\n\n| 功能 | 狀態 |\n|---|---|\n| 分頁 | 有 |\n| 雙欄 | 有 |\n\n```\ncargo test -p fm-core\n```\n\n詳見[專案頁面](https://example.invalid)。\n";

const CSV: &str = "品名,數量,單價,備註\n\"蘋果, 富士\",12,35,\n香蕉,6,18,\"熟度 \"\"剛好\"\"\"\n牛奶,2,95,冷藏\n雞蛋,1,88,\n";

const CODE: &str = "//! 範例程式。\n\nuse std::collections::HashMap;\n\nfn main() {\n    let mut counts = HashMap::new();\n    for word in \"a b c a\".split_whitespace() {\n\t\t*counts.entry(word).or_insert(0) += 1;\n    }\n    println!(\"{counts:?}\");\n}\n";

fn log_text() -> String {
    (1..=4_000)
        .map(|n: u32| {
            let level = if n % 37 == 0 { "WARN" } else { "INFO" };
            format!(
                "2026-12-26 {:02}:{:02}:{:02} {level} {} {n} {} request_id={:08x}\n",
                n / 3600 % 24,
                n / 60 % 60,
                n % 60,
                d("第", "record"),
                d("筆 處理完成", "processed"),
                n.wrapping_mul(2_654_435u32)
            )
        })
        .collect()
}
