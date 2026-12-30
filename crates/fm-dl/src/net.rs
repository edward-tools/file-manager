//! HTTP 傳輸的接口與轉址規則。真正的傳輸在 `winhttp`。

use std::io::Read;

use crate::url::Url;

const MOST_REDIRECTS: usize = 10;

#[derive(Debug, Clone)]
pub struct NetError {
    /// 重試也沒用（憑證、不允許的轉址）。
    pub fatal: bool,
    /// 找不到伺服器或連不上：可能只是網路還沒好。
    pub offline: bool,
    /// 連上了但伺服器沒回應就斷掉（限制連線數的做法之一）。
    pub dropped: bool,
    pub message: String,
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NetError {}

pub struct Response {
    pub status: u16,
    /// 名稱一律小寫。
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

pub trait Transport: Send + Sync {
    /// 送一個 GET，不跟轉址、不帶 cookie、不自動登入。
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<Response, NetError>;
}

/// 標頭是一個位元組一個字：`Location` 直接放 UTF-8 時先認回原字，
/// 不是 UTF-8（例如 Big5）就把高位元組各自編碼，送回去的才是同樣的位元組。
fn readable(location: &str) -> String {
    let Some(bytes) = location
        .chars()
        .map(|c| u8::try_from(c).ok())
        .collect::<Option<Vec<u8>>>()
    else {
        return location.to_string();
    };
    String::from_utf8(bytes).unwrap_or_else(|_| {
        location
            .chars()
            .map(|c| match c {
                '\u{80}'..='\u{ff}' => format!("%{:02X}", u32::from(c)),
                _ => c.to_string(),
            })
            .collect()
    })
}

pub fn fatal(message: impl Into<String>) -> NetError {
    NetError {
        fatal: true,
        offline: false,
        dropped: false,
        message: message.into(),
    }
}

/// 自己跟轉址：`https` 不可以被帶到 `http`，也不可以帶出帳號密碼。
pub fn fetch(
    transport: &dyn Transport,
    start: &Url,
    headers: &[(&str, String)],
) -> Result<(Response, Url), NetError> {
    let mut url = start.clone();
    for _ in 0..=MOST_REDIRECTS {
        let response = transport.get(&url, headers)?;
        if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            return Ok((response, url));
        }
        let location = response
            .header("location")
            .ok_or_else(|| fatal(fm_core::download::Note::RedirectNoTarget.code()))?;
        let next = url.join(&readable(location)).map_err(fatal)?;
        if url.secure && !next.secure {
            return Err(fatal(fm_core::download::Note::RedirectInsecure.code()));
        }
        url = next;
    }
    Err(fatal(fm_core::download::Note::TooManyRedirects.code()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一律回轉址到固定位置。
    struct Always(&'static str);

    impl Transport for Always {
        fn get(&self, url: &Url, _: &[(&str, String)]) -> Result<Response, NetError> {
            let done = url.path == "/end";
            Ok(Response {
                status: if done { 200 } else { 302 },
                headers: vec![("location".into(), self.0.into())],
                body: Box::new(std::io::empty()),
            })
        }
    }

    fn go(to: &'static str, from: &str) -> Result<Url, NetError> {
        let start = Url::parse(from).unwrap();
        fetch(&Always(to), &start, &[]).map(|(_, url)| url)
    }

    #[test]
    fn encrypted_never_becomes_plain() {
        let refused = go("http://a.example/end", "https://a.example/x").unwrap_err();
        assert!(refused.fatal && fm_core::download::render(&refused.message).contains("未加密"));
        assert!(go("//b.example/end", "https://a.example/x").unwrap().secure);
        assert!(
            go("https://a.example/end", "http://a.example/x")
                .unwrap()
                .secure
        );
        assert!(go("https://u:p@a.example/end", "https://a.example/x").is_err());
        assert!(go("ftp://a.example/end", "https://a.example/x").is_err());
        assert!(go("/again", "https://a.example/x").is_err());
    }
}
