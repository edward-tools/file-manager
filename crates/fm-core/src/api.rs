//! 畫面（fm-app）與 Windows 層（fm-win）之間的接口。
//!
//! 規則：
//! - 所有方法立刻返回，不碰硬碟或網路；結果從 `Receiver` 送回來。
//! - 丟掉 `Receiver` 就代表不要這個結果了，後端要儘快停手。
//! - 這裡只有讀取（加上中斷網路連線，不動任何檔案）；會改動檔案的在 `ops`。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

pub use async_channel::Receiver;

use crate::columns::Media;
use crate::drive::{DriveFacts, DriveInfo, Health};
use crate::net::{RemotePath, RemoteTarget};
use crate::search::{UnderEvent, UnderQuery};

/// 可以瀏覽的位置。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    /// 本機：列出磁碟機。
    ThisPc,
    /// `\\伺服器`：列出共用資料夾。
    Server(String),
    /// 一般資料夾，含 `\\伺服器\共用\…`。
    Folder(PathBuf),
    /// 「遠端連線」的資料夾。`path` 是 `None` 表示起始位置，列出後換成實際位置。
    Site {
        id: String,
        path: Option<RemotePath>,
    },
    /// 側欄的「最近」。內容由畫面自己組，不向後端要。
    Recent,
    /// 資源回收筒。項目的 `location` 是回收筒裡那個檔案，`type_name` 是原位置，
    /// `modified` 是刪除日期。
    RecycleBin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    Drive,
    Share,
    Folder,
    File,
}

/// 磁碟序號加檔案編號；改名、同磁碟搬移都不會變。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct FileId {
    pub volume: u64,
    pub file: [u8; 16],
}

/// 清單裡的一列。
#[derive(Clone, Debug)]
pub struct Entry {
    /// 真正的檔名，可能含無法顯示的字元；組路徑一律用它。
    pub name: OsString,
    /// 顯示用。磁碟機是「標籤 (C:)」。
    pub display: Arc<str>,
    pub location: PathBuf,
    pub kind: EntryKind,
    /// 資料夾與未知為 None。
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    /// 建立時間；遠端與不提供的位置是 `None`。
    pub created: Option<SystemTime>,
    /// 照片、影片的資料，背景讀到才有（見 `Backend::media`）。
    pub media: Option<Box<Media>>,
    /// 磁碟的空間與硬體資訊：只有「本機」清單的磁碟，背景查到才有。
    pub drive: Option<Box<DriveFacts>>,
    /// 類型說明，例如「文字文件」。同副檔名共用同一份字串。
    pub type_name: Arc<str>,
    pub flags: EntryFlags,
    /// 與內建檔案總管相同順序的排序鍵（數字照大小、中文照系統地區），逐位元組比較。
    pub sort_key: Arc<[u8]>,
    /// 用來確認動手時還是畫面上那一個。磁碟機、共用資料夾與不提供的伺服器沒有。
    pub id: Option<FileId>,
    /// 遠端項目才有。遠端動作只從這裡取路徑；`location` 只是清單的鍵（見 `site`）。
    pub remote: Option<Box<RemoteTarget>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryFlags {
    pub hidden: bool,
    pub system: bool,
    pub read_only: bool,
    /// 捷徑資料夾、符號連結、掛接點。
    pub link: bool,
    /// 只在雲端（例如 OneDrive）。不可為了預覽或縮圖去讀內容，否則會觸發下載。
    pub cloud_only: bool,
}

#[derive(Clone, Debug)]
pub enum ListEvent {
    /// 一批項目，未排序。第一批要儘快送。
    Batch(Vec<Entry>),
    /// 超過 1 秒還沒有回應，畫面顯示「等待回應」。
    Slow,
    /// 正常列完。
    Done,
    /// 失敗。之前送過的批次仍然有效，但清單不完整。
    Failed(FmError),
}

/// 一個名稱現在的樣子（`Backend::stat_names`）。
pub type NameNow = (OsString, Option<Entry>);

/// 資料夾內容有變，畫面應重新列出。後端要合併短時間內的多次變化。
#[derive(Clone, Debug)]
pub enum WatchEvent {
    Changed,
    /// 只有這些名稱（資料夾裡的檔名）有變，可以只更新它們。
    Names(Vec<OsString>),
    /// 資料夾不見了或監看中斷，不會再有通知。
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    NotFound,
    AccessDenied,
    /// 伺服器連不上或逾時。
    Unreachable,
    /// 太多要求卡在同一台伺服器，這次沒有送出。
    Busy,
    CloudOnly,
    TooLarge,
    Unsupported,
    /// 已經有同名的。
    Exists,
    InvalidName,
    /// 進不了資源回收筒，所以不刪。
    NotRecyclable,
    /// 已經不是畫面上看到的那一個。
    Changed,
    /// 別的程式正在使用。
    InUse,
    NoSpace,
    Other,
}

#[derive(Clone, Debug)]
pub struct FmError {
    pub kind: ErrorKind,
    /// 給使用者看的繁體中文說明。
    pub message: String,
    /// Windows 錯誤碼。
    pub code: Option<u32>,
}

/// BGRA、預乘透明度、由上到下、每列 `width * 4` 位元組。
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
}

/// 除了 `File` 以外，圖示只看種類與副檔名，不開檔案。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconKey {
    Drive,
    Share,
    Folder,
    /// 小寫、不含點；沒有副檔名是空字串。
    Extension(String),
    /// 可能自訂了圖示的資料夾（唯讀或系統屬性）。圖示跟一般資料夾一樣時回錯誤。
    /// 網路上的資料夾不問。
    CustomFolder(std::path::PathBuf),
    /// 程式、捷徑這類每個檔案圖示不同的。帶修改時間，檔案換過就重取。
    File {
        path: std::path::PathBuf,
        modified: Option<std::time::SystemTime>,
    },
}

#[derive(Clone, Debug)]
pub enum Preview {
    Text {
        text: String,
        /// 例如「UTF-8」「Big5」。
        encoding: &'static str,
        /// 只讀了開頭一部分。
        truncated: bool,
    },
    Image {
        bitmap: Bitmap,
        /// 原圖尺寸，bitmap 可能已縮小。
        original: (u32, u32),
    },
    /// 捷徑檔裡寫的東西；只讀檔，不追目標。
    Shortcut {
        /// 指向「控制台」這類沒有一般路徑的項目是 `None`。
        target: Option<String>,
        arguments: String,
        /// 目標在別台電腦上。
        elsewhere: bool,
    },
}

/// PDF、Office、網頁的預覽要哪一頁、畫多寬。
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct DocumentRequest {
    /// PDF 的頁、投影片、工作表，從 0 開始。
    pub page: u32,
    /// 預覽窗格的寬度（螢幕實際像素）。PDF 與網頁照這個寬度畫。
    pub width: u32,
    /// 螢幕的縮放比例。
    pub scale: f32,
    /// 使用者按了「載入預覽」：網路上的大檔案也讀。
    pub load_large: bool,
    /// 副檔名不是網頁、內容是（先前回了 [`DocumentBody::Disguised`]）：照網頁畫。
    #[serde(default)]
    pub web: bool,
}

/// 網頁預覽畫不出來是因為這台電腦沒有 WebView2 或它被關掉。
pub fn no_web_view() -> &'static str {
    crate::t!(shared::no_web_view)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum DocumentBody {
    /// PDF 的一頁或整個網頁，就是 `pictures` 的第一張。
    Picture,
    /// Word 與 PowerPoint 的內容；`Block::Image` 指到 `pictures`。
    Blocks(Vec<crate::markdown::Block>),
    /// Excel 的一張工作表。
    Table(Vec<Vec<String>>),
    /// 副檔名跟內容不一樣，還沒解析：照實際的內容再要一次。
    Disguised(crate::preview::Actual),
}

#[derive(Clone, Debug)]
pub struct Document {
    pub body: DocumentBody,
    pub pictures: Vec<Bitmap>,
    pub page: u32,
    /// 總頁數、投影片數或工作表數。
    pub pages: u32,
    /// 工作表名稱。
    pub sheets: Vec<String>,
    /// 只顯示開頭一部分。
    pub truncated: bool,
}

/// 「新增」選單上的一種文件。
#[derive(Clone, Debug)]
pub struct NewFileType {
    pub label: String,
    /// 含點，例如 `.docx`。
    pub extension: String,
    pub template: crate::ops::NewTemplate,
}

#[derive(Clone, Debug)]
pub struct Place {
    pub display: Arc<str>,
    pub location: Location,
    pub kind: PlaceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// 桌面、下載、文件、圖片等。
    Known,
    Drive,
    /// 已連過或已對應的網路位置。
    Network,
    /// 掛載的 ISO（退得掉的光碟機）；側欄跟本機磁碟放在一起。實體光碟機是 `Drive`。
    Disc,
    /// USB 隨身碟、外接硬碟、記憶卡（可以退出）；側欄跟本機磁碟放在一起。
    Removable,
}

/// 一個磁碟的總容量與目前可用（位元組）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskSpace {
    pub total: u64,
    pub free: u64,
}

pub type Reply<T> = Receiver<Result<T, FmError>>;

pub trait Backend: Send + Sync + 'static {
    fn list(&self, location: &Location) -> Receiver<ListEvent>;
    fn watch(&self, folder: &Path) -> Receiver<WatchEvent>;
    /// 重讀資料夾裡這幾個名稱現在的樣子；已經不在的是 `None`。
    /// 沒實作的後端丟掉通道，畫面就整個重列。
    fn stat_names(&self, _folder: &Path, _names: Vec<OsString>) -> Reply<Vec<NameNow>> {
        async_channel::bounded(1).1
    }
    fn icon(&self, key: &IconKey, pixels: u32) -> Reply<Bitmap>;
    fn thumbnail(&self, file: &Path, pixels: u32) -> Reply<Bitmap>;
    /// 依副檔名與內容決定種類；不支援回 `Unsupported`。圖片縮到長邊 `max_pixels` 以內。
    fn preview(&self, file: &Path, max_pixels: u32) -> Reply<Preview>;
    /// 記憶體裡的圖片或文字（遠端抓下來的開頭）。`name` 只看副檔名；`truncated` 是後面還有。
    fn preview_bytes(
        &self,
        _name: &Path,
        _data: Vec<u8>,
        _truncated: bool,
        _max_pixels: u32,
    ) -> Reply<Preview> {
        async_channel::bounded(1).1
    }
    /// PDF、Office、網頁（種類見 `preview::rich_kind`）。沒實作的後端丟掉通道。
    fn document(&self, _file: &Path, _request: DocumentRequest) -> Reply<Document> {
        async_channel::bounded(1).1
    }
    /// 預覽的不是原本那個檔案了（換檔、關掉預覽）：為它留著的東西可以放掉。
    fn close_document(&self) {}
    /// 程式要結束了：停掉還在做的預覽，清掉它放在磁碟上的暫存資料。
    fn shutdown(&self) {}
    /// 用 Windows 預設程式開啟，等同在內建檔案總管雙擊。
    fn open(&self, file: &Path) -> Reply<()>;
    /// 用記事本開（文字腳本：不可以讓 Windows 執行它）。
    fn open_text(&self, file: &Path) -> Reply<()>;
    /// 開啟本機的網頁檔並停在 `#section`。沒實作的後端只開檔案。
    fn open_at(&self, page: &Path, _section: &str) -> Reply<()> {
        self.open(page)
    }
    /// 捷徑（`.lnk`）記的目標，與它是不是資料夾（捷徑檔沒記就是 `None`）。
    /// 只讀捷徑檔本身，不碰目標。整個是 `None` 表示沒有路徑可開。
    fn shortcut_target(&self, _file: &Path) -> Reply<Option<(PathBuf, Option<bool>)>> {
        let (sender, receiver) = async_channel::bounded(1);
        let _ = sender.try_send(Ok(None));
        receiver
    }
    /// 目標搬走了就照 Windows 的方式追（不跳視窗、不改寫捷徑）；
    /// 回現在找得到的位置與它是不是資料夾。
    fn shortcut_find(&self, _file: &Path) -> Reply<Option<(PathBuf, bool)>> {
        let (sender, receiver) = async_channel::bounded(1);
        let _ = sender.try_send(Ok(None));
        receiver
    }
    /// 這台電腦登記的新文件類型（文字文件以外的）。沒實作的後端沒有。
    fn new_file_types(&self) -> Reply<Vec<NewFileType>> {
        let (sender, receiver) = async_channel::bounded(1);
        let _ = sender.try_send(Ok(Vec::new()));
        receiver
    }
    /// 常用位置與磁碟。`reread` 是名稱要重讀的磁碟代號（A 是最低位）：
    /// 啟動與 F5 給全部，磁碟變動給有變的，其他沿用已知的。
    fn places(&self, reread: u32) -> Reply<Vec<Place>>;
    /// 磁碟用量。沒實作的後端丟掉通道，畫面就不畫用量條。
    fn disk_space(&self, _root: &Path) -> Reply<DiskSpace> {
        async_channel::bounded(1).1
    }
    /// 磁碟的格式與實體硬碟。另開執行緒問，一顆卡住不影響別顆；休眠中的硬碟不叫醒。
    /// 沒實作的後端丟掉通道，畫面就空著。
    fn drive_info(&self, _root: &Path) -> Reply<DriveInfo> {
        async_channel::bounded(1).1
    }
    /// 這幾顆實體硬碟的健康狀態，跟 `disks` 一一對應。沒實作的後端丟掉通道。
    fn drive_health(&self, _disks: Vec<u32>) -> Reply<Vec<Health>> {
        async_channel::bounded(1).1
    }
    /// 磁碟清單可能變了（插拔、掛載、網路磁碟）就送一次；連續多次可以只剩一次。
    /// 值是有變的磁碟代號（A 是最低位，併起來送），不知道是哪個就是 0。
    /// 沒實作的後端丟掉通道。
    fn drive_changes(&self) -> Receiver<u32> {
        async_channel::bounded(1).1
    }
    /// 網路磁碟（`Z:\`）對應的 `\\伺服器\共用`；不是的話 `None`。只查本機的連線表，
    /// 不碰網路，畫面執行緒可以直接叫。
    fn mapped_target(&self, _root: &Path) -> Option<PathBuf> {
        None
    }
    /// 中斷網路磁碟（`Z:\`）或共用（`\\伺服器\共用`）的連線；有代號的連「下次登入自動連」
    /// 的登記一起拿掉。不刪 Windows 存的帳號密碼。`force` 是 false 時，還有檔案開著就
    /// 什麼都不做、回 `InUse`。沒實作的後端丟掉通道。
    fn disconnect(&self, _root: &Path, _force: bool) -> Reply<()> {
        async_channel::bounded(1).1
    }
    /// 在資料夾和子資料夾裡找名稱，邊找邊送；丟掉 `Receiver` 就停。
    /// 沒實作的後端丟掉通道。
    fn search_under(&self, _query: UnderQuery) -> Receiver<UnderEvent> {
        async_channel::bounded(1).1
    }
    /// 照片、影片的拍攝時間、尺寸、長度，一個檔讀完送一個；沒下載的雲端檔案不讀。
    /// 丟掉 `Receiver` 就停。沒實作的後端丟掉通道。
    fn media(&self, _files: Vec<PathBuf>) -> Receiver<(PathBuf, Media)> {
        async_channel::bounded(1).1
    }
    /// 照片的拍攝時間（EXIF 的 `YYYY:MM:DD HH:MM:SS`），跟 `files` 一一對應；沒有的、
    /// 雲端未下載的是 `None`。丟掉 `Receiver` 就停。沒實作的後端丟掉通道。
    fn taken_times(&self, _files: Vec<PathBuf>) -> Reply<Vec<Option<String>>> {
        async_channel::bounded(1).1
    }
    /// Windows 自己的「連線網路磁碟機」視窗；回有沒有連上（取消是 `false`）。
    /// 密碼由 Windows 處理。沒實作的後端丟掉通道。
    fn connect_drive(&self) -> Reply<bool> {
        async_channel::bounded(1).1
    }
    /// 把「最近」紀錄加密、解密（Windows 上是目前使用者的 DPAPI）。
    /// 做不到回 `None`：紀錄就只留在記憶體裡。
    fn seal(&self, _plain: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn unseal(&self, _sealed: &[u8]) -> Option<Vec<u8>> {
        None
    }

    /// 退出 `root` 會一起消失的磁碟代號（同一顆磁碟的其他分割區，含自己）。
    fn drive_group(&self, root: &Path) -> Reply<Vec<PathBuf>> {
        let (sender, receiver) = async_channel::bounded(1);
        let _ = sender.try_send(Ok(vec![root.to_path_buf()]));
        receiver
    }
    /// 退出抽得走的裝置（`E:\`）。有程式開著上面的檔案時什麼都不做、回 `InUse`。
    /// 沒實作的後端丟掉通道。
    fn eject_drive(&self, _root: &Path) -> Reply<()> {
        async_channel::bounded(1).1
    }
}
