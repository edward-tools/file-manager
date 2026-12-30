//! 網址：只收 `http`、`https`，不收帶帳號密碼的。純邏輯。

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub secure: bool,
    /// 不含方括號的主機名稱或位址。
    pub host: String,
    pub port: u16,
    /// 一定以 `/` 開頭，含查詢字串，已做百分比編碼。
    pub path: String,
}

impl Url {
    pub fn parse(text: &str) -> Result<Url, String> {
        let text = text.trim();
        let (scheme, rest) = text
            .split_once("://")
            .ok_or_else(|| fm_core::download::Note::NeedScheme.code())?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "http" => false,
            "https" => true,
            _ => return Err(fm_core::download::Note::HttpOnly.code()),
        };
        let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(cut);
        if authority.contains('@') {
            return Err(fm_core::download::Note::UrlHasLogin.code());
        }
        let (host, port) = split_port(authority, if secure { 443 } else { 80 })?;
        Ok(Url {
            secure,
            host,
            port,
            path: request_path(tail),
        })
    }

    /// 轉址的 `Location`：完整網址、`//主機/…`、`/路徑` 或相對路徑。
    pub fn join(&self, location: &str) -> Result<Url, String> {
        let location = location.trim();
        if has_scheme(location) {
            return Url::parse(location);
        }
        let scheme = if self.secure { "https" } else { "http" };
        if let Some(rest) = location.strip_prefix("//") {
            return Url::parse(&format!("{scheme}://{rest}"));
        }
        let base = self.path.split('?').next().unwrap_or("/");
        let tail = if location.starts_with('/') {
            location.to_string()
        } else if location.starts_with('?') {
            format!("{base}{location}")
        } else {
            let folder = &base[..=base.rfind('/').unwrap_or(0)];
            format!("{folder}{location}")
        };
        Ok(Url {
            path: request_path(&tail),
            ..self.clone()
        })
    }

    /// 路徑最後一段（百分比解碼後），給檔名用；沒有就是空字串。
    pub fn last_segment(&self) -> String {
        let path = self.path.split('?').next().unwrap_or("");
        percent_decode(path.rsplit('/').next().unwrap_or(""))
    }
}

fn has_scheme(location: &str) -> bool {
    location.split_once("://").is_some_and(|(s, _)| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+')
    })
}

fn split_port(authority: &str, default: u16) -> Result<(String, u16), String> {
    let bad = || fm_core::download::Note::BadHost.code();
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or_else(bad)?;
        (host, after.strip_prefix(':'))
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_control() || c == ' ' || c == '\\')
    {
        return Err(bad());
    }
    let port = match port {
        None | Some("") => default,
        Some(p) => p.parse().map_err(|_| bad())?,
    };
    Ok((host.to_string(), port))
}

/// 去掉 `#` 之後的部分，空白與非 ASCII 字元編碼。
fn request_path(tail: &str) -> String {
    let tail = tail.split('#').next().unwrap_or("");
    let mut out = String::new();
    if !tail.starts_with('/') {
        out.push('/');
    }
    for byte in tail.bytes() {
        if byte <= b' ' || byte >= 0x7f || b"\"<>\\^`{|}".contains(&byte) {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

/// 解出來照 UTF-8、Big5 認字；都不是就一個位元組一個字。
pub fn percent_decode(text: &str) -> String {
    let bytes = percent_bytes(text);
    crate::name::decode(&bytes).unwrap_or_else(|| bytes.iter().copied().map(char::from).collect())
}

pub fn percent_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(value) => {
                out.push(value);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_web_addresses_without_credentials() {
        for bad in [
            "ftp://a/b",
            "file:///c:/x",
            "a.example/x",
            "https://user:pw@a.example/x",
            "http://user@a.example/x",
            "http:///x",
            "http://a:99999/",
        ] {
            assert!(Url::parse(bad).is_err(), "{bad}");
        }
        let url = Url::parse("HTTPS://a.example:8443/中 文?k=v@w#frag").unwrap();
        assert_eq!((url.secure, url.port), (true, 8443));
        assert_eq!(url.path, "/%E4%B8%AD%20%E6%96%87?k=v@w");
        assert_eq!(url.last_segment(), "中 文");
        assert_eq!(Url::parse("http://[::1]:81").unwrap().host, "::1");
        assert_eq!(Url::parse("http://a?x=1").unwrap().path, "/?x=1");
    }

    #[test]
    fn follows_locations() {
        let base = Url::parse("https://a.example/d/e/f?q").unwrap();
        let join = |l: &str| base.join(l).unwrap();
        assert_eq!(join("g").path, "/d/e/g");
        assert_eq!(join("/g").path, "/g");
        assert_eq!(join("?z").path, "/d/e/f?z");
        assert_eq!(join("//b.example/g").host, "b.example");
        assert!(!join("http://b.example/").secure);
        assert_eq!(join("g?u=http://x").host, "a.example");
    }
}
