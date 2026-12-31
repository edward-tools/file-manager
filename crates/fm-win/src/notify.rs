//! Windows 通知（下載完成）。通知只能掛在系統匣圖示上：掛一個自己的圖示，過一陣子拿掉。
//! 尊重「勿擾／專注」設定。

use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, IDI_APPLICATION, LoadIconW, WINDOW_EX_STYLE,
    WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

/// 圖示留多久。
const LINGER: Duration = Duration::from_secs(8);

fn copy_into(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    let mut at = 0;
    for c in text.chars() {
        let mut units = [0u16; 2];
        let units = c.encode_utf16(&mut units);
        if at + units.len() > room {
            break;
        }
        to[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    to[at] = 0;
}

/// 馬上回來；顯示與收掉在自己的執行緒做。做不到就算了（畫面上的清單本來就看得到）。
pub(crate) fn show(title: &str, text: &str) {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let (title, text) = (title.to_owned(), text.to_owned());
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let _ = thread::Builder::new()
        .name("fm-notify".into())
        .spawn(move || {
            // SAFETY: 系統內建類別的訊息視窗，看不到；這條執行緒自己建、自己收。
            let Ok(window) = (unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    PCWSTR::null(),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
            }) else {
                return;
            };
            // SAFETY: 本程式的模組；資源不在就用系統的圖示。
            let icon = unsafe {
                let module = GetModuleHandleW(None).ok().map(Into::into);
                LoadIconW(module, PCWSTR(std::ptr::without_provenance(1)))
                    .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            };
            let mut item = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: id,
                uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
                dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
                ..Default::default()
            };
            item.hIcon = icon.unwrap_or_default();
            copy_into(&mut item.szTip, &title);
            copy_into(&mut item.szInfoTitle, &title);
            copy_into(&mut item.szInfo, &text);
            // SAFETY: item 完整；系統會複製文字。
            if unsafe { Shell_NotifyIconW(NIM_ADD, &item) }.as_bool() {
                thread::sleep(LINGER);
                // SAFETY: 只拿掉自己的圖示。
                let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &item) };
            }
            // SAFETY: 自己建的視窗。
            let _ = unsafe { DestroyWindow(window) };
        });
}
