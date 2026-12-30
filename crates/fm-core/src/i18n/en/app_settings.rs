//! 設定、語言、說明、關於（步驟 1）。

// 設定視窗與語言

pub fn title() -> &'static str {
    "Settings"
}

/// 「說明」選單裡開設定視窗的那一項。
pub fn menu_item() -> &'static str {
    "Language"
}

pub fn language() -> &'static str {
    "Language"
}

pub fn language_note() -> &'static str {
    "Takes effect right away. Tool descriptions in AI tools update after they reconnect."
}

pub fn language_system() -> &'static str {
    "Same as Windows"
}

/// 語言名稱照原文。
pub fn chinese() -> &'static str {
    "繁體中文"
}

/// 語言名稱照原文。
pub fn english() -> &'static str {
    "English"
}

/// 第一次開啟的詢問：兩種語言並列。
pub fn ask_title() -> &'static str {
    "語言 Language"
}

pub fn ask_body() -> &'static str {
    "請選擇畫面語言。之後可以在「說明」選單的「語言（Language）」改。\n\
     Choose a display language. You can change it later from the Help menu."
}

pub fn system_both() -> &'static str {
    "跟 Windows 一樣 Same as Windows"
}

pub fn close() -> &'static str {
    "Close"
}

// 說明

pub fn manual_name() -> &'static str {
    "the user guide"
}

pub fn licenses_name() -> &'static str {
    "the third-party license list"
}

pub fn open_failed(why: &str) -> String {
    format!("Couldn't open it: {why}")
}

pub fn version_copied() -> &'static str {
    "Version info copied"
}

pub fn document_missing(what: &str, file: &str) -> String {
    format!(
        "Couldn't find {what}: {file}. It's in the docs folder of an installed copy of the app."
    )
}

/// 貼出去的路徑裡代替使用者名稱的字。
pub fn hidden_user() -> &'static str {
    "<user>"
}

// 關於

pub fn about_title() -> &'static str {
    "About File Manager FM"
}

pub fn not_saved() -> &'static str {
    "Not saved this time"
}

pub fn version_line(version: &str, built: &str) -> String {
    format!("Version {version} (built {built})")
}

pub fn install_location(path: &str) -> String {
    format!("Install location: {path}")
}

pub fn data_location(path: &str) -> String {
    format!("Settings and records: {path}")
}

pub fn publisher() -> &'static str {
    "Publisher: Edward"
}

pub fn license() -> &'static str {
    "License: MIT"
}

pub fn version_text(version: &str, built: &str, build: u32, location: &str, data: &str) -> String {
    format!(
        "File Manager FM {version} (built {built})\nWindows build {build}\n\
         Install location: {location}\nSettings and records: {data}"
    )
}

pub fn see_licenses() -> &'static str {
    "Third-party licenses"
}

pub fn copy_version() -> &'static str {
    "Copy version info"
}
