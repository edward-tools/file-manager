//! Windows 的地區設定（只讀）。

use std::path::{Path, PathBuf};

use fm_core::i18n::{self, Lang};
use fm_core::settings::Store;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, GetUserDefaultUILanguage, LOCALE_IFIRSTDAYOFWEEK,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{PCWSTR, w};

/// 一週的第一天：0 是星期一……6 是星期日。讀不到就當星期一。
pub fn first_day_of_week() -> u32 {
    let mut text = [0u16; 4];
    // SAFETY: 空指標是「目前使用者的地區」；緩衝區長度跟著切片走。
    let length =
        unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut text)) };
    let digit = u32::from(text[0]).wrapping_sub(u32::from(b'0'));
    if length > 0 && digit < 7 { digit } else { 0 }
}

/// Windows 顯示語言是任何一種中文就用繁體中文，其他用英文。
pub fn windows_language() -> Lang {
    // SAFETY: 沒有參數。低 10 位元是主要語言，0x04 是中文。
    from_langid(unsafe { GetUserDefaultUILanguage() })
}

fn from_langid(id: u16) -> Lang {
    if id & 0x3ff == 0x04 {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// 安裝檔寫在 `HKCU\Software\FileManagerFm` 的 `Language`（`zh` 或 `en`）。
pub fn installer_language() -> Option<Lang> {
    let mut buffer = [0u16; 8];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: 緩衝區與它的位元組數一起給。
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\FileManagerFm"),
            w!("Language"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result.is_err() {
        return None;
    }
    let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    match String::from_utf16_lossy(&buffer[..length]).as_str() {
        "zh" => Some(Lang::Zh),
        "en" => Some(Lang::En),
        _ => None,
    }
}

/// 這個執行檔是不是裝在安裝檔的固定位置（不是的話就是免安裝版）。
pub fn installed() -> bool {
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(|local| PathBuf::from(local).join("Programs").join("FileManagerFm"));
    let exe = std::env::current_exe().ok();
    match (folder, exe.as_ref().and_then(|exe| exe.parent())) {
        (Some(folder), Some(parent)) => parent.as_os_str().eq_ignore_ascii_case(folder.as_os_str()),
        _ => false,
    }
}

/// 這次啟動要用的語言：命令列、設定（`folder` 裡的）、安裝時選的、Windows。
pub fn startup_language(folder: Option<&Path>, forced: Option<Lang>) -> Lang {
    forced.unwrap_or_else(|| {
        let chosen = folder.and_then(|f| Store::new(f.to_path_buf()).language());
        let installer = installed().then(installer_language).flatten();
        i18n::resolve(chosen, installer, windows_language())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_chinese_is_traditional_chinese() {
        for id in [0x0404, 0x0804, 0x0c04] {
            assert_eq!(from_langid(id), Lang::Zh);
        }
        for id in [0x0409, 0x0411, 0x0407] {
            assert_eq!(from_langid(id), Lang::En);
        }
    }
}
