//! fm-app 的下載（1.5 的新功能）。

pub fn advanced() -> &'static str {
    "進階"
}
pub fn extract() -> &'static str {
    "下載完解壓到同名資料夾"
}
pub fn start_at() -> &'static str {
    "開始時間"
}
pub fn only_between() -> &'static str {
    "只在時段"
}
pub fn time_example() -> &'static str {
    "例如 23:00"
}
pub fn to() -> &'static str {
    "到"
}
pub fn timer_note() -> &'static str {
    "定時要檔案總管開著、電腦沒睡眠才有效。"
}
pub fn bad_time() -> &'static str {
    "時間要寫成 HH:MM，時段的起訖都要填且不能相同。"
}
pub fn headers() -> &'static str {
    "其他標頭"
}
pub fn headers_example() -> &'static str {
    "一行一個「名稱: 值」"
}
pub fn login_note() -> &'static str {
    "登入資料只留在記憶體、只送給網址裡的主機；關掉檔案總管後要重貼。"
}
pub fn bad_headers() -> &'static str {
    "標頭要寫成「名稱: 值」一行一個，不能有 Host、Range 這類由下載程式決定的。"
}
pub fn sort_note() -> &'static str {
    "依類型分資料夾已開啟：上面的位置沒改，認得的類型會放到設定的資料夾。"
}
pub fn many() -> &'static str {
    "多個網址…"
}
pub fn many_title() -> &'static str {
    "一次下載多個"
}
pub fn settings() -> &'static str {
    "下載設定"
}
pub fn settings_short() -> &'static str {
    "設定"
}
pub fn speed() -> &'static str {
    "限速"
}
pub fn speed_unit() -> &'static str {
    "KB/秒，全部加總；空白是不限"
}
pub fn unlimited() -> &'static str {
    "不限"
}
pub fn parallel() -> &'static str {
    "同時下載"
}
pub fn parallel_unit() -> &'static str {
    "個（1～10）"
}
pub fn bad_settings() -> &'static str {
    "限速要填數字，同時下載要填 1～10。"
}
pub fn sort_by_type() -> &'static str {
    "依類型分資料夾"
}
pub fn categories() -> [&'static str; 5] {
    ["文件", "圖片", "影片", "壓縮檔", "程式"]
}
pub fn compressed_folder() -> &'static str {
    "壓縮檔"
}
pub fn programs_folder() -> &'static str {
    "程式"
}
pub fn clipboard_hint_setting() -> &'static str {
    "複製到檔案網址時提示一行"
}
pub fn bad_folder() -> &'static str {
    "分類資料夾要填這台電腦上的完整路徑。"
}
pub fn save() -> &'static str {
    "儲存"
}
pub fn list_urls() -> &'static str {
    "列出"
}
pub fn urls_note() -> &'static str {
    "一行一個網址；序號可以寫成 [001-120]。一次最多 500 個。"
}
pub fn too_many() -> &'static str {
    "一次最多 500 個網址。"
}
pub fn bad_line(url: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{url}：{why}")
}
pub fn all() -> &'static str {
    "全選"
}
pub fn none() -> &'static str {
    "全不選"
}
pub fn as_typed() -> &'static str {
    "照原網址下載"
}
pub fn download_count(n: usize) -> String {
    format!("下載 {n} 個")
}
pub fn new_url() -> &'static str {
    "換網址"
}
pub fn new_url_note() -> &'static str {
    "貼上同一個檔案的新網址；核對是同一個檔案就接著下載。"
}
pub fn accept() -> &'static str {
    "照樣接著下載"
}
pub fn unsure() -> &'static str {
    "要你決定"
}
pub fn sign_in() -> &'static str {
    "重貼登入資料"
}
pub fn needs_sign_in() -> &'static str {
    "要重貼登入資料"
}
pub fn need_something() -> &'static str {
    "請貼 Cookie 或標頭。"
}
pub fn login_tag() -> &'static str {
    "要登入"
}
pub fn start_now() -> &'static str {
    "現在開始"
}
pub fn starts_at(time: impl std::fmt::Display) -> String {
    format!("排定 {time} 開始")
}
pub fn waits_for(from: impl std::fmt::Display, to: impl std::fmt::Display) -> String {
    format!("{from}～{to} 才下載")
}
pub fn move_up() -> &'static str {
    "往前排"
}
pub fn move_down() -> &'static str {
    "往後排"
}
pub fn pause_all() -> &'static str {
    "全部暫停"
}
pub fn resume_all() -> &'static str {
    "全部繼續"
}
pub fn clear_done() -> &'static str {
    "清掉已完成"
}
pub fn pause_all_body(n: usize) -> String {
    format!("有 {n} 個下載不能續傳，暫停後要從頭下載。")
}
pub fn pause_resumable_only() -> &'static str {
    "這些繼續下載"
}
pub fn pause_everything() -> &'static str {
    "全部暫停"
}
pub fn finished_title() -> &'static str {
    "下載完成"
}
pub fn copied_url() -> &'static str {
    "剪貼簿裡有下載網址："
}
pub fn download_it() -> &'static str {
    "下載"
}
pub fn dismiss() -> &'static str {
    "不用"
}
