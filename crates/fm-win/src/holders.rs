//! 誰占用這個檔案：Restart Manager 只查詢。
//! 這裡不呼叫、也不可以呼叫任何會關閉或重啟別的程式的函式。

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::shell::{CANCELLED, Holder};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, MAX_PATH, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::core::{PCWSTR, PWSTR};

use crate::shell::PendingPath;
use crate::{error, path};

pub(crate) fn start(pending: PendingPath) -> Reply<Vec<Holder>> {
    let (reply, receiver) = async_channel::bounded(1);
    let worker = reply.clone();
    let spawned = std::thread::Builder::new()
        .name("fm-holders".into())
        .spawn(move || {
            let result = who(pending.path(), || worker.is_closed());
            drop(pending);
            let _ = worker.try_send(result);
        });
    if let Err(error) = spawned {
        let _ = reply.try_send(Err(error::from_io(&error)));
    }
    receiver
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: RmStartSession 成功給的代號，只結束一次。
        let _ = unsafe { RmEndSession(self.0) };
    }
}

fn check(status: WIN32_ERROR) -> Result<(), FmError> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(error::from_code(status.0))
    }
}

pub(crate) fn too_long(path: &Path) -> bool {
    path.as_os_str().encode_wide().count() >= MAX_PATH as usize
}

/// 8.3 短檔名的一般寫法；那個磁碟沒有短檔名就還是長的。
fn short_name(verbatim: &Path) -> Option<PathBuf> {
    let long = path::wide(verbatim);
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: long 以 0 結尾；buffer 的長度一併給了。
    let length = unsafe { GetShortPathNameW(PCWSTR(long.as_ptr()), Some(&mut buffer)) } as usize;
    let short = buffer.get(..length).filter(|s| !s.is_empty())?;
    let text = String::from_utf16(short).ok()?;
    Some(match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    })
}

/// 空清單代表沒有程式占用；任何一步失敗都回錯誤，不可以當成「沒有」。
pub(crate) fn who(file: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<Holder>, FmError> {
    let check_cancelled = || {
        if cancelled() {
            Err(error::from_code(CANCELLED))
        } else {
            Ok(())
        }
    };
    check_cancelled()?;
    let unsupported = |text: &str| error::new(ErrorKind::Unsupported, text);
    let absolute =
        path::absolute(file).ok_or_else(|| unsupported(fm_core::t!(win::unsupported_path)))?;
    // 不存在的檔 Restart Manager 會回「沒有人」。
    let found = std::fs::metadata(absolute.verbatim()).map_err(|e| error::from_io(&e))?;
    if found.is_dir() {
        return Err(unsupported(fm_core::t!(win::holders::folder)));
    }
    let mut plain = absolute.plain();
    if too_long(&plain) {
        // Restart Manager 只吃 260 字元以內的寫法（`\\?\` 也不行），只能靠短檔名。
        plain = short_name(&absolute.verbatim())
            .filter(|short| !too_long(short))
            .ok_or_else(|| unsupported(fm_core::t!(win::holders::path_too_long)))?;
    }
    let name = path::wide(plain);

    let mut handle = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    check_cancelled()?;
    // SAFETY: key 的長度符合文件要求；handle 接收工作階段代號。
    check(unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) })?;
    let session = Session(handle);
    let files = [PCWSTR(name.as_ptr())];
    check_cancelled()?;
    // SAFETY: name 以 0 結尾且活到呼叫結束。
    check(unsafe { RmRegisterResources(session.0, Some(&files), None, None) })?;

    let mut list: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..5 {
        check_cancelled()?;
        let mut needed = 0u32;
        let mut count = list.len() as u32;
        let mut reasons = 0u32;
        let buffer = (!list.is_empty()).then_some(list.as_mut_ptr());
        // SAFETY: count 是 list 的容量。
        let status = unsafe { RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons) };
        if status == ERROR_MORE_DATA {
            list = vec![RM_PROCESS_INFO::default(); needed as usize + 4];
            continue;
        }
        check(status)?;
        list.truncate(count as usize);
        return Ok(list
            .iter()
            .map(|info| Holder {
                pid: info.Process.dwProcessId,
                created: (u64::from(info.Process.ProcessStartTime.dwHighDateTime) << 32)
                    | u64::from(info.Process.ProcessStartTime.dwLowDateTime),
                name: path::from_wide(&info.strAppName)
                    .to_string_lossy()
                    .into_owned(),
            })
            .collect());
    }
    Err(error::new(
        ErrorKind::Other,
        fm_core::t!(win::holders::unsettled),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_queries_stop_before_file_or_restart_manager_calls() {
        let result = who(Path::new(""), || true);
        assert_eq!(result.unwrap_err().code, Some(CANCELLED));
    }
}
