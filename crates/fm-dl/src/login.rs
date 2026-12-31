//! 要登入的下載：使用者貼的 Cookie 與標頭只送給使用者填的那台主機。

use std::sync::Arc;

use fm_core::download::Secrets;

use crate::net::{NetError, Response, Transport};
use crate::url::Url;

pub struct SignedIn {
    pub inner: Arc<dyn Transport>,
    /// 使用者填的網址。
    pub to: Url,
    pub secrets: Secrets,
}

impl SignedIn {
    /// 同一台主機的同一個服務；`http` 轉到同主機的 `https`（預設埠）也算。
    fn same_site(&self, url: &Url) -> bool {
        let upgraded = !self.to.secure && self.to.port == 80 && url.secure && url.port == 443;
        url.host.eq_ignore_ascii_case(&self.to.host)
            && (url.secure == self.to.secure && url.port == self.to.port || upgraded)
    }
}

impl Transport for SignedIn {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<Response, NetError> {
        if !self.same_site(url) {
            return self.inner.get(url, headers);
        }
        let mut all: Vec<(&str, String)> = headers.to_vec();
        let mine = self.secrets.headers().iter();
        all.extend(mine.map(|(name, value)| (name.as_str(), value.clone())));
        self.inner.get(url, &all)
    }
}
