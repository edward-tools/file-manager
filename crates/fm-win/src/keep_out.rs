//! AI 不能寫進去的地方：就算在允許的資料夾底下也不行。使用者自己的操作與讀取不受影響。
//!
//! - 目前使用者與所有使用者的「啟動」資料夾（這一類可以問使用者，按了允許那一件工作才能寫）
//! - `%LOCALAPPDATA%\Programs`
//! - 檔案總管程式所在的資料夾
//! - 這次在用的設定資料夾（[`protect`] 登記）
//!
//! 兩邊都先換成解析後的真正位置（接合點、連結、短檔名都算）再比；還不存在的部分接在
//! 存在的那一層後面。解不出來的一律當成不能寫。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartup, FOLDERID_LocalAppData, FOLDERID_Startup, KF_FLAG_DONT_VERIFY,
    SHGetKnownFolderPath,
};
use windows::core::GUID;

use fm_core::ai_job::StartupPlace;

use crate::path;
use crate::remote::guard;

static MORE: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());
/// 測試用的假「啟動」資料夾：（位置、所有使用者）。
static MORE_STARTUP: RwLock<Vec<(PathBuf, bool)>> = RwLock::new(Vec::new());

/// 一個位置的待遇。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Free,
    /// 「啟動」資料夾：要使用者同意。
    Startup {
        all_users: bool,
    },
    Refused,
}

/// 這個行程在用的設定資料夾也不給寫。
pub fn protect(folder: &Path) {
    let mut more = MORE.write().unwrap_or_else(PoisonError::into_inner);
    if !more.iter().any(|known| known == folder) {
        more.push(folder.to_path_buf());
    }
}

/// 再把一個資料夾當成「啟動」資料夾（測試用假的那一個）。只會多擋，不會放寬。
pub fn protect_startup(folder: &Path, all_users: bool) {
    let mut more = MORE_STARTUP.write().unwrap_or_else(PoisonError::into_inner);
    more.push((folder.to_path_buf(), all_users));
}

/// 同名時自動取的「名稱 (2).副檔名」原本叫什麼（`lower` 是小寫）。
fn unnumbered(lower: &str) -> Option<String> {
    let close = lower.rfind(')')?;
    let (head, extension) = (&lower[..close], &lower[close + 1..]);
    let (stem, digits) = head.rsplit_once(" (")?;
    let number = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
    (number && (extension.is_empty() || extension.starts_with('.')))
        .then(|| format!("{stem}{extension}"))
}

fn known(id: GUID) -> Option<PathBuf> {
    // SAFETY: 成功時回傳的字串以 0 結尾，讀完用 CoTaskMemFree 釋放。
    unsafe {
        let text = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let found = String::from_utf16_lossy(text.as_wide());
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0 as *const _));
        Some(PathBuf::from(found))
    }
}

/// 一件工作用一份：查過的資料夾記著，不重複開。
pub struct KeepOut {
    roots: Vec<PathBuf>,
    /// 「啟動」資料夾：（真正位置、所有使用者）。
    startup: Vec<(PathBuf, bool)>,
    /// 這一件工作使用者允許的。
    grant: Vec<(PathBuf, HashSet<String>)>,
    seen: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
}

impl Default for KeepOut {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepOut {
    pub fn new() -> Self {
        let mut startup: Vec<(PathBuf, bool)> = [
            known(FOLDERID_Startup).map(|folder| (folder, false)),
            known(FOLDERID_CommonStartup).map(|folder| (folder, true)),
        ]
        .into_iter()
        .flatten()
        .collect();
        startup.extend(
            MORE_STARTUP
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .cloned(),
        );
        let mut roots: Vec<PathBuf> = [
            known(FOLDERID_LocalAppData).map(|local| local.join("Programs")),
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        ]
        .into_iter()
        .flatten()
        .collect();
        roots.extend(
            MORE.read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .cloned(),
        );
        let mut made = Self {
            roots: Vec::new(),
            startup: Vec::new(),
            grant: Vec::new(),
            seen: RefCell::default(),
        };
        made.startup = startup
            .into_iter()
            .map(|(root, all)| (made.real(&root).unwrap_or(root), all))
            .collect();
        made.roots = roots
            .into_iter()
            .map(|root| made.real(&root).unwrap_or(root))
            .collect();
        made
    }

    fn real(&self, path: &Path) -> Option<PathBuf> {
        if let Some(found) = self.seen.borrow().get(path) {
            return found.clone();
        }
        let found = match guard::resolve(path) {
            Some(real) => Some(real.path),
            None => match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => self.real(parent).map(|p| p.join(name)),
                _ => None,
            },
        };
        self.seen
            .borrow_mut()
            .insert(path.to_path_buf(), found.clone());
        found
    }

    /// 帶著使用者這一次允許的地方。
    pub fn allowing(mut self, grant: &[StartupPlace]) -> Self {
        let lower = |names: &[String]| names.iter().map(|n| n.to_lowercase()).collect();
        self.grant = grant
            .iter()
            .map(|place| (place.folder.clone(), lower(&place.names)))
            .collect();
        self
    }

    /// AI 不能在這個位置留下東西（「啟動」資料夾裡沒有被允許的也算）。
    pub fn blocks(&self, target: &Path) -> bool {
        let Some(real) = path::absolute(target).and_then(|p| self.real(&p.plain())) else {
            return true;
        };
        match self.of(&real) {
            Place::Free => false,
            Place::Refused => true,
            Place::Startup { .. } => !self.granted(&real),
        }
    }

    pub fn place(&self, target: &Path) -> Place {
        match path::absolute(target).and_then(|p| self.real(&p.plain())) {
            Some(real) => self.of(&real),
            None => Place::Refused,
        }
    }

    fn of(&self, real: &Path) -> Place {
        if self
            .roots
            .iter()
            .any(|root| guard::looks_within(real, root))
        {
            return Place::Refused;
        }
        self.startup
            .iter()
            .find(|(root, _)| guard::looks_within(real, root))
            .map_or(Place::Free, |&(_, all_users)| Place::Startup { all_users })
    }

    /// 是允許的那個資料夾本身，或裡面視窗上列出的那些名稱（含底下的）。
    fn granted(&self, real: &Path) -> bool {
        self.grant.iter().any(|(folder, names)| {
            if !guard::looks_within(real, folder) {
                return false;
            }
            match real.components().nth(folder.components().count()) {
                None => true,
                Some(first) => {
                    let first = first.as_os_str().to_string_lossy().to_lowercase();
                    names.contains(&first)
                        || unnumbered(&first).is_some_and(|name| names.contains(&name))
                }
            }
        })
    }

    /// 這個位置裡面裝著 AI 不能寫的地方：搬走或改名它等於動到那裡。
    pub fn holds(&self, folder: &Path) -> bool {
        let Some(real) = path::absolute(folder).and_then(|p| self.real(&p.plain())) else {
            return true;
        };
        self.roots
            .iter()
            .chain(self.startup.iter().map(|(root, _)| root))
            .any(|root| guard::looks_within(root, &real))
    }
}

/// 只查一個位置。
pub fn blocks(target: &Path) -> bool {
    KeepOut::new().blocks(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    /// 只查不寫：真正的啟動資料夾、程式安裝位置與程式自己的資料夾都擋。
    #[test]
    fn the_real_places_are_blocked() {
        let keep = KeepOut::new();
        for root in [
            known(FOLDERID_Startup).unwrap(),
            known(FOLDERID_CommonStartup).unwrap(),
            known(FOLDERID_LocalAppData).unwrap().join("Programs"),
        ] {
            assert!(keep.blocks(&root), "{}", root.display());
            assert!(
                keep.blocks(&root.join(r"還沒有\a.bat")),
                "{}",
                root.display()
            );
            let upper = PathBuf::from(root.to_string_lossy().to_uppercase());
            assert!(keep.blocks(&upper.join("a.bat")));
        }
        let exe = std::env::current_exe().unwrap();
        assert!(keep.blocks(&exe.with_file_name("a.dll")));
        assert!(!keep.blocks(&known(FOLDERID_LocalAppData).unwrap().join("Temp")));
    }

    #[test]
    fn links_short_names_and_new_subfolders_lead_to_the_same_place() {
        let root = std::env::temp_dir().join(format!("fm-keep-out-{}", std::process::id()));
        let (guarded, open) = (root.join("Guarded Settings Folder"), root.join("open"));
        for folder in [&guarded, &open] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let link = open.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&guarded)
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(made.status.success());
        assert!(!blocks(&guarded.join("a.txt")), "還沒登記");
        protect(&guarded);
        let keep = KeepOut::new();
        assert!(keep.blocks(&guarded));
        assert!(keep.blocks(&guarded.join(r"new\deeper\a.txt")));
        assert!(keep.blocks(&link.join("a.txt")), "接合點");
        assert!(keep.blocks(&open.join(r"..\Guarded Settings Folder\a.txt")));
        // 磁碟沒開短檔名時這個名稱不存在，也就寫不到那裡。
        let short = root.join("GUARDE~1");
        if short.exists() {
            assert!(keep.blocks(&short.join("a.txt")), "短檔名");
        }
        assert!(!keep.blocks(&open.join("a.txt")));
        assert!(!keep.blocks(&root.join("Guarded Settings Folder 2")));
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn only_the_shown_names_are_let_into_a_startup_folder() {
        let root = std::env::temp_dir().join(format!("fm-keep-startup-{}", std::process::id()));
        let start = root.join("start");
        std::fs::create_dir_all(&start).unwrap();
        protect_startup(&start, true);
        let keep = KeepOut::new();
        assert_eq!(
            keep.place(&start.join("a.bat")),
            Place::Startup { all_users: true }
        );
        assert_eq!(keep.place(&root.join("a.bat")), Place::Free);
        assert!(keep.blocks(&start.join("a.bat")), "沒允許");
        assert!(keep.holds(&root), "裝著它的資料夾不能搬");
        let real = guard::resolve(&start).unwrap().path;
        let keep = KeepOut::new().allowing(&[StartupPlace {
            folder: real,
            names: vec!["a.bat".into(), "tool".into()],
            all_users: true,
        }]);
        for allowed in [
            "a.bat",
            "A.BAT",
            "a (2).bat",
            r"tool\deep\x.exe",
            "tool (3)",
        ] {
            assert!(!keep.blocks(&start.join(allowed)), "{allowed}");
        }
        for refused in ["b.bat", "a (x).bat", "a.bat.exe", r"other\a.bat"] {
            assert!(keep.blocks(&start.join(refused)), "{refused}");
        }
        // 一律不准的那幾處，給了許可也不行。
        let programs = known(FOLDERID_LocalAppData).unwrap().join("Programs");
        let keep = KeepOut::new().allowing(&[StartupPlace {
            folder: programs.clone(),
            names: vec!["x.exe".into()],
            all_users: false,
        }]);
        assert_eq!(keep.place(&programs.join("x.exe")), Place::Refused);
        assert!(keep.blocks(&programs.join("x.exe")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
