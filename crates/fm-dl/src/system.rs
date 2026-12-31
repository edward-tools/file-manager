//! 引擎要問系統的兩件事：現在幾點（定時下載）、下載時不讓電腦自動睡眠。

use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::SystemInformation::GetLocalTime;

pub trait System: Send {
    /// （1970 起的秒數, 當地時間的第幾分鐘）。
    fn now(&self) -> (u64, u16) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // SAFETY: 沒有參數，回傳整個結構。
        let local = unsafe { GetLocalTime() };
        (seconds, local.wHour * 60 + local.wMinute)
    }

    /// 要求或放掉「不要自動睡眠」（螢幕照關）。只在引擎那條執行緒呼叫。
    fn keep_awake(&mut self, on: bool) {
        let _ = on;
    }
}

/// 只看時間，不動電源。
pub struct Quiet;

impl System for Quiet {}

/// 出版的 `fm-dl.exe` 用的。
pub struct Real;

impl System for Real {
    fn keep_awake(&mut self, on: bool) {
        let state = match on {
            true => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
            false => ES_CONTINUOUS,
        };
        // SAFETY: 只設定本執行緒的電源要求；行程結束系統會自己放掉。
        let _ = unsafe { SetThreadExecutionState(state) };
    }
}
