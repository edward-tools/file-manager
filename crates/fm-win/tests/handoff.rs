//! `--select` 的轉送：用自己開的隱藏視窗當接收端，識別字是這支測試專用的。
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fm_win::{forward, identity, listen, select_target};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SendMessageW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
};
use windows::core::w;

#[test]
fn only_full_paths_are_accepted() {
    for good in [r"C:\a", r"C:\", r"\\nas\share\a b", r"D:\中 文\a&b%c%.txt"] {
        assert_eq!(select_target(Path::new(good)), Some(good.into()), "{good}");
    }
    assert_eq!(select_target(Path::new(r"\\?\C:\a")), Some(r"C:\a".into()));
    assert_eq!(
        select_target(Path::new(r"\\?\UNC\nas\share\a")),
        Some(r"\\nas\share\a".into())
    );
    let long = format!(r"C:\{}", "很長\\".repeat(200));
    assert!(select_target(Path::new(&long)).is_some());
    for bad in [
        "",
        "a.txt",
        r"C:a",
        r"\a",
        r"\\.\pipe\x",
        r"\\.\C:",
        r"\\?\Volume{0}\a",
        "C:\\a\nb",
        "--new-window",
        "https://example.com/",
    ] {
        assert_eq!(select_target(Path::new(bad)), None, "{bad}");
    }
}

/// 另一條執行緒上的視窗：掛上接收端、跑訊息迴圈，收到的送回來。
fn window(id: String) -> (mpsc::Receiver<PathBuf>, mpsc::Sender<()>, isize) {
    let (ready, is_ready) = mpsc::channel();
    let (found, received) = mpsc::channel();
    let (close, closed) = mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: 系統內建的視窗類別，不顯示。
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let listener = listen(window.0 as isize, &id).unwrap();
        ready.send(window.0 as isize).unwrap();
        let start = Instant::now();
        while closed.try_recv().is_err() && start.elapsed() < Duration::from_secs(30) {
            let mut message = MSG::default();
            // SAFETY: message 可寫。
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: 剛取出的訊息。
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            while let Ok(path) = listener.requests.try_recv() {
                let _ = found.send(path);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // SAFETY: 自己建的視窗。
        unsafe { DestroyWindow(window) }.unwrap();
    });
    let handle = is_ready.recv_timeout(Duration::from_secs(10)).unwrap();
    (received, close, handle)
}

#[test]
fn a_request_goes_to_the_window_used_last() {
    let unique = std::env::temp_dir().join(format!("fm-handoff-test-{}", std::process::id()));
    let id = identity(&unique);
    let path = Path::new(r"C:\demo\中 文 & %TEMP%\a b.txt");
    // 還沒有視窗：自己開。
    assert!(!forward(&id, path, true));

    let (first, close_first, _) = window(id.clone());
    std::thread::sleep(Duration::from_millis(50));
    let (second, close_second, _) = window(id.clone());
    assert!(forward(&id, path, true));
    assert_eq!(
        second.recv_timeout(Duration::from_secs(5)).unwrap(),
        path.to_path_buf()
    );
    assert!(first.try_recv().is_err());
    // 別的設定資料夾收不到。
    assert!(!forward(&identity(&unique.join("other")), path, true));
    // 不是完整路徑的不送。
    assert!(!forward(&id, Path::new("a.txt"), true));

    // 後開的關掉之後回到前一個。
    close_second.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(forward(&id, path, true));
    assert_eq!(
        first.recv_timeout(Duration::from_secs(5)).unwrap(),
        path.to_path_buf()
    );
    close_first.send(()).unwrap();
}

#[test]
fn anything_else_is_thrown_away() {
    let unique = std::env::temp_dir().join(format!("fm-handoff-bad-{}", std::process::id()));
    let (received, close, window) = window(identity(&unique));
    let send = |kind: usize, bytes: &[u8]| {
        let data = COPYDATASTRUCT {
            dwData: kind,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr().cast_mut().cast(),
        };
        // SAFETY: data 與 bytes 在呼叫期間有效。
        unsafe {
            SendMessageW(
                HWND(window as *mut _),
                WM_COPYDATA,
                Some(WPARAM(0)),
                Some(LPARAM((&raw const data) as isize)),
            )
        }
        .0
    };
    let text = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let good = text(r"C:\a");
    assert_eq!(send(1, &good), 0);
    assert_eq!(send(0x464D_0001, &good[..good.len() - 1]), 0);
    assert_eq!(send(0x464D_0001, &text("notepad.exe")), 0);
    assert_eq!(send(0x464D_0001, &text("C:\\a\0b")), 0);
    assert_eq!(send(0x464D_0001, &[]), 0);
    assert_eq!(send(0x464D_0001, &good), 1);
    assert_eq!(
        received.recv_timeout(Duration::from_secs(5)).unwrap(),
        PathBuf::from(r"C:\a")
    );
    assert!(received.try_recv().is_err());
    close.send(()).unwrap();
}
