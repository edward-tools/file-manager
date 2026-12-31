//! 下載網址與核對碼的檢查。只比對字串，不連網。

use fm_core::download::{Category, extension};

pub fn url_hint() -> &'static str {
    fm_core::t!(app_downloads::url_hint)
}

fn rest(url: &str) -> Option<&str> {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://"]
        .iter()
        .find(|scheme| lower.starts_with(*scheme))
        .map(|scheme| &url[scheme.len()..])
}

/// 看起來像下載網址（剪貼簿有的話先填好）。
pub fn looks_like_url(text: &str) -> bool {
    !text.contains(char::is_whitespace) && rest(text).is_some_and(|r| !r.is_empty())
}

/// 沒有加密的網址。
pub fn is_plain(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("http://")
}

/// 主機名稱；示範用的假下載也靠它。
pub fn host(url: &str) -> &str {
    let after = rest(url).unwrap_or(url);
    after.split(['/', '?', '#']).next().unwrap_or(after)
}

pub fn check_url(url: &str) -> Result<(), &'static str> {
    if url.is_empty() {
        Err(fm_core::t!(app_downloads::paste_url))
    } else if !looks_like_url(url) {
        Err(fm_core::t!(app_downloads::only_http))
    } else if host(url).contains('@') {
        Err(fm_core::t!(app_downloads::no_credentials))
    } else if host(url).is_empty() {
        Err(fm_core::t!(app_downloads::incomplete_url))
    } else {
        Ok(())
    }
}

/// 空白代表不核對。
pub fn check_sha256(text: &str) -> Result<Option<String>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() != 64 || !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(fm_core::t!(app_downloads::sha_digits));
    }
    Ok(Some(text.to_ascii_lowercase()))
}

/// 一次最多幾個。
pub const MOST_URLS: usize = 500;

/// 網址裡的序號範圍 `[001-120]`：位置、起、迄、位數。
fn range(url: &str) -> Option<(usize, usize, u64, u64, usize)> {
    url.match_indices('[').find_map(|(open, _)| {
        let close = open + url[open..].find(']')?;
        let (from, to) = url[open + 1..close].split_once('-')?;
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(from) || !digits(to) {
            return None;
        }
        // 任一邊補了零就補到那個寬度（`[001-120]`、`[100-001]`）。
        let padded = |s: &str| if s.starts_with('0') { s.len() } else { 0 };
        let width = padded(from).max(padded(to));
        Some((open, close + 1, from.parse().ok()?, to.parse().ok()?, width))
    })
}

pub fn has_range(url: &str) -> bool {
    range(url).is_some()
}

/// 一行一個網址，序號範圍展開。超過 [`MOST_URLS`] 個回 `None`。
pub fn expand(text: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((open, close, from, to, width)) = range(line) else {
            out.push(line.to_owned());
            if out.len() > MOST_URLS {
                return None;
            }
            continue;
        };
        let count = from.abs_diff(to).saturating_add(1);
        if count > MOST_URLS.saturating_sub(out.len()) as u64 {
            return None;
        }
        for step in 0..count {
            let n = if from <= to { from + step } else { from - step };
            out.push(format!("{}{n:0width$}{}", &line[..open], &line[close..]));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|url| seen.insert(url.clone()));
    Some(out)
}

/// 剪貼簿提示用：看起來是檔案（不是網頁）的 `http`／`https` 網址。
pub fn looks_like_file(text: &str) -> bool {
    if text.contains(char::is_whitespace) || !looks_like_url(text) || check_url(text).is_err() {
        return false;
    }
    let path = text.split(['?', '#']).next().unwrap_or(text);
    let after = path.split_once("//").map_or("", |(_, rest)| rest);
    let Some((_, name)) = after.rsplit_once('/') else {
        return false;
    };
    let more = [
        "bin", "apk", "dmg", "deb", "rpm", "torrent", "mp3", "flac", "wav", "cab",
    ];
    Category::of(name).is_some() || extension(name).is_some_and(|e| more.contains(&e.as_str()))
}

/// `HH:MM` 換成一天的第幾分鐘。
pub fn minute_of_day(text: &str) -> Option<u16> {
    let (hour, minute) = text.trim().split_once([':', '：'])?; // i18n-ok: 全形冒號也收
    let (hour, minute): (u16, u16) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

pub fn clock_text(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// 示範模式假裝剪貼簿裡的網址。
pub const DEMO_URL: &str = "https://files.example.com/photos-2026.zip";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_are_accepted() {
        assert!(check_url("https://example.com/a.zip").is_ok());
        assert!(check_url("HTTP://example.com").is_ok());
        for bad in [
            "",
            "ftp://example.com/a",
            "example.com/a",
            "https://",
            "https://user:pw@example.com/a",
            "https://a b",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        assert_eq!(host("https://example.com:8080/x?y"), "example.com:8080");
        assert!(check_sha256("").unwrap().is_none());
        assert!(check_sha256("abc").is_err());
        assert!(check_sha256(&"A".repeat(64)).unwrap().is_some());
    }
}
