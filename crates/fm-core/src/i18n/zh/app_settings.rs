//! 設定、語言、說明、關於（步驟 1）。

// 設定視窗與語言

pub fn title() -> &'static str {
    "設定"
}

/// 「說明」選單裡開設定視窗的那一項。
pub fn menu_item() -> &'static str {
    "語言（Language）"
}

pub fn language() -> &'static str {
    "語言"
}

pub fn language_note() -> &'static str {
    "選了立刻生效。AI 工具裡的工具說明，重新連線後才會換。"
}

pub fn language_system() -> &'static str {
    "跟 Windows 一樣"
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
    "關閉"
}

// 說明

pub fn manual_name() -> &'static str {
    "使用說明"
}

pub fn licenses_name() -> &'static str {
    "套件授權清單"
}

pub fn open_failed(why: &str) -> String {
    format!("開啟失敗：{why}")
}

pub fn version_copied() -> &'static str {
    "已複製版本資訊"
}

pub fn document_missing(what: &str, file: &str) -> String {
    format!("找不到{what}：{file}。用安裝包裝好的版本，程式資料夾的 docs 裡才有。")
}

/// 貼出去的路徑裡代替使用者名稱的字。
pub fn hidden_user() -> &'static str {
    "<使用者>"
}

// 關於

pub fn about_title() -> &'static str {
    "關於檔案總管 FM"
}

pub fn not_saved() -> &'static str {
    "這次不存檔"
}

pub fn version_line(version: &str, built: &str) -> String {
    format!("版本 {version}（{built} 建置）")
}

pub fn install_location(path: &str) -> String {
    format!("安裝位置：{path}")
}

pub fn data_location(path: &str) -> String {
    format!("設定與紀錄：{path}")
}

pub fn publisher() -> &'static str {
    "發行者：Edward"
}

pub fn license() -> &'static str {
    "授權：MIT"
}

pub fn version_text(version: &str, built: &str, build: u32, location: &str, data: &str) -> String {
    format!(
        "檔案總管 FM {version}（{built} 建置）\nWindows 組建 {build}\n安裝位置：{location}\n設定與紀錄：{data}"
    )
}

pub fn see_licenses() -> &'static str {
    "看套件授權"
}

pub fn copy_version() -> &'static str {
    "複製版本資訊"
}
