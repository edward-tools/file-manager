//! 畫面文字。一個語言一個資料夾（`zh/`、`en/`），檔名與函式名稱兩邊一一對應；
//! 用 `t!(區::名稱(參數…))` 取字，少寫任何一邊就編譯不過。
//! 加語言：多一個資料夾、[`Lang`] 多一項、`t!` 與 [`either!`](crate::either) 各多一行。
//!
//! 一句話一個函式：固定字回 `&'static str`；有數字或名稱的用具名參數回 `String`，
//! 英文單複數寫在函式裡。
//!
//! 預設是繁體中文：沒呼叫過 [`set`] 的行程與測試照原本的中文。
//!
//! 子行程（`fm-dl.exe`、`fm-net.exe`、各種工作行程）啟動時收到 `--lang zh|en`
//! （[`from_args`]）；開著的引擎由 `Command::Language` 跟著換。

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

pub mod en;
pub mod zh;

/// 實際顯示的語言。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    /// 命令列與登錄值的寫法。
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [Self::Zh, Self::En]
            .into_iter()
            .find(|lang| lang.code().eq_ignore_ascii_case(code))
    }
}

/// 設定裡選的語言。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    /// 跟 Windows 一樣。
    #[default]
    System,
    Zh,
    En,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::System, Self::Zh, Self::En];

    pub fn resolve(self, windows: Lang) -> Lang {
        match self {
            Self::System => windows,
            Self::Zh => Lang::Zh,
            Self::En => Lang::En,
        }
    }
}

/// 自己選過的優先，再來是安裝時選的，都沒有就跟 Windows。
pub fn resolve(chosen: Option<Language>, installer: Option<Lang>, windows: Lang) -> Lang {
    match chosen {
        Some(choice) => choice.resolve(windows),
        None => installer.unwrap_or(windows),
    }
}

/// 命令列裡的 `--lang zh|en`。
pub fn from_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Option<Lang> {
    let mut args = args.into_iter();
    args.find(|a| a == "--lang")?;
    Lang::from_code(args.next()?.to_str()?)
}

/// 子行程開頭呼叫：照啟動它的那一方給的 `--lang`。
pub fn set_from_args() {
    if let Some(lang) = from_args(std::env::args_os()) {
        set(lang);
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

thread_local! {
    static PINNED: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// 整個行程改用這個語言。
pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// 目前執行緒要用的語言。
pub fn lang() -> Lang {
    PINNED.get().unwrap_or_else(screen)
}

/// 整個行程的語言：不受 [`pin`] 影響。
pub fn screen() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::En,
        _ => Lang::Zh,
    }
}

/// 只讓目前這個執行緒用某個語言，放掉就還原。測試用。
#[must_use]
pub fn pin(lang: Lang) -> Pin {
    Pin(PINNED.replace(Some(lang)))
}

pub struct Pin(Option<Lang>);

impl Drop for Pin {
    fn drop(&mut self) {
        PINNED.set(self.0);
    }
}

#[macro_export]
macro_rules! t {
    ($($path:ident)::+ $(($($arg:expr),* $(,)?))?) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Zh => $crate::i18n::zh::$($path)::+($($($arg),*)?),
            $crate::i18n::Lang::En => $crate::i18n::en::$($path)::+($($($arg),*)?),
        }
    };
}

/// 同一句的兩種語言 `[中, 英]`：拿來比對別處（可能是切換語言前）組好的字。
#[macro_export]
macro_rules! either {
    ($($path:ident)::+) => {
        [$crate::i18n::zh::$($path)::+(), $crate::i18n::en::$($path)::+()]
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_order() {
        assert_eq!(resolve(None, None, Lang::En), Lang::En);
        assert_eq!(resolve(None, Some(Lang::Zh), Lang::En), Lang::Zh);
        let chosen = Some(Language::En);
        assert_eq!(resolve(chosen, Some(Lang::Zh), Lang::Zh), Lang::En);
        let system = Some(Language::System);
        assert_eq!(resolve(system, Some(Lang::Zh), Lang::En), Lang::En);
    }

    #[test]
    fn pin_is_per_thread_and_restores() {
        let _outer = pin(Lang::En);
        {
            let _inner = pin(Lang::Zh);
            assert_eq!(lang(), Lang::Zh);
        }
        assert_eq!(lang(), Lang::En);
    }

    #[test]
    fn argument() {
        let args = |line: &[&str]| from_args(line.iter().map(Into::into));
        assert_eq!(args(&["--state-dir", "x", "--lang", "en"]), Some(Lang::En));
        assert_eq!(args(&["--lang", "ZH"]), Some(Lang::Zh));
        assert_eq!(args(&["--lang", "fr"]), None);
        assert_eq!(args(&["--lang"]), None);
    }
}
