//! 遠端「編輯」用的副本：放在設定資料夾的 `edit` 底下，只給目前使用者。
//!
//! 一份一個資料夾：`<行程>-<序號>\edit.json` 與 `…\f\<檔名>`。紀錄一份一個檔，
//! 兩個 FM 同時開著也不會互相蓋掉。只刪自己建的東西。

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::edit::{Edit, Edits, Stamp};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{PCWSTR, PWSTR};

use super::shell::{self, Control, Verb};
use crate::path::wide;

const RECORD: &str = "edit.json";

#[derive(Serialize, Deserialize)]
struct Record {
    /// 正在管它的 FM。
    owner: u32,
    edit: Edit,
}

pub struct EditFolder {
    root: PathBuf,
    next: AtomicU32,
}

impl EditFolder {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            root: config_dir.join("edit"),
            next: AtomicU32::new(0),
        }
    }

    /// `file` 是這裡面的副本時，回它那一份的資料夾。
    fn own(&self, file: &Path) -> Option<PathBuf> {
        let copies = file.parent()?;
        let one = copies.parent()?;
        (one.parent()? == self.root && copies.file_name()? == "f").then(|| one.to_path_buf())
    }

    fn clear(&self, one: &Path) {
        let _ = fs::remove_file(one.join(RECORD));
        // 編輯器留下別的檔就留著整個資料夾。
        let _ = fs::remove_dir(one.join("f"));
        let _ = fs::remove_dir(one);
    }
}

/// 建一個只有目前使用者開得了的資料夾（裡面的東西跟著繼承）。
fn create_private(folder: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    let sid =
        fm_ai::wire::current_sid().map_err(|_| io::Error::other(fm_core::t!(win_ai::no_user)))?;
    let sddl = wide(format!("D:P(A;OICI;FA;;;{sid})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: sddl 以 0 結尾；descriptor 是可寫的變數。
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(io::Error::other)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let name = wide(folder);
    // SAFETY: name 以 0 結尾；attributes 與 descriptor 在呼叫期間有效。
    let made = unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&attributes)) };
    // SAFETY: descriptor 由轉換函式配置，只放一次。
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    made.map_err(io::Error::other)
}

/// 那個行程還開著，而且跟自己是同一支程式。
fn running_fm(pid: u32) -> bool {
    // SAFETY: 只查詢；控制代碼用完就關。
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let mut name = [0u16; 1024];
    let mut length = name.len() as u32;
    // SAFETY: name 與 length 是可寫的緩衝區。
    let asked = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        )
    };
    // SAFETY: 上面開的。
    let _ = unsafe { CloseHandle(process) };
    let theirs = PathBuf::from(String::from_utf16_lossy(&name[..length as usize]));
    asked.is_ok()
        && theirs.file_name()
            == std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(Path::file_name)
}

struct Quiet(std::sync::atomic::AtomicBool);

impl Control for Quiet {
    fn cancelled(&self) -> &std::sync::atomic::AtomicBool {
        &self.0
    }
    fn progress(&self, _: u64, _: u64) {}
    fn current(&self, _: &Path) {}
}

impl Edits for EditFolder {
    fn folder(&self) -> io::Result<PathBuf> {
        create_private(&self.root)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let folder = self
            .root
            .join(format!("{}-{now}-{number}", std::process::id()))
            .join("f");
        fs::create_dir_all(&folder)?;
        Ok(folder)
    }

    fn save(&self, edit: &Edit) -> io::Result<()> {
        let one = self
            .own(&edit.local)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let record = Record {
            owner: std::process::id(),
            edit: edit.clone(),
        };
        fs::write(one.join(RECORD), serde_json::to_vec(&record)?)
    }

    fn load(&self) -> Vec<Edit> {
        let Ok(folders) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for one in folders.flatten() {
            let Some(record) = fs::read(one.path().join(RECORD))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
            else {
                continue;
            };
            if record.owner != std::process::id() && running_fm(record.owner) {
                continue;
            }
            // 紀錄指到別的地方（資料夾被搬過、被改過）的不碰。
            if self.own(&record.edit.local) == Some(one.path()) {
                let _ = self.save(&record.edit);
                found.push(record.edit);
            }
        }
        found
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        let meta = fs::symlink_metadata(file).ok().filter(|m| m.is_file())?;
        let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Stamp {
            size: meta.len(),
            modified: u64::try_from(modified.as_nanos()).ok()?,
        })
    }

    fn forget(&self, file: &Path) {
        if let Some(one) = self.own(file) {
            let _ = fs::remove_file(file);
            self.clear(&one);
        }
    }

    fn drop_copy(&self, file: &Path) {
        if self.own(file).is_some() {
            let _ = fs::remove_file(file);
        }
    }

    fn discard(&self, file: &Path) -> io::Result<()> {
        let one = self
            .own(file)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let file = file.to_path_buf();
        let done = std::thread::spawn({
            let file = file.clone();
            move || {
                let _com = crate::com::init_sta();
                let control = std::rc::Rc::new(Quiet(Default::default()));
                shell::perform(Verb::Recycle, &file, control, &|| Ok(()))
                    .is_ok_and(|report| report.error.is_none() && !report.cancelled)
            }
        })
        .join()
        .unwrap_or(false);
        if !done || file.exists() {
            return Err(io::Error::other(fm_core::t!(win::ops::not_touched)));
        }
        self.clear(&one);
        Ok(())
    }

    fn keep(&self, file: &Path, into: &Path) -> io::Result<PathBuf> {
        let name = file
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let stem = Path::new(name)
            .file_stem()
            .unwrap_or(name)
            .to_string_lossy();
        let extension = Path::new(name)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let mut source = File::open(file)?;
        for number in 1..1000 {
            let target = match number {
                1 => into.join(name),
                _ => into.join(format!("{stem} ({number}){extension}")),
            };
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
            {
                Ok(mut out) => {
                    io::copy(&mut source, &mut out)?;
                    return Ok(target);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox() -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"..\..\target\testdata")
            .join(format!("edit-{}", std::process::id()));
        std::path::absolute(dir).unwrap()
    }

    #[test]
    fn copies_are_private_survive_reload_and_only_own_files_are_touched() {
        let root = sandbox();
        let store = EditFolder::new(&root);
        let local = store.folder().unwrap().join("筆記.txt");
        fs::write(&local, "first").unwrap();
        let edit = Edit {
            site: "s".into(),
            site_name: "伺服器".into(),
            remote: fm_core::net::RemotePath::parse("/home/筆記.txt").unwrap(),
            local: local.clone(),
            remote_size: Some(5),
            remote_modified: None,
            synced: store.stamp(&local).unwrap(),
        };
        store.save(&edit).unwrap();
        // 另一次啟動讀得回來；紀錄裡沒有密碼欄位。
        assert_eq!(EditFolder::new(&root).load(), std::slice::from_ref(&edit));
        let record = fs::read_to_string(local.parent().unwrap().parent().unwrap().join(RECORD));
        assert!(!record.unwrap().to_lowercase().contains("password"));
        // 只有目前使用者：DACL 不繼承、只有一條。
        let listed = std::process::Command::new("icacls")
            .arg(root.join("edit"))
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert_eq!(listed.matches(":(").count(), 1, "{listed}");

        let elsewhere = root.join("keep");
        fs::create_dir_all(&elsewhere).unwrap();
        let first = store.keep(&local, &elsewhere).unwrap();
        let second = store.keep(&local, &elsewhere).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&second).unwrap(), "first");
        // 不是自己的副本：不動。
        store.forget(&first);
        store.drop_copy(&first);
        assert!(first.is_file());

        store.drop_copy(&local);
        assert!(store.stamp(&local).is_none());
        assert_eq!(store.load().len(), 1);
        store.forget(&local);
        assert!(store.load().is_empty());
        for file in [first, second] {
            fs::remove_file(file).unwrap();
        }
        let _ = fs::remove_dir(elsewhere);
        let _ = fs::remove_dir(root.join("edit"));
        let _ = fs::remove_dir(root);
    }
}
