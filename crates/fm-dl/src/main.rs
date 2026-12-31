//! `fm-dl.exe --state-dir <資料夾>`：沒有視窗，用標準輸入輸出跟檔案總管講話。
#![windows_subsystem = "windows"]

use std::path::PathBuf;

fn state_dir() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    (args.next()? == "--state-dir")
        .then(|| args.next().map(PathBuf::from))
        .flatten()
        .filter(|p| p.is_absolute())
}

fn main() {
    #[cfg(windows)]
    system_dlls_only();
    fm_core::i18n::set_from_args();
    let code = match state_dir() {
        Some(folder) => fm_dl::serve(folder),
        None => 2,
    };
    std::process::exit(code);
}

/// 程式旁邊放的同名 DLL 不可以被載入：之後用名稱載入的只從 System32 找（同 `fm_win::system_dlls_only`，
/// 這個程式不依賴 `fm-win`）。
#[cfg(windows)]
fn system_dlls_only() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
    };
    // SAFETY: 只改這個行程的搜尋順序。
    let _ = unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
    };
}
