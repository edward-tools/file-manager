//! 遠端檔案直接編輯：暫存副本與它的紀錄。寫檔、刪檔都由後端做。
//!
//! 紀錄裡只有連線代號、路徑、大小與時間，沒有密碼。

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::net::RemotePath;

/// 本機檔案當下的樣子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    /// 1970 起的奈秒。
    pub modified: u64,
}

/// 一份下載來編輯的副本。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub site: String,
    /// 提醒時給使用者看的連線名稱。
    pub site_name: String,
    pub remote: RemotePath,
    pub local: PathBuf,
    /// 下載（或上一次上傳）時遠端那份的大小與時間。
    pub remote_size: Option<u64>,
    pub remote_modified: Option<i64>,
    /// 本機跟遠端一樣時的樣子；不一樣就是改過、還沒上傳。
    pub synced: Stamp,
}

/// 暫存副本放哪裡、怎麼留、怎麼清。
pub trait Edits: Send + Sync + 'static {
    /// 開一個只給目前使用者的空資料夾。
    fn folder(&self) -> io::Result<PathBuf>;
    fn save(&self, edit: &Edit) -> io::Result<()>;
    /// 之前留下的（別的 FM 正在用的不算）。
    fn load(&self) -> Vec<Edit>;
    /// 檔案不在時是 `None`。
    fn stamp(&self, file: &Path) -> Option<Stamp>;
    /// 剛下載好的副本在伺服器上的大小與時間（秒），也就是下載前問到的那一份：
    /// 下載會把副本的時間設成遠端的時間。
    fn downloaded(&self, file: &Path) -> Option<(u64, i64)> {
        let stamp = self.stamp(file)?;
        Some((stamp.size, (stamp.modified / 1_000_000_000) as i64))
    }
    /// 副本與紀錄都清掉。
    fn forget(&self, file: &Path);
    /// 只刪副本（沒改過的，關程式時）；紀錄留著，之後又存檔的話下次還認得。
    fn drop_copy(&self, file: &Path);
    /// 副本丟進資源回收筒，紀錄清掉。
    fn discard(&self, file: &Path) -> io::Result<()>;
    /// 另存一份到 `into`，不覆蓋；回新檔案。
    fn keep(&self, file: &Path, into: &Path) -> io::Result<PathBuf>;
}

/// 「編輯」要怎麼開。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenWith {
    /// 用預設程式。
    Default,
    /// 文字腳本：只用記事本，不會被執行。
    Notepad,
}

/// 程式類的不提供編輯。
const PROGRAMS: &[&str] = &[
    "exe",
    "com",
    "scr",
    "pif",
    "msi",
    "msp",
    "mst",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "dll",
    "sys",
    "cpl",
    "ocx",
    "drv",
    "lnk",
    "url",
    "jar",
    "msc",
    "appref-ms",
    "application",
    "gadget",
    "scf",
    "settingcontent-ms",
    "diagcab",
    "chm",
    "hlp",
    "library-ms",
    "search-ms",
];

/// 雙擊會執行（或匯入）的文字檔。
const SCRIPTS: &[&str] = &[
    "bat", "cmd", "ps1", "psm1", "psd1", "ps1xml", "vbs", "vbe", "js", "jse", "wsf", "wsh", "ws",
    "hta", "reg", "inf", "py", "pyw", "rb", "pl", "sh", "ahk", "au3",
];

/// `None`：這種檔不能用「編輯」開。
pub fn open_with(name: &str) -> Option<OpenWith> {
    // Windows 會丟掉結尾的點與空白。
    let name = name.trim_end_matches(['.', ' ']);
    let Some((_, extension)) = name.rsplit_once('.') else {
        return Some(OpenWith::Notepad);
    };
    let extension = extension.to_ascii_lowercase();
    if PROGRAMS.contains(&extension.as_str()) {
        None
    } else if SCRIPTS.contains(&extension.as_str()) {
        Some(OpenWith::Notepad)
    } else {
        Some(OpenWith::Default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_not_offered_and_scripts_only_open_in_notepad() {
        for name in ["a.EXE", "b.lnk", "c.msi", "d.exe. ", "e.url", "f.jar"] {
            assert_eq!(open_with(name), None, "{name}");
        }
        for name in ["a.bat", "b.PS1", "c.vbs", "d.reg", "e.py", "沒有副檔名"] {
            assert_eq!(open_with(name), Some(OpenWith::Notepad), "{name}");
        }
        for name in ["a.txt", "b.docx", "c.conf", "d.exe.txt"] {
            assert_eq!(open_with(name), Some(OpenWith::Default), "{name}");
        }
    }
}
