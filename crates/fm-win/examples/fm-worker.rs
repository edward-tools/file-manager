//! 測試用：跟 `fm.exe --archive-worker` 一樣的工作行程。

fn main() {
    std::process::exit(fm_win::run_archive_worker());
}
