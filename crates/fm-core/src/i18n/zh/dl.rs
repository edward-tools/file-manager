//! fm-dl（B）。

pub fn file_replaced() -> &'static str {
    "檔案已經被換掉"
}

pub fn need_full_folder() -> &'static str {
    "存放位置要是完整路徑。"
}

pub fn folder_missing() -> &'static str {
    "存放的資料夾不存在或打不開。"
}

pub fn not_a_folder() -> &'static str {
    "存放位置不是資料夾。"
}

pub fn local_disk_only() -> &'static str {
    "只能下載到這台電腦的磁碟。要放到網路磁碟，請先下載到本機再複製。"
}

pub fn bad_sha() -> &'static str {
    "SHA-256 要是 64 個十六進位字。"
}

pub fn temp_size_wrong() -> &'static str {
    "暫存檔大小不對，沒有改成正式檔名。"
}

pub fn size_unknown() -> &'static str {
    "伺服器沒說大小，無法確認完整。"
}

pub fn no_mark_streams() -> &'static str {
    "這顆磁碟存不了「來自網際網路」的來源標記，打開前請自己確認來源。"
}

pub fn sha_mismatch() -> &'static str {
    "SHA-256 不符，沒有改成正式檔名。按「繼續」重新下載。"
}

pub fn no_temp_record() -> &'static str {
    "沒有暫存檔紀錄。"
}

pub fn mark_failed() -> &'static str {
    "沒辦法標記「來自網際網路」，沒有改成正式檔名。"
}

pub fn no_free_name() -> &'static str {
    "找不到可以用的檔名。"
}

pub fn one_at_a_time() -> &'static str {
    "這顆磁碟只能從頭一段一段寫，所以只用一條連線。"
}

pub fn disk_full() -> &'static str {
    "磁碟已滿，空出空間後按「繼續」。"
}

pub fn thread_died() -> &'static str {
    "下載執行緒意外結束。"
}

pub fn temp_gone() -> &'static str {
    "暫存檔不見了或已經被換掉。按「重新下載」從頭來。"
}

pub fn too_many_temps() -> &'static str {
    "同名的暫存檔太多。"
}

pub fn no_disk_info() -> &'static str {
    "讀不到這顆磁碟的資訊。"
}

pub fn part_kept() -> &'static str {
    "已下載的部分還留著。"
}

pub fn bad_range() -> &'static str {
    "伺服器回的區間不對。"
}

pub fn resume_refused() -> &'static str {
    "伺服器這次不接受續傳。稍後按「繼續」，或「重新下載」。"
}

pub fn compressed_response() -> &'static str {
    "伺服器回傳壓縮過的內容，沒有下載。"
}

pub fn retry_later(seconds: u64) -> String {
    format!("伺服器要求 {seconds} 秒後再試，請晚點按「繼續」。")
}

pub fn temp_closed() -> &'static str {
    "暫存檔已關閉。"
}

pub fn retried(times: u32, message: impl std::fmt::Display) -> String {
    format!("重試 {times} 次仍然失敗：{message}")
}

pub fn kept_slowing() -> &'static str {
    "伺服器一直要求放慢，先停下來。"
}

pub fn no_room_for_page() -> &'static str {
    "磁碟空間不夠，網頁沒有存下來。空出空間後按「繼續」。"
}

pub fn server_busy(status: u16) -> String {
    format!("伺服器忙碌中（{status}）。")
}

pub fn server_error_status(status: u16) -> String {
    format!("伺服器錯誤（{status}）。")
}

pub fn server_refused_status(status: u16) -> String {
    match status {
        404 => "伺服器說沒有這個檔案（404）。".to_owned(),
        _ => format!("伺服器拒絕（{status}）。"),
    }
}

pub fn bad_gzip() -> &'static str {
    "壓縮的網頁不完整或壞掉了。"
}

pub fn whole_for_part() -> &'static str {
    "伺服器對分段回了整份。"
}

pub fn short_data() -> &'static str {
    "收到的資料比伺服器說的少。"
}

pub fn page_too_big() -> &'static str {
    "網頁解開後超過 200 MB，停止下載。"
}

pub fn redirect_no_target() -> &'static str {
    "伺服器要求轉址，但沒有給新網址。"
}

pub fn redirect_insecure() -> &'static str {
    "伺服器要把加密連線轉到未加密的網址，已停止。"
}

pub fn too_many_redirects() -> &'static str {
    "轉址太多次。"
}

pub fn need_scheme() -> &'static str {
    "網址要以 http:// 或 https:// 開頭。"
}

pub fn http_only() -> &'static str {
    "只支援 http 與 https 網址。"
}

pub fn url_has_login() -> &'static str {
    "網址裡帶有帳號密碼，不下載。"
}

pub fn bad_host() -> &'static str {
    "網址的主機名稱或埠號不對。"
}

pub fn certificate_problem() -> &'static str {
    "伺服器的憑證有問題，已停止。"
}

pub fn timed_out() -> &'static str {
    "連線逾時。"
}

pub fn host_not_found() -> &'static str {
    "找不到這台伺服器。"
}

pub fn cant_connect() -> &'static str {
    "連不上伺服器。"
}

pub fn dropped() -> &'static str {
    "連線中斷。"
}

pub fn client_cert() -> &'static str {
    "伺服器要求用戶端憑證，不支援。"
}

pub fn no_proxy_settings(code: u32) -> String {
    format!("找不到網路代理的設定（{code}）。")
}

pub fn network_error(code: u32) -> String {
    format!("網路錯誤（{code}）。")
}

pub fn bad_header() -> &'static str {
    "伺服器給了不合法的標頭。"
}

pub fn bad_headers() -> &'static str {
    "伺服器的回應標頭不對。"
}

pub fn bad_response() -> &'static str {
    "伺服器的回應看不懂。"
}

pub fn proxy_wants_password() -> &'static str {
    "網路代理伺服器要另外輸入帳號密碼（407），這裡還不支援。\
     請找管理網路的人開放下載，或改用別的網路。"
}

pub fn proxy_old_windows() -> &'static str {
    "網路代理伺服器要求登入（407）。這台電腦的 Windows 比較舊，\
     沒辦法只把身分交給代理，所以沒有送出。請更新 Windows 或改用別的網路。"
}

pub fn site_wants_proxy() -> &'static str {
    "網站回了代理伺服器才會有的登入要求（407），沒有送出身分，已停止。"
}

pub fn proxy_refused() -> &'static str {
    "網路代理伺服器不接受目前 Windows 登入的身分（407）。\
     它可能要另外的帳號密碼（這裡還不支援），請找管理網路的人。"
}

pub fn read_temp(error: impl std::fmt::Display) -> String {
    format!("讀不到暫存檔：{error}")
}

pub fn write_disk(error: impl std::fmt::Display) -> String {
    format!("寫不進磁碟：{error}")
}

pub fn read_back(error: impl std::fmt::Display) -> String {
    format!("讀不回暫存檔：{error}")
}

pub fn write_progress(error: impl std::fmt::Display) -> String {
    format!("寫不了進度檔：{error}")
}

pub fn rename_failed(error: impl std::fmt::Display) -> String {
    format!("改不了檔名：{error}")
}

pub fn file_info(error: impl std::fmt::Display) -> String {
    format!("讀不到檔案資訊：{error}")
}

pub fn free_space(error: impl std::fmt::Display) -> String {
    format!("讀不到磁碟剩餘空間：{error}")
}

pub fn create_temp(error: impl std::fmt::Display) -> String {
    format!("建立不了暫存檔：{error}")
}

pub fn clear_temp(error: impl std::fmt::Display) -> String {
    format!("清不掉舊的暫存檔：{error}")
}

pub fn open_temp(error: impl std::fmt::Display) -> String {
    format!("開不了暫存檔：{error}")
}

pub fn fat32(size: impl std::fmt::Display) -> String {
    format!(
        "這顆磁碟是 FAT32，單一檔案最大 4 GB，這個檔案{size}放不下。\
         請改存到別顆磁碟，例如電腦的 C 槽。"
    )
}

pub fn fat32_size(gb: f64) -> String {
    format!("（{gb:.1} GB）")
}

pub fn disk_short(need: u64, free: u64) -> String {
    format!("磁碟空間不足：需要 {need} MB，只剩 {free} MB。")
}

pub fn cant_create_config(error: impl std::fmt::Display) -> String {
    format!("建立不了設定資料夾：{error}")
}

pub fn cant_save_records(error: impl std::fmt::Display) -> String {
    format!("存不了下載紀錄：{error}")
}

pub fn cant_read_records(error: impl std::fmt::Display) -> String {
    format!("讀不到下載紀錄：{error}")
}

pub fn records_broken(kept: impl std::fmt::Display) -> String {
    format!("下載紀錄壞了，舊的另存為 {kept}。")
}

pub fn not_kept() -> &'static str {
    "（沒有存成）"
}

pub fn unknown_command() -> &'static str {
    "看不懂的指令。"
}

pub fn ai_place_changed() -> &'static str {
    "存放的位置已經不是你允許的那一個，或是 AI 不能寫的地方，所以沒有寫入。"
}

pub fn ai_name_taken() -> &'static str {
    "視窗上列的檔名已經被用掉了，沒有寫入。"
}
