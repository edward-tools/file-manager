//! 用 WinHTTP 實作 `Transport`：系統代理與系統憑證，HTTP/1.1。
//! 不送 cookie、不用 Windows 帳號自動登入、不提供略過憑證錯誤。

use std::ffi::c_void;
use std::io::{self, Read};
use std::sync::Arc;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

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
        ERROR_WINHTTP_SECURE_FAILURE => (true, "伺服器的憑證有問題，已停止。".to_string()),
        12002 => (false, "連線逾時。".to_string()),
        12007 => (false, "找不到這台伺服器。".to_string()),
        12029 => (false, "連不上伺服器。".to_string()),
        12030 => (false, "連線中斷。".to_string()),
        12044 => (true, "伺服器要求用戶端憑證，不支援。".to_string()),
        _ => (false, format!("網路錯誤（{code}）。")),
    };
    NetError { fatal, message }
}

pub struct WinHttp {
    session: Handle,
}

impl WinHttp {
    pub fn new() -> Result<WinHttp, NetError> {
        // SAFETY: 字串在呼叫期間有效；代理用系統自動偵測。
        let session = wrap(unsafe {
            WinHttpOpen(
                &HSTRING::from(AGENT),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        })?;
        // SAFETY: 有效的 session 控制代碼。
        unsafe { WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) }
            .map_err(|e| failure(&e))?;
        Ok(WinHttp { session })
    }

    fn open(&self, url: &Url) -> Result<(Handle, Handle), NetError> {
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
        harden(&request)?;
        Ok((connection, request))
    }
}

fn set_number(request: &Handle, option: u32, value: u32) -> Result<(), NetError> {
    // SAFETY: 有效的要求控制代碼；這些選項的值都是 DWORD。
    unsafe { WinHttpSetOption(Some(request.0), option, Some(&value.to_ne_bytes())) }
        .map_err(|e| failure(&e))
}

/// 關掉 cookie、自動轉址、自動驗證與 Windows 帳號自動登入。
fn harden(request: &Handle) -> Result<(), NetError> {
    set_number(
        request,
        WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION,
    )?;
    set_number(
        request,
        WINHTTP_OPTION_AUTOLOGON_POLICY,
        WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
    )
}

fn send(request: &Handle, headers: &[(&str, String)]) -> Result<(), NetError> {
    let mut block = String::from("Accept-Encoding: identity\r\n");
    for (name, value) in headers {
        if value.contains(['\r', '\n']) {
            return Err(crate::net::fatal("伺服器給了不合法的標頭。"));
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

fn raw_headers(request: &Handle) -> Result<String, NetError> {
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
    if bytes == 0 || bytes > 256 * 1024 {
        return Err(crate::net::fatal("伺服器的回應標頭不對。"));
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
    Ok(String::from_utf16_lossy(&buffer[..bytes as usize / 2]))
}

/// 狀態行與 `名稱: 值`。
fn parse_headers(raw: &str) -> Option<(u16, Vec<(String, String)>)> {
    let mut lines = raw.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Some((status, headers))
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
            .map_err(|e| io::Error::other(failure(&e).message))?;
        Ok(read as usize)
    }
}

/// `Body` 要讓 session 活著，所以用 `Arc` 包一層。
pub struct Shared(pub Arc<WinHttp>);

impl Transport for Shared {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<Response, NetError> {
        let (connection, request) = self.0.open(url)?;
        send(&request, headers)?;
        let (status, headers) = parse_headers(&raw_headers(&request)?)
            .ok_or_else(|| crate::net::fatal("伺服器的回應看不懂。"))?;
        let body = Body {
            request,
            _connection: connection,
            _session: self.0.clone(),
        };
        Ok(Response {
            status,
            headers,
            body: Box::new(body),
        })
    }
}
