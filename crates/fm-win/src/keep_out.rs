//! AI 不能寫進去的地方：就算在允許的資料夾底下也不行。使用者自己的操作與讀取不受影響。
//!
//! - 目前使用者與所有使用者的「啟動」資料夾
//! - `%LOCALAPPDATA%\Programs`
//! - 檔案總管程式所在的資料夾
//! - 這次在用的設定資料夾（[`protect`] 登記）
//!
//! 兩邊都先換成解析後的真正位置（接合點、連結、短檔名都算）再比；還不存在的部分接在
//! 存在的那一層後面。解不出來的一律當成不能寫。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartup, FOLDERID_LocalAppData, FOLDERID_Startup, KF_FLAG_DONT_VERIFY,
    SHGetKnownFolderPath,
};
use windows::core::GUID;

use crate::path;
use crate::remote::guard;

static MORE: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// 這個行程在用的設定資料夾也不給寫。
pub fn protect(folder: &Path) {
    let mut more = MORE.write().unwrap_or_else(PoisonError::into_inner);
    if !more.iter().any(|known| known == folder) {
        more.push(folder.to_path_buf());
    }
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
    seen: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
}

impl Default for KeepOut {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepOut {
    pub fn new() -> Self {
        let mut roots: Vec<PathBuf> = [
            known(FOLDERID_Startup),
            known(FOLDERID_CommonStartup),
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
            seen: RefCell::default(),
        };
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

    /// AI 不能在這個位置留下東西。
    pub fn blocks(&self, target: &Path) -> bool {
        let Some(real) = path::absolute(target).and_then(|p| self.real(&p.plain())) else {
            return true;
        };
        self.roots
            .iter()
            .any(|root| guard::looks_within(&real, root))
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
