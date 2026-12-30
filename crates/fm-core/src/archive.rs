//! 壓縮檔與光碟映像：畫面、Windows 層、解壓工作行程共用的型別與接口。
//!
//! # 給做畫面的人
//!
//! **看內容**：[`Archives::list`] → [`Listing`]。`need` 有值時清單可能不完整（要密碼、
//! 或超過上限只列到一半）；回答後用新的參數再叫一次。`legacy_names` 是 `true` 時讓使用者
//! 改編碼（[`NameEncoding`]），再叫一次就看得到新檔名。
//!
//! **解壓**：`ops::Request::Extract` 交給 `FileOps::prepare`：
//! - `plan.need` 有值：`start` 不會動手。`Password` → 把輸入的密碼放進
//!   `Extract::passwords` 再 `prepare`；`HighRatio`／`TooMany` → 使用者同意後設
//!   `allow_large` 再 `prepare`。使用者取消就丟掉，硬碟沒有任何改動。
//! - `plan.conflicts`：跟複製一樣問「取代、略過、保留兩份」。
//! - `plan.blocked`：不會解的項目（名稱不安全、連結）。
//! - 進行中收到 `OpEvent::Ask`：呼叫 `Job::answer(true)` 繼續、`false` 停止。
//! - `Outcome::notes`：要讓使用者看到的說明（解了幾個、來源標記存不了……）。
//!
//! **壓縮**：`ops::Request::Compress`；完成的項目 `now` 是實際寫出的檔名
//! （同名會自動變成「名稱 (2).zip」）。沒壓進去的項目在 `items` 裡是 `Failed`。

use crate::t;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::api::{FileId, Receiver, Reply};
use crate::ops::Target;

/// 密碼。只放記憶體：丟掉時清掉，`Debug` 不印內容。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// 舊壓縮檔的檔名編碼。`Auto` 由程式判斷。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameEncoding {
    #[default]
    Auto,
    Utf8,
    Big5,
    Gbk,
    ShiftJis,
    Cp437,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Gz,
    Bz2,
    Xz,
    Zst,
    Rar,
    Iso,
}

/// 壓縮檔裡的一個項目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveEntry {
    /// 在這個壓縮檔裡的編號，`Extract::entries` 用它指定。
    pub index: u32,
    /// 用 `/` 分隔、沒有結尾 `/`。`problem` 有值時是原樣（只能拿來顯示）。
    pub path: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub encrypted: bool,
    /// 不會解出來的原因。
    pub problem: Option<String>,
}

/// 開始前（或進行中）要使用者回答的事。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Need {
    /// `wrong`：剛才給的密碼不對。
    Password { wrong: bool },
    /// 解開後超過 1 GB，而且超過壓縮檔的 100 倍。`unpacked` 可能只是「至少」。
    HighRatio { unpacked: u64, packed: u64 },
    /// 超過 10 萬個項目。
    TooMany { items: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    #[serde(skip)]
    pub stamp: Option<ArchiveStamp>,
    /// 通過驗證的是第幾個密碼。
    #[serde(skip)]
    pub password: Option<usize>,
    pub format: ArchiveFormat,
    /// 實際用的編碼。
    pub encoding: NameEncoding,
    /// 有舊式（沒標明編碼的）檔名：改編碼會有差。
    pub legacy_names: bool,
    pub entries: Vec<ArchiveEntry>,
    /// 宣告的解開大小合計。
    pub total: u64,
    pub need: Option<Need>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveStamp {
    pub id: Option<FileId>,
    pub size: u64,
    /// FILETIME。
    pub modified: u64,
}

pub fn archive_changed() -> &'static str {
    t!(archive::changed)
}

/// 解到哪一層。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtractMode {
    /// 最上層只有一個項目就直接放在 `into`，否則建一個以壓縮檔命名的資料夾。
    #[default]
    Smart,
    /// 直接放在 `into`。
    Here,
    /// 放進 `into\壓縮檔名稱\`。
    NewFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extract {
    pub archive: PathBuf,
    pub stamp: Option<ArchiveStamp>,
    /// 目的資料夾。
    pub into: PathBuf,
    pub mode: ExtractMode,
    /// 「看內容」裡選的項目（選資料夾含裡面的全部）；`None` 是全部。
    pub entries: Option<Vec<u32>>,
    /// 選取時所在的資料夾（`a/b`，最上層是空字串）：解出來的路徑去掉這一段。
    pub base: String,
    /// 依序試。多個壓縮檔時，把上一個成功的放最前面。
    pub passwords: Vec<Secret>,
    pub encoding: NameEncoding,
    /// 使用者同意解開超過上限的（見 `Need`）。
    pub allow_large: bool,
}

impl Extract {
    pub fn new(archive: impl Into<PathBuf>, into: impl Into<PathBuf>) -> Self {
        Self {
            archive: archive.into(),
            stamp: None,
            into: into.into(),
            mode: ExtractMode::Smart,
            entries: None,
            base: String::new(),
            passwords: Vec::new(),
            encoding: NameEncoding::Auto,
            allow_large: false,
        }
    }
}

/// 可以做出來的格式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackFormat {
    #[default]
    Zip,
    SevenZ,
    TarGz,
    /// 電腦有裝 WinRAR 才能用（[`Archives::rar_available`]）。
    Rar,
}

impl PackFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::TarGz => "tar.gz",
            Self::Rar => "rar",
        }
    }

    /// ZIP 與 7z 可以設密碼。
    pub fn takes_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Fast,
    #[default]
    Normal,
    Best,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compress {
    pub items: Vec<Target>,
    /// 輸出檔放在哪個資料夾。
    pub into: PathBuf,
    /// 輸出檔名（含副檔名）。
    pub name: OsString,
    pub format: PackFormat,
    pub level: Level,
    pub password: Option<Secret>,
    /// 同名的輸出檔丟進回收筒、用原本的名稱（AI 的 `--replace`）；否則另外編號。
    pub replace: bool,
}

/// 預設的輸出檔名：一個項目用它的名字，多個用所在資料夾的名字。
pub fn default_pack_name(items: &[Target], format: PackFormat) -> OsString {
    let base = match items {
        [one] => {
            let name = one.path.file_name().unwrap_or_default();
            if one.path.is_dir() {
                name.to_os_string()
            } else {
                Path::new(name).file_stem().unwrap_or(name).to_os_string()
            }
        }
        [first, ..] => first
            .path
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_os_string(),
        [] => OsString::new(),
    };
    let mut name = if base.is_empty() {
        OsString::from(t!(archive::default_name))
    } else {
        base
    };
    name.push(".");
    name.push(format.extension());
    name
}

/// 看壓縮檔內容。所有方法立刻返回；丟掉 `Receiver` 就是取消。
pub trait Archives: Send + Sync + 'static {
    fn list(
        &self,
        archive: &Path,
        passwords: Vec<Secret>,
        encoding: NameEncoding,
        allow_large: bool,
    ) -> Reply<Listing>;
    /// 有裝 WinRAR 才提供「壓成 RAR」。
    fn rar_available(&self) -> bool;
}

/// 退出光碟前讓畫面「先離開並放掉監看」：拿到磁碟根目錄（`E:\`），
/// 做完後從回傳的通道送一個 `()`（丟掉傳送端也算做完）。引擎最多等 5 秒。
pub type Release = Box<dyn FnOnce(&Path) -> Receiver<()> + Send>;

/// 掛載、退出動手之前問一下：回 `true` 就不做了。
pub type Stop = Box<dyn Fn() -> bool + Send>;

/// 因為 [`Stop`] 而沒有做時，錯誤裡的字。
pub fn disc_stopped() -> &'static str {
    t!(archive::disc_stopped)
}

/// ISO 掛載。
pub trait Discs: Send + Sync + 'static {
    /// 已經掛載的話回磁碟根目錄（`E:\`）。
    fn mounted(&self, iso: &Path) -> Reply<Option<PathBuf>>;
    /// 掛載（唯讀，關掉檔案總管後仍在）；已經掛著就回原本那個。回磁碟根目錄。
    fn mount(&self, iso: &Path) -> Reply<PathBuf>;
    /// 退出。`target` 是 ISO 檔，或光碟機的根目錄。有檔案開著時回錯誤、不退。
    fn eject(&self, target: &Path, release: Release) -> Reply<()>;
    /// 同 `mount`，但還沒真的掛之前 `stop` 成立就回 [`disc_stopped`]。
    fn mount_unless(&self, iso: &Path, stop: Stop) -> Reply<PathBuf> {
        let _ = stop;
        self.mount(iso)
    }
    /// 同 `eject`，但還沒真的退之前 `stop` 成立就回 [`DISC_STOPPED`]。
    fn eject_unless(&self, target: &Path, release: Release, stop: Stop) -> Reply<()> {
        let _ = stop;
        self.eject(target, release)
    }
}
