//! 正式的執行檔帶 `--archive-worker` 就是解壓工作行程。

use std::path::PathBuf;
use std::process::Command;

use fm_core::archive::{Archives, NameEncoding};
use fm_win::WindowsArchives;

#[test]
fn fm_exe_lists_an_archive_as_a_worker() {
    let folder = std::env::temp_dir().join(format!("fm-test-worker-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("檔案.txt"), "內容").unwrap();
    // 不用 tar.exe 做樣本：英文版 Windows 上它不收中文檔名。
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Compress-Archive -LiteralPath '檔案.txt' -DestinationPath 'x.zip'",
        ])
        .env_remove("PSModulePath")
        .current_dir(&folder)
        .status()
        .unwrap();
    assert!(status.success());

    let listing = WindowsArchives::with_worker(PathBuf::from(env!("CARGO_BIN_EXE_fm")))
        .list(&folder.join("x.zip"), Vec::new(), NameEncoding::Auto, false)
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].path, "檔案.txt");
    // 只刪自己剛建的兩個檔與資料夾。
    for name in ["x.zip", "檔案.txt"] {
        std::fs::remove_file(folder.join(name)).unwrap();
    }
    std::fs::remove_dir(&folder).unwrap();
}
