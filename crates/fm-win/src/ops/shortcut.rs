//! 建立捷徑：內容在記憶體裡做好，再用「只建新檔」寫出去，不可能蓋掉既有的檔。

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IPersistStream, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

use crate::path::{self, wide};
use crate::{error, holders, shell};

const EXTENSION: &str = "lnk";

/// 「名稱 - 捷徑.lnk」「名稱 - 捷徑 (2).lnk」……
fn link_name(target: &OsStr, folder: bool, number: u32) -> OsString {
    let path = Path::new(target);
    let stem = if folder {
        target
    } else {
        path.file_stem().unwrap_or(target)
    };
    let mut name = stem.to_os_string();
    name.push(fm_core::t!(win::shortcut::suffix));
    if number > 1 {
        name.push(format!(" ({number})"));
    }
    name.push(".");
    name.push(EXTENSION);
    name
}

fn contents(target: &Path, folder: bool) -> Result<Vec<u8>, FmError> {
    let failed = |e: windows::core::Error| error::from_windows(&e);
    let name = wide(target);
    // SAFETY: STA 執行緒上的 COM 物件；字串都以 0 結尾且活到呼叫結束。
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(failed)?;
        if holders::too_long(target) {
            // `SetPath` 只收 260 字元；改給 Shell 的項目清單，它也不收就說清楚。
            let list = shell::id_list(target).map_err(|_| too_long())?;
            link.SetIDList(list.0).map_err(|_| too_long())?;
        } else {
            link.SetPath(PCWSTR(name.as_ptr())).map_err(failed)?;
        }
        if !folder && let Some(parent) = target.parent().filter(|p| !holders::too_long(p)) {
            let parent = wide(parent);
            link.SetWorkingDirectory(PCWSTR(parent.as_ptr()))
                .map_err(failed)?;
        }
        let stream = CreateStreamOnHGlobal(Default::default(), true).map_err(failed)?;
        let persist: IPersistStream = link.cast().map_err(failed)?;
        persist.Save(&stream, true).map_err(failed)?;
        stream.Seek(0, STREAM_SEEK_SET, None).map_err(failed)?;
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0u32;
            stream
                .Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut read),
                )
                .ok()
                .map_err(failed)?;
            if read == 0 {
                return Ok(bytes);
            }
            bytes.extend_from_slice(&chunk[..read as usize]);
        }
    }
}

fn too_long() -> FmError {
    error::new(
        ErrorKind::Unsupported,
        fm_core::t!(win::shortcut::path_too_long),
    )
}

fn create(item: &Path) -> Result<PathBuf, FmError> {
    let target = shell::plain(item)?;
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::shortcut::drive),
        ));
    };
    let folder = target.is_dir();
    let bytes = contents(&target, folder)?;
    for number in 1..1000 {
        let file = parent.join(link_name(name, folder, number));
        let long = path::absolute(&file).map_or_else(|| file.clone(), |a| a.verbatim());
        match OpenOptions::new().write(true).create_new(true).open(long) {
            Ok(mut out) => {
                out.write_all(&bytes).map_err(|e| error::from_io(&e))?;
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(error::from_io(&e)),
        }
    }
    Err(error::new(
        ErrorKind::Exists,
        fm_core::t!(win::shortcut::too_many),
    ))
}

/// 一個失敗就停，前面建好的留著。
pub(crate) fn create_shortcuts(items: &[PathBuf]) -> Result<Vec<PathBuf>, FmError> {
    items.iter().map(|item| create(item)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 超過 260 字元的目標：建得出來就要真的指到它。
    #[test]
    fn a_long_target_is_recorded_whole() {
        use windows::Win32::System::Com::{IPersistFile, STGM_READ};
        use windows::Win32::UI::Shell::{SHGetNameFromIDList, SIGDN_DESKTOPABSOLUTEPARSING};

        let _com = crate::com::init_sta();
        let mut folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"..\..\target\testdata\shortcut")
            .join(std::process::id().to_string());
        folder = std::path::absolute(folder).unwrap();
        for _ in 0..3 {
            folder.push("很長的資料夾名稱".repeat(12));
        }
        let verbatim = |p: &Path| PathBuf::from(format!(r"\\?\{}", p.display()));
        std::fs::create_dir_all(verbatim(&folder)).unwrap();
        let file = folder.join("檔案.txt");
        std::fs::write(verbatim(&file), b"x").unwrap();
        let made = create(&file).unwrap();
        let name = wide(verbatim(&made));
        let target = wide(&made);
        // SAFETY: STA 執行緒上的 COM 物件；字串以 0 結尾，回傳的字串與清單各放掉一次。
        let recorded = unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            // 讀捷徑本身也可能超過 260 字元。
            persist
                .Load(PCWSTR(name.as_ptr()), STGM_READ)
                .or_else(|_| persist.Load(PCWSTR(target.as_ptr()), STGM_READ))
                .unwrap();
            let list = link.GetIDList().unwrap();
            let text = SHGetNameFromIDList(list, SIGDN_DESKTOPABSOLUTEPARSING).unwrap();
            let out = path::from_wide(text.as_wide())
                .to_string_lossy()
                .into_owned();
            windows::Win32::System::Com::CoTaskMemFree(Some(text.0.cast_const().cast()));
            windows::Win32::UI::Shell::ILFree(Some(list));
            out
        };
        // Shell 對長路徑記成 `\\?\` 寫法，指的是同一個檔。
        assert_eq!(recorded.trim_start_matches(r"\\?\"), file.to_string_lossy());
        // 很長的路徑留在原地不好清。
        std::fs::remove_dir_all(verbatim(folder.ancestors().nth(3).unwrap())).unwrap();
    }

    #[test]
    fn link_names() {
        assert_eq!(link_name("報告.txt".as_ref(), false, 1), "報告 - 捷徑.lnk");
        assert_eq!(link_name("v1.2".as_ref(), true, 2), "v1.2 - 捷徑 (2).lnk");
        assert_eq!(
            link_name(".gitignore".as_ref(), false, 1),
            ".gitignore - 捷徑.lnk"
        );
    }
}
