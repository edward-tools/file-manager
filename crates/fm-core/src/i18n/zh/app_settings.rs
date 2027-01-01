//! 設定、語言、說明、關於（步驟 1）。

// 設定視窗與語言

pub fn title() -> &'static str {
    "設定"
}

/// 「說明」選單裡開設定視窗的那一項。
pub fn menu_item() -> &'static str {
    "設定（Language）"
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
    "請選擇畫面語言。之後可以在「說明」選單的「設定（Language）」改。\n\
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

// 自訂右鍵指令

pub fn commands() -> &'static str {
    "自訂右鍵指令"
}

pub fn commands_note() -> &'static str {
    "出現在右鍵的「自訂指令」，用一般權限執行。可以選 .exe、.com、.bat、.cmd、.ps1；.ps1 有裝 PowerShell 7 就用它，沒有就用 Windows 內建的；被這台電腦的執行原則擋下時會顯示原因。AI 看不到、不能新增、也不能執行。"
}

pub fn command_add() -> &'static str {
    "新增指令…"
}

pub fn command_edit() -> &'static str {
    "編輯…"
}

pub fn command_remove() -> &'static str {
    "刪除"
}

pub fn command_new_title() -> &'static str {
    "新增指令"
}

pub fn command_edit_title() -> &'static str {
    "編輯指令"
}

pub fn command_name() -> &'static str {
    "名稱"
}

pub fn command_program() -> &'static str {
    "程式"
}

pub fn browse() -> &'static str {
    "瀏覽…"
}

pub fn command_args() -> &'static str {
    "參數（一行一個）"
}

pub fn command_args_note() -> &'static str {
    r"{files} 自己一行：選到的檔案，選幾個就傳幾個參數。{folder}：目前資料夾。不用加引號，每一行原樣傳給程式。"
}

pub fn command_extensions() -> &'static str {
    "適用的副檔名（空白是全部；例：jpg png）"
}

pub fn command_any_type() -> &'static str {
    "全部"
}

pub fn save() -> &'static str {
    "儲存"
}

pub fn cancel() -> &'static str {
    "取消"
}

pub fn command_no_name() -> &'static str {
    "請填名稱。"
}

pub fn command_relative() -> &'static str {
    "程式要填完整路徑，例如 C:\\Tools\\app.exe。"
}

pub fn command_cmd() -> &'static str {
    "不能用 cmd.exe：它後面的字會被當成指令。批次檔請直接選那個 .bat。"
}

pub fn command_not_program() -> &'static str {
    "只能用 .exe、.com、.bat、.cmd、.ps1。其他腳本請填它的直譯器，腳本路徑放在參數第一行。"
}

pub fn command_powershell() -> &'static str {
    r"PowerShell 只能用 -File：{files}、{folder} 要放在 -File 與腳本路徑之後，否則檔名會被當成指令。"
}

pub fn command_files_alone() -> &'static str {
    r"{files} 要自己一行。"
}
