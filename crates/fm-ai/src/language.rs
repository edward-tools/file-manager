//! `fm-ai` 用哪個語言：`--lang` ＞ 設定裡選的 ＞ 安裝時選的 ＞ Windows。
//! 自己讀，不必等檔案總管開著；`mcp` 每次呼叫前重讀，切換語言後下一次就換。

use std::path::PathBuf;

use fm_core::i18n::Lang;

use crate::locale;

/// 把命令列裡的 `--lang zh|en` 拿掉。別的寫法原樣留著，照指令寫錯處理。
pub fn take(args: &mut Vec<String>) -> Option<Lang> {
    let at = args
        .windows(2)
        .position(|pair| pair[0] == "--lang" && Lang::from_code(&pair[1]).is_some())?;
    let code = args.drain(at..at + 2).nth(1)?;
    Lang::from_code(&code)
}

pub fn resolve(forced: Option<Lang>) -> Lang {
    // 跟 `fm.exe` 預設的設定資料夾同一個；只看不改。
    let folder =
        std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("FileManagerFm"));
    locale::startup_language(folder.as_deref(), forced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_option_is_taken_out() {
        let take = |line: &[&str]| {
            let mut args: Vec<String> = line.iter().map(|s| s.to_string()).collect();
            (take(&mut args), args)
        };
        let (lang, rest) = take(&["guide", "--lang", "en"]);
        assert_eq!((lang, rest), (Some(Lang::En), vec!["guide".to_string()]));
        let (lang, rest) = take(&["--lang", "zh", "mcp"]);
        assert_eq!((lang, rest), (Some(Lang::Zh), vec!["mcp".to_string()]));
        let (lang, rest) = take(&["search", "--lang"]);
        assert_eq!((lang, rest.len()), (None, 2));
    }
}
