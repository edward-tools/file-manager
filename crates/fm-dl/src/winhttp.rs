//! 用 WinHTTP 實作 `Transport`：系統代理與系統憑證，HTTP/1.1。
//! 不送 cookie、不把 Windows 登入的身分給網站（只回答代理）、不提供略過憑證錯誤。

use std::ffi::c_void;
use std::io::{self, Read};
use std::sync::Arc;

use windows::Win32::Globalization::{CP_ACP, WideCharToMultiByte};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{HSTRING, PCSTR, PCWSTR};

use crate::net::{NetError, Response, Transport};
use crate::url::Url;

const AGENT: &str = "fm-dl/0.1";
const TIMEOUT_MS: i32 = 30_000;

/// WinHTTP 控制代碼，離開範圍就關。
struct Handle(*mut c_void);

// SAFETY: WinHTTP 的控制代碼可以跨執行緒使用；每個要求只由一條執行緒操作。
unsafe impl Send for Handle {}
// SAFETY: session 控制代碼設定完之後只讀，WinHTTP 允許多執行緒同時用它開連線。
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 控制代碼由本物件獨占，只關一次。
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wrap(raw: *mut c_void) -> Result<Handle, NetError> {
    if raw.is_null() {
        return Err(failure(&windows::core::Error::from_thread()));
    }
    Ok(Handle(raw))
}

fn failure(error: &windows::core::Error) -> NetError {
    let code = (error.code().0 as u32) & 0xFFFF;
    let (fatal, message) = match code {
        ERROR_WINHTTP_SECURE_FAILURE => (true, fm_core::download::Note::Certificate.code()),
        12002 => (false, fm_core::download::Note::TimedOut.code()),
        12007 => (false, fm_core::download::Note::HostNotFound.code()),
        12029 => (false, fm_core::download::Note::CantConnect.code()),
        12030 => (false, fm_core::download::Note::Dropped.code()),
        12044 => (true, fm_core::download::Note::ClientCert.code()),
        12167 | 12178 | 12180 => (
            false,
            fm_core::download::Note::NoProxySettings { code }.code(),
        ),
        _ => (false, fm_core::download::Note::Network { code }.code()),
    };
    // 睡醒或斷線會遇到的：逾時、找不到主機、連不上、連線中斷、代理偵測失敗。
    let offline = matches!(code, 12002 | 12007 | 12029 | 12030 | 12167 | 12178 | 12180);
    // 12030 連線中斷、12152 回應不成樣子。
    let dropped = matches!(code, 12030 | 12152);
    NetError {
        fatal,
        offline,
        dropped,
        message,
    }
}

pub struct WinHttp {
    session: Handle,
    /// 回答代理用的帳號密碼；平常沒有，用目前登入的身分。只有測試會給假的。
    account: Option<(HSTRING, HSTRING)>,
    #[cfg(feature = "test-tls")]
    test_certificate: bool,
}

impl WinHttp {
    pub fn new() -> Result<WinHttp, NetError> {
        WinHttp::open_session(None)
    }

    /// 指定代理（`主機:埠號`）而不看系統設定；測試用假代理。
    /// `account` 給了就用它回答代理（沒有可用的 Windows 密碼的電腦也能走完交握）。
    pub fn with_proxy(proxy: &str, account: Option<(&str, &str)>) -> Result<WinHttp, NetError> {
        let mut http = WinHttp::open_session(Some(proxy))?;
        http.account = account.map(|(name, password)| (name.into(), password.into()));
        Ok(http)
    }

    /// 接受測試網站自己簽的憑證。只有測試建置才有，出版的執行檔沒有。
    #[cfg(feature = "test-tls")]
    pub fn trust_test_certificate(&mut self) {
        self.test_certificate = true;
    }

    fn open_session(proxy: Option<&str>) -> Result<WinHttp, NetError> {
        let named = proxy.map(HSTRING::from);
        let (kind, name) = match &named {
            Some(name) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, PCWSTR(name.as_ptr())),
            None => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null()),
        };
        // SAFETY: 字串在呼叫期間有效。
        let session =
            wrap(unsafe { WinHttpOpen(&HSTRING::from(AGENT), kind, name, PCWSTR::null(), 0) })?;
        // SAFETY: 有效的 session 控制代碼。
        unsafe { WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) }
            .map_err(|e| failure(&e))?;
        Ok(WinHttp {
            session,
            account: None,
            #[cfg(feature = "test-tls")]
            test_certificate: false,
        })
    }

    /// `proxy_sign_in`：代理要求驗證之後重開的要求，才打開 WinHTTP 的驗證功能。
    fn open(&self, url: &Url, proxy_sign_in: bool) -> Result<(Handle, Handle), NetError> {
        let host = if url.host.contains(':') {
            format!("[{}]", url.host)
        } else {
            url.host.clone()
        };
        // SAFETY: session 有效，主機名稱字串在呼叫期間有效。
        let connection = wrap(unsafe {
            WinHttpConnect(self.session.0, &HSTRING::from(host.as_str()), url.port, 0)
        })?;
        let mut flags = WINHTTP_FLAG_ESCAPE_DISABLE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY;
        if url.secure {
            flags |= WINHTTP_FLAG_SECURE;
        }
        // SAFETY: connection 有效；版本與 referrer 傳 null 表示 HTTP/1.1、不送 referrer。
        let request = wrap(unsafe {
            WinHttpOpenRequest(
                connection.0,
                &HSTRING::from("GET"),
                &HSTRING::from(url.path.as_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        })?;
        harden(&request, proxy_sign_in)?;
        #[cfg(feature = "test-tls")]
        if self.test_certificate && url.secure {
            set_number(
                &request,
                WINHTTP_OPTION_SECURITY_FLAGS,
                SECURITY_FLAG_IGNORE_UNKNOWN_CA,
            )?;
        }
        Ok((connection, request))
    }
}

fn set_number(request: &Handle, option: u32, value: u32) -> Result<(), NetError> {
    // SAFETY: 有效的要求控制代碼；這些選項的值都是 DWORD。
    unsafe { WinHttpSetOption(Some(request.0), option, Some(&value.to_ne_bytes())) }
        .map_err(|e| failure(&e))
}

/// 關掉 cookie、自動轉址、自動驗證與 Windows 帳號自動登入。
/// 代理要驗證時才打開驗證功能，自動登入限定「只給代理」：網站回 401 時 WinHTTP 不會送出身分。
/// 沒有這個等級的舊 Windows 就不送（其他等級不是會給網站，就是連代理也不給）。
fn harden(request: &Handle, proxy_sign_in: bool) -> Result<(), NetError> {
    let mut off = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
    if !proxy_sign_in {
        off |= WINHTTP_DISABLE_AUTHENTICATION;
    }
    set_number(request, WINHTTP_OPTION_DISABLE_FEATURE, off)?;
    let policy = if proxy_sign_in {
        WINHTTP_AUTOLOGON_SECURITY_LEVEL_PROXY_ONLY
    } else {
        WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH
    };
    set_number(request, WINHTTP_OPTION_AUTOLOGON_POLICY, policy).map_err(|e| {
        if proxy_sign_in {
            crate::net::fatal(PROXY_OLD_WINDOWS.code())
        } else {
            e
        }
    })
}

fn send(request: &Handle, headers: &[(&str, String)]) -> Result<(), NetError> {
    let mut block = String::from("Accept-Encoding: identity\r\n");
    for (name, value) in headers {
        if value.contains(['\r', '\n']) {
            return Err(crate::net::fatal(fm_core::download::Note::BadHeader.code()));
        }
        block.push_str(&format!("{name}: {value}\r\n"));
    }
    let wide: Vec<u16> = block.encode_utf16().collect();
    // SAFETY: 有效的要求控制代碼；標頭緩衝區在呼叫期間有效。
    unsafe { WinHttpSendRequest(request.0, Some(&wide), None, 0, 0, 0) }
        .map_err(|e| failure(&e))?;
    // SAFETY: 同上，保留參數是 null。
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.map_err(|e| failure(&e))
}

type QueryHeadersEx = unsafe extern "system" fn(
    *const c_void,
    u32,
    u64,
    u32,
    *mut u32,
    *const WINHTTP_HEADER_NAME,
    *mut c_void,
    *mut u32,
    *mut *mut WINHTTP_EXTENDED_HEADER,
    *mut u32,
) -> u32;

/// 可以拿到原始位元組的查詢函式。比較舊的 Windows 10 沒有，所以執行時才找。
fn query_headers_ex() -> Option<QueryHeadersEx> {
    // SAFETY: 名稱是固定的字串；winhttp.dll 已經被本程式載入。
    let found = unsafe {
        let module = GetModuleHandleW(windows::core::w!("winhttp.dll")).ok()?;
        GetProcAddress(module, windows::core::s!("WinHttpQueryHeadersEx"))?
    };
    // SAFETY: 這個匯出函式的簽章就是上面的型別。
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryHeadersEx>(found)
    })
}

const BAD_HEADERS: fm_core::download::Note = fm_core::download::Note::BadHeaders;
const MOST_HEADER_BYTES: u32 = 256 * 1024;

/// 伺服器送來的原始位元組，一個位元組當一個字，之後才能判斷是哪種編碼。
fn latin_1(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

fn wire_headers(request: &Handle, ex: QueryHeadersEx) -> Result<Vec<(String, String)>, NetError> {
    let mut list = std::ptr::null_mut::<WINHTTP_EXTENDED_HEADER>();
    let mut count = 0u32;
    let mut query = |buffer: *mut c_void, bytes: &mut u32| {
        // SAFETY: 緩衝區是 null 或至少有 bytes 位元組；不用的輸入輸出給 null。
        unsafe {
            ex(
                request.0,
                WINHTTP_QUERY_RAW_HEADERS | WINHTTP_QUERY_FLAG_WIRE_ENCODING,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null(),
                buffer,
                bytes,
                &mut list,
                &mut count,
            )
        }
    };
    let mut bytes = 0u32;
    // 不給緩衝區只問大小，失敗是預期的。
    query(std::ptr::null_mut(), &mut bytes);
    if bytes == 0 || bytes > MOST_HEADER_BYTES {
        return Err(crate::net::fatal(BAD_HEADERS.code()));
    }
    // 緩衝區前面放的是指標陣列，用 u64 配置確保對齊。
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
    if query(buffer.as_mut_ptr().cast(), &mut bytes) != 0 || list.is_null() {
        return Err(crate::net::fatal(BAD_HEADERS.code()));
    }
    // SAFETY: 成功時 list 指向 buffer 裡的 count 個項目，buffer 這時還活著。
    let list = unsafe { std::slice::from_raw_parts(list, count as usize) };
    let headers = list
        .iter()
        .map(|header| {
            // SAFETY: 要的是原始位元組，名稱與值是 `\0` 結尾的字串。
            let (name, value) = unsafe {
                (
                    header.Anonymous1.pszName.as_bytes(),
                    header.Anonymous2.pszValue.as_bytes(),
                )
            };
            (
                latin_1(name).to_ascii_lowercase(),
                trim_header(&latin_1(value)).to_string(),
            )
        })
        .collect();
    drop(buffer);
    Ok(headers)
}

/// 舊 Windows：WinHTTP 用系統字碼頁轉過了，盡量轉回原來的位元組。
/// 系統字碼頁裡不合法的位元組組合救不回來。
fn converted_headers(request: &Handle) -> Result<String, NetError> {
    let mut bytes = 0u32;
    // SAFETY: 不給緩衝區只問大小，失敗是預期的。
    let _ = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            PCWSTR::null(),
            None,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if bytes == 0 || bytes > MOST_HEADER_BYTES {
        return Err(crate::net::fatal(BAD_HEADERS.code()));
    }
    let mut buffer = vec![0u16; bytes as usize / 2 + 1];
    // SAFETY: 緩衝區至少有 bytes 位元組。
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_RAW_HEADERS_CRLF,
            PCWSTR::null(),
            Some(buffer.as_mut_ptr().cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| failure(&e))?;
    let wide = &buffer[..bytes as usize / 2];
    // SAFETY: 不給輸出緩衝區只問長度。
    let length = unsafe { WideCharToMultiByte(CP_ACP, 0, wide, None, PCSTR::null(), None) };
    let mut narrow = vec![0u8; usize::try_from(length).unwrap_or(0)];
    // SAFETY: 輸出緩衝區長度由切片帶入。
    let written =
        unsafe { WideCharToMultiByte(CP_ACP, 0, wide, Some(&mut narrow), PCSTR::null(), None) };
    narrow.truncate(usize::try_from(written).unwrap_or(0));
    Ok(latin_1(&narrow))
}

fn status_code(request: &Handle) -> Result<u16, NetError> {
    let mut status = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: 要的是數字，緩衝區就是一個 DWORD。
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(std::ptr::from_mut(&mut status).cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| failure(&e))?;
    u16::try_from(status)
        .map_err(|_| crate::net::fatal(fm_core::download::Note::BadResponse.code()))
}

/// 只去掉空白與定位字元：`trim()` 會把中文結尾的 `A0`、`85` 位元組也吃掉。
fn trim_header(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

/// 狀態行與 `名稱: 值`。
fn parse_headers(raw: &str) -> Option<(u16, Vec<(String, String)>)> {
    let mut lines = raw.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), trim_header(v).to_string()))
        .collect();
    Some((status, headers))
}

const PROXY_WANTS_PASSWORD: fm_core::download::Note = fm_core::download::Note::ProxyWantsPassword;
const PROXY_OLD_WINDOWS: fm_core::download::Note = fm_core::download::Note::ProxyOldWindows;
const SITE_WANTS_PROXY_SIGN_IN: fm_core::download::Note = fm_core::download::Note::SiteWantsProxy;
const PROXY_REFUSED: fm_core::download::Note = fm_core::download::Note::ProxyRefused;
/// NTLM 一來一回要兩次；再多就是不收了。
const PROXY_TRIES: u32 = 3;

fn status_of(request: &Handle) -> Result<(u16, Vec<(String, String)>), NetError> {
    match query_headers_ex() {
        Some(ex) => Ok((status_code(request)?, wire_headers(request, ex)?)),
        None => parse_headers(&converted_headers(request)?)
            .ok_or_else(|| crate::net::fatal(fm_core::download::Note::BadResponse.code())),
    }
}

/// 代理要求 Windows 整合驗證時，用目前登入的身分回答它。
/// 只回應代理（`WINHTTP_AUTH_TARGET_PROXY`），網站的 401 一律不回應。
fn sign_in_to_proxy(
    request: &Handle,
    account: &Option<(HSTRING, HSTRING)>,
) -> Result<(), NetError> {
    let (mut supported, mut first, mut target) = (0u32, 0u32, 0u32);
    // SAFETY: 有效的要求控制代碼；三個輸出變數在呼叫期間有效。
    unsafe { WinHttpQueryAuthSchemes(request.0, &mut supported, &mut first, &mut target) }
        .map_err(|_| crate::net::fatal(PROXY_WANTS_PASSWORD.code()))?;
    // 只回答代理；要驗證的是網站就不送。
    if target != WINHTTP_AUTH_TARGET_PROXY {
        return Err(crate::net::fatal(SITE_WANTS_PROXY_SIGN_IN.code()));
    }
    let scheme = [WINHTTP_AUTH_SCHEME_NEGOTIATE, WINHTTP_AUTH_SCHEME_NTLM]
        .into_iter()
        .find(|s| supported & s.0 != 0)
        .ok_or_else(|| crate::net::fatal(PROXY_WANTS_PASSWORD.code()))?;
    let (name, password) = match account {
        Some((name, password)) => (PCWSTR(name.as_ptr()), PCWSTR(password.as_ptr())),
        None => (PCWSTR::null(), PCWSTR::null()),
    };
    // SAFETY: 帳號密碼給 null 表示目前登入的 Windows 身分；字串在呼叫期間有效。
    unsafe {
        WinHttpSetCredentials(
            request.0,
            WINHTTP_AUTH_TARGET_PROXY,
            scheme.0,
            name,
            password,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| failure(&e))
}

/// 跟網站建好 TLS 之後才拿得到網站的憑證；代理在建通道時回的 407 沒有。
fn from_site(request: &Handle, url: &Url) -> bool {
    if !url.secure {
        return false;
    }
    let mut context = 0usize;
    let mut bytes = size_of::<usize>() as u32;
    // SAFETY: 要的是一個憑證指標，緩衝區正好放一個指標。
    let found = unsafe {
        WinHttpQueryOption(
            request.0,
            WINHTTP_OPTION_SERVER_CERT_CONTEXT,
            Some(std::ptr::from_mut(&mut context).cast()),
            &mut bytes,
        )
    };
    if found.is_err() || context == 0 {
        return false;
    }
    // SAFETY: 上面拿到的憑證內容要由呼叫端釋放，只放一次。
    unsafe { CertFreeCertificateContext(context as *const c_void) };
    true
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CertFreeCertificateContext(context: *const c_void) -> i32;
}

struct Body {
    // 欄位順序就是關閉順序：先關要求，再關連線，最後放掉 session。
    request: Handle,
    _connection: Handle,
    _session: Arc<WinHttp>,
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut read = 0u32;
        let room = buffer.len().min(u32::MAX as usize) as u32;
        // SAFETY: 緩衝區至少 room 位元組，呼叫期間有效。
        unsafe { WinHttpReadData(self.request.0, buffer.as_mut_ptr().cast(), room, &mut read) }
            // 留著分類：讀到一半斷線也要能走「等網路」。
            .map_err(|e| io::Error::other(failure(&e)))?;
        Ok(read as usize)
    }
}

/// `Body` 要讓 session 活著，所以用 `Arc` 包一層。
pub struct Shared(pub Arc<WinHttp>);

impl Transport for Shared {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<Response, NetError> {
        let (mut connection, mut request) = self.0.open(url, false)?;
        send(&request, headers)?;
        let (mut status, mut answer) = status_of(&request)?;
        if status == 407 && !from_site(&request, url) {
            (connection, request) = self.0.open(url, true)?;
            send(&request, headers)?;
            (status, answer) = status_of(&request)?;
        }
        if status == 407 && !from_site(&request, url) {
            // 身分只設一次：NTLM 的下一步由 WinHTTP 接著做，重設會從頭來。
            sign_in_to_proxy(&request, &self.0.account)?;
            for _ in 0..PROXY_TRIES {
                send(&request, headers)?;
                (status, answer) = status_of(&request)?;
                if status != 407 || from_site(&request, url) {
                    break;
                }
            }
        }
        if status == 407 {
            let message = if from_site(&request, url) {
                SITE_WANTS_PROXY_SIGN_IN.code()
            } else {
                PROXY_REFUSED.code()
            };
            return Err(crate::net::fatal(message));
        }
        let body = Body {
            request,
            _connection: connection,
            _session: self.0.clone(),
        };
        Ok(Response {
            status,
            headers: answer,
            body: Box::new(body),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_sleep_and_lost_networks_cause_counts_as_offline() {
        let of = |code: u32| {
            let hresult = windows::core::HRESULT((0x8007_0000 | code) as i32);
            failure(&windows::core::Error::from_hresult(hresult))
        };
        for code in [12002, 12007, 12029, 12030, 12167, 12178, 12180] {
            assert!(of(code).offline && !of(code).fatal, "{code}");
        }
        for code in [ERROR_WINHTTP_SECURE_FAILURE, 12044] {
            assert!(!of(code).offline && of(code).fatal, "{code}");
        }
        assert!(!of(12152).offline);
    }

    #[test]
    fn header_bytes_that_look_like_spaces_are_kept() {
        let wire = latin_1(" /a/\u{4f60}\t".as_bytes());
        assert_eq!(trim_header(&wire), latin_1("/a/\u{4f60}".as_bytes()));
    }
}
