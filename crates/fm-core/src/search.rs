//! 整機檔名搜尋與資料夾大小的接口。只讀，不碰檔案內容。

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::api::{Entry, EntryKind, FmError, Receiver, Reply};
use crate::group::size_band;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// 索引裡的全部。只有使用者自己搜尋時用。
    Everything,
    /// 只找這些資料夾底下的；空的就什麼都找不到。必須是真正的路徑。
    Under(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub scope: Scope,
    pub limit: usize,
}

#[derive(Clone, Debug)]
pub struct Found {
    /// 排好順序。`Entry::location` 是完整路徑，`id` 是 `None`。
    pub entries: Vec<Entry>,
    /// 符合的總數，可能比 `entries` 多。
    pub total: usize,
    /// 清單還沒建完，結果可能不完整。
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    /// 還沒用過搜尋，沒有掃過。
    Off,
    /// `usable`：已有上次的清單或掃到一半的，可以先搜。
    Scanning {
        items: u64,
        usable: bool,
    },
    Ready {
        items: u64,
        /// 沒有權限而略過的資料夾數。
        skipped: u64,
    },
    Failed(String),
}

pub trait Search: Send + Sync + 'static {
    /// 開始建立或更新清單；已經在做就不重複。第一次搜尋時由畫面呼叫。
    fn wake(&self);
    /// 先送目前狀態，之後有變才送（最多每 0.2 秒一次）。
    fn status(&self) -> Receiver<IndexStatus>;
    /// 丟掉 `Receiver` 就停止查詢。
    fn find(&self, query: Query) -> Reply<Found>;
    /// 發現這個路徑已經不在了。
    fn forget(&self, path: &Path);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderSize {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// 讀不到的資料夾數；不是 0 就代表實際更大。
    pub unreadable: u64,
}

#[derive(Clone, Debug)]
pub enum SizeEvent {
    /// 目前累計。
    Progress(FolderSize),
    Done(FolderSize),
    Failed(FmError),
}

pub trait Sizes: Send + Sync + 'static {
    /// 丟掉 `Receiver` 就停止計算。
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent>;
}

/// 「這個資料夾和子資料夾」的類型篩選。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    Any,
    Folder,
    Document,
    Picture,
    Video,
    Audio,
    Archive,
    Program,
}

impl KindFilter {
    pub const ALL: [Self; 8] = [
        Self::Any,
        Self::Folder,
        Self::Document,
        Self::Picture,
        Self::Video,
        Self::Audio,
        Self::Archive,
        Self::Program,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => crate::t!(core::search::all_kinds),
            Self::Folder => crate::t!(core::search::folder),
            Self::Document => crate::t!(core::search::document),
            Self::Picture => crate::t!(core::search::picture),
            Self::Video => crate::t!(core::search::video),
            Self::Audio => crate::t!(core::search::audio),
            Self::Archive => crate::t!(core::search::archive),
            Self::Program => crate::t!(core::search::program),
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Any | Self::Folder => &[],
            Self::Document => &[
                "txt", "md", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
                "odp", "rtf", "csv", "log", "htm", "html", "xml", "json",
            ],
            Self::Picture => &[
                "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "ico",
                "raw", "cr2", "nef",
            ],
            Self::Video => &[
                "mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v", "mpg", "mpeg",
            ],
            Self::Audio => &["mp3", "wav", "flac", "aac", "m4a", "ogg", "wma", "opus"],
            Self::Archive => &[
                "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab",
            ],
            Self::Program => &[
                "exe", "msi", "bat", "cmd", "ps1", "com", "scr", "msix", "appx",
            ],
        }
    }

    fn matches(self, entry: &Entry) -> bool {
        let folder = entry.kind == EntryKind::Folder;
        match self {
            Self::Any => true,
            Self::Folder => folder,
            _ => {
                !folder
                    && entry
                        .location
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            self.extensions()
                                .iter()
                                .any(|wanted| ext.eq_ignore_ascii_case(wanted))
                        })
            }
        }
    }
}

/// 大小篩選，照 Windows 檔案總管的分段。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SizeFilter {
    #[default]
    Any,
    Empty,
    Tiny,
    Small,
    Medium,
    Large,
    Huge,
    Gigantic,
}

impl SizeFilter {
    pub const ALL: [Self; 8] = [
        Self::Any,
        Self::Empty,
        Self::Tiny,
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::Huge,
        Self::Gigantic,
    ];

    /// 在 [`SIZE_BANDS`] 裡的第幾級；「所有大小」沒有。
    fn band(self) -> Option<usize> {
        match self {
            Self::Any => None,
            Self::Empty => Some(0),
            Self::Tiny => Some(1),
            Self::Small => Some(2),
            Self::Medium => Some(3),
            Self::Large => Some(4),
            Self::Huge => Some(5),
            Self::Gigantic => Some(6),
        }
    }

    pub fn label(self) -> &'static str {
        self.band()
            .map_or(crate::t!(core::search::all_sizes), crate::group::size_name)
    }

    /// 資料夾沒有大小，選了大小就不列資料夾。
    fn matches(self, entry: &Entry) -> bool {
        let Some(band) = self.band() else {
            return true;
        };
        entry.kind != EntryKind::Folder && entry.size.is_some_and(|size| size_band(size) == band)
    }
}

/// 在一個資料夾和它的子資料夾裡找名稱。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnderQuery {
    pub folder: PathBuf,
    /// 空白隔開的詞全部要符合，不分大小寫；含 `*`、`?` 的詞比對整個名稱。
    pub text: String,
    pub kind: KindFilter,
    pub size: SizeFilter,
    /// 修改時間在 `[after, before)`。
    pub after: Option<SystemTime>,
    pub before: Option<SystemTime>,
    /// 不進隱藏、系統資料夾；也不列隱藏的項目。
    pub show_hidden: bool,
}

impl UnderQuery {
    /// 這一項要不要列出（名稱與篩選）。
    pub fn matcher(&self) -> impl Fn(&Entry) -> bool + Send + use<> {
        let words: Vec<Vec<char>> = self
            .text
            .to_lowercase()
            .split_whitespace()
            .map(|w| w.chars().collect())
            .collect();
        let (kind, size, after, before, hidden) = (
            self.kind,
            self.size,
            self.after,
            self.before,
            self.show_hidden,
        );
        move |entry| {
            if !hidden && (entry.flags.hidden || entry.flags.system) {
                return false;
            }
            if !kind.matches(entry) || !size.matches(entry) {
                return false;
            }
            if after.is_some() || before.is_some() {
                let Some(at) = entry.modified else {
                    return false;
                };
                if after.is_some_and(|after| at < after)
                    || before.is_some_and(|before| at >= before)
                {
                    return false;
                }
            }
            let name = entry.display.to_lowercase();
            words.iter().all(|word| {
                if word.iter().any(|&c| c == '*' || c == '?') {
                    glob(word, &name.chars().collect::<Vec<_>>())
                } else {
                    name.contains(&word.iter().collect::<String>())
                }
            })
        }
    }
}

/// `*` 任意多個字、`?` 一個字，比對整個名稱。
fn glob(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if let Some((at, from)) = star {
            p = at + 1;
            n = from + 1;
            star = Some((at, n));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// 邊找邊送。丟掉 `Receiver` 就停止。
#[derive(Debug)]
pub enum UnderEvent {
    /// 一批符合的項目，照找到的順序。
    Found(Vec<Entry>),
    /// 已經看過幾個資料夾。
    Progress(u64),
    Done {
        folders: u64,
        /// 讀不到而略過的資料夾數。
        skipped: u64,
        /// 找到太多，只列前面這些。
        truncated: bool,
    },
    /// 起點讀不到。
    Failed(FmError),
}

/// 子資料夾搜尋最多列出這麼多個，避免把記憶體用光。
pub const UNDER_LIMIT: usize = 100_000;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::EntryFlags;

    fn entry(name: &str, kind: EntryKind, size: u64) -> Entry {
        Entry {
            name: name.into(),
            display: name.into(),
            location: PathBuf::from(r"C:\x").join(name),
            kind,
            size: (kind == EntryKind::File).then_some(size),
            modified: None,
            type_name: "".into(),
            flags: EntryFlags::default(),
            sort_key: [].into(),
            id: None,
            remote: None,
        }
    }

    fn query(text: &str) -> UnderQuery {
        UnderQuery {
            text: text.into(),
            ..UnderQuery::default()
        }
    }

    #[test]
    fn words_and_wildcards() {
        let found =
            |text: &str, name: &str| query(text).matcher()(&entry(name, EntryKind::File, 1));
        assert!(found("REPORT 2026", "2026 report.docx"));
        assert!(!found("report 2025", "2026 report.docx"));
        assert!(found("*.docx", "a.DOCX"));
        assert!(!found("*.docx", "a.docx.bak"));
        assert!(found("a?c", "abc"));
        assert!(found("中*檔", "中文測試檔"));
        assert!(found("*ab*ab", "abXabab"));
    }

    #[test]
    fn filters_narrow_the_matches() {
        let file = |name: &str, size| entry(name, EntryKind::File, size);
        let mut q = query("a");
        q.kind = KindFilter::Picture;
        let m = q.matcher();
        assert!(m(&file("a.JPG", 1)) && !m(&file("a.txt", 1)));
        assert!(!m(&entry("a.jpg", EntryKind::Folder, 0)));
        q.kind = KindFilter::Folder;
        assert!(q.matcher()(&entry("a", EntryKind::Folder, 0)));
        q.kind = KindFilter::Any;
        q.size = SizeFilter::Tiny;
        let m = q.matcher();
        // 級距照檔案總管：16,383 位元組起算「小」。
        assert!(m(&file("a", 16_382)) && !m(&file("a", 16_383)) && !m(&file("a", 0)));
        assert!(!m(&entry("a", EntryKind::Folder, 0)));
        q.size = SizeFilter::Any;
        let now = SystemTime::now();
        q.after = Some(now);
        let mut old = file("a", 1);
        old.modified = Some(now - std::time::Duration::from_secs(1));
        assert!(!q.matcher()(&old) && !q.matcher()(&file("a", 1)));
        old.modified = Some(now);
        assert!(q.matcher()(&old));
        let mut hidden = file("a", 1);
        hidden.flags.hidden = true;
        assert!(!query("a").matcher()(&hidden));
        let mut q = query("a");
        q.show_hidden = true;
        assert!(q.matcher()(&hidden));
    }
}
