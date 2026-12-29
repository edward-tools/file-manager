//! 刪掉 WebView2 自己產生的暫存資料夾。
//!
//! 整個程式不准永久刪除（`tests/no_write_calls.rs`），這裡是為它開的例外：
//! 只收「資料夾/webview2/編號」，裡面只有瀏覽器的暫存資料，沒有使用者的檔案。
//! 連結不會跟著走出去（連結本身被拿掉，指到的東西不動）。

use std::path::Path;

/// 刪掉 `<data_dir>/webview2/<number>`。呼叫端要先拿到這個編號的鎖。
pub(crate) fn remove(data_dir: &Path, number: usize) -> bool {
    let own = data_dir.join("webview2").join(number.to_string());
    std::fs::remove_dir_all(&own).is_ok() || !own.exists()
}

/// `<data_dir>/webview2` 空了才刪得掉。
pub(crate) fn remove_empty(data_dir: &Path) {
    let _ = std::fs::remove_dir(data_dir.join("webview2"));
}
