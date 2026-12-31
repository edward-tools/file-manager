//! fm-app 的壓縮、解壓、光碟（C）。

pub fn chain_left(count: usize) -> String {
    format!("剩下 {count} 個壓縮檔沒有解。")
}

pub fn password() -> &'static str {
    "密碼"
}

pub fn where_hint() -> &'static str {
    "解到哪個資料夾"
}

pub fn need_folder() -> &'static str {
    "位置要填一個資料夾的完整路徑。"
}

pub fn file_name() -> &'static str {
    "檔名"
}

pub fn put_hint() -> &'static str {
    "放在哪個資料夾"
}

pub fn no_password_hint() -> &'static str {
    "不設密碼就留空"
}

pub fn again_hint() -> &'static str {
    "再輸入一次"
}

pub fn need_name() -> &'static str {
    "要填檔名。"
}

pub fn bad_name_chars() -> &'static str {
    r#"檔名不可以有這些字元：\ / : * ? " < > |"#
}

pub fn passwords_differ() -> &'static str {
    "兩次輸入的密碼不一樣。"
}

pub fn filter() -> &'static str {
    "過濾"
}

pub fn mounting(name: &str) -> String {
    format!("正在掛載「{name}」…")
}

pub fn not_mounted(name: &str, why: &str) -> String {
    format!("沒有掛載「{name}」：{why}")
}

pub fn mount_no_answer() -> &'static str {
    "掛載沒有回應。"
}

pub fn ejecting() -> &'static str {
    "正在退出…"
}

pub fn ejected(drive: &str) -> String {
    format!("已退出 {drive}")
}

pub fn eject_no_answer() -> &'static str {
    "退出沒有回應。"
}

pub fn not_ejected(why: &str) -> String {
    format!("沒有退出：{why}")
}

pub fn still_busy_paste() -> &'static str {
    "有項目還在處理中，等它做完再貼上。"
}

pub fn archive_busy(name: &str) -> String {
    format!("「{name}」已經在處理中，等它做完再試。")
}

pub fn archive_busy_skipped(name: &str) -> String {
    format!("「{name}」已經在處理中，這次略過。")
}

pub fn check_failed() -> &'static str {
    "檢查沒有完成，沒有動任何檔案。"
}

pub fn same_name() -> &'static str {
    "已經有同名的項目。"
}

pub fn did_nothing(what: &str) -> String {
    format!("沒有做任何事：{what}")
}

pub fn cannot_undo_step() -> &'static str {
    "這一步不能復原了，再按 Ctrl+Z 會復原更早的動作。"
}

pub fn all_skipped() -> &'static str {
    "沒有解開任何檔案（全部略過）"
}

pub fn nothing_inside(name: &str) -> String {
    format!("「{name}」裡面沒有可以解的項目")
}

pub fn receiving() -> &'static str {
    "接收中"
}

pub fn stalled() -> &'static str {
    "沒有回應，還不確定有沒有做完"
}

pub fn stopping() -> &'static str {
    "正在停止…"
}

pub fn queued() -> &'static str {
    "排隊中"
}

pub fn paused() -> &'static str {
    "已暫停"
}

pub fn pause() -> &'static str {
    "暫停"
}

pub fn resume() -> &'static str {
    "繼續"
}

pub fn start_now() -> &'static str {
    "立刻開始"
}

pub fn working() -> &'static str {
    "進行中"
}

pub fn items_done(done: usize, total: usize) -> String {
    format!("（{done}／{total}）")
}

pub fn waiting_you() -> &'static str {
    "等你回答"
}

pub fn band_doing(title: &str, status: &str) -> String {
    format!("正在{title}：{status}")
}

pub fn band_paused(title: &str, percent: Option<u64>) -> String {
    match percent {
        Some(n) => format!("已暫停：{title}：{n}%"),
        None => format!("已暫停：{title}"),
    }
}

pub fn queued_count(count: usize) -> String {
    format!("{count} 個排隊中")
}

pub fn panel_jobs(count: usize) -> String {
    format!("檔案動作（{count}）")
}

pub fn panel_transfers(count: usize) -> String {
    format!("傳輸（{count}）")
}

pub fn panel_downloads(count: usize) -> String {
    format!("下載（{count}）")
}

pub fn band_checking(title: &str) -> String {
    format!("正在檢查：{title}")
}

pub fn band_ai(prefix: &str, title: &str, status: &str) -> String {
    format!("{prefix}{title}：{status}")
}

pub fn collapse() -> &'static str {
    "收起"
}

pub fn expand_more(count: usize) -> String {
    format!("展開（{count}）")
}

pub fn expand() -> &'static str {
    "展開"
}

pub fn undo() -> &'static str {
    "復原"
}

pub fn cancel() -> &'static str {
    "取消"
}

pub fn checking() -> &'static str {
    "正在檢查"
}

pub fn report_line(name: &str, text: &str) -> String {
    format!("{name}：{text}")
}

pub fn close() -> &'static str {
    "關閉"
}

pub fn from_ai() -> &'static str {
    "AI 要求。密碼只在這裡使用，不會交給 AI。"
}

pub fn high_ratio(unpacked: &str, packed: &str) -> String {
    format!("解開後有 {unpacked} 以上，壓縮檔本身只有 {packed}。壓縮率高得不尋常。")
}

pub fn too_many(items: u64) -> String {
    format!("裡面有超過 {items} 個項目。")
}

pub fn needs_password() -> &'static str {
    "需要密碼。"
}

pub fn enter_password() -> &'static str {
    "輸入密碼"
}

pub fn has_password(name: &str) -> String {
    format!("「{name}」有密碼。")
}

pub fn wrong_password() -> &'static str {
    "密碼不對，請再試一次。"
}

pub fn ok() -> &'static str {
    "確定"
}

pub fn continue_title() -> &'static str {
    "要繼續解壓縮嗎？"
}

pub fn proceed() -> &'static str {
    "繼續"
}

pub fn over_limit(why: &str) -> String {
    format!("解到一半超過上限。{why}")
}

pub fn stop() -> &'static str {
    "停下來"
}

pub fn keep_extracting() -> &'static str {
    "繼續解"
}

pub fn location() -> &'static str {
    "位置"
}

pub fn browse() -> &'static str {
    "瀏覽…"
}

pub fn extract_to(name: &str) -> String {
    format!("「{name}」解壓縮到")
}

pub fn extract() -> &'static str {
    "解壓縮"
}

pub fn compress_title(count: usize) -> String {
    format!("壓縮 {count} 個項目")
}

pub fn fast() -> &'static str {
    "快"
}

pub fn normal() -> &'static str {
    "標準"
}

pub fn smallest() -> &'static str {
    "最小"
}

pub fn format() -> &'static str {
    "格式"
}

pub fn level() -> &'static str {
    "壓縮程度"
}

pub fn confirm_password() -> &'static str {
    "確認密碼"
}

pub fn zip_hint() -> &'static str {
    "有密碼的 ZIP，Windows 內建的可能打不開。"
}

pub fn unicode_hint() -> &'static str {
    "密碼有中文等非英數的字，別的程式可能打不開。"
}

pub fn no_password_format() -> &'static str {
    "這個格式不能設密碼。"
}

pub fn compress() -> &'static str {
    "壓縮"
}

pub fn contents_of(name: &str) -> String {
    format!("「{name}」的內容")
}

pub fn loading() -> &'static str {
    "讀取中…"
}

pub fn cannot_read(why: &str) -> String {
    format!("讀不出內容：{why}")
}

pub fn encrypted_contents() -> &'static str {
    "內容有加密，請輸入密碼。"
}

pub fn top_level() -> &'static str {
    "最上層"
}

pub fn up() -> &'static str {
    "上一層"
}

pub fn encoding_auto() -> &'static str {
    "自動"
}

pub fn encoding_western() -> &'static str {
    "西歐"
}

pub fn name_encoding() -> &'static str {
    "檔名編碼"
}

pub fn partial_list() -> &'static str {
    "項目太多或太大，只列出一部分。"
}

pub fn list_all() -> &'static str {
    "全部列出"
}

pub fn column_name() -> &'static str {
    "名稱"
}

pub fn column_size() -> &'static str {
    "大小"
}

pub fn column_modified() -> &'static str {
    "修改時間"
}

pub fn footer_into(total: usize, chosen: usize, into: &str) -> String {
    format!("共 {total} 項，選了 {chosen} 項。解到 {into}")
}

pub fn footer(total: usize) -> String {
    format!("共 {total} 項")
}

pub fn extract_selected() -> &'static str {
    "解壓縮選取的項目"
}

pub fn not_extractable(name: &str, why: &str) -> String {
    format!("{name}（不會解：{why}）")
}

pub fn expand_short() -> &'static str {
    "展開"
}

pub fn collapse_short() -> &'static str {
    "收起"
}
