//! 開啟檔案：`ShellExecuteExW`，自己的 STA 執行緒。
//!
//! 用 PIDL 指定目標，不讓 Shell 自己猜副檔名；不加任何略過安全檢查或警告的旗標。

use std::path::PathBuf;

use fm_core::api::{ErrorKind, FmError, Reply};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILFree, SEE_MASK_IDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHParseDisplayName,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::path::{self, wide};
use crate::{error, reply, thumbnail};

pub(crate) fn start(file: PathBuf) -> Reply<()> {
    reply::on_own_thread(move || open(&file))
}

/// 一定用系統的記事本開：檔案只是它的參數，不會被當程式跑。
pub(crate) fn notepad(file: PathBuf) -> Reply<()> {
    reply::on_own_thread(move || {
        thumbnail::stat(&file)?;
        let mut system = [0u16; 260];
        // SAFETY: system 是可寫的緩衝區。
        let length = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
        let program =
            wide(PathBuf::from(String::from_utf16_lossy(&system[..length])).join("notepad.exe"));
        // Windows 檔名不能有引號。
        let argument = wide(format!("\"{}\"", file.display()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpFile: PCWSTR(program.as_ptr()),
            lpParameters: PCWSTR(argument.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: 字串以 0 結尾，活到呼叫返回。
        unsafe { ShellExecuteExW(&mut info) }.map_err(|e| error::from_windows(&e))
    })
}

struct IdList(*mut ITEMIDLIST);

impl Drop for IdList {
    fn drop(&mut self) {
        // SAFETY: SHParseDisplayName 配置的清單，只釋放一次。
        unsafe { ILFree(Some(self.0)) };
    }
}

fn open(file: &std::path::Path) -> Result<(), FmError> {
    let unsupported = |text: &str| error::new(ErrorKind::Unsupported, text);
    let absolute =
        path::absolute(file).ok_or_else(|| unsupported(fm_core::t!(win::unsupported_path)))?;
    // 先確認存在，不存在就不要讓 Shell 去猜別的名稱。
    thumbnail::stat(file)?;
    if absolute.shell_would_rename() {
        return Err(unsupported(fm_core::t!(win::open_trailing_space)));
    }
    let name = wide(absolute.plain());
    let mut list = IdList(std::ptr::null_mut());
    // SAFETY: name 以 0 結尾；list.0 接收新配置的清單。
    unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut list.0, 0, None) }
        .map_err(|e| error::from_windows(&e))?;

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC,
        lpVerb: w!("open"),
        lpIDList: list.0.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: info 與 list 在呼叫期間有效。
    let mut result = unsafe { ShellExecuteExW(&mut info) };
    // 沒有 open 動作的類型改用預設動作（雙擊的行為，通常是「選擇應用程式」）。
    if result
        .as_ref()
        .is_err_and(|e| e.code().0 as u32 & 0xFFFF == 1155)
    {
        info.lpVerb = PCWSTR::null();
        // SAFETY: 同上。
        result = unsafe { ShellExecuteExW(&mut info) };
    }
    result.map_err(|e| error::from_windows(&e))
}
