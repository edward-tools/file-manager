//! 好幾份都用到、或拿來比對的固定字（步驟 1）。

pub fn stale() -> &'static str {
    "請重新開啟檔案總管"
}

pub fn closing() -> &'static str {
    "正在關閉，不開始新的動作。"
}

pub fn not_here() -> &'static str {
    "遠端資料夾不支援這個功能。"
}

/// AI 做的事，標題與紀錄開頭。
pub fn ai_prefix() -> &'static str {
    "AI 要求："
}

pub fn uploaded_but() -> &'static str {
    "檔案已經傳好了。"
}

pub fn moved_but() -> &'static str {
    "已經搬好了。"
}

pub fn join_verified() -> &'static str {
    "SHA-256 核對相符"
}

pub fn no_web_view() -> &'static str {
    "這台電腦不能畫網頁（沒有 WebView2 或被關掉）"
}

/// 取代時會直接蓋掉原檔：伺服器不能改名。
pub fn direct_overwrite() -> &'static str {
    "這台伺服器不能改名，取代時會直接蓋掉原檔，中途斷線原檔就不完整。"
}

/// 同上：只有部分檔案不准用改名取代。
pub fn direct_overwrite_some() -> &'static str {
    "有的檔案伺服器不准用改名取代，取代時會直接蓋掉原檔，中途斷線原檔就不完整。"
}

/// 寫在 Windows 錯誤說明裡的錯誤碼。
pub fn error_number(code: u32) -> String {
    format!("錯誤 {code}）")
}
