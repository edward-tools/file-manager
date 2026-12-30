//! 中斷網路磁碟與共用的連線（等同內建的「中斷連線」）。只動連線，不動任何檔案，
//! 也不刪 Windows 存的帳號密碼。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, Reply};
use windows::Win32::Foundation::{
    ERROR_DEVICE_IN_USE, ERROR_NOT_CONNECTED, ERROR_OPEN_FILES, HWND, NO_ERROR, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_UPDATE_PROFILE, NET_CONNECT_FLAGS, RESOURCETYPE_DISK, WNetCancelConnection2W,
    WNetConnectionDialog,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PCWSTR;

use crate::path::wide;
use crate::reply;

/// 剛放掉的監看、縮圖要一下子才真的關掉，不強制時多試幾次。
const TRIES: u32 = 5;
const WAIT: Duration = Duration::from_millis(200);

/// 另開執行緒做：離線的主機可能等很久。
pub(crate) fn disconnect(root: PathBuf, force: bool) -> Reply<()> {
    reply::on_own_thread(move || {
        cancel(&root, force)?;
        // 沒代號的共用是列舉來的：上次的清單裡也要拿掉，側欄才會馬上消失。
        crate::places::forget(&root);
        Ok(())
    })
}

fn cancel(root: &Path, force: bool) -> Result<(), FmError> {
    // `Z:\` 是代號 `Z:`；`\\伺服器\共用` 是沒有代號、只是連著的共用。
    let text = root.to_string_lossy();
    let name = text.trim_end_matches('\\');
    let mapped = name.ends_with(':');
    let name = wide(name);
    let call = |flags: NET_CONNECT_FLAGS| {
        // SAFETY: name 以 0 結尾，呼叫期間有效。
        unsafe { WNetCancelConnection2W(PCWSTR(name.as_ptr()), flags, force) }
    };
    // Windows 在回報「有檔案開著」之前就先把自動重連的登記拿掉了，所以分兩步：
    // 先只斷這次的連線，斷成了才拿掉登記。強制的不會失敗在這裡，一步做完。
    let first = match mapped && force {
        true => CONNECT_UPDATE_PROFILE,
        false => NET_CONNECT_FLAGS(0),
    };
    for attempt in 1.. {
        match call(first) {
            // 本來就沒連著也算中斷了。
            NO_ERROR | ERROR_NOT_CONNECTED => break,
            ERROR_OPEN_FILES | ERROR_DEVICE_IN_USE if !force && attempt < TRIES => {
                thread::sleep(WAIT);
            }
            status @ (ERROR_OPEN_FILES | ERROR_DEVICE_IN_USE) => {
                return Err(FmError {
                    kind: ErrorKind::InUse,
                    message: fm_core::t!(win::files_still_open(status.0)),
                    code: Some(status.0),
                });
            }
            status => return Err(crate::error::from_code(status.0)),
        }
    }
    if mapped && !force {
        match call(CONNECT_UPDATE_PROFILE) {
            NO_ERROR | ERROR_NOT_CONNECTED => {}
            status => return Err(crate::error::from_code(status.0)),
        }
    }
    Ok(())
}

/// Windows 自己的「連線網路磁碟機」視窗：磁碟代號、資料夾、帳號密碼全由它處理，
/// FM 不碰、不記任何密碼。回傳有沒有連上（使用者按取消是 `false`）。
pub(crate) fn connect() -> Reply<bool> {
    reply::on_own_thread(|| {
        let owner = our_front_window();
        // SAFETY: owner 是自己行程的視窗或沒有；其餘是常數。
        let status =
            unsafe { WNetConnectionDialog(owner.unwrap_or_default(), RESOURCETYPE_DISK.0) };
        match status {
            NO_ERROR => Ok(true),
            // 使用者按了取消。
            WIN32_ERROR(u32::MAX) => Ok(false),
            status => Err(crate::error::from_code(status.0)),
        }
    })
}

/// 使用者剛按了「＋」，前景視窗就是 FM 自己的；不是的話對話框沒有擁有者。
fn our_front_window() -> Option<HWND> {
    // SAFETY: 只查詢目前的前景視窗與它屬於哪個行程。
    unsafe {
        let front = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(front, Some(&mut process));
        (!front.is_invalid() && process == GetCurrentProcessId()).then_some(front)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };
    use windows::core::BOOL;

    use super::*;

    unsafe extern "system" fn close_ours(window: HWND, closed: LPARAM) -> BOOL {
        let mut process = 0;
        // SAFETY: closed 是呼叫端的 `u32`，列舉期間有效；只關自己行程看得到的視窗。
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            if process == GetCurrentProcessId() && IsWindowVisible(window).as_bool() {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                *(closed.0 as *mut u32) += 1;
            }
        }
        true.into()
    }

    /// 真的叫出 Windows 的視窗再關掉（等於按取消），不連線。
    /// 會在畫面上跳一下，手動跑：`cargo test -p fm-win -- --ignored netdrive`
    #[test]
    #[ignore = "會跳出 Windows 的視窗"]
    fn windows_dialog_opens_and_cancelling_returns_false() {
        let reply = connect();
        let start = Instant::now();
        let mut closed = 0u32;
        let answer = loop {
            if let Ok(answer) = reply.try_recv() {
                break answer;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "視窗沒有關掉");
            std::thread::sleep(Duration::from_millis(200));
            // SAFETY: 回呼只在這次呼叫裡用到 closed。
            let _ =
                unsafe { EnumWindows(Some(close_ours), LPARAM(&mut closed as *mut u32 as isize)) };
        };
        eprintln!("closed {closed}, took {:?}", start.elapsed());
        assert!(closed > 0, "沒有看到視窗就回來了");
        assert!(!answer.unwrap());
    }
}
