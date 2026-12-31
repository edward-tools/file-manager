//! 下載引擎的新訊息（1.5）。

pub fn not_same_file() -> &'static str {
    "新網址的檔案跟已下載的部分不是同一個。要重新下載嗎？"
}

pub fn cant_tell() -> &'static str {
    "核對不出新網址是不是同一個檔案（內容抽查相同）。"
}

pub fn need_login() -> &'static str {
    "檔案總管關過，登入資料沒有保留，請重貼。"
}

pub fn missed_schedule() -> &'static str {
    "錯過了排定時間（當時檔案總管沒開著）。按「繼續」現在開始。"
}

pub fn sort_folder(error: impl std::fmt::Display) -> String {
    format!("建不了分類的資料夾：{error}")
}
