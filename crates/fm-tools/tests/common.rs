#![allow(dead_code)]
//! 測試樣本：都在系統暫存資料夾裡自己產生、結束時刪掉。

use std::path::{Path, PathBuf};

use fm_core::tools::ToolProgress;

pub struct Temp(pub PathBuf);

impl Temp {
    /// 資料夾名稱帶中文、空白與 `&` `'` `;`。
    pub fn new(tag: &str) -> Temp {
        let path = std::env::temp_dir().join(format!(
            "fm-tools-{tag}-{} 中文 & '引號';",
            fm_archive::staging::token()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(fm_archive::long_path(path.parent().unwrap())).unwrap();
        std::fs::write(fm_archive::long_path(&path), bytes).unwrap();
        path
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(fm_archive::long_path(&path)).unwrap();
        path
    }

    /// 超過 260 字元的相對資料夾。
    pub fn deep(&self) -> String {
        let part = "很長的資料夾名稱".repeat(5);
        let deep = format!("{part}\\{part}\\{part}\\{part}\\{part}\\{part}\\{part}");
        assert!(self.path(&deep).as_os_str().len() > 280);
        deep
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(fm_archive::long_path(&self.0));
    }
}

pub fn read(path: &Path) -> Vec<u8> {
    std::fs::read(fm_archive::long_path(path)).unwrap()
}

pub fn go() -> impl FnMut(&ToolProgress) -> bool {
    |_| true
}

pub fn stop() -> impl FnMut(&ToolProgress) -> bool {
    |_| false
}

/// 獨占開著：別人讀不了。
pub fn lock(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

/// 測試自己的檔案：拿掉讀取權限，丟掉時還原。
pub struct Denied(PathBuf);

impl Denied {
    pub fn new(path: &Path) -> Denied {
        icacls(path, &["/deny", &format!("{}:(RD)", user())]);
        Denied(path.to_path_buf())
    }
}

impl Drop for Denied {
    fn drop(&mut self) {
        icacls(&self.0, &["/remove:d", &user()]);
    }
}

fn user() -> String {
    std::env::var("USERNAME").unwrap()
}

fn icacls(path: &Path, args: &[&str]) {
    let ok = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "icacls {args:?} 失敗");
}

/// 固定但不重複的內容。
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

pub fn set_time(path: &Path, seconds: u64) {
    std::fs::File::options()
        .write(true)
        .open(fm_archive::long_path(path))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
        .unwrap();
}
