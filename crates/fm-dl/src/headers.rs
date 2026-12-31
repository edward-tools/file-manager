//! 回應標頭的判讀：`Content-Range`、驗證資訊、日期、`Retry-After`。純邏輯。

use serde::{Deserialize, Serialize};

/// 可以拿來確認「伺服器上還是同一個檔」的強驗證資訊。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Validator {
    Etag(String),
    LastModified(String),
    /// 換過網址、伺服器沒給驗證資訊：只能靠大小與內容比對，每次接續都重新比一段。
    Size,
}

impl Validator {
    /// 放進 `If-Range` 的值。
    pub fn guard(&self) -> Option<String> {
        match self {
            Validator::Etag(v) | Validator::LastModified(v) => Some(v.clone()),
            Validator::Size => None,
        }
    }
}

/// 只有強 `ETag`，或 `Last-Modified` 比 `Date` 早 60 秒以上，才算數。
pub fn validator(
    etag: Option<&str>,
    modified: Option<&str>,
    date: Option<&str>,
) -> Option<Validator> {
    if let Some(tag) = etag.map(str::trim) {
        let strong = tag.len() >= 2 && tag.starts_with('"') && tag.ends_with('"');
        // 有弱的 ETag 就不退回用日期：伺服器自己說內容可能不是逐位元組相同。
        return strong.then(|| Validator::Etag(tag.to_string()));
    }
    let modified = modified?.trim();
    let age = http_date(date?)?.checked_sub(http_date(modified)?)?;
    (age >= 60).then(|| Validator::LastModified(modified.to_string()))
}

/// 這次回應跟記下來的驗證資訊是不是同一個檔。
pub fn same_version(expected: &Validator, etag: Option<&str>, modified: Option<&str>) -> bool {
    match expected {
        Validator::Etag(tag) => etag.map(str::trim) == Some(tag),
        Validator::LastModified(when) => modified.map(str::trim) == Some(when),
        Validator::Size => true,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    /// 含這一個位元組。
    pub end: u64,
    pub total: u64,
}

/// `bytes 起-迄/總長`；總長是 `*` 或數字不合理都不收。
pub fn content_range(value: &str) -> Option<ContentRange> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let range = ContentRange {
        start: number(start)?,
        end: number(end)?,
        total: number(total)?,
    };
    (range.start <= range.end && range.end < range.total).then_some(range)
}

pub fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` → 1970 起的秒數。
pub fn http_date(value: &str) -> Option<u64> {
    let mut words = value.split_whitespace().skip(1);
    let day: u64 = words.next()?.parse().ok()?;
    let name = words.next()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| *m == name)? as u64
        + 1;
    let year: u64 = words.next()?.parse().ok()?;
    let mut clock = words.next()?.split(':').map(|p| p.parse::<u64>().ok());
    let (h, m, s) = (clock.next()??, clock.next()??, clock.next()??);
    if !(1970..=9999).contains(&year) || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(days_since_1970(year, month, day) * 86_400 + h * 3600 + m * 60 + s)
}

/// 格里曆換算（以三月為年首，閏日落在年尾）。
fn days_since_1970(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let month = if month <= 2 { month + 9 } else { month - 3 };
    let in_era = year % 400;
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = in_era * 365 + in_era / 4 - in_era / 100 + day_of_year;
    (year / 400 * 146_097 + day_of_era).saturating_sub(719_468)
}

/// `Retry-After`：秒數或日期。`date` 是伺服器現在時間。
pub fn retry_after(value: &str, date: Option<&str>) -> Option<u64> {
    number(value).or_else(|| {
        let now = http_date(date?)?;
        Some(http_date(value)?.saturating_sub(now))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "Sat, 26 Dec 2026 12:00:00 GMT";

    #[test]
    fn only_strong_validators_count() {
        let tag = |t| validator(Some(t), None, Some(NOW));
        assert_eq!(tag("\"abc\""), Some(Validator::Etag("\"abc\"".into())));
        assert_eq!(tag("W/\"abc\""), None);
        assert_eq!(tag("abc"), None);
        let date = |m| validator(None, Some(m), Some(NOW));
        assert!(date("Sat, 26 Dec 2026 11:59:00 GMT").is_some());
        assert_eq!(date("Sat, 26 Dec 2026 11:59:01 GMT"), None);
        assert_eq!(date("Sat, 26 Dec 2026 12:05:00 GMT"), None);
        let old = "Mon, 01 Jan 2024 00:00:00 GMT";
        assert_eq!(validator(Some("W/\"x\""), Some(old), Some(NOW)), None);
        assert_eq!(validator(None, Some(old), None), None);
    }

    #[test]
    fn dates_ranges_and_waits() {
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:10 GMT"), Some(10));
        assert_eq!(
            http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(http_date("yesterday"), None);
        let ok = ContentRange {
            start: 5,
            end: 9,
            total: 10,
        };
        assert_eq!(content_range("bytes 5-9/10"), Some(ok));
        for bad in [
            "bytes 5-9/*",
            "bytes 9-5/10",
            "bytes 0-10/10",
            "items 0-1/2",
            "bytes +0-1/2",
        ] {
            assert_eq!(content_range(bad), None, "{bad}");
        }
        assert_eq!(retry_after("7", None), Some(7));
        assert_eq!(
            retry_after("Sat, 26 Dec 2026 12:00:30 GMT", Some(NOW)),
            Some(30)
        );
        assert_eq!(retry_after("soon", Some(NOW)), None);
    }
}
