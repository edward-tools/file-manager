//! 工具（找重複、圖片、編碼、差異、比較資料夾、分割合併、Git 狀態）的資料與接口。
//!
//! 核心實作在 `fm-tools`（不碰畫面）；畫面與 AI 都走這裡的型別。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use crate::api::Receiver;

/// 做到哪裡。`total`、`bytes_total` 是 0 代表還不知道。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolProgress {
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolError {
    Cancelled,
    Failed(String),
}

impl ToolError {
    pub fn message(&self) -> String {
        match self {
            ToolError::Cancelled => crate::t!(core_tools::cancelled).into(),
            ToolError::Failed(why) => why.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ToolEvent<T> {
    Progress(ToolProgress),
    Done(T),
    Failed(String),
}

/// 讀不到或刻意略過的項目與原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub why: String,
}

// ---- 找重複檔案 ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DupFile {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DupGroup {
    pub size: u64,
    /// 最早的排第一個（畫面上「勾選其他的」留下它）。
    pub files: Vec<DupFile>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DupReport {
    /// 佔空間多的排前面。
    pub groups: Vec<DupGroup>,
    pub scanned: u64,
    /// 同一個檔案的其他硬連結：刪掉省不了空間，不算重複。
    pub hard_links: u64,
    pub skipped: Vec<Skipped>,
}

impl DupReport {
    /// 每組只留一個可以省下的大小。
    pub fn wasted(&self) -> u64 {
        self.groups
            .iter()
            .map(|g| g.size * (g.files.len().saturating_sub(1) as u64))
            .sum()
    }
}

// ---- 比較資料夾 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareKind {
    LeftOnly,
    RightOnly,
    Different,
    Same,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompareMeta {
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareRow {
    /// 相對於兩邊資料夾。
    pub path: PathBuf,
    pub kind: CompareKind,
    pub left: Option<CompareMeta>,
    pub right: Option<CompareMeta>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompareReport {
    pub left: PathBuf,
    pub right: PathBuf,
    pub by_content: bool,
    /// 只在一邊的資料夾只列一次，裡面的不展開。
    pub rows: Vec<CompareRow>,
    pub skipped: Vec<Skipped>,
}

impl CompareReport {
    pub fn count(&self, kind: CompareKind) -> usize {
        self.rows.iter().filter(|r| r.kind == kind).count()
    }
}

// ---- 文字編碼 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Big5,
    Gbk,
    ShiftJis,
    Western,
}

impl TextEncoding {
    pub const ALL: [TextEncoding; 8] = [
        TextEncoding::Utf8,
        TextEncoding::Utf8Bom,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
        TextEncoding::Big5,
        TextEncoding::Gbk,
        TextEncoding::ShiftJis,
        TextEncoding::Western,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::Utf8Bom => crate::t!(core_tools::encoding::utf8_bom),
            TextEncoding::Utf16Le => "UTF-16 LE",
            TextEncoding::Utf16Be => "UTF-16 BE",
            TextEncoding::Big5 => crate::t!(core_tools::encoding::big5),
            TextEncoding::Gbk => crate::t!(core_tools::encoding::gbk),
            TextEncoding::ShiftJis => crate::t!(core_tools::encoding::shift_jis),
            TextEncoding::Western => crate::t!(core_tools::encoding::western),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Newline {
    /// 原檔是什麼就是什麼。
    #[default]
    Keep,
    CrLf,
    Lf,
    Cr,
}

impl Newline {
    pub fn label(self) -> &'static str {
        match self {
            Newline::Keep => crate::t!(core_tools::newline::keep),
            Newline::CrLf => crate::t!(core_tools::newline::crlf),
            Newline::Lf => crate::t!(core_tools::newline::lf),
            Newline::Cr => "CR",
        }
    }
}

/// 原檔裡實際用的換行。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NewlineCounts {
    pub crlf: u64,
    pub lf: u64,
    pub cr: u64,
}

impl NewlineCounts {
    pub fn label(self) -> &'static str {
        match (self.crlf > 0, self.lf > 0, self.cr > 0) {
            (false, false, false) => crate::t!(core_tools::newline::none),
            (true, false, false) => "CRLF",
            (false, true, false) => "LF",
            (false, false, true) => "CR",
            _ => crate::t!(core_tools::newline::mixed),
        }
    }
}

/// 轉不過去的字在哪裡（行、欄都從 1 起算）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadChar {
    pub line: u64,
    pub column: u64,
    pub ch: char,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPreview {
    /// 自動判斷的結果。
    pub detected: TextEncoding,
    /// 這次實際用哪個解。
    pub from: TextEncoding,
    pub to: TextEncoding,
    pub newlines: NewlineCounts,
    /// 開頭一段解出來的文字。
    pub text: String,
    /// `text` 是不是整個檔案。
    pub whole: bool,
    pub lines: u64,
    /// 原檔用 `from` 讀不出來的地方有幾個。
    pub unreadable: u64,
    /// 目的編碼寫不出來的字有幾個。
    pub unmappable: u64,
    /// 前幾個的位置。
    pub places: Vec<BadChar>,
}

// ---- 文字差異 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Changed,
    /// 只在左邊。
    Removed,
    /// 只在右邊。
    Added,
}

/// 一行的一邊：行號、內容、這一行裡不一樣的位元組範圍。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSide {
    pub number: u64,
    pub text: String,
    pub marks: Vec<std::ops::Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffKind,
    pub left: Option<DiffSide>,
    pub right: Option<DiffSide>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Diff {
    /// 至少一邊不是文字檔：只說是否相同。
    Binary { same: bool },
    /// 超過上限。`same` 是整個檔案的比對結果。
    TooLarge { same: bool, limit: String },
    Text {
        rows: Vec<DiffRow>,
        /// 每一處不同的第一列在 `rows` 的位置。
        blocks: Vec<usize>,
        /// 兩邊的位元組完全一樣。
        same_bytes: bool,
        left: (TextEncoding, &'static str),
        right: (TextEncoding, &'static str),
    },
}

// ---- 圖片 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Jpeg,
    Png,
    /// 只有無損。
    Webp,
    Bmp,
    Gif,
    Tiff,
    Ico,
    Tga,
    Qoi,
}

impl ImageKind {
    pub const ALL: [ImageKind; 9] = [
        ImageKind::Jpeg,
        ImageKind::Png,
        ImageKind::Webp,
        ImageKind::Bmp,
        ImageKind::Gif,
        ImageKind::Tiff,
        ImageKind::Ico,
        ImageKind::Tga,
        ImageKind::Qoi,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ImageKind::Jpeg => "JPG",
            ImageKind::Png => "PNG",
            ImageKind::Webp => "WebP",
            ImageKind::Bmp => "BMP",
            ImageKind::Gif => "GIF",
            ImageKind::Tiff => "TIFF",
            ImageKind::Ico => "ICO",
            ImageKind::Tga => "TGA",
            ImageKind::Qoi => "QOI",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ImageKind::Jpeg => "jpg",
            ImageKind::Png => "png",
            ImageKind::Webp => "webp",
            ImageKind::Bmp => "bmp",
            ImageKind::Gif => "gif",
            ImageKind::Tiff => "tif",
            ImageKind::Ico => "ico",
            ImageKind::Tga => "tga",
            ImageKind::Qoi => "qoi",
        }
    }

    /// 可以當來源的副檔名。
    pub fn readable(extension: &str) -> bool {
        matches!(
            extension.to_ascii_lowercase().as_str(),
            "jpg"
                | "jpeg"
                | "jfif"
                | "png"
                | "webp"
                | "bmp"
                | "gif"
                | "tif"
                | "tiff"
                | "ico"
                | "tga"
                | "qoi"
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Resize {
    #[default]
    Keep,
    Percent(u32),
    /// 放得進這個長寬、維持比例。只填一邊就照那一邊。
    Fit {
        width: Option<u32>,
        height: Option<u32>,
    },
}

/// 順時針。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    None,
    Right,
    Half,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageEdit {
    /// `None`：跟原檔同一種格式。
    pub format: Option<ImageKind>,
    /// 只有 JPG 用，1～100。
    pub quality: u8,
    pub resize: Resize,
    pub turn: Turn,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

impl Default for ImageEdit {
    fn default() -> Self {
        ImageEdit {
            format: None,
            quality: 90,
            resize: Resize::Keep,
            turn: Turn::None,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

// ---- 分割與合併 ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinPlan {
    /// 第一片。
    pub first: PathBuf,
    /// 合併出來的檔名。
    pub name: String,
    pub parts: u32,
    pub bytes: u64,
    /// 缺的片（檔名），最多列前面一百個。有缺就不能合併。
    pub missing: Vec<String>,
    /// 一共缺幾片。
    pub missing_total: u32,
    /// 旁邊的 `.sha256` 記的值。
    pub sha256: Option<String>,
}

/// 合併做完、校驗值相符時的那一句；其他情況一律是沒有核對。
pub fn join_verified() -> &'static str {
    crate::t!(shared::join_verified)
}

/// `名稱.012` → (名稱, 12)。
pub fn parse_part(file_name: &str) -> Option<(&str, u32)> {
    let (name, digits) = file_name.rsplit_once('.')?;
    (digits.len() >= 3 && !name.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok().map(|n| (name, n)))
        .flatten()
        .filter(|(_, n)| *n > 0)
}

// ---- 會寫出新檔案的工具（走檔案操作，有進度、可取消、可復原） ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Make {
    /// 另存新的圖片在原檔旁邊。
    Images {
        items: Vec<PathBuf>,
        edit: ImageEdit,
    },
    /// 另存轉了編碼的文字檔。
    Text {
        item: PathBuf,
        from: TextEncoding,
        to: TextEncoding,
        newline: Newline,
    },
    /// 分割成 `名稱.001`…，加一個 `名稱.sha256`。
    Split { item: PathBuf, part_size: u64 },
    /// 從第一片合併回來並核對 SHA-256。
    Join { first: PathBuf },
}

impl Make {
    /// 讀哪些檔案。
    pub fn sources(&self) -> Vec<PathBuf> {
        match self {
            Make::Images { items, .. } => items.clone(),
            Make::Text { item, .. } | Make::Split { item, .. } => vec![item.clone()],
            Make::Join { first } => vec![first.clone()],
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Make::Images { .. } => crate::t!(core_tools::make::images),
            Make::Text { .. } => crate::t!(core_tools::make::text),
            Make::Split { .. } => crate::t!(core_tools::make::split),
            Make::Join { .. } => crate::t!(core_tools::make::join),
        }
    }
}

// ---- Git ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitMark {
    /// 改過（含已暫存的）。
    Changed,
    /// 新加進索引、還沒提交。
    Added,
    Untracked,
    /// 資料夾裡面有改動。
    Inside,
}

impl GitMark {
    pub fn label(self) -> &'static str {
        match self {
            GitMark::Changed => crate::t!(core_tools::git::changed),
            GitMark::Added => crate::t!(core_tools::git::added),
            GitMark::Untracked => crate::t!(core_tools::git::untracked),
            GitMark::Inside => crate::t!(core_tools::git::inside),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatus {
    /// 工作目錄的最上層。
    pub root: PathBuf,
    pub branch: String,
    pub detached: bool,
    /// 整個專案的數量。
    pub changed: u32,
    pub added: u32,
    pub untracked: u32,
    pub deleted: u32,
    /// 目前資料夾裡的項目（名稱 → 標記）。
    /// 目前資料夾整個在一個未追蹤的資料夾裡：裡面每一項都算未追蹤。
    pub untracked_folder: bool,
    pub marks: BTreeMap<String, GitMark>,
}

// ---- 找最大的檔案 ----

#[derive(Clone, Debug, Default)]
pub struct LargestReport {
    /// 大的在前。
    pub files: Vec<DupFile>,
    pub scanned: u64,
    /// 沒有看到的（打不開、連結、只在雲端）。
    pub skipped: Vec<Skipped>,
}

// ---- 接口 ----

/// 只讀的工具查詢。所有方法立刻返回；丟掉 `Receiver` 就是取消。
pub trait Tools: Send + Sync {
    fn duplicates(&self, roots: Vec<PathBuf>) -> Receiver<ToolEvent<DupReport>>;

    /// 裡面最大的 `limit` 個檔案（含子資料夾），大的在前。
    fn largest(&self, roots: Vec<PathBuf>, limit: usize) -> Receiver<ToolEvent<LargestReport>>;

    /// 丟進資源回收筒之前再看一次：回傳掃描之後大小或時間變了、或不見了的檔案。
    fn changed(&self, files: Vec<DupFile>) -> Receiver<ToolEvent<Vec<PathBuf>>>;

    fn compare(
        &self,
        left: PathBuf,
        right: PathBuf,
        by_content: bool,
    ) -> Receiver<ToolEvent<CompareReport>>;

    fn diff(&self, left: PathBuf, right: PathBuf) -> Receiver<ToolEvent<Diff>>;

    /// `from` 是 `None` 就自動判斷。
    fn text_preview(
        &self,
        path: PathBuf,
        from: Option<TextEncoding>,
        to: TextEncoding,
        newline: Newline,
    ) -> Receiver<ToolEvent<TextPreview>>;

    fn join_plan(&self, first: PathBuf) -> Receiver<ToolEvent<JoinPlan>>;

    /// 不在 Git 專案裡回傳 `None`。
    fn git_status(&self, folder: PathBuf) -> Receiver<ToolEvent<Option<GitStatus>>>;
}
