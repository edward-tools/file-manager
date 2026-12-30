//! fm-preview（D）。

pub fn open_instead(reason: impl std::fmt::Display) -> String {
    format!("{reason}，按 Enter 用原本的程式開")
}

pub fn no_preview() -> &'static str {
    "這種檔案沒有預覽。"
}

pub fn rtf() -> &'static str {
    "這其實是 RTF 格式，預覽看不了"
}

pub fn old_word() -> &'static str {
    "這個版本的 Word 檔看不了"
}

pub fn old_powerpoint() -> &'static str {
    "PowerPoint 95 以前的舊格式，預覽看不了"
}

pub fn no_slides() -> &'static str {
    "這份簡報沒有投影片"
}

pub fn old_slide_no_text() -> &'static str {
    "這張投影片沒有文字（舊格式只顯示文字）"
}

pub fn damaged() -> &'static str {
    "這個檔案壞了，看不了"
}

pub fn password() -> &'static str {
    "這個檔案有密碼"
}

pub fn too_large_unpacked() -> &'static str {
    "檔案解開後太大，不預覽"
}

pub fn too_deep() -> &'static str {
    "檔案的結構太深，不預覽"
}

pub fn picture() -> &'static str {
    "［圖片］"
}

pub fn pdf_password() -> &'static str {
    "這個 PDF 有密碼"
}

pub fn pdf_encryption() -> &'static str {
    "這個 PDF 的加密方式看不了"
}

pub fn pdf_damaged() -> &'static str {
    "這個 PDF 壞了，看不了"
}

pub fn pdf_page_size() -> &'static str {
    "這一頁的大小不對，看不了"
}

pub fn slide_empty() -> &'static str {
    "這張投影片沒有文字或圖片"
}

pub fn too_big() -> &'static str {
    "預覽的結果超過上限"
}

pub fn unknown_text() -> &'static str {
    "看不出這個檔案的文字編碼"
}
