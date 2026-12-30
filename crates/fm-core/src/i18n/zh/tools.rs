//! fm-tools（D）。

pub fn comparing_folders() -> &'static str {
    "比較中"
}

pub fn cant_read(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("讀不到「{name}」：{why}")
}

pub fn link_not_followed() -> &'static str {
    "是捷徑連結，沒有跟進去比"
}

pub fn cloud_only() -> &'static str {
    "只在雲端，沒有下載來比"
}

pub fn with_reason(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{name}：{why}")
}

pub fn diffing() -> &'static str {
    "比對中"
}

pub fn over_mb(mb: impl std::fmt::Display) -> String {
    format!("超過 {mb} MB")
}

pub fn over_lines(lines: impl std::fmt::Display) -> String {
    format!("超過 {lines} 行")
}

pub fn matching_ends() -> &'static str {
    "比對開頭與結尾"
}

pub fn matching_full() -> &'static str {
    "比對完整內容"
}

pub fn finding() -> &'static str {
    "尋找檔案"
}

pub fn link_skipped() -> &'static str {
    "是捷徑連結，沒有跟進去"
}

pub fn git_failed(why: impl std::fmt::Display) -> String {
    format!("讀不到 Git 狀態：{why}")
}

pub fn image_too_big() -> &'static str {
    "圖片太大，記憶體放不下。"
}

pub fn image_unsupported() -> &'static str {
    "不支援這種圖片。"
}

pub fn image_damaged() -> &'static str {
    "圖片內容壞掉或不完整。"
}

pub fn side_limit(
    kind: impl std::fmt::Display,
    limit: impl std::fmt::Display,
    width: impl std::fmt::Display,
    height: impl std::fmt::Display,
) -> String {
    format!("{kind} 最大 {limit}×{limit}，這張是 {width}×{height}，請同時指定縮小。")
}

pub fn resize_memory(width: impl std::fmt::Display, height: impl std::fmt::Display) -> String {
    format!("縮放後是 {width}×{height}，記憶體不夠。")
}

pub fn animation_first_frame(name: impl std::fmt::Display) -> String {
    format!("「{name}」是動畫，只轉了第一格。")
}

pub fn cant_write_out(why: impl std::fmt::Display) -> String {
    format!("寫不出去：{why}")
}

pub fn cant_write(why: impl std::fmt::Display) -> String {
    format!("寫不進去：{why}")
}

pub fn converting() -> &'static str {
    "轉換中"
}

pub fn unreadable_in_source(count: u64) -> String {
    format!("原檔有 {count} 處讀不出來。")
}

pub fn unmappable_replaced(count: u64) -> String {
    format!("{count} 個字寫不出來，換成了「?」。")
}

pub fn leftovers(count: usize, names: impl std::fmt::Display) -> String {
    format!("有 {count} 個檔案清不掉，還留在原檔的資料夾，可以自己刪掉：{names}")
}

pub fn no_need_to_split(name: impl std::fmt::Display) -> String {
    format!("「{name}」不比一片大，不需要分割。")
}

pub fn too_many_parts(parts: impl std::fmt::Display) -> String {
    format!("這樣會分成 {parts} 片，超過可以記錄的片數，請把每一片設大一點。")
}

pub fn splitting() -> &'static str {
    "分割中"
}

pub fn got_shorter(name: impl std::fmt::Display) -> String {
    format!("「{name}」讀到一半變短了。")
}

pub fn cant_rename(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("改不了名稱「{name}」：{why}")
}

pub fn not_a_part(name: impl std::fmt::Display) -> String {
    format!("「{name}」不是分割檔。")
}

pub fn missing_parts(names: impl std::fmt::Display) -> String {
    format!("缺少分割片：{names}")
}

pub fn joining() -> &'static str {
    "合併中"
}

pub fn hash_mismatch(name: impl std::fmt::Display) -> String {
    format!("合併出來的內容跟「{name}.sha256」不符，沒有留下檔案。請重新取得分割片。")
}

pub fn not_verified(name: impl std::fmt::Display) -> String {
    format!("沒有核對：旁邊沒有可用的「{name}.sha256」，無法確認尾端的分割片有沒有少、內容對不對。")
}

pub fn reading() -> &'static str {
    "讀取中"
}

pub fn not_found() -> &'static str {
    "找不到了"
}

pub fn no_permission() -> &'static str {
    "沒有權限"
}

pub fn in_use() -> &'static str {
    "正在被其他程式使用"
}

pub fn disk_full() -> &'static str {
    "磁碟空間不足"
}

pub fn read_only_disk() -> &'static str {
    "磁碟是唯讀的"
}

/// 原本的原因後面再接一句。
pub fn error_then(why: impl std::fmt::Display, more: impl std::fmt::Display) -> String {
    format!("{why}。{more}")
}

pub fn not_text() -> &'static str {
    "這不是文字檔。"
}
