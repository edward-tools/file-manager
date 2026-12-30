//! Windows 錯誤碼 → 給使用者看的 `FmError`。

use fm_core::api::{ErrorKind, FmError};

pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: None,
    }
}

pub(crate) fn from_code(code: u32) -> FmError {
    let (kind, text) = describe(code);
    FmError {
        kind,
        message: fm_core::t!(win::error::with_code(&text, &code)),
        code: Some(code),
    }
}

pub(crate) fn from_windows(error: &windows::core::Error) -> FmError {
    let hresult = error.code().0 as u32;
    // 0x8007xxxx 是包成 HRESULT 的 Win32 錯誤碼。
    if hresult & 0xFFFF_0000 == 0x8007_0000 {
        return from_code(hresult & 0xFFFF);
    }
    FmError {
        kind: ErrorKind::Other,
        message: fm_core::t!(win::error::hresult(hresult, &error.message())),
        code: Some(hresult),
    }
}

pub(crate) fn from_io(error: &std::io::Error) -> FmError {
    match error.raw_os_error() {
        Some(code) => from_code(code as u32),
        None => new(
            ErrorKind::Other,
            fm_core::t!(win::error::read_failed(&error)),
        ),
    }
}

pub(crate) fn busy() -> FmError {
    new(ErrorKind::Busy, fm_core::t!(win::error::still_waiting))
}

pub(crate) fn timed_out() -> FmError {
    new(
        ErrorKind::Unreachable,
        fm_core::t!(win::error::server_timeout),
    )
}

fn describe(code: u32) -> (ErrorKind, &'static str) {
    use ErrorKind::*;
    match code {
        2 => (NotFound, fm_core::t!(win::error::file_not_found)),
        3 | 15 => (NotFound, fm_core::t!(win::error::path_not_found)),
        5 => (AccessDenied, fm_core::t!(win::error::access_denied)),
        19 => (Other, fm_core::t!(win::error::write_protected)),
        21 => (Other, fm_core::t!(win::error::not_ready)),
        32 | 33 => (Other, fm_core::t!(win::error::file_in_use)),
        51 => (Unreachable, fm_core::t!(win::error::computer_silent)),
        53 => (Unreachable, fm_core::t!(win::error::network_path)),
        55 => (Unreachable, fm_core::t!(win::error::resource_gone)),
        64 => (Unreachable, fm_core::t!(win::error::network_lost)),
        67 | 2310 => (NotFound, fm_core::t!(win::error::no_share)),
        86 | 1326 | 1327 | 1244 => (AccessDenied, fm_core::t!(win::error::bad_login)),
        121 => (Unreachable, fm_core::t!(win::error::network_timeout)),
        123 | 161 => (NotFound, fm_core::t!(win::error::bad_name)),
        267 => (NotFound, fm_core::t!(win::error::not_a_folder)),
        1005 => (Other, fm_core::t!(win::error::unknown_filesystem)),
        1155 => (Unsupported, fm_core::t!(win::error::no_program)),
        1167 => (Other, fm_core::t!(win::error::not_connected)),
        1203 | 1222 | 1231 | 1232 | 1225 | 1236 | 2250 => {
            (Unreachable, fm_core::t!(win::error::unreachable))
        }
        1219 => (AccessDenied, fm_core::t!(win::error::other_account)),
        1223 => (Other, fm_core::t!(win::error::user_cancelled)),
        1265 | 1311 => (Unreachable, fm_core::t!(win::error::no_domain)),
        1920 => (AccessDenied, fm_core::t!(win::error::system_denied)),
        4390..=4394 => (Other, fm_core::t!(win::error::bad_link)),
        _ => (Other, fm_core::t!(win::error::windows)),
    }
}
