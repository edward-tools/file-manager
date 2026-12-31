//! 量測與截圖用（`FM_QUIET_WINDOW`）：程式的視窗一建立就固定在所有螢幕之外、不進工作列。
//!
//! GPUI 開窗時會自己把位置拉回螢幕內並立刻顯示，事後再移走會閃一下，
//! 所以在本執行緒掛 CBT 掛鉤，視窗還沒顯示前就接手它的位置與樣式。

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, HCBT_ACTIVATE, HCBT_CREATEWND,
    SWP_NOMOVE, SetWindowLongPtrW, SetWindowsHookExW, WH_CBT, WINDOWPOS, WM_WINDOWPOSCHANGING,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

/// 虛擬桌面到不了的位置（系統放最小化視窗的地方）。
const AWAY: i32 = -32000;

/// GPUI 一般視窗的類別名稱。
const CLASS: &str = "Zed::Window";

/// 之後在呼叫它的執行緒上開的 GPUI 視窗都留在螢幕外。要在開第一個視窗之前呼叫。
pub fn keep_windows_off_screen() {
    // SAFETY: 掛鉤只掛在本執行緒，回呼是靜態函式。
    let _ = unsafe { SetWindowsHookExW(WH_CBT, Some(on_create), None, GetCurrentThreadId()) };
}

unsafe extern "system" fn on_create(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let window = HWND(wparam.0 as *mut _);
    // 放到最大之類的動作會順便啟用視窗、搶走使用者的鍵盤：擋掉。
    if code == HCBT_ACTIVATE as i32 && ours(window) {
        return LRESULT(1);
    }
    if code == HCBT_CREATEWND as i32 && ours(window) {
        // SAFETY: HCBT_CREATEWND 的 wparam 是正在建立的視窗；子類別程序是靜態函式，不帶資料。
        unsafe {
            let _ = SetWindowSubclass(window, Some(held), 1, 0);
            off_taskbar(window);
        }
    }
    // SAFETY: 原樣交給下一個掛鉤。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn ours(window: HWND) -> bool {
    let mut name = [0u16; 32];
    // SAFETY: 掛鉤給的是存在中的視窗。
    let length = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length]) == CLASS
}

/// 每次移動、顯示之前把位置改到螢幕外。
unsafe extern "system" fn held(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_WINDOWPOSCHANGING {
        // SAFETY: 這個訊息的 lparam 是系統給的 WINDOWPOS，處理期間可以改。
        unsafe {
            let at = &mut *(lparam.0 as *mut WINDOWPOS);
            at.x = AWAY;
            at.y = AWAY;
            at.flags &= !SWP_NOMOVE;
            off_taskbar(window);
        }
    }
    // SAFETY: 原樣交給原本的視窗程序。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// 改成工具視窗：不在工作列，也不在 Alt+Tab。
unsafe fn off_taskbar(window: HWND) {
    // SAFETY: 呼叫端給的是存在中的視窗。
    unsafe {
        let now = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = (now | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        if wanted != now {
            SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
        }
    }
}
