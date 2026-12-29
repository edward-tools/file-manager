//! 路徑處理：長路徑形式、伺服器判斷。

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::WindowsProgramming::DRIVE_REMOTE;
use windows::core::{PCWSTR, PWSTR};

use crate::sched::Key;

const SEP: u16 = b'\\' as u16;

/// 以 0 結尾的 UTF-16。
pub(crate) fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// 讀到第一個 0 為止。
pub(crate) fn from_wide(buffer: &[u16]) -> OsString {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    OsString::from_wide(&buffer[..end])
}

/// 整理過的絕對路徑：反斜線、沒有 `.`／`..`、磁碟根目錄帶反斜線。
/// 結尾的空白與點原樣保留。
#[derive(Debug, PartialEq)]
pub(crate) enum Absolute {
    Drive {
        letter: u8,
        parts: Vec<Vec<u16>>,
    },
    Unc {
        server: Vec<u16>,
        parts: Vec<Vec<u16>>,
    },
    /// 本來就是 `\\?\Volume{…}` 之類的形式，原樣使用。
    Verbatim(Vec<u16>),
}

fn starts_with(text: &[u16], prefix: &str) -> bool {
    let mut units = prefix.encode_utf16();
    let length = units.clone().count();
    text.len() >= length
        && text[..length]
            .iter()
            .all(|&c| units.next().is_some_and(|p| upper(c) == upper(p)))
}

fn upper(c: u16) -> u16 {
    if (b'a' as u16..=b'z' as u16).contains(&c) {
        c - 32
    } else {
        c
    }
}

/// `keep` 是 `..` 不能越過的前幾段（UNC 的伺服器與共用）。
fn components(text: &[u16], keep: usize) -> Vec<Vec<u16>> {
    let dot = b'.' as u16;
    let mut parts: Vec<Vec<u16>> = Vec::new();
    for part in text.split(|&c| c == SEP) {
        match part {
            [] => {}
            [a] if *a == dot => {}
            [a, b] if *a == dot && *b == dot => {
                if parts.len() > keep {
                    parts.pop();
                }
            }
            _ => parts.push(part.to_vec()),
        }
    }
    parts
}

fn drive_letter(text: &[u16]) -> Option<u8> {
    match text {
        [letter, colon, ..] if *colon == b':' as u16 => u8::try_from(*letter)
            .ok()
            .filter(u8::is_ascii_alphabetic)
            .map(|l| l.to_ascii_uppercase()),
        _ => None,
    }
}

fn unc(text: &[u16]) -> Option<Absolute> {
    let mut parts = components(text, 2);
    if parts.is_empty() {
        return None;
    }
    let server = parts.remove(0);
    Some(Absolute::Unc { server, parts })
}

/// `None` 表示裝置路徑（`\\.\`）或空字串，不處理。
pub(crate) fn absolute(path: &Path) -> Option<Absolute> {
    let mut text: Vec<u16> = path.as_os_str().encode_wide().collect();
    if starts_with(&text, r"\\?\") {
        if starts_with(&text, r"\\?\UNC\") {
            return unc(&text[8..]);
        }
        return match drive_letter(&text[4..]) {
            Some(letter) => Some(Absolute::Drive {
                letter,
                parts: components(&text[6..], 0),
            }),
            None => Some(Absolute::Verbatim(text)),
        };
    }
    for c in &mut text {
        if *c == b'/' as u16 {
            *c = SEP;
        }
    }
    if text.is_empty() || starts_with(&text, r"\\.\") {
        return None;
    }
    if starts_with(&text, r"\\") {
        return unc(&text[2..]);
    }
    if let Some(letter) = drive_letter(&text) {
        return Some(Absolute::Drive {
            letter,
            parts: components(&text[2..], 0),
        });
    }
    // 相對路徑：接到目前資料夾。
    let current = std::env::current_dir().ok()?;
    let mut base: Vec<u16> = current.as_os_str().encode_wide().collect();
    if text.first() == Some(&SEP) {
        base.truncate(2);
    }
    base.push(SEP);
    base.extend_from_slice(&text);
    let joined = PathBuf::from(OsString::from_wide(&base));
    joined.is_absolute().then(|| absolute(&joined)).flatten()
}

impl Absolute {
    fn assemble(&self, drive_prefix: &str, unc_prefix: &str) -> PathBuf {
        let (mut out, parts): (Vec<u16>, &[Vec<u16>]) = match self {
            Absolute::Verbatim(text) => return PathBuf::from(OsString::from_wide(text)),
            Absolute::Drive { letter, parts } => {
                let head = format!("{drive_prefix}{}:\\", *letter as char);
                (head.encode_utf16().collect(), parts)
            }
            Absolute::Unc { server, parts } => {
                let mut head: Vec<u16> = unc_prefix.encode_utf16().collect();
                head.extend_from_slice(server);
                if !parts.is_empty() {
                    head.push(SEP);
                }
                (head, parts)
            }
        };
        out.extend_from_slice(&parts.join(&SEP));
        PathBuf::from(OsString::from_wide(&out))
    }

    /// 給檔案 API 用：`\\?\` 形式，支援長路徑，也不會吃掉結尾的空白與點。
    pub(crate) fn verbatim(&self) -> PathBuf {
        self.assemble(r"\\?\", r"\\?\UNC\")
    }

    /// 一般寫法，給畫面與 Shell API 用。
    pub(crate) fn plain(&self) -> PathBuf {
        self.assemble("", r"\\")
    }

    /// Shell 與一般程式會自動去掉名稱結尾的空白與點，可能指到另一個檔案。
    pub(crate) fn shell_would_rename(&self) -> bool {
        let parts = match self {
            Absolute::Drive { parts, .. } | Absolute::Unc { parts, .. } => parts,
            Absolute::Verbatim(_) => return false,
        };
        parts
            .iter()
            .any(|p| matches!(p.last(), Some(&c) if c == b' ' as u16 || c == b'.' as u16))
    }
}

/// 對應的網路磁碟指到哪裡（`\\伺服器\共用`）。只查本機的連線表，不碰網路。
pub(crate) fn mapped_target(letter: u8) -> Option<OsString> {
    let local = wide(format!("{}:", letter as char));
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: local 以 0 結尾；buffer 與 length 一致且在呼叫期間有效。
    let _ = unsafe {
        WNetGetConnectionW(
            PCWSTR(local.as_ptr()),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
    };
    // 斷線中但記住的磁碟會回錯誤碼，名稱照樣填好，所以看內容。
    let target = from_wide(&buffer);
    (!target.is_empty()).then_some(target)
}

pub(crate) fn drive_type(letter: u8) -> u32 {
    let root = wide(format!("{}:\\", letter as char));
    // SAFETY: root 以 0 結尾且在呼叫期間有效。
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
}

/// 這個路徑的工作要排在哪個佇列。不碰硬碟或網路。
pub(crate) fn server_key(path: &Path) -> Key {
    match absolute(path) {
        Some(Absolute::Unc { server, .. }) => Key::server(&OsString::from_wide(&server)),
        Some(Absolute::Drive { letter, .. }) if drive_type(letter) == DRIVE_REMOTE => {
            match mapped_target(letter)
                .map(PathBuf::from)
                .as_deref()
                .and_then(absolute)
            {
                Some(Absolute::Unc { server, .. }) => Key::server(&OsString::from_wide(&server)),
                _ => Key::server(OsStr::new(&format!("{}:", letter as char))),
            }
        }
        _ => Key::Local,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verbatim(text: &str) -> String {
        absolute(Path::new(text))
            .unwrap()
            .verbatim()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn verbatim_forms() {
        assert_eq!(verbatim(r"c:"), r"\\?\C:\");
        assert_eq!(verbatim(r"C:/a//b/./c/../d"), r"\\?\C:\a\b\d");
        assert_eq!(verbatim(r"C:\a. \b.."), r"\\?\C:\a. \b..");
        assert_eq!(verbatim(r"\\srv\share\x"), r"\\?\UNC\srv\share\x");
        assert_eq!(verbatim(r"\\?\UNC\srv\share"), r"\\?\UNC\srv\share");
        assert_eq!(verbatim(r"\\?\C:\x "), r"\\?\C:\x ");
        assert!(absolute(Path::new(r"\\.\PhysicalDrive0")).is_none());
    }

    #[test]
    fn dot_dot_stops_at_the_share_root() {
        assert_eq!(verbatim(r"\\NAS\A\..\B"), r"\\?\UNC\NAS\A\B");
        assert_eq!(verbatim(r"\\NAS\A\x\..\..\..\y"), r"\\?\UNC\NAS\A\y");
        assert_eq!(verbatim(r"\\?\UNC\NAS\A\.."), r"\\?\UNC\NAS\A");
        assert_eq!(verbatim(r"\\NAS\.."), r"\\?\UNC\NAS");
        assert_eq!(verbatim(r"C:\..\..\a"), r"\\?\C:\a");
    }

    #[test]
    fn server_names_ignore_case() {
        assert_eq!(
            server_key(Path::new(r"\\NAS\a")),
            server_key(Path::new(r"\\nas\b"))
        );
        assert_eq!(server_key(Path::new(r"C:\x")), Key::Local);
    }
}
