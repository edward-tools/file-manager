//! 找工作管理員 TM、叫它選好一個程式。
//! 只列舉行程、讀版本資訊、啟動它；不動任何檔案與別的行程。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;

use fm_ai::wire;
use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::PCWSTR;

use crate::{error, path};

const PROGRAM: &str = "tm.exe";
/// 安裝版的資料夾（跟 TM 的 `mkmsi` 一樣）。
const FOLDER: &str = "TaskManagerTm";
// i18n-ok: 比對 TM 版本資訊裡的產品名稱，不是畫面上的字。
const PRODUCT: &str = "工作管理員 TM";
const OLDEST: (u16, u16, u16) = (1, 3, 0);

/// 先看正在執行的，再看安裝版；版本資訊不對的當沒有。
pub(crate) fn task_manager() -> Option<PathBuf> {
    let installed = std::env::var_os("LOCALAPPDATA").map(|local| {
        PathBuf::from(local)
            .join("Programs")
            .join(FOLDER)
            .join(PROGRAM)
    });
    // 正在執行的沒有合的才讀安裝位置。
    usable(running(PROGRAM)).or_else(|| usable(installed))
}

/// 第一個版本合用的。
pub fn usable(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|file| accepted(file))
}

fn accepted(file: &Path) -> bool {
    version_of(file).is_some_and(|(product, version)| product == PRODUCT && version >= OLDEST)
}

/// 版本資訊裡的產品名稱與檔案版本。
fn version_of(file: &Path) -> Option<(String, (u16, u16, u16))> {
    let name = path::wide(file);
    // SAFETY: name 以 0 結尾。
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut block = vec![0u8; size as usize];
    // SAFETY: block 的大小照傳。
    unsafe { GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, block.as_mut_ptr().cast()) }
        .ok()?;
    let fixed = query(&block, r"\")?;
    if fixed.1 < size_of::<VS_FIXEDFILEINFO>() as u32 {
        return None;
    }
    // SAFETY: 上面確認過長度；指標在 block 裡。
    let fixed = unsafe { std::ptr::read_unaligned(fixed.0.cast::<VS_FIXEDFILEINFO>()) };
    let version = (
        (fixed.dwFileVersionMS >> 16) as u16,
        fixed.dwFileVersionMS as u16,
        (fixed.dwFileVersionLS >> 16) as u16,
    );
    let language = query(&block, r"\VarFileInfo\Translation")?;
    if language.1 < 4 {
        return None;
    }
    // SAFETY: 至少 4 位元組：語言與字碼頁各一個 u16。
    let [lang, page] = unsafe { std::ptr::read_unaligned(language.0.cast::<[u16; 2]>()) };
    let (text, length) = query(
        &block,
        &format!(r"\StringFileInfo\{lang:04x}{page:04x}\ProductName"),
    )?;
    // SAFETY: 字串值的長度以字元計，指標在 block 裡。
    let text = unsafe { std::slice::from_raw_parts(text.cast::<u16>(), length as usize) };
    let product = String::from_utf16_lossy(text);
    Some((product.trim_end_matches('\0').to_owned(), version))
}

fn query(block: &[u8], key: &str) -> Option<(*const c_void, u32)> {
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let mut value = std::ptr::null_mut();
    let mut length = 0;
    // SAFETY: block 是 GetFileVersionInfoW 填的；key 以 0 結尾。
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(key.as_ptr()),
            &mut value,
            &mut length,
        )
    };
    (found.as_bool() && !value.is_null()).then_some((value.cast_const(), length))
}

/// 同一個使用者、同一個登入工作階段裡叫這個名字的行程的程式檔。
pub fn running(name: &str) -> Vec<PathBuf> {
    let Ok(mine) = wire::current_sid() else {
        return Vec::new();
    };
    // SAFETY: 沒有指標參數。
    let session = session_of(unsafe { GetCurrentProcessId() });
    let mut ids = vec![0u32; 4096];
    let size = loop {
        let mut used = 0;
        let bytes = size_of_val(ids.as_slice()) as u32;
        // SAFETY: ids 的大小照傳。
        if unsafe { EnumProcesses(ids.as_mut_ptr(), bytes, &mut used) }.is_err() {
            return Vec::new();
        }
        if used < bytes {
            break used as usize / size_of::<u32>();
        }
        ids.resize(ids.len() * 2, 0);
    };
    ids[..size]
        .iter()
        .filter_map(|&id| {
            let file = wire::process_path(id).ok()?;
            (file
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
                && session_of(id) == session
                && wire::process_sid(id).is_ok_and(|sid| sid == mine))
            .then_some(file)
        })
        .collect()
}

fn session_of(process: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: session 可寫。
    unsafe { ProcessIdToSessionId(process, &mut session) }
        .ok()
        .map(|()| session)
}

/// `tm.exe --select-process <pid> <建立時間>`：參數一個一個傳。
pub(crate) fn select_process(tm: &Path, pid: u32, created: u64) -> Result<(), FmError> {
    // 找到之後檔案可能換掉了：啟動前再核對一次。
    if !accepted(tm) {
        return Err(error::new(
            ErrorKind::NotFound,
            fm_core::t!(app_tools::holders::no_task_manager),
        ));
    }
    let child = Command::new(tm)
        .arg("--select-process")
        .arg(pid.to_string())
        .arg(created.to_string())
        .spawn()
        .map_err(|e| error::from_io(&e))?;
    // 讓它（或它轉交的那個）能到最前面。
    // SAFETY: 只傳行程編號。
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_no_longer_the_task_manager_is_not_started() {
        let root = std::env::var_os("SystemRoot").unwrap();
        let other = PathBuf::from(root).join(r"System32\whoami.exe");
        let failed = select_process(&other, 1, 1).unwrap_err();
        assert_eq!(failed.kind, ErrorKind::NotFound);
    }
}
