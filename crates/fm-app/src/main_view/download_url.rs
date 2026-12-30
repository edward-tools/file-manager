//! 下載網址與核對碼的檢查。只比對字串，不連網。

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
