//! 這台電腦畫不了網頁時說得出原因。
//! 這支只有一個測試：要先設環境變數，讓工作行程找不到 WebView2。

mod preview_samples;

use std::path::{Path, PathBuf};

use fm_core::api::{Backend, DocumentRequest, no_web_view};
use fm_win::WindowsBackend;
use preview_samples as samples;

#[test]
fn without_web_view_the_reason_is_said() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("preview-no-webview");
    std::fs::create_dir_all(&folder).unwrap();
    // SAFETY: 這個執行檔只有這一個測試，這時候還沒有別的執行緒。
    unsafe {
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", folder.join("沒有"));
    }
    samples::write_html(&folder, "網頁.html", samples::html("utf-8", "").as_bytes());
    let backend = WindowsBackend::new()
        .preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")))
        .preview_data(Some(folder.clone()));
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    let reply = backend.document(&folder.join("網頁.html"), request);
    let failure = reply.recv_blocking().unwrap().unwrap_err();
    assert_eq!(failure.message, no_web_view());
}
