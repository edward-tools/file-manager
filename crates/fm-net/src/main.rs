//! `fm-net.exe --state-dir <資料夾>`：沒有視窗，用標準輸入輸出跟檔案總管講話。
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
    fm_win::system_dlls_only();
    fm_core::i18n::set_from_args();
    let code = match state_dir() {
        Some(folder) => fm_net::serve(folder),
        None => 2,
    };
    std::process::exit(code);
}
