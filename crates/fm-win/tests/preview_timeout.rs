//! 預覽的工作行程卡住時，10 秒後停掉並說明原因。

use std::time::Instant;

use fm_core::api::{Backend, DocumentRequest};
use fm_win::WindowsBackend;

/// 範例程式跟測試一起建，在某一層上面的 `examples/`。
fn example(name: &str) -> std::path::PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .map(|folder| folder.join("examples").join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("沒有 {name}：{}", test.display()))
}

/// 檔案總管更新了、舊視窗還開著：工作行程回的狀態認不得。
#[test]
fn a_newer_worker_asks_to_reopen() {
    let backend = WindowsBackend::new().preview_program(example("fm-newer.exe"));
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("較新.pdf");
    std::fs::write(&file, b"%PDF-1.7").unwrap();
    let reply = backend.document(&file, request);
    let failure = reply.recv_blocking().expect("一定要有回覆").unwrap_err();
    assert_eq!(failure.message, fm_core::stale());
}

#[test]
fn a_worker_that_hangs_is_stopped_after_ten_seconds() {
    let backend = WindowsBackend::new().preview_program(example("fm-hang.exe"));
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    // 主程式先讀檔才交給工作行程，所以要有真的檔案。
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("卡住.pdf");
    std::fs::write(&file, b"%PDF-1.7").unwrap();
    let started = Instant::now();
    let reply = backend.document(&file, request);
    let failure = reply.recv_blocking().expect("一定要有回覆").unwrap_err();
    assert!(
        failure.message.contains("超過 10 秒"),
        "{}",
        failure.message
    );
    let spent = started.elapsed().as_secs();
    assert!((10..15).contains(&spent), "{spent}");
}
