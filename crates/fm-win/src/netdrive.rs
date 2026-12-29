//! 中斷網路磁碟與共用的連線（等同內建的「中斷連線」）。只動連線，不動任何檔案，
//! 也不刪 Windows 存的帳號密碼。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, Reply};
use windows::Win32::Foundation::{
    ERROR_DEVICE_IN_USE, ERROR_NOT_CONNECTED, ERROR_OPEN_FILES, NO_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_UPDATE_PROFILE, NET_CONNECT_FLAGS, WNetCancelConnection2W,
};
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
                    message: format!("還有檔案開著（錯誤 {}）", status.0),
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
