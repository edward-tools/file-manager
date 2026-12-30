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

fn date_name(rank: usize) -> &'static str {
    match rank {
        0 => crate::t!(core::group::today),
        1 => crate::t!(core::group::yesterday),
        2 => crate::t!(core::group::this_week),
        3 => crate::t!(core::group::last_week),
        4 => crate::t!(core::group::this_month),
        5 => crate::t!(core::group::last_month),
        6 => crate::t!(core::group::this_year),
        7 => crate::t!(core::group::long_ago),
        _ => crate::t!(core::group::no_date),
    }
}

/// 大小級距：各級的下限，照 Windows 11 檔案總管的分組
/// （`System.Size` 的屬性說明）。分組與搜尋篩選共用這一份。
pub(crate) const SIZE_BANDS: [u64; 7] = [
    0,
    1,
    16_383,
    1_048_577,
    134_217_729,
    1_073_741_825,
    4_294_967_297,
];

/// 第 `band` 級的名稱。
pub(crate) fn size_name(band: usize) -> &'static str {
    match band {
        0 => crate::t!(core::group::empty),
        1 => crate::t!(core::group::tiny),
        2 => crate::t!(core::group::small),
        3 => crate::t!(core::group::medium),
        4 => crate::t!(core::group::large),
        5 => crate::t!(core::group::huge),
        _ => crate::t!(core::group::gigantic),
    }
}

/// 落在第幾級。
pub(crate) fn size_band(size: u64) -> usize {
    SIZE_BANDS.partition_point(|&min| min <= size) - 1
}

/// 中文、日文漢字。
fn is_han(c: char) -> bool {
    // i18n-ok: 字元範圍，不是畫面文字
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

/// 組的標題，照目前的語言。
pub(crate) fn title(by: GroupBy, (rank, kind): (u8, &str)) -> String {
    match by {
        GroupBy::Name => match rank {
            0 => "0–9".into(),
            1..=26 => char::from(b'A' + rank - 1).to_string(),
            27 => crate::t!(core::group::han).into(),
            _ => crate::t!(core::group::other).into(),
        },
        GroupBy::Modified => date_name(usize::from(rank)).into(),
        GroupBy::Kind => kind.to_owned(),
        GroupBy::Size => match usize::from(rank) {
            0 => crate::t!(core::group::unspecified).into(),
            at => size_name(at - 1).into(),
        },
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;

    #[test]
    fn size_bands_start_where_explorer_starts_them() {
        for (at, &min) in SIZE_BANDS.iter().enumerate() {
            assert_eq!(size_band(min), at);
            if at > 0 {
                assert_eq!(size_band(min - 1), at - 1);
            }
        }
        assert_eq!(size_band(u64::MAX), SIZE_BANDS.len() - 1);
    }
}
