//! 本機那一側：暫存檔、不覆蓋的改名、取代前把舊檔丟進資源回收筒。

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::ops::{FileOps, ItemResult, OpEvent, Plan, Request, Target};
use fm_core::rename_many::name_problem;
use fm_win::WindowsFileOps;
use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
use windows::core::PCWSTR;

/// Windows 一個名稱最長這麼多 UTF-16 單位。
const LONGEST: usize = 255;

/// 本機舊檔的去處。測試用假的。
pub trait Recycler: Send + Sync {
    /// 能不能丟；能的話回傳要先讓使用者知道的事。
    fn check(&self, path: &Path) -> Result<Vec<String>, String>;
    fn recycle(&self, path: &Path) -> Result<(), String>;
}

/// 用檔案總管本身丟東西的那一套（含「進不了回收筒就不丟」的把關）。
pub struct WindowsBin(WindowsFileOps);

impl WindowsBin {
    pub fn new(state_dir: &Path) -> Self {
        // 自己一份操作紀錄，不跟主程式搶。
        Self(WindowsFileOps::new(state_dir.join("net")))
    }

    fn plan(&self, path: &Path) -> Result<Plan, String> {
        let request = Request::Recycle {
            items: vec![Target {
                path: path.to_path_buf(),
                id: None,
            }],
        };
        let plan = self
            .0
            .prepare(request)
            .recv_blocking()
            .map_err(|_| fm_core::t!(net::bin_check_silent).to_owned())?
            .map_err(|e| e.message)?;
        match plan.blocked.first() {
            Some(blocked) => Err(blocked.error.message.clone()),
            None => Ok(plan),
        }
    }
}

impl Recycler for WindowsBin {
    fn check(&self, path: &Path) -> Result<Vec<String>, String> {
        self.plan(path).map(|plan| plan.warnings)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        let job = self.0.start(self.plan(path)?, Vec::new());
        while let Ok(event) = job.events.recv_blocking() {
            if let OpEvent::Finished(outcome) = event {
                return match outcome.items.into_iter().next().map(|i| i.result) {
                    Some(ItemResult::Done { .. }) => Ok(()),
                    Some(ItemResult::Failed(e)) => Err(e.message),
                    Some(ItemResult::Uncertain(message)) => Err(message),
                    _ => Err(fm_core::t!(net::not_recycled).to_owned()),
                };
            }
        }
        Err(fm_core::t!(net::recycle_silent).to_owned())
    }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    // 超過傳統長度上限的要用 `\\?\` 寫法。
    let full = std::path::absolute(path)?;
    let text: Vec<u16> = full.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc: Vec<u16> = r"\\".encode_utf16().collect();
    let mut out = if text.len() < 248 || text.starts_with(&prefix) {
        text
    } else if text.starts_with(&unc) {
        r"\\?\UNC\"
            .encode_utf16()
            .chain(text[2..].iter().copied())
            .collect()
    } else {
        prefix.into_iter().chain(text).collect()
    };
    out.push(0);
    Ok(out)
}

/// 改名；目的地已經有東西就失敗，絕不覆蓋。
pub fn rename_keeping(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: 兩個字串以 0 結尾且在呼叫期間有效；沒有給取代旗標。
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

pub fn seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

pub fn time_of(seconds: i64) -> Option<SystemTime> {
    u64::try_from(seconds)
        .ok()
        .map(|s| UNIX_EPOCH + Duration::from_secs(s))
}

/// 本機 IO 錯誤的白話說明。
pub fn explain(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(112 | 39) => fm_core::t!(net::local_disk_full).to_owned(),
        Some(5) => fm_core::t!(net::local_denied).to_owned(),
        Some(32 | 33) => fm_core::t!(net::local_in_use).to_owned(),
        Some(2 | 3) => fm_core::t!(net::local_not_found).to_owned(),
        Some(80 | 183) => fm_core::t!(net::local_exists).to_owned(),
        _ => fm_core::t!(net::local_io_failed(&error)),
    }
}

/// 把遠端的名稱改成 Windows 放得下的：不能用的字換成 `_`、結尾的空格與句點去掉、
/// 保留名稱前面加 `_`、太長就截短（留副檔名）。結果一定只是一層名稱。
pub fn windows_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out.truncate(out.trim_end_matches([' ', '.']).len());
    if out.trim().is_empty() {
        out = "_".into();
    }
    if out.encode_utf16().count() > LONGEST {
        let at = out
            .rfind('.')
            .filter(|&at| out[at..].encode_utf16().count() < 32)
            .unwrap_or(out.len());
        let (stem, extension) = out.split_at(at);
        let mut left = LONGEST - extension.encode_utf16().count();
        let kept: String = stem
            .chars()
            .take_while(|c| {
                let fits = c.len_utf16() <= left;
                left = left.saturating_sub(c.len_utf16());
                fits
            })
            .collect();
        out = format!("{kept}{extension}");
        out.truncate(out.trim_end_matches([' ', '.']).len());
    }
    // 剩下的問題只可能是保留名稱。
    if name_problem(OsStr::new(&out)).is_some() {
        out.insert(0, '_');
    }
    out
}

/// 暫存檔名 `名稱.<短雜湊>.fmpart`；名稱太長就截掉一些。本機與遠端共用。
pub fn part_name(name: &str, tag: &str) -> String {
    let mut end = name.len().min(230);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}.{tag}.fmpart", &name[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_names_become_single_windows_names() {
        for (from, to) in [
            ("a:b", "a_b"),
            (r"..\..\evil", ".._.._evil"),
            (r"C:\x", "C__x"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("end. . ", "end"),
            ("...", "_"),
            ("  ", "_"),
            ("中文 檔.txt", "中文 檔.txt"),
            ("a<>|?*\"", "a______"),
        ] {
            assert_eq!(windows_name(from), to, "{from}");
        }
        let long = windows_name(&format!("{}.txt", "長".repeat(300)));
        assert_eq!(long.encode_utf16().count(), 255);
        assert!(long.ends_with(".txt"));
        for name in [
            long,
            windows_name(&"x".repeat(400)),
            windows_name("COM1 .a:"),
        ] {
            assert_eq!(name_problem(OsStr::new(&name)), None, "{name}");
        }
    }
}
