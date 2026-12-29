//! 預覽太久要停下來，而且工作行程真的要結束。這支測試的執行檔自己當那個
//! 「卡住的工作行程」。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{Backend, DocumentRequest};
use fm_win::WindowsBackend;

const PID_FILE: &str = "FM_TEST_STUCK_PID";

fn running(pid: &str) -> bool {
    let filter = format!("PID eq {pid}");
    let found = Command::new("tasklist")
        .args(["/FI", &filter, "/NH"])
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&found.stdout)
        .split_whitespace()
        .any(|word| word == pid)
}

fn main() {
    if std::env::args().any(|a| a == "--preview-worker") {
        let file = std::env::var_os(PID_FILE).expect("測試沒給檔名");
        std::fs::write(file, std::process::id().to_string()).unwrap();
        thread::sleep(Duration::from_secs(120));
        return;
    }
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("preview-timeout");
    std::fs::create_dir_all(&folder).unwrap();
    let pid_file = folder.join("pid");
    let _ = std::fs::remove_file(&pid_file);
    // SAFETY: 這時只有這一條執行緒。
    unsafe { std::env::set_var(PID_FILE, &pid_file) };
    let file: PathBuf = folder.join("慢.pdf");
    std::fs::write(&file, b"%PDF-1.4").unwrap();

    let backend = WindowsBackend::new().preview_program(std::env::current_exe().unwrap());
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    let started = Instant::now();
    let result = backend.document(&file, request).recv_blocking().unwrap();
    let message = result.expect_err("卡住的工作行程不可能有結果").message;
    assert!(message.contains("超過 10 秒"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(20));
    let pid = std::fs::read_to_string(&pid_file).expect("工作行程沒有啟動");
    let waiting = Instant::now();
    while running(&pid) {
        assert!(waiting.elapsed() < Duration::from_secs(5), "工作行程還在");
        thread::sleep(Duration::from_millis(100));
    }
    println!("preview_timeout ... ok");
}
