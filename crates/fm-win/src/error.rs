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
        message: format!("{text}（錯誤 {code}）"),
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
        message: format!("Windows 回報錯誤（0x{hresult:08X}）：{}", error.message()),
        code: Some(hresult),
    }
}

pub(crate) fn from_io(error: &std::io::Error) -> FmError {
    match error.raw_os_error() {
        Some(code) => from_code(code as u32),
        None => new(ErrorKind::Other, format!("讀取失敗：{error}")),
    }
}

pub(crate) fn busy() -> FmError {
    new(
        ErrorKind::Busy,
        "這個位置還有太多要求在等待回應，這次沒有送出，請稍後重試。",
    )
}

pub(crate) fn timed_out() -> FmError {
    new(ErrorKind::Unreachable, "伺服器超過時間沒有回應，連不上。")
}

fn describe(code: u32) -> (ErrorKind, &'static str) {
    use ErrorKind::*;
    match code {
        2 => (NotFound, "找不到檔案"),
        3 | 15 => (NotFound, "找不到路徑"),
        5 => (AccessDenied, "沒有權限存取"),
        19 => (Other, "磁碟有防寫保護"),
        21 => (Other, "裝置尚未就緒（磁碟機裡可能沒有媒體）"),
        32 | 33 => (Other, "檔案正被其他程式使用中"),
        51 => (Unreachable, "網路上的電腦沒有回應"),
        53 => (Unreachable, "找不到網路路徑，伺服器可能沒開或名稱不對"),
        55 => (Unreachable, "網路資源已經不存在"),
        64 => (Unreachable, "網路連線中斷"),
        67 | 2310 => (NotFound, "伺服器上沒有這個共用資料夾"),
        86 | 1326 | 1327 | 1244 => (AccessDenied, "帳號或密碼不對，或尚未登入這台伺服器"),
        121 => (Unreachable, "網路作業逾時"),
        123 | 161 => (NotFound, "名稱或路徑的格式不正確"),
        267 => (NotFound, "這不是資料夾"),
        1005 => (Other, "無法辨識這個磁碟的檔案系統"),
        1155 => (Unsupported, "沒有可以開啟這種檔案的程式"),
        1167 => (Other, "裝置沒有連接"),
        1203 | 1222 | 1231 | 1232 | 1225 | 1236 | 2250 => (Unreachable, "網路連不上這個位置"),
        1219 => (AccessDenied, "已經用另一組帳號連到這台伺服器"),
        1223 => (Other, "使用者取消了"),
        1265 | 1311 => (Unreachable, "找不到可以登入的網域伺服器"),
        1920 => (AccessDenied, "系統無法存取這個檔案"),
        4390..=4394 => (Other, "連結資料夾的內容無法解讀"),
        _ => (Other, "Windows 回報錯誤"),
    }
}
