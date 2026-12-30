//! 大小與日期的文字。

use crate::api::FmError;

/// KB 取整數（跟內建檔案總管一樣），MB 以上給一位小數。
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 || unit == 0 {
        format!("{} {}", group_digits(value.round() as u64), UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 給確認視窗看的字：左右反轉字元、控制字元會讓名稱看起來像別的，改成看得見的代號
/// （例如 `⟨U+202E⟩`）。
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
    };
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// 三位一組加逗號。
pub fn group_digits(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `local_seconds`：已加上時區位移的 Unix 秒數。輸出「2026/12/26 14:05」。
pub fn date_text(local_seconds: i64) -> String {
    let days = local_seconds.div_euclid(86_400);
    let seconds = local_seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}/{month:02}/{day:02} {:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60
    )
}

/// 1970-01-01 起算的天數換成年月日（Howard Hinnant 的 civil_from_days）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// 錯誤的說明加錯誤碼；後端的說明裡已經寫了就不重複。
pub fn error_text(error: &FmError) -> String {
    let Some(code) = error.code else {
        return error.message.clone();
    };
    let shown = [
        crate::t!(shared::error_number(code)),
        format!("0x{code:08X}"),
    ];
    if shown.iter().any(|s| error.message.contains(s)) {
        return error.message.clone();
    }
    crate::t!(core::misc::error_code(&error.message, code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ErrorKind;

    #[test]
    fn sizes() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1536), "2 KB");
        assert_eq!(size_text(1_572_864), "1.5 MB");
        assert_eq!(size_text(500 * 1024), "500 KB");
        assert_eq!(size_text(1024 * 1024 * 1024), "1.0 GB");
        assert_eq!(group_digits(1_234_567), "1,234,567");
    }

    #[test]
    fn dates() {
        assert_eq!(date_text(0), "1970/01/01 00:00");
        // 2024-02-29 13:45:00
        assert_eq!(date_text(1_709_214_300), "2024/02/29 13:45");
        assert_eq!(date_text(-1), "1969/12/31 23:59");
    }

    #[test]
    fn the_error_code_is_shown_once() {
        let error = |message: &str, code| FmError {
            kind: ErrorKind::Other,
            message: message.into(),
            code,
        };
        let from_backend = error("找不到網路路徑（錯誤 53）", Some(53));
        assert_eq!(error_text(&from_backend), "找不到網路路徑（錯誤 53）");
        let hresult = error("Windows 回報錯誤（0x80004005）", Some(0x8000_4005));
        assert_eq!(error_text(&hresult), hresult.message);
        assert_eq!(
            error_text(&error("連不上", Some(53))),
            "連不上（錯誤碼 53）"
        );
        assert_eq!(error_text(&error("連不上", None)), "連不上");
    }
}

#[cfg(test)]
mod visible_tests {
    use super::*;

    #[test]
    fn reversed_and_control_characters_are_shown() {
        assert_eq!(visible("a\u{202e}fdp.exe"), "a⟨U+202E⟩fdp.exe");
        assert_eq!(visible("x\ny"), "x⟨U+000A⟩y");
        assert_eq!(visible("中文 👨‍👩‍👧.txt"), "中文 👨‍👩‍👧.txt");
    }
}
