//! AI 動作紀錄：設定資料夾裡一行一筆 JSON，超過上限丟最舊的（做法同 TM 1.1.5）。
//!
//! 只有固定的欄位：時間、工具、對象、結果、有沒有經過使用者確認。錯誤訊息、密碼、
//! 金鑰路徑、檔案內容、網址的查詢字串都不寫。

use std::io::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "ai-log.jsonl";
pub const MAX_BYTES: u64 = 1024 * 1024;

static WRITING: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// 本機時間 `2026-12-31 13:45:00`。
    pub time: String,
    pub tool: String,
    /// 本機路徑、`帳號@主機:埠`，下載網址是 `主機/檔名`。
    pub target: String,
    /// `done`、`partial`、`failed`、`cancelled`、`refused`。
    pub result: String,
    /// 使用者在檔案總管的確認視窗按過確定。
    pub confirmed: bool,
    /// 要寫進「啟動」資料夾、問過使用者（`confirmed` 是允許或沒有）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub startup: bool,
}

/// 別的檔案總管也在寫、裁切、清除時排隊（旁邊的 `.lock` 檔，放掉控制代碼就解開）。
/// 等兩秒還拿不到就照做：寧可漏一行，不讓使用者的動作失敗。
fn lock(file: &Path) -> Option<std::fs::File> {
    let held = std::fs::OpenOptions::new()
        .read(true)
        .truncate(false)
        .write(true)
        .create(true)
        .open(file.with_extension("jsonl.lock"))
        .ok()?;
    for _ in 0..200 {
        if held.try_lock().is_ok() {
            return Some(held);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    None
}

/// 加一行；超過上限就丟掉最舊的幾行。
pub fn append(file: &Path, line: &str) -> std::io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let _others = lock(file);
    let mut handle = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    writeln!(handle, "{line}")?;
    let size = handle.metadata()?.len();
    drop(handle);
    if size <= MAX_BYTES {
        return Ok(());
    }
    trim(file, size)
}

/// 留下大約九成，免得滿了之後每寫一行都重寫一次。
fn trim(file: &Path, size: u64) -> std::io::Result<()> {
    let bytes = std::fs::read(file)?;
    let over = size.saturating_sub(MAX_BYTES * 9 / 10) as usize;
    let from = bytes
        .get(over..)
        .and_then(|rest| rest.iter().position(|&b| b == b'\n'))
        .map_or(bytes.len(), |at| over + at + 1);
    let temporary = file.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    std::fs::write(&temporary, &bytes[from..])?;
    std::fs::rename(&temporary, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// 清掉紀錄；本來就沒有也算成功。
pub fn clear(file: &Path) -> std::io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let _others = lock(file);
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// 下載網址只留主機與檔名：帳號、查詢字串、中間的路徑都不要。
pub fn url_target(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit('@').next().unwrap_or("");
    match path.rsplit('/').next().filter(|name| !name.is_empty()) {
        Some(name) => format!("{host}/{name}"),
        None => host.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_lines_under_the_cap() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata")
            .join(format!("ai-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join(FILE_NAME);
        let filler = "x".repeat(1000);
        for n in 0..1200 {
            append(&file, &format!("{n} {filler}")).unwrap();
        }
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.len() as u64 <= MAX_BYTES);
        assert!(
            text.lines().next().unwrap().ends_with(&filler),
            "整行整行丟"
        );
        assert!(text.lines().last().unwrap().starts_with("1199 "));
        assert!(!text.starts_with("0 "), "最舊的丟掉");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_url_keeps_only_host_and_file_name() {
        for (url, expected) in [
            (
                "https://example.com/a/b/setup.exe?token=SECRET#frag",
                "example.com/setup.exe",
            ),
            (
                "http://me:pw@example.com:8080/x.zip",
                "example.com:8080/x.zip",
            ),
            ("https://example.com/?q=SECRET", "example.com"),
            ("https://example.com?q=SECRET", "example.com"),
        ] {
            assert_eq!(url_target(url), expected);
        }
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[test]
    fn a_held_lock_delays_but_never_fails_the_write() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata")
            .join(format!("ai-log-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE_NAME);
        let held = lock(&file).unwrap();
        assert!(lock(&file).is_none(), "別人拿著時拿不到");
        append(&file, "one").unwrap();
        clear(&file).unwrap();
        append(&file, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "two");
        drop(held);
        assert!(lock(&file).is_some());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
