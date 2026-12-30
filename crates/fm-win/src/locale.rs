//! Windows 的地區設定（只讀）。

use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
use windows::core::PCWSTR;

/// 一週的第一天：0 是星期一……6 是星期日。讀不到就當星期一。
pub fn first_day_of_week() -> u32 {
    let mut text = [0u16; 4];
    // SAFETY: 空指標是「目前使用者的地區」；緩衝區長度跟著切片走。
    let length =
        unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut text)) };
    let digit = u32::from(text[0]).wrapping_sub(u32::from(b'0'));
    if length > 0 && digit < 7 { digit } else { 0 }
}
