//! 詳細檢視名稱以外的欄位：哪些顯示、什麼順序、多寬；以及在背景讀的照片、影片資料。

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 名稱欄一定在最前面，不在這裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Column {
    Modified,
    Kind,
    Size,
    Created,
    Taken,
    Dimensions,
    Duration,
}

impl Column {
    pub const ALL: [Column; 7] = [
        Column::Modified,
        Column::Kind,
        Column::Size,
        Column::Created,
        Column::Taken,
        Column::Dimensions,
        Column::Duration,
    ];

    /// 1.6 就有的三欄：沒改過欄位時顯示它們，寬度沿用舊設定。
    pub fn is_basic(self) -> bool {
        matches!(self, Column::Modified | Column::Kind | Column::Size)
    }

    /// 要另外打開檔案才知道的。
    pub fn is_media(self) -> bool {
        matches!(self, Column::Taken | Column::Dimensions | Column::Duration)
    }

    /// 新加欄位一開始的寬度。
    pub fn default_width(self) -> f32 {
        match self {
            Column::Modified | Column::Created | Column::Taken => 132.,
            Column::Kind => 112.,
            Column::Size => 84.,
            Column::Dimensions => 100.,
            Column::Duration => 84.,
        }
    }
}

/// 一個資料夾自己的欄位。`order` 一定是七欄各一次。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(String, u16)>", into = "Vec<(String, u16)>")]
pub struct ColumnSet {
    order: [Column; 7],
    /// 照 `Column::ALL` 的位置。
    shown: [bool; 7],
    /// 0 是沒調過。
    widths: [u16; 7],
}

impl Default for ColumnSet {
    fn default() -> Self {
        Self {
            order: Column::ALL,
            shown: Column::ALL.map(Column::is_basic),
            widths: [0; 7],
        }
    }
}

impl ColumnSet {
    pub fn is_shown(&self, column: Column) -> bool {
        self.shown[column as usize]
    }

    /// 看得到的欄，照畫面順序。
    pub fn shown(&self) -> impl Iterator<Item = Column> + '_ {
        self.order.iter().copied().filter(|&c| self.is_shown(c))
    }

    pub fn has_media(&self) -> bool {
        self.shown().any(Column::is_media)
    }

    pub fn toggle(&mut self, column: Column) {
        let shown = !self.is_shown(column);
        self.shown[column as usize] = shown;
        // 新打開的排在看得到的最後面。
        if shown {
            let last = self.order.len() - 1;
            self.move_to(column, last);
        }
    }

    pub fn width(&self, column: Column) -> Option<f32> {
        Some(self.widths[column as usize])
            .filter(|&w| w > 0)
            .map(f32::from)
    }

    pub fn set_width(&mut self, column: Column, width: f32) {
        self.widths[column as usize] = width.round() as u16;
    }

    fn move_to(&mut self, column: Column, at: usize) {
        let Some(from) = self.order.iter().position(|&c| c == column) else {
            return;
        };
        if from < at {
            self.order[from..=at].rotate_left(1);
        } else {
            self.order[at..=from].rotate_right(1);
        }
    }

    /// 拖曳：把 `column` 放到 `onto` 現在的位置（往右拖在它後面，往左拖在它前面）。
    pub fn drag(&mut self, column: Column, onto: Column) {
        if let Some(at) = self.order.iter().position(|&c| c == onto) {
            self.move_to(column, at);
        }
    }
}

fn name_of(column: Column) -> String {
    format!("{column:?}")
}

impl From<Vec<(String, u16)>> for ColumnSet {
    /// 檔案裡是看得到的欄與寬度，再來是藏起來但調過寬的（名稱前面有 `-`）；不認得的略過。
    fn from(saved: Vec<(String, u16)>) -> Self {
        let mut set = Self {
            order: Column::ALL,
            shown: [false; 7],
            widths: [0; 7],
        };
        let mut at = 0;
        for (name, width) in saved {
            if let Some(hidden) = name.strip_prefix('-') {
                if let Some(column) = Column::ALL.into_iter().find(|&c| name_of(c) == hidden) {
                    set.widths[column as usize] = width;
                }
                continue;
            }
            let found = Column::ALL.into_iter().find(|&c| name_of(c) == name);
            if let Some(column) = found
                && !set.is_shown(column)
            {
                set.move_to(column, at);
                set.shown[column as usize] = true;
                set.widths[column as usize] = width;
                at += 1;
            }
        }
        set
    }
}

impl From<ColumnSet> for Vec<(String, u16)> {
    fn from(set: ColumnSet) -> Self {
        let hidden = Column::ALL
            .into_iter()
            .filter(|&c| !set.is_shown(c) && set.widths[c as usize] > 0)
            .map(|c| (format!("-{}", name_of(c)), set.widths[c as usize]));
        set.shown()
            .map(|c| (name_of(c), set.widths[c as usize]))
            .chain(hidden)
            .collect()
    }
}

/// 照片與影片裡讀到的資料；沒有的是 `None`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    /// EXIF 的 `YYYY:MM:DD HH:MM:SS`。
    pub taken: Option<String>,
    /// 轉正之後的寬、高。
    pub dimensions: Option<(u32, u32)>,
    pub duration: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Picture,
    Video,
}

/// 看副檔名就知道有沒有得讀。
pub fn media_kind(path: &Path) -> Option<MediaKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "bmp" | "dib" | "tif" | "tiff"
        | "ico" | "webp" | "heic" | "heif" | "avif" | "jxr" | "wdp" | "cr2" | "cr3" | "nef"
        | "arw" | "dng" | "orf" | "rw2" => Some(MediaKind::Picture),
        "mp4" | "m4v" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "mpg" | "mpeg" | "ts" | "m2ts"
        | "mts" | "3gp" | "3g2" | "flv" => Some(MediaKind::Video),
        _ => None,
    }
}

/// `4032 × 3024`
pub fn dimensions_text((width, height): (u32, u32)) -> String {
    format!("{width} × {height}")
}

/// `4:05`、`1:02:03`
pub fn duration_text(length: Duration) -> String {
    let seconds = (length.as_millis() + 500) / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// EXIF 時間寫成清單用的樣子：`2026/11/07 09:05`。認不得的照原樣。
pub fn taken_text(taken: &str) -> String {
    match taken.get(..16) {
        Some(head) if head.is_ascii() => format!(
            "{}/{}/{} {}",
            &head[..4],
            &head[5..7],
            &head[8..10],
            &head[11..]
        ),
        _ => taken.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(set: &ColumnSet) -> Vec<Column> {
        set.shown().collect()
    }

    #[test]
    fn default_is_the_three_old_columns() {
        use Column::*;
        assert_eq!(names(&ColumnSet::default()), [Modified, Kind, Size]);
    }

    #[test]
    fn toggle_drag_and_width_survive_a_round_trip() {
        use Column::*;
        let mut set = ColumnSet::default();
        set.toggle(Taken);
        set.toggle(Kind);
        assert_eq!(names(&set), [Modified, Size, Taken]);
        set.drag(Taken, Modified);
        assert_eq!(names(&set), [Taken, Modified, Size]);
        set.drag(Taken, Size);
        assert_eq!(names(&set), [Modified, Size, Taken]);
        set.set_width(Size, 90.4);
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(json, r#"[["Modified",0],["Size",90],["Taken",0]]"#);
        let back: ColumnSet = serde_json::from_str(&json).unwrap();
        assert_eq!(names(&back), names(&set));
        assert_eq!(back.width(Size), Some(90.));
        assert_eq!(back.width(Taken), None);
        // 之後的版本多出來的欄位略過。
        let newer: ColumnSet = serde_json::from_str(r#"[["Rating",50],["Kind",0]]"#).unwrap();
        assert_eq!(names(&newer), [Kind]);
    }

    #[test]
    fn texts() {
        assert_eq!(duration_text(Duration::from_millis(245_400)), "4:05");
        assert_eq!(duration_text(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(dimensions_text((4032, 3024)), "4032 × 3024");
        assert_eq!(taken_text("2026:11:07 09:05:30"), "2026/11/07 09:05");
        assert_eq!(taken_text("?"), "?");
    }
}
