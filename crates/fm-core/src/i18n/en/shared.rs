//! 好幾份都用到、或拿來比對的固定字（步驟 1）。

pub fn stale() -> &'static str {
    "Close File Manager and open it again"
}

pub fn closing() -> &'static str {
    "Closing, so nothing new will start."
}

pub fn not_here() -> &'static str {
    "This isn't available in remote folders."
}

/// AI 做的事，標題與紀錄開頭。
pub fn ai_prefix() -> &'static str {
    "AI request: "
}

pub fn uploaded_but() -> &'static str {
    "The file was uploaded. "
}

pub fn moved_but() -> &'static str {
    "The item was moved. "
}

pub fn join_verified() -> &'static str {
    "SHA-256 matches"
}

pub fn no_web_view() -> &'static str {
    "This PC can't display web pages (WebView2 is missing or turned off)"
}

/// 取代時會直接蓋掉原檔：伺服器不能改名。
pub fn direct_overwrite() -> &'static str {
    "This server can't rename files, so replacing overwrites the original directly. \
     If the connection drops partway, the original is left incomplete."
}

/// 同上：只有部分檔案不准用改名取代。
pub fn direct_overwrite_some() -> &'static str {
    "The server doesn't allow some files to be replaced by renaming, so they're overwritten \
     directly. If the connection drops partway, the original is left incomplete."
}

/// 寫在 Windows 錯誤說明裡的錯誤碼。
pub fn error_number(code: u32) -> String {
    format!("error {code})")
}
