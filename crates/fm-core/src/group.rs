//! 分組：依名稱、修改日期、類型、大小把清單分段。

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::api::{Entry, EntryKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupBy {
    Name,
    Modified,
    Kind,
    Size,
}

/// 日期分組的分界（本地時間算好傳進來）：各段的第一刻。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateCuts {
    pub today: SystemTime,
    pub yesterday: SystemTime,
    pub week: SystemTime,
    pub last_week: SystemTime,
    pub month: SystemTime,
    pub last_month: SystemTime,
    pub year: SystemTime,
}

impl Default for DateCuts {
    fn default() -> Self {
        let at = SystemTime::UNIX_EPOCH;
        Self {
            today: at,
            yesterday: at,
            week: at,
            last_week: at,
            month: at,
            last_month: at,
            year: at,
        }
    }
}

const DATES: [&str; 9] = [
    "今天",
    "昨天",
    "本週稍早",
    "上週",
    "本月稍早",
    "上個月",
    "今年稍早",
    "很久以前",
    "沒有日期",
];

/// 大小級距：各級的下限與名稱，照 Windows 11 檔案總管（繁體中文）的分組
/// （`System.Size` 的屬性說明）。分組與搜尋篩選共用這一份。
pub(crate) const SIZE_BANDS: [(u64, &str); 7] = [
    (0, "空 (0 KB)"),
    (1, "極小 (0-16KB)"),
    (16_383, "小 (16 KB-1 MB)"),
    (1_048_577, "中 (1-128 MB)"),
    (134_217_729, "大 (128 MB-1 GB)"),
    (1_073_741_825, "超大 (1-4 GB)"),
    (4_294_967_297, "非常大 (>4 GB)"),
];
const NO_SIZE: &str = "未指定";

/// 落在第幾級。
pub(crate) fn size_band(size: u64) -> usize {
    SIZE_BANDS.partition_point(|&(min, _)| min <= size) - 1
}

/// 中文、日文漢字。
fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// 一項屬於哪一組：先比數字，再比類型名稱（只有依類型分組時有字）。
pub(crate) fn key<'a>(entry: &'a Entry, by: GroupBy, cuts: &DateCuts) -> (u8, &'a str) {
    match by {
        GroupBy::Name => {
            let first = entry.display.chars().next().unwrap_or(' ');
            let rank = match first {
                '0'..='9' => 0,
                'a'..='z' | 'A'..='Z' => first.to_ascii_uppercase() as u8 - b'A' + 1,
                c if is_han(c) => 27,
                _ => 28,
            };
            (rank, "")
        }
        GroupBy::Modified => {
            let rank = entry.modified.map_or(8, |at| {
                let cuts = [
                    cuts.today,
                    cuts.yesterday,
                    cuts.week,
                    cuts.last_week,
                    cuts.month,
                    cuts.last_month,
                    cuts.year,
                ];
                cuts.iter().position(|&cut| at >= cut).unwrap_or(7) as u8
            });
            (rank, "")
        }
        GroupBy::Kind => {
            let folder = matches!(
                entry.kind,
                EntryKind::Folder | EntryKind::Drive | EntryKind::Share
            );
            (u8::from(!folder), &entry.type_name)
        }
        GroupBy::Size => {
            let rank = entry.size.map_or(0, |size| size_band(size) as u8 + 1);
            (rank, "")
        }
    }
}

/// 組的標題。同一種分組裡標題不重複，收合狀態照它記。
pub(crate) fn title(by: GroupBy, (rank, kind): (u8, &str)) -> String {
    match by {
        GroupBy::Name => match rank {
            0 => "0–9".into(),
            1..=26 => char::from(b'A' + rank - 1).to_string(),
            27 => "中文".into(),
            _ => "其他".into(),
        },
        GroupBy::Modified => DATES[usize::from(rank).min(DATES.len() - 1)].into(),
        GroupBy::Kind => kind.to_owned(),
        GroupBy::Size => match usize::from(rank) {
            0 => NO_SIZE.into(),
            at => SIZE_BANDS[at - 1].1.into(),
        },
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;

    #[test]
    fn size_bands_start_where_explorer_starts_them() {
        for (at, &(min, _)) in SIZE_BANDS.iter().enumerate() {
            assert_eq!(size_band(min), at);
            if at > 0 {
                assert_eq!(size_band(min - 1), at - 1);
            }
        }
        assert_eq!(size_band(u64::MAX), SIZE_BANDS.len() - 1);
    }
}
