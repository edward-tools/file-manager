//! fm-app 的下載（B）。

pub fn url_hint() -> &'static str {
    "貼上 http:// 或 https:// 開頭的網址"
}

pub fn paste_url() -> &'static str {
    "請貼上網址。"
}

pub fn only_http() -> &'static str {
    "只能下載 http:// 或 https:// 開頭的網址。"
}

pub fn no_credentials() -> &'static str {
    "網址裡不可以帶帳號密碼。"
}

pub fn incomplete_url() -> &'static str {
    "網址不完整。"
}

pub fn sha_digits() -> &'static str {
    "SHA-256 要剛好 64 個 0～9、a～f 的字。"
}

pub fn folder_example() -> &'static str {
    "例如 D:\\下載"
}

pub fn connections_range() -> &'static str {
    "1～32"
}

pub fn optional() -> &'static str {
    "可以不填"
}

pub fn need_folder() -> &'static str {
    "請填要存到哪個資料夾。"
}

pub fn local_only() -> &'static str {
    "只能下載到這台電腦的磁碟，請先下載到本機再複製過去。"
}

pub fn connections_invalid() -> &'static str {
    "連線數要填 1～32。"
}

pub fn queued() -> &'static str {
    "排隊中"
}

pub fn running() -> &'static str {
    "下載中"
}

pub fn slow_down(seconds: impl std::fmt::Display) -> String {
    format!("網站要求慢一點，{seconds} 秒後再試")
}

pub fn restart_over() -> &'static str {
    "重新下載"
}

pub fn resume_by_itself() -> &'static str {
    "自己接著下載"
}

pub fn offline_retry(attempt: impl std::fmt::Display, next: impl std::fmt::Display) -> String {
    format!("連不上這台伺服器，正在重試（第 {attempt} 次）；連上後會{next}")
}

pub fn paused() -> &'static str {
    "已暫停"
}

pub fn checking() -> &'static str {
    "核對中"
}

pub fn done() -> &'static str {
    "完成"
}

pub fn changed() -> &'static str {
    "網站上的檔案換過了，要重新下載嗎？"
}

pub fn failed(message: impl std::fmt::Display) -> String {
    format!("失敗：{message}")
}

pub fn web_after_short() -> &'static str {
    "拿到網頁：Wi-Fi 登入後按「繼續」，網站登入請用瀏覽器"
}

pub fn web_after_full() -> &'static str {
    "如果是 Wi-Fi 要先登入，登入後按「繼續」。\n\
             如果是這個網站要登入，FM 用不到瀏覽器的登入，請改用瀏覽器下載。"
}

pub fn web_first_short() -> &'static str {
    "伺服器給的是網頁，可能要先登入"
}

pub fn web_first_full() -> &'static str {
    "如果是 Wi-Fi 要先登入，登入後按「取消」，再新增下載一次。\n\
             如果是這個網站要登入，FM 用不到瀏覽器的登入，請改用瀏覽器下載。\n\
             要把這個網頁存下來，就按「照樣存」。"
}

pub fn left_secs(seconds: u64) -> String {
    format!("剩 {} 秒", seconds)
}

pub fn left_mins(m: u64, s: u64) -> String {
    format!("剩 {} 分 {} 秒", m, s)
}

pub fn left_hours(h: u64, m: u64) -> String {
    format!("剩 {} 小時 {} 分", h, m)
}

pub fn done_of_total(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("{done}／{}", total)
}

pub fn per_second(size: impl std::fmt::Display) -> String {
    format!("{}/秒", size)
}

pub fn connections(n: u8) -> String {
    format!("{} 條連線", n)
}

pub fn part_gap() -> &'static str {
    "　"
}

pub fn cancel() -> &'static str {
    "取消"
}

pub fn remove() -> &'static str {
    "從清單移除"
}

pub fn pause() -> &'static str {
    "暫停"
}

pub fn resume() -> &'static str {
    "繼續"
}

pub fn restart() -> &'static str {
    "重新下載"
}

pub fn save_anyway() -> &'static str {
    "照樣存"
}

pub fn restart_from_scratch_body() -> &'static str {
    "這個下載不能續傳，繼續會從頭下載。"
}

pub fn start_over() -> &'static str {
    "從頭下載"
}

pub fn not_now() -> &'static str {
    "先不要"
}

pub fn remove_partial(size: impl std::fmt::Display) -> String {
    format!("已經下載了 {}，移除會刪掉這些部分。", size)
}

pub fn delete_remove() -> &'static str {
    "刪掉並移除"
}

pub fn keep_in_list() -> &'static str {
    "不移除"
}

pub fn restart_partial(size: impl std::fmt::Display) -> String {
    format!("已經下載了 {}，重新下載會刪掉這些部分。", size)
}

pub fn delete_restart() -> &'static str {
    "刪掉重新下載"
}

pub fn pause_body() -> &'static str {
    "這個下載不能續傳，暫停後要從頭下載。"
}

pub fn pause_anyway() -> &'static str {
    "仍要暫停"
}

pub fn keep_downloading() -> &'static str {
    "繼續下載"
}

pub fn cancel_partial(size: impl std::fmt::Display) -> String {
    format!("已經下載了 {}，取消會刪掉這些部分。", size)
}

pub fn delete_cancel() -> &'static str {
    "刪掉並取消"
}

pub fn keep_download() -> &'static str {
    "不取消"
}

pub fn title() -> &'static str {
    "下載"
}

pub fn new_download() -> &'static str {
    "新增下載"
}

pub fn hide() -> &'static str {
    "收起"
}

pub fn not_encrypted() -> &'static str {
    "未加密"
}

pub fn anonymous() -> &'static str {
    "匿名"
}

pub fn no_resume() -> &'static str {
    "不能續傳"
}

pub fn show_in_folder() -> &'static str {
    "開啟所在資料夾"
}
