//! 白名單。要求裡的文字一律先換成真正的位置（跟著連結走到底、短檔名換長檔名、`..` 消掉）
//! 再以資料夾為單位比對；通過之後只用換出來的那個路徑。看不懂、查不到的一律不給。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW};

use crate::ops::{identity, names};
use crate::path::{self, from_wide};

/// 只讀屬性。
const READ_ATTRIBUTES: u32 = 0x80;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_NO_RECALL: u32 = 0x0010_0000;
/// 只准別人讀寫，不准改名、刪除。
const SHARE_KEEP: u32 = 0x1 | 0x2;

/// 存在的位置。
#[derive(Debug)]
pub(crate) struct Real {
    /// 一般寫法的真正路徑。
    pub path: PathBuf,
    pub folder: bool,
}

/// 只收 `X:\…` 與 `\\伺服器\共用\…`（含 `\\?\` 寫法）。回傳消掉 `..` 之後的一般寫法。
pub(super) fn acceptable(text: &str) -> Option<PathBuf> {
    let text = text.replace('/', "\\");
    let text = match text.strip_prefix(r"\\?\") {
        Some(rest) => match rest.get(..4) {
            Some(head) if head.eq_ignore_ascii_case("UNC\\") => format!(r"\\{}", &rest[4..]),
            _ if drive_rooted(rest) => rest.to_string(),
            _ => return None,
        },
        None => text,
    };
    let below = match text.strip_prefix(r"\\") {
        Some(share) => {
            let mut parts = share.splitn(3, '\\');
            let server = parts.next().filter(|p| !matches!(*p, "" | "." | "?"))?;
            let name = parts.next().filter(|p| !matches!(*p, "" | "." | ".."))?;
            if !clean(server) || !clean(name) {
                return None;
            }
            parts.next().unwrap_or("")
        }
        None if drive_rooted(&text) => &text[3..],
        None => return None,
    };
    if !below.split('\\').all(clean) {
        return None;
    }
    Some(path::absolute(Path::new(&text))?.plain())
}

/// `X:\` 開頭；`X:abc` 這種相對於磁碟目前資料夾的不收。
fn drive_rooted(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == br":\"
}

/// 資料流（`:`）、萬用字元、控制字元、結尾的空白與點（一般程式會自動拿掉）都不收。
fn clean(part: &str) -> bool {
    if matches!(part, "" | "." | "..") {
        return true;
    }
    !part.contains([':', '*', '?', '"', '<', '>', '|'])
        && !part.chars().any(char::is_control)
        && !part.ends_with([' ', '.'])
}

/// 開起來問系統它真正在哪。問不到就當不存在，絕不退回用原本的文字。
pub(crate) fn resolve(path: &Path) -> Option<Real> {
    let file = OpenOptions::new()
        .access_mode(READ_ATTRIBUTES)
        .share_mode(identity::SHARE_ALL)
        .custom_flags(BACKUP_SEMANTICS | OPEN_NO_RECALL)
        .open(identity::verbatim(path).ok()?)
        .ok()?;
    let folder = identity::stamp_handle(&file).ok()?.folder;
    Some(Real {
        path: final_path(&file)?,
        folder,
    })
}

/// 開著的東西現在真正在哪（一般寫法）。
fn final_path(file: &File) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: handle 由 file 持有；buffer 長度由切片帶入。
    let length = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut buffer,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let real = PathBuf::from(from_wide(&buffer[..length]));
    Some(path::absolute(&real)?.plain())
}

/// 開著它直到做完。`real` 是 [`resolve`] 給的位置；檢查完到現在之間被換成別的東西
/// （連結、接合點）回 `None`。拿著的期間它和上面每一層資料夾都改不了名、刪不掉，
/// 所以之後照路徑讀到的就是這一個。
pub(super) fn pin(real: &Path) -> io::Result<Option<File>> {
    let verbatim = identity::verbatim(real).map_err(|e| io::Error::other(e.message))?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_KEEP)
        .custom_flags(BACKUP_SEMANTICS)
        .open(verbatim)?;
    let same = final_path(&file).is_some_and(|now| within(&now, real) && within(real, &now));
    Ok(same.then_some(file))
}

/// `path` 是 `root` 或在它底下。以一層資料夾為單位。
/// 兩邊都是系統給的真正路徑時大小寫就是磁碟上的，逐字比；只有磁碟代號與伺服器名不分大小寫。
pub(super) fn within(path: &Path, root: &Path) -> bool {
    let mut inside = path.components();
    root.components().all(|wanted| {
        inside.next().is_some_and(|got| match (got, wanted) {
            (Component::Prefix(a), Component::Prefix(b)) => {
                names::same(a.as_os_str(), b.as_os_str())
            }
            (a, b) => a == b,
        })
    })
}

/// 還沒碰網路之前的粗篩：只看文字，不分大小寫。
pub(crate) fn looks_within(path: &Path, root: &Path) -> bool {
    let mut inside = path.components();
    root.components().all(|wanted| {
        inside
            .next()
            .is_some_and(|got| names::same(got.as_os_str(), wanted.as_os_str()))
    })
}

fn is_unc(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().starts_with(r"\\")
}

/// 一次要求用的白名單（每次都重新解析，資料夾換了指向也跟著變）。
pub(super) struct Allowed {
    /// 真正的位置。
    pub roots: Vec<PathBuf>,
    /// 設定裡寫的樣子。
    written: Vec<PathBuf>,
}

impl Allowed {
    pub(super) fn new(folders: &[PathBuf]) -> Self {
        let written: Vec<PathBuf> = folders
            .iter()
            .filter_map(|f| acceptable(f.to_str()?))
            .collect();
        let roots = written
            .iter()
            .filter_map(|f| resolve(f))
            .filter(|real| real.folder)
            .map(|real| real.path)
            .collect();
        Self { roots, written }
    }

    fn contains(&self, real: &Path) -> bool {
        self.roots.iter().any(|root| within(real, root))
    }

    /// 存在而且在範圍內才有。
    pub(super) fn check(&self, text: &str) -> Option<Real> {
        if self.roots.is_empty() {
            return None;
        }
        let path = acceptable(text)?;
        // 範圍外的網路路徑連開都不開：光是開就會把帳號資訊送給那台伺服器。
        let mut near = self.roots.iter().chain(&self.written);
        if is_unc(&path) && !near.any(|root| looks_within(&path, root)) {
            return None;
        }
        resolve(&path).filter(|real| self.contains(&real.path))
    }

    pub(super) fn folder(&self, text: &str) -> Option<PathBuf> {
        self.check(text)
            .filter(|real| real.folder)
            .map(|real| real.path)
    }

    /// 之前查過的真正位置現在是不是仍在範圍內（不再開檔）。
    pub(super) fn covers(&self, real: &Path) -> bool {
        self.contains(real)
    }

    /// 能不能說出這個項目的名字：所在資料夾在範圍內（是連結也只給名字），
    /// 或它本身就是範圍內的。
    pub(super) fn name_of(&self, text: &str) -> Option<PathBuf> {
        let path = acceptable(text)?;
        let parent = path.parent().and_then(|p| self.folder(p.to_str()?));
        match (parent, path.file_name()) {
            (Some(folder), Some(name)) => Some(folder.join(name)),
            _ => self.check(text).map(|real| real.path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Option<String> {
        acceptable(text).map(|p| p.to_string_lossy().into_owned())
    }

    #[test]
    fn what_is_accepted() {
        assert_eq!(plain(r"d:/a/b/..//c").as_deref(), Some(r"D:\a\c"));
        assert_eq!(plain(r"\\?\D:\a\..\b").as_deref(), Some(r"D:\b"));
        assert_eq!(
            plain(r"\\?\UNC\nas\share\x").as_deref(),
            Some(r"\\nas\share\x")
        );
        assert_eq!(plain("//nas/share").as_deref(), Some(r"\\nas\share"));
        for bad in [
            "",
            "a",
            r"a\b",
            r"\a",
            "D:",
            "D:a",
            r"\\.\C:\a",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\x",
            r"\\?\Volume{0}\a",
            r"\??\C:\a",
            r"\\nas",
            r"D:\a:stream",
            r"D:\a::$DATA",
            r"D:\a.",
            r"D:\a \b",
            r"D:\a\...",
            r"D:\a*",
            "D:\\a\0b",
        ] {
            assert_eq!(plain(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_checked_path_that_became_a_link_is_not_opened() {
        use std::os::windows::process::CommandExt;
        let root = std::env::temp_dir().join(format!("fm-pin-{}", std::process::id()));
        for folder in ["a", "outside"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("f.txt"), folder).unwrap();
        }
        let real = resolve(&root.join(r"a\f.txt")).unwrap().path;

        let held = pin(&real).unwrap().expect("沒換過的開得起來");
        let moved = root.join("moved");
        assert!(
            std::fs::rename(root.join("a"), &moved).is_err(),
            "拿著時換不掉上層"
        );
        drop(held);

        std::fs::rename(root.join("a"), &moved).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join("a"))
            .arg(root.join("outside"))
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(made.status.success());
        assert!(pin(&real).unwrap().is_none(), "指到別處的不給");
        std::fs::remove_dir(root.join("a")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn folders_are_compared_level_by_level() {
        let inside = |a: &str, b: &str| within(Path::new(a), Path::new(b));
        assert!(inside(r"D:\A\x", r"D:\A"));
        assert!(inside(r"D:\A", r"D:\A"));
        assert!(inside(r"D:\A", r"d:\"));
        assert!(!inside(r"D:\AB", r"D:\A"));
        assert!(!inside(r"D:\", r"D:\A"));
        assert!(!inside(r"C:\A", r"D:\A"));
        // 區分大小寫的資料夾裡，`a` 與 `A` 是兩個。
        assert!(!inside(r"D:\a", r"D:\A"));
        assert!(inside(r"\\NAS\Share\x", r"\\nas\share"));
    }
}
