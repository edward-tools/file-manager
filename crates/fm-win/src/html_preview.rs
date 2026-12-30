//! 網頁的樣子：用 WebView2 在看不見的視窗裡畫成圖（只在預覽工作行程裡跑）。
//!
//! 打開預覽不可以讓任何東西連出去：
//! - 網頁掛在假的網址 `https://preview.invalid/` 底下，內容由這裡從它的資料夾讀給它；
//!   別的網址一律拒絕，頁面也不能跳去別的地方。
//! - 同資料夾的檔案只給圖片、樣式表、字型；頁面裡的框架與內嵌物件不載入，下載一律取消。
//! - 瀏覽器的代理指到沒人聽的位址：預先連線這類不經過上面那一關的也出不去。
//! - 指令碼關閉。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

use base64::Engine as _;
use fm_core::api::{Document, DocumentBody, DocumentRequest, no_web_view};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DownloadStartingEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassW, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::{link, path, thumbnail};

const HOST: &str = "https://preview.invalid/";
const BROWSER_ARGUMENTS: &str = "--proxy-server=http://127.0.0.1:9 \
    --proxy-bypass-list=<-loopback> --host-resolver-rules=\"MAP * ~NOTFOUND\" \
    --disable-background-networking \
    --disable-component-update --no-pings";
/// 網頁引用的單一檔案上限。
const RESOURCE_LIMIT: u64 = 32 << 20;
/// 整頁圖的邊長上限（實際像素）。
const LONGEST_SIDE: f64 = 8192.;
/// 頁面自己能載入什麼（指令碼、框架、內嵌物件都不行）。
const POLICY: &str = "default-src 'none'; img-src 'self' data:; \
    style-src 'self' data: 'unsafe-inline'; font-src 'self' data:; \
    frame-src 'none'; object-src 'none'; form-action 'none'";

type Failed = windows::core::Error;

/// 頁面拿這個網址做什麼。
#[derive(Clone, Copy, PartialEq)]
enum Wanted {
    Page,
    Picture,
    Style,
    Font,
}

pub(crate) fn render(
    file: &Path,
    html: Vec<u8>,
    request: DocumentRequest,
    data_dir: &Path,
) -> Result<Document, String> {
    let folder = file.parent().ok_or(fm_core::t!(win::preview::web_failed))?;
    let name = file.file_name().and_then(|n| n.to_str());
    let name = name.ok_or(fm_core::t!(win::preview::web_failed))?;
    let page = Page {
        folder: folder.to_owned(),
        start: format!("{HOST}{}", encode(name)),
        name: name.to_owned(),
        html,
    };
    let (png, truncated) = capture(page, request, data_dir)?;
    let picture =
        fm_preview::picture_from_png(&png).ok_or(fm_core::t!(win::preview::web_failed))?;
    Ok(Document {
        body: DocumentBody::Picture,
        pictures: vec![picture],
        page: 0,
        pages: 1,
        sheets: Vec::new(),
        truncated,
    })
}

struct Page {
    folder: PathBuf,
    start: String,
    name: String,
    html: Vec<u8>,
}

fn encode(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let pair = [bytes.next()?, bytes.next()?];
            let pair = std::str::from_utf8(&pair).ok()?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("html" | "htm") => "text/html",
        Some("css") => "text/css",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("jfif") => "image/jpeg",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        _ => "application/octet-stream",
    }
}

/// 沒有副檔名的（另存網頁常見）看開頭幾個位元組：只認圖片與字型。
fn sniff(data: &[u8]) -> &'static str {
    let at = |from: usize, mark: &[u8]| data.get(from..from + mark.len()) == Some(mark);
    match data {
        _ if at(0, b"\x89PNG") => "image/png",
        _ if at(0, b"\xFF\xD8\xFF") => "image/jpeg",
        _ if at(0, b"GIF8") => "image/gif",
        _ if at(0, b"RIFF") && at(8, b"WEBP") => "image/webp",
        _ if at(4, b"ftypavif") => "image/avif",
        _ if at(0, b"BM") => "image/bmp",
        _ if at(0, &[0, 0, 1, 0]) => "image/x-icon",
        _ if at(0, b"<svg") => "image/svg+xml",
        _ if at(0, b"wOFF") => "font/woff",
        _ if at(0, b"wOF2") => "font/woff2",
        _ if at(0, b"OTTO") => "font/otf",
        _ if at(0, &[0, 1, 0, 0]) => "font/ttf",
        _ => "application/octet-stream",
    }
}

impl Page {
    /// 網址對應到的內容。網頁本身之外只給資料夾（含子資料夾）裡的圖片、樣式表、字型，
    /// 而且頁面要拿它當哪一種用就得是哪一種。
    fn resource(&self, url: &str, wanted: Wanted) -> Option<(Vec<u8>, String)> {
        let rest = url.strip_prefix(HOST)?;
        let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
        let parts: Vec<String> = rest.split('/').map(decode).collect::<Option<_>>()?;
        if wanted == Wanted::Page {
            return (parts == [self.name.as_str()]).then(|| (self.html.clone(), self.html_type()));
        }
        let name = parts.last()?;
        let unnamed = !name.contains('.');
        let mut kind = content_type(name);
        let prefix = match wanted {
            Wanted::Picture => "image/",
            Wanted::Style => "text/css",
            _ => "font/",
        };
        if !unnamed && !kind.starts_with(prefix) {
            return None;
        }
        let mut file = self.folder.clone();
        for part in &parts {
            // 不准 `..`、磁碟代號、資料串流，也不跟著連結走出去。
            if part.is_empty() || part == "." || part == ".." || part.contains(['\\', '/', ':']) {
                return None;
            }
            file.push(part);
            let kind = std::fs::symlink_metadata(&file).ok()?.file_type();
            if kind.is_symlink() {
                return None;
            }
        }
        // 只在雲端的檔案不為了預覽下載。
        if thumbnail::stat(&file).ok()?.cloud_only {
            return None;
        }
        let opened = link::open(&path::absolute(&file)?.verbatim()).ok()?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(opened, RESOURCE_LIMIT), &mut data)
            .ok()?;
        if unnamed {
            kind = sniff(&data);
        }
        kind.starts_with(prefix).then(|| (data, kind.into()))
    }

    /// 網頁自己沒說編碼時，跟文字預覽一樣在 UTF-8 與 Big5 之間猜。
    fn html_type(&self) -> String {
        let bom = self.html.starts_with(&[0xEF, 0xBB, 0xBF])
            || self.html.starts_with(&[0xFF, 0xFE])
            || self.html.starts_with(&[0xFE, 0xFF]);
        if bom || declares_charset(&self.html[..self.html.len().min(4096)]) {
            "text/html".into()
        } else if std::str::from_utf8(&self.html).is_ok() {
            "text/html; charset=utf-8".into()
        } else {
            "text/html; charset=big5".into()
        }
    }
}

/// 有沒有 `<meta charset=…>` 或 `<meta http-equiv="content-type" content="…charset=…">`。
/// 別的 meta 文字裡、註解裡的 `charset` 字樣不算。
fn declares_charset(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let mut rest = text.as_str();
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            let Some(end) = comment.find("-->") else {
                return false;
            };
            rest = &comment[end + 3..];
            continue;
        }
        let Some(tag) = rest.strip_prefix("<meta") else {
            rest = &rest[1..];
            continue;
        };
        let (attributes, after) = attributes(tag);
        rest = after;
        let get = |name: &str| attributes.iter().find(|(n, _)| *n == name).map(|a| a.1);
        let content_type = get("http-equiv") == Some("content-type")
            && get("content").is_some_and(|c| c.contains("charset="));
        if get("charset").is_some() || content_type {
            return true;
        }
    }
    false
}

/// 一個標籤的屬性（名稱、值）與標籤後面剩下的字。引號裡的 `>` 不算結束。
fn attributes(mut tag: &str) -> (Vec<(&str, &str)>, &str) {
    let mut found = Vec::new();
    let space = |c: char| c.is_ascii_whitespace() || c == '/';
    loop {
        tag = tag.trim_start_matches(space);
        if tag.is_empty() || tag.starts_with('>') {
            return (found, tag);
        }
        // 第一個字一定算名稱的一部分（可能不只一個位元組）。
        let end = tag
            .char_indices()
            .skip(1)
            .find(|&(_, c)| space(c) || c == '=' || c == '>')
            .map_or(tag.len(), |(i, _)| i);
        let (name, after) = tag.split_at(end);
        tag = after.trim_start();
        let mut value = "";
        if let Some(after) = tag.strip_prefix('=') {
            let after = after.trim_start();
            match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let after = &after[1..];
                    let end = after.find(quote).unwrap_or(after.len());
                    value = &after[..end];
                    tag = after.get(end + 1..).unwrap_or_default();
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_ascii_whitespace() || c == '>')
                        .unwrap_or(after.len());
                    (value, tag) = after.split_at(end);
                }
            }
        }
        found.push((name, value));
    }
}

unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: 原樣轉給系統的預設處理。
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// 從沒顯示過的視窗：不會出現在畫面上，也不搶焦點。
fn hidden_window(width: i32, height: i32) -> Result<HWND, Failed> {
    let class = w!("fm-preview-web");
    // SAFETY: 類別與視窗程序在行程存在期間有效。
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            None,
            None,
        )
    }
}

/// 等非同步的結果（邊收視窗訊息）。
fn wait<T>(rx: mpsc::Receiver<T>) -> Result<T, Failed> {
    webview2_com::wait_with_pump(rx).map_err(|_| Failed::empty())
}

fn environment(data_dir: &Path) -> Result<ICoreWebView2Environment, Failed> {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: 還沒交給 WebView2 之前設定。
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGUMENTS.into());
        options.set_is_custom_crash_reporting_enabled(true);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let data = HSTRING::from(data_dir.as_os_str());
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: 參數在呼叫期間有效。
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data, &options, &handler)
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, environment| {
            result?;
            let _ = tx.send(environment);
            Ok(())
        }),
    )
    .map_err(|_| Failed::empty())?;
    rx.recv().ok().flatten().ok_or_else(Failed::empty)
}

/// 無痕模式的控制器：不留瀏覽紀錄。
fn controller(
    environment: &ICoreWebView2Environment,
    window: HWND,
) -> Result<ICoreWebView2Controller, Failed> {
    let environment: ICoreWebView2Environment10 = environment.cast()?;
    // SAFETY: 介面有效。
    let options = unsafe { environment.CreateCoreWebView2ControllerOptions()? };
    // SAFETY: 同上。
    unsafe { options.SetIsInPrivateModeEnabled(true)? };
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: 視窗與介面有效。
            unsafe {
                environment.CreateCoreWebView2ControllerWithOptions(window, &options, &handler)
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, controller| {
            result?;
            let _ = tx.send(controller);
            Ok(())
        }),
    )
    .map_err(|_| Failed::empty())?;
    rx.recv().ok().flatten().ok_or_else(Failed::empty)
}

/// 指令碼與用不到的功能關掉。
fn lock_down(view: &ICoreWebView2) -> Result<(), Failed> {
    // SAFETY: 介面有效；以下都只是設定。
    unsafe {
        let settings = view.Settings()?;
        settings.SetIsScriptEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        // 不把網址送去做安全性查詢。
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings8>() {
            settings.SetIsReputationCheckingRequired(false)?;
        }
    }
    Ok(())
}

/// 網頁要的每一樣東西都經過這裡；頁面只准停在起始網址。
fn guard(
    view: &ICoreWebView2,
    environment: &ICoreWebView2Environment,
    page: Rc<Page>,
) -> Result<(), Failed> {
    let mut token = 0;
    let environment = environment.clone();
    let served = page.clone();
    // SAFETY: 介面有效；處理常式在這條執行緒上被呼叫。
    unsafe {
        view.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut url = PWSTR::null();
                args.Request()?.Uri(&mut url)?;
                let url = take_pwstr(url);
                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                args.ResourceContext(&mut context)?;
                let wanted = match context {
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => Some(Wanted::Page),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Some(Wanted::Picture),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => Some(Wanted::Style),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => Some(Wanted::Font),
                    _ => None,
                };
                let found = wanted.and_then(|wanted| served.resource(&url, wanted));
                let (body, status, reason, headers) = match found {
                    Some((body, kind)) => {
                        let headers =
                            format!("Content-Type: {kind}\r\nContent-Security-Policy: {POLICY}");
                        (body, 200, w!("OK"), headers)
                    }
                    None => (Vec::new(), 403, w!("Forbidden"), String::new()),
                };
                let stream = SHCreateMemStream(Some(&body));
                let response = environment.CreateWebResourceResponse(
                    stream.as_ref(),
                    status,
                    reason,
                    &HSTRING::from(headers),
                )?;
                args.SetResponse(&response)
            })),
            &mut token,
        )?;
        let start = page.start.clone();
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut url = PWSTR::null();
                    args.Uri(&mut url)?;
                    if take_pwstr(url) != start {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        // 框架一律不載入。
        view.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        // 任何下載都取消，下載資料夾裡不留東西。
        view.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// 呼叫 DevTools 協定，回傳 JSON。
fn call(view: &ICoreWebView2, method: &str, parameters: &str) -> Result<serde_json::Value, Failed> {
    let got = Rc::new(RefCell::new(String::new()));
    let store = got.clone();
    let view = view.clone();
    let (method, parameters) = (HSTRING::from(method), HSTRING::from(parameters));
    CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: 參數在呼叫期間有效。
            unsafe { view.CallDevToolsProtocolMethod(&method, &parameters, &handler) }
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, json| {
            result?;
            *store.borrow_mut() = json;
            Ok(())
        }),
    )
    .map_err(|_| Failed::empty())?;
    serde_json::from_str(&got.borrow()).map_err(|_| Failed::empty())
}

/// 版面寬度（CSS 像素）。
fn layout_width(view: &ICoreWebView2) -> Result<f64, Failed> {
    let size = call(view, "Page.getLayoutMetrics", "{}")?;
    let width = size["cssLayoutViewport"]["clientWidth"].as_f64();
    width.ok_or_else(Failed::empty)
}

/// 畫面照要求的寬度，不跟著這台電腦的螢幕縮放。
fn size_to(controller: &ICoreWebView2Controller, width: i32, height: i32) -> Result<(), Failed> {
    // SAFETY: 介面有效；以下都只是設定。
    unsafe {
        let scaled: ICoreWebView2Controller3 = controller.cast()?;
        scaled.SetShouldDetectMonitorScaleChanges(false)?;
        scaled.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
        scaled.SetRasterizationScale(1.)?;
        controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        })
    }
}

/// 回傳整頁的 PNG；第二個值表示頁面太長或太寬、沒有畫完。
fn capture(
    page: Page,
    request: DocumentRequest,
    data_dir: &Path,
) -> Result<(Vec<u8>, bool), String> {
    let unavailable = |_: Failed| no_web_view().to_owned();
    let failed = |_: Failed| fm_core::t!(win::preview::web_failed).to_owned();
    let scale = f64::from(request.scale).clamp(0.5, 4.);
    let width = (f64::from(request.width) / scale)
        .round()
        .clamp(200., 2048.);
    let pixels = (
        (width * scale).round() as i32,
        (800. * scale).round() as i32,
    );
    // SAFETY: 這個行程的主執行緒，只初始化一次。
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }.map_err(failed)?;
    let window = hidden_window(pixels.0, pixels.1).map_err(failed)?;
    let environment = environment(data_dir).map_err(unavailable)?;
    let controller = controller(&environment, window).map_err(unavailable)?;
    draw(page, &environment, &controller, width, scale).map_err(failed)
}

fn draw(
    page: Page,
    environment: &ICoreWebView2Environment,
    controller: &ICoreWebView2Controller,
    width: f64,
    scale: f64,
) -> Result<(Vec<u8>, bool), Failed> {
    let pixels = (
        (width * scale).round() as i32,
        (800. * scale).round() as i32,
    );
    size_to(controller, pixels.0, pixels.1)?;
    // SAFETY: 介面有效。
    let view = unsafe {
        controller.SetIsVisible(true)?;
        controller.CoreWebView2()?
    };
    lock_down(&view)?;
    let page = Rc::new(page);
    let start = HSTRING::from(page.start.as_str());
    guard(&view, environment, page)?;
    call(&view, "Emulation.setScrollbarsHidden", r#"{"hidden":true}"#)?;
    let metrics =
        format!(r#"{{"width":{width},"height":800,"deviceScaleFactor":{scale},"mobile":false}}"#);
    call(&view, "Emulation.setDeviceMetricsOverride", &metrics)?;

    let (tx, rx) = mpsc::channel();
    let mut token = 0;
    // SAFETY: 介面有效。
    unsafe {
        view.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                let _ = tx.send(());
                Ok(())
            })),
            &mut token,
        )?;
        view.Navigate(&start)?;
    }
    wait(rx)?;

    // 換頁後瀏覽器可能把尺寸改回它自己的，再套一次；版面寬度要跟要求的一樣才截圖。
    for _ in 0..3 {
        size_to(controller, pixels.0, pixels.1)?;
        call(&view, "Emulation.setDeviceMetricsOverride", &metrics)?;
        if (layout_width(&view)? - width).abs() <= 1. {
            break;
        }
    }
    if (layout_width(&view)? - width).abs() > 1. {
        return Err(Failed::empty());
    }

    let size = call(&view, "Page.getLayoutMetrics", "{}")?;
    let content = &size["cssContentSize"];
    let most = (LONGEST_SIDE / scale).floor();
    let full = content["height"].as_f64().unwrap_or(800.).max(1.);
    let wide = content["width"].as_f64().unwrap_or(width).max(width);
    let shot_width = wide.min(most);
    let shot_height = full.min(most);
    let shot = call(
        &view,
        "Page.captureScreenshot",
        &format!(
            r#"{{"format":"png","captureBeyondViewport":true,"clip":{{"x":0,"y":0,"width":{shot_width},"height":{shot_height},"scale":1}}}}"#
        ),
    )?;
    let data = shot["data"].as_str().ok_or_else(Failed::empty)?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| Failed::empty())?;
    // SAFETY: 做完就關掉瀏覽器。
    unsafe { controller.Close()? };
    Ok((png, full > most || wide > most))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::path::absolute(folder).unwrap()
    }

    #[test]
    fn a_saved_page_gets_its_pictures_and_nothing_else() {
        let folder = folder("preview-resource-test");
        let page = Page {
            folder: folder.clone(),
            start: format!("{HOST}a.html"),
            name: "a.html".into(),
            html: Vec::new(),
        };
        let png: &[u8] = b"\x89PNG\r\n\x1a\n";
        for (name, data) in [
            ("a.jfif", &b"\xFF\xD8\xFF"[..]),
            ("a.avif", b"\0\0\0\x1cftypavif"),
            ("noname", png),
            ("font", b"wOF2...."),
            ("secret", b"password=1"),
            ("secret.txt", png),
        ] {
            std::fs::write(folder.join(name), data).unwrap();
        }
        let given = |name: &str, wanted| {
            let found = page.resource(&format!("{HOST}{name}"), wanted);
            found.map(|(_, kind)| kind)
        };
        let picture = |name| given(name, Wanted::Picture);
        assert_eq!(picture("a.jfif").as_deref(), Some("image/jpeg"));
        assert_eq!(picture("a.avif").as_deref(), Some("image/avif"));
        assert_eq!(picture("noname").as_deref(), Some("image/png"));
        assert_eq!(given("font", Wanted::Font).as_deref(), Some("font/woff2"));
        assert_eq!(picture("secret"), None);
        assert_eq!(picture("secret.txt"), None);
        assert_eq!(given("secret", Wanted::Style), None);
        assert_eq!(given("noname", Wanted::Font), None);
    }

    /// 繞過 CSP 與資源那兩關：`data:` 的下載連結用滑鼠事件點下去，下載真的開始，要被取消。
    #[test]
    fn a_download_that_really_starts_is_cancelled() {
        use webview2_com::DownloadStartingEventHandler;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };

        let data = folder("preview-download-test");
        // SAFETY: 這條測試執行緒只初始化一次。
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }.unwrap();
        let window = hidden_window(400, 300).ok().unwrap();
        let environment = environment(&data).expect("這個測試需要 WebView2");
        let controller = controller(&environment, window).ok().unwrap();
        size_to(&controller, 400, 300).ok().unwrap();
        // SAFETY: 介面有效。
        let view = unsafe {
            controller.SetIsVisible(true).unwrap();
            controller.CoreWebView2().unwrap()
        };
        lock_down(&view).ok().unwrap();
        let link = r#"<a href="data:application/octet-stream,x" download="fm-test.bin"
            style="display:block;width:400px;height:300px">get</a>"#;
        let page = Rc::new(Page {
            folder: data.clone(),
            start: format!("{HOST}a.html"),
            name: "a.html".into(),
            html: link.into(),
        });
        let start = HSTRING::from(page.start.as_str());
        guard(&view, &environment, page).ok().unwrap();
        let (loaded_tx, loaded) = mpsc::channel();
        let (started_tx, started) = mpsc::channel();
        let mut token = 0;
        // SAFETY: 介面有效。比 `guard` 晚掛，看得到它做了什麼。
        unsafe {
            view.cast::<ICoreWebView2_4>()
                .unwrap()
                .add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut cancelled = Default::default();
                            args.Cancel(&mut cancelled)?;
                            let _ = started_tx.send(cancelled.as_bool());
                        }
                        Ok(())
                    })),
                    &mut token,
                )
                .unwrap();
            view.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                    let _ = loaded_tx.send(());
                    Ok(())
                })),
                &mut token,
            )
            .unwrap();
            view.Navigate(&start).unwrap();
        }
        wait(loaded).ok().unwrap();
        let since = std::time::Instant::now();
        let mut clicked = None::<std::time::Instant>;
        let cancelled = loop {
            if let Ok(cancelled) = started.try_recv() {
                break cancelled;
            }
            assert!(since.elapsed().as_secs() < 30, "下載沒有開始");
            // 畫面剛載入時的點擊可能沒被接到：隔一秒再點。
            if clicked.is_none_or(|at| at.elapsed().as_secs() >= 1) {
                for kind in ["mousePressed", "mouseReleased"] {
                    let click = format!(
                        r#"{{"type":"{kind}","x":50,"y":50,"button":"left","clickCount":1}}"#
                    );
                    call(&view, "Input.dispatchMouseEvent", &click)
                        .ok()
                        .unwrap();
                }
                clicked = Some(std::time::Instant::now());
            }
            let mut message = MSG::default();
            // SAFETY: 這條執行緒自己的訊息佇列。
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(cancelled, "下載沒有被取消");
        // SAFETY: 做完就關掉瀏覽器。
        unsafe { controller.Close().unwrap() };
    }

    /// 對照組：同一份網頁，沒有限制的瀏覽器真的會連到伺服器，正式的畫法不會。
    /// 只用自己綁在 127.0.0.1 的伺服器。名稱查詢做不了對照：沒有限制的查詢會送到
    /// 這台電腦設定的 DNS 伺服器（不是我們自己的），這裡不做；正式畫法沒有名稱查詢
    /// 由 `fm-app` 的 `preview_dns.rs` 看。
    #[test]
    fn the_same_page_connects_only_without_the_limits() {
        use std::io::{Read as _, Write as _};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let _ = stream.read(&mut [0; 1024]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let at = format!("http://127.0.0.1:{port}");
        let html = format!(
            r#"<link rel="stylesheet" href="{at}/a.css"><link rel="preconnect" href="{at}">
<img src="{at}/a.png">"#
        );

        let limited = folder("preview-limits-on");
        let request = DocumentRequest {
            page: 0,
            width: 400,
            scale: 1.,
            load_large: false,
            web: false,
        };
        render(
            &limited.join("a.html"),
            html.clone().into(),
            request,
            &limited,
        )
        .unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(hits.load(Ordering::SeqCst), 0, "有限制時連出去了");

        // 不加參數、不攔請求的瀏覽器。
        let data = HSTRING::from(folder("preview-limits-off").as_os_str());
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                // SAFETY: 參數在呼叫期間有效。
                unsafe {
                    CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data, None, &handler)
                }
                .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |result, environment| {
                result?;
                let _ = tx.send(environment);
                Ok(())
            }),
        )
        .unwrap();
        let environment = rx.recv().unwrap().unwrap();
        let window = hidden_window(400, 300).ok().unwrap();
        let controller = controller(&environment, window).ok().unwrap();
        // SAFETY: 介面有效。
        unsafe {
            controller
                .CoreWebView2()
                .unwrap()
                .NavigateToString(&HSTRING::from(html))
                .unwrap();
        }
        let since = Instant::now();
        while hits.load(Ordering::SeqCst) == 0 {
            assert!(since.elapsed().as_secs() < 30, "沒有限制時也沒連到");
            pump();
        }
        // SAFETY: 做完就關掉瀏覽器。
        unsafe { controller.Close().unwrap() };
    }

    /// 收一輪視窗訊息。
    fn pump() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };
        let mut message = MSG::default();
        // SAFETY: 這條執行緒自己的訊息佇列。
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    #[test]
    fn only_a_real_meta_declares_the_encoding() {
        for head in [
            r#"<meta charset="big5">"#,
            "<META CHARSET=utf-8>",
            r#"<meta content="text/html; charset=big5" http-equiv="Content-Type">"#,
            r#"<meta name="a" content=">"><meta charset='utf-8'>"#,
        ] {
            assert!(declares_charset(head.as_bytes()), "{head}");
        }
        for head in [
            r#"<meta name="description" content="講 charset=utf-8 的文章">"#,
            r#"<meta name="charset" content="x">"#,
            r#"<!-- <meta charset="utf-8"> --><title>charset</title>"#,
            "<meta 中文 content=charset>",
        ] {
            assert!(!declares_charset(head.as_bytes()), "{head}");
        }
    }
}
