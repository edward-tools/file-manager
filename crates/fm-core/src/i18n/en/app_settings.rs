//! 設定、語言、說明、關於（步驟 1）。

// 設定視窗與語言

pub fn title() -> &'static str {
    "Settings"
}

/// 「說明」選單裡開設定視窗的那一項。
pub fn menu_item() -> &'static str {
    "Settings (Language)"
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
    "請選擇畫面語言。之後可以在「說明」選單的「設定（Language）」改。\n\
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

// 自訂右鍵指令

pub fn commands() -> &'static str {
    "Custom right-click commands"
}

pub fn commands_note() -> &'static str {
    "They appear under \"Custom commands\" in the right-click menu and run with normal permissions. You can choose .exe, .com, .bat, .cmd or .ps1 files; .ps1 runs with PowerShell 7 if it is installed, otherwise with the one built into Windows; if this computer's execution policy blocks it, the reason is shown. AI tools cannot see, add or run them."
}

pub fn command_add() -> &'static str {
    "New command…"
}

pub fn command_edit() -> &'static str {
    "Edit…"
}

pub fn command_remove() -> &'static str {
    "Remove"
}

pub fn command_new_title() -> &'static str {
    "New command"
}

pub fn command_edit_title() -> &'static str {
    "Edit command"
}

pub fn command_name() -> &'static str {
    "Name"
}

pub fn command_program() -> &'static str {
    "Program"
}

pub fn browse() -> &'static str {
    "Browse…"
}

pub fn command_args() -> &'static str {
    "Arguments (one per line)"
}

pub fn command_args_note() -> &'static str {
    r"{files} on its own line: the selected files, one argument each. {folder}: the current folder. No quotes needed; each line reaches the program exactly as written."
}

pub fn command_extensions() -> &'static str {
    "File types (empty means all; e.g. jpg png)"
}

pub fn command_any_type() -> &'static str {
    "All"
}

pub fn save() -> &'static str {
    "Save"
}

pub fn cancel() -> &'static str {
    "Cancel"
}

pub fn command_no_name() -> &'static str {
    "Enter a name."
}

pub fn command_relative() -> &'static str {
    "Enter the full path of the program, for example C:\\Tools\\app.exe."
}

pub fn command_cmd() -> &'static str {
    "cmd.exe cannot be used: what follows it is read as commands. For a batch file, choose the .bat itself."
}

pub fn command_not_program() -> &'static str {
    "Only .exe, .com, .bat, .cmd and .ps1 work. For other scripts, enter the interpreter and put the script path on the first argument line."
}

pub fn command_powershell() -> &'static str {
    r"With PowerShell use -File: put {files} and {folder} after -File and the script path, otherwise file names are read as code."
}

pub fn command_files_alone() -> &'static str {
    r"{files} must be on its own line."
}
