//! 磁碟用量。另開執行緒問，卡住的磁碟不影響別的工作。

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use fm_core::api::{DiskSpace, FmError, Reply};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::core::PCWSTR;

use crate::reply;

pub(crate) fn start(root: PathBuf) -> Reply<DiskSpace> {
    reply::on_own_thread(move || query(root))
}

fn query(root: PathBuf) -> Result<DiskSpace, FmError> {
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: wide 以 0 結尾且在呼叫期間有效；輸出指向本地變數。先關掉「磁碟機裡沒有磁片」的
    // 系統對話框（只影響本執行緒）。
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .map_err(|error| crate::error::from_windows(&error))?;
    Ok(DiskSpace { total, free })
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Diagnostics::Debug::{GetThreadErrorMode, SEM_FAILCRITICALERRORS};

    /// 空光碟機、空讀卡機不可以讓系統跳「磁碟機裡沒有磁片」。
    #[test]
    fn a_query_never_lets_windows_ask_for_a_disk() {
        std::thread::spawn(|| {
            super::query(std::env::temp_dir()).unwrap();
            // SAFETY: 只讀目前執行緒的錯誤模式。
            let mode = unsafe { GetThreadErrorMode() };
            assert_ne!(mode & SEM_FAILCRITICALERRORS.0, 0, "錯誤模式 {mode:#x}");
        })
        .join()
        .unwrap();
    }
}
