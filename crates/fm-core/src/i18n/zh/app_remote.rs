//! fm-app 的遠端連線與傳輸（B）。

pub fn no_service() -> &'static str {
    "這個版本沒有遠端連線。"
}

pub fn deleted_site() -> &'static str {
    "已刪除的連線"
}

pub fn save_list_failed(error: impl std::fmt::Display) -> String {
    format!("連線清單存不進去：{error}")
}

pub fn changed_elsewhere() -> &'static str {
    "連線設定在另一個視窗改過了，按「重新連線」。"
}

pub fn site_deleted() -> &'static str {
    "這筆連線已經刪除。"
}

pub fn connect_cancelled() -> &'static str {
    "已取消連線。"
}

pub fn disconnected() -> &'static str {
    "已中斷連線。"
}

pub fn unreadable_name() -> &'static str {
    "這個名稱讀不出來，不能開啟。"
}

pub fn link_not_followed() -> &'static str {
    "這是連結，不會跟進去。"
}

pub fn special_file() -> &'static str {
    "這種特殊檔案不能開啟。"
}

pub fn copied_paths(n: usize) -> String {
    format!("已複製 {} 個路徑", n)
}

pub fn no_match() -> &'static str {
    "找不到符合的遠端路徑或連線。"
}

pub fn port_hint() -> &'static str {
    "不填就自動找"
}

pub fn copy_of(name: impl std::fmt::Display) -> String {
    format!("{} 的副本", name)
}

pub fn example_nas() -> &'static str {
    "例如：家裡的 NAS"
}

pub fn name_or_ip() -> &'static str {
    "名稱或 IP"
}

pub fn user_name() -> &'static str {
    "帳號"
}

pub fn key_path() -> &'static str {
    "金鑰檔的完整路徑"
}

pub fn start_hint() -> &'static str {
    "不填就開伺服器給的位置"
}

pub fn example_root() -> &'static str {
    "例如 /srv/share"
}

pub fn bad_ai_root() -> &'static str {
    "「AI 只能用這個資料夾底下」要用 / 開頭，不能有「..」；不限就留空。"
}

pub fn gone_not_saved() -> &'static str {
    "這個連線已經刪掉了，沒有儲存。"
}

pub fn settings_changed() -> &'static str {
    "連線設定改過了，按「重新連線」。"
}

pub fn delete_busy() -> &'static str {
    "這個連線還有傳輸沒做完，做完或取消後再刪。"
}

pub fn close_direct() -> &'static str {
    "直接上傳的會刪掉傳到一半的檔案"
}

pub fn close_overwriting() -> &'static str {
    "；正在直接蓋掉的原檔會不完整或不見"
}

pub fn sentence_end() -> &'static str {
    "。"
}

pub fn close_early() -> &'static str {
    "剛開始上傳的還不確定能不能接著傳。"
}

pub fn close_kept(after_other: bool) -> &'static str {
    let _ = after_other;
    "傳到一半的檔案會留著，下次可以接著傳。"
}

pub fn close_other() -> &'static str {
    "其他"
}

pub fn close_copying() -> &'static str {
    "在主機上複製的停下來：複製好的留著，沒寫完的檔案會刪掉，不能接著傳。"
}

pub fn close_changing() -> &'static str {
    "正在刪除（搬移、改名）的會停在一半，已經做完的不會復原。"
}

pub fn close_body(n: usize, what: impl std::fmt::Display) -> String {
    format!("還有 {} 個在做。停下來的話，{what}", n)
}

pub fn quoted(name: impl std::fmt::Display) -> String {
    format!("「{}」", name)
}

pub fn items_count(n: usize) -> String {
    format!(" {} 個項目", n)
}

pub fn verb_create() -> &'static str {
    "新增資料夾"
}

pub fn verb_rename() -> &'static str {
    "改名"
}

pub fn verb_delete() -> &'static str {
    "刪除"
}

pub fn verb_download() -> &'static str {
    "下載"
}

pub fn new_folder_named(name: impl std::fmt::Display) -> String {
    format!("新增資料夾「{name}」")
}

pub fn rename_to(from: impl std::fmt::Display, name: impl std::fmt::Display) -> String {
    format!("把「{}」改名為「{name}」", from)
}

pub fn move_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("搬移{}到 {into}", what)
}

pub fn delete_what(what: impl std::fmt::Display) -> String {
    format!("刪除{}", what)
}

pub fn upload_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("上傳{}到 {into}", what)
}

pub fn download_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("下載{}到 {}", what, into)
}

pub fn from_start() -> &'static str {
    "按「繼續」會再傳沒做完的；直接上傳的檔案要從頭傳。"
}

pub fn two_servers() -> &'static str {
    "兩台遠端主機之間不能直接傳，先下載到本機再上傳。"
}

pub fn already_running() -> &'static str {
    "一樣的動作還在做。"
}

pub fn connection_gone() -> &'static str {
    "這筆連線已經不在了。"
}

pub fn cancelled_sentence() -> &'static str {
    "已取消。"
}

pub fn remembered_no_rename(name: impl std::fmt::Display) -> String {
    format!("已記住這台不能改名：{name}")
}

pub fn remembered_hint() -> &'static str {
    "之後直接用正式名稱上傳。可以在連線設定的進階取消。"
}

pub fn nothing_done(title: impl std::fmt::Display) -> String {
    format!("沒有做任何事：{}", title)
}

pub fn resume_partial() -> &'static str {
    "做到一半的檔案留著，按「繼續」可以接著傳。"
}

pub fn not_resumed(title: impl std::fmt::Display) -> String {
    format!("還沒接著做：{}", title)
}

pub fn name_exists() -> &'static str {
    "已經有同名的項目。"
}

pub fn uncertain_result(message: impl std::fmt::Display) -> String {
    format!("不確定有沒有完成：{message}")
}

pub fn cancelled_head() -> &'static str {
    "已取消"
}

pub fn cancelled_after(done: u32) -> String {
    format!("已取消，做完 {done} 個")
}

pub fn skipped_tail(skipped: u32) -> String {
    format!("，略過 {skipped} 個")
}

pub fn uncertain_mark() -> &'static str {
    "不確定"
}

pub fn uncertain_head() -> &'static str {
    "不確定有沒有完成"
}

pub fn backup_left() -> &'static str {
    "傳好了，但舊檔的備份刪不掉"
}

pub fn temp_left() -> &'static str {
    "傳好了，但有暫存檔刪不掉"
}

pub fn moved_backup_left() -> &'static str {
    "搬好了，但舊檔的備份刪不掉"
}

pub fn not_all_done() -> &'static str {
    "沒有全部完成"
}

pub fn head_title(head: impl std::fmt::Display, title: impl std::fmt::Display) -> String {
    format!("{head}：{}", title)
}

pub fn ai_not_all_done(prefix: impl std::fmt::Display, title: impl std::fmt::Display) -> String {
    format!("沒有全部完成：{}{title}", prefix)
}

pub fn reconnect_first() -> &'static str {
    "已經中斷連線，先按「重新連線」。"
}

pub fn one_rename() -> &'static str {
    "遠端一次只能改一個名稱。"
}

pub fn name_label() -> &'static str {
    "名稱"
}

pub fn bad_name() -> &'static str {
    "名稱不能空白、不能是 . 或 ..，也不能有 /。"
}

pub fn no_downloads_folder() -> &'static str {
    "找不到「下載」資料夾。開雙欄後用「下載到另一欄」。"
}

pub fn cut_count(count: usize) -> String {
    format!("已剪下 {count} 個，貼上後才會搬移")
}

pub fn copied_count(count: usize) -> String {
    format!("已複製 {count} 個，貼到同一台主機是複製，貼到本機資料夾就是下載")
}

pub fn upload_copies() -> &'static str {
    "上傳是複製，本機的檔案不會被搬走。"
}

pub fn not_pasted(error: impl std::fmt::Display) -> String {
    format!("沒有貼上：{}", error)
}

pub fn clipboard_empty() -> &'static str {
    "剪貼簿裡沒有檔案。"
}

pub fn download_copies() -> &'static str {
    "下載是複製，遠端的檔案不會被刪掉。"
}

pub fn done_created(n: u32) -> String {
    format!("已新增資料夾 {n} 個")
}

pub fn done_renamed(n: u32) -> String {
    format!("已改名 {n} 個")
}

pub fn done_moved(n: u32) -> String {
    format!("已搬移 {n} 個")
}

pub fn done_deleted(n: u32) -> String {
    format!("已刪除 {n} 個")
}

pub fn done_uploaded(n: u32) -> String {
    format!("已上傳 {n} 個")
}

pub fn done_downloaded(n: u32) -> String {
    format!("已下載 {n} 個")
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

pub fn stopping() -> &'static str {
    "正在停止…"
}

pub fn checking() -> &'static str {
    "正在檢查"
}

pub fn done_of_total(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("{}／{}", done, total)
}

pub fn item_of(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("第 {}／{} 個", done, total)
}

pub fn per_second(size: impl std::fmt::Display) -> String {
    format!("{}/秒", size)
}

pub fn in_progress() -> &'static str {
    "進行中"
}

pub fn part_gap() -> &'static str {
    "　"
}

pub fn remote_heading() -> &'static str {
    "遠端連線"
}

pub fn disconnect() -> &'static str {
    "中斷連線"
}

pub fn edit() -> &'static str {
    "編輯"
}

pub fn copy() -> &'static str {
    "複製"
}

pub fn new_connection() -> &'static str {
    "新增連線"
}

pub fn type_label() -> &'static str {
    "類型"
}

pub fn auto() -> &'static str {
    "自動"
}

pub fn ftps_implicit() -> &'static str {
    "FTPS（990）"
}

pub fn host() -> &'static str {
    "主機"
}

pub fn port() -> &'static str {
    "埠"
}

pub fn login_method() -> &'static str {
    "登入方式"
}

pub fn password() -> &'static str {
    "密碼"
}

pub fn key_file() -> &'static str {
    "金鑰檔"
}

pub fn ssh_agent() -> &'static str {
    "Windows 的 SSH 代理程式"
}

pub fn start_at() -> &'static str {
    "開啟位置"
}

pub fn ai_allowed() -> &'static str {
    "AI 可以用"
}

pub fn ai_root_label() -> &'static str {
    "AI 只能用這個資料夾底下（留空＝不限）"
}

pub fn clear_password() -> &'static str {
    "清除記住的密碼"
}

pub fn ftp_warning() -> &'static str {
    "FTP 沒有加密：密碼和檔案內容在路上都看得到。\
                         能用 SFTP 或 FTPS 就不要用它。"
}

pub fn use_anyway_confirm() -> &'static str {
    "我知道，還是要用"
}

pub fn advanced() -> &'static str {
    "進階"
}

pub fn name_encoding() -> &'static str {
    "檔名編碼"
}

pub fn tls_version() -> &'static str {
    "TLS 版本"
}

pub fn tls12_only() -> &'static str {
    "只用 1.2"
}

pub fn tls_note() -> &'static str {
    "連線時伺服器需要 1.2 會自動改成這樣；選「自動」可以改回。"
}

pub fn direct_upload() -> &'static str {
    "直接用正式名稱上傳（伺服器不准改名或刪除時用）"
}

pub fn identity() -> &'static str {
    "主機身分"
}

pub fn clear_identity() -> &'static str {
    "清除記住的主機身分"
}

pub fn no_identity() -> &'static str {
    "沒有記住的主機身分，下次連線時會再確認。"
}

pub fn connection_settings() -> &'static str {
    "連線設定"
}

pub fn password_later() -> &'static str {
    "密碼不在這裡填，連線時才會問。"
}

pub fn save() -> &'static str {
    "儲存"
}

pub fn remove_title() -> &'static str {
    "刪除這個連線？"
}

pub fn remove_body() -> &'static str {
    "存的密碼會一起刪掉。遠端主機上的檔案不會動。"
}

pub fn force_disconnect() -> &'static str {
    "強制中斷"
}

pub fn disconnect_ok() -> &'static str {
    "中斷"
}

pub fn ai_wants_connect() -> &'static str {
    "AI 要求連線"
}

pub fn passphrase_word() -> &'static str {
    "通行碼"
}

pub fn remember_passphrase() -> &'static str {
    "記住通行碼"
}

pub fn remember_password() -> &'static str {
    "記住密碼"
}

pub fn connect_to(name: impl std::fmt::Display) -> String {
    format!("連到「{name}」")
}

pub fn connect() -> &'static str {
    "連線"
}

pub fn plain_site_title() -> &'static str {
    "這個連線用沒有加密的 FTP"
}

pub fn plain_body() -> &'static str {
    "密碼和檔案內容在路上都看得到。"
}

pub fn plain_port_title() -> &'static str {
    "這個埠只有沒有加密的 FTP"
}

pub fn plain_port_body() -> &'static str {
    "只試了你填的埠；把埠清空會連其他埠一起找。用一般 FTP，密碼和檔案內容在路上都看得到。"
}

pub fn plain_host_title() -> &'static str {
    "這台只有沒有加密的 FTP"
}

pub fn plain_host_body() -> &'static str {
    "這台沒有 SFTP 或 FTPS。用一般 FTP，密碼和檔案內容在路上都看得到。"
}

pub fn use_anyway() -> &'static str {
    "還是要用"
}

pub fn first_time() -> &'static str {
    "這是第一次連到這台主機。下面的指紋和管理者給你的一樣，才按「信任並連線」。"
}

pub fn key_type() -> &'static str {
    "金鑰類型"
}

pub fn fingerprint() -> &'static str {
    "指紋"
}

pub fn known_hosts() -> &'static str {
    "你的 known_hosts 裡已經有同一把金鑰。"
}

pub fn trust_host_title() -> &'static str {
    "要信任這台主機嗎？"
}

pub fn trust_connect() -> &'static str {
    "信任並連線"
}

pub fn untrusted_cert(reason: impl std::fmt::Display) -> String {
    format!("Windows 不信任這張憑證：{reason}")
}

pub fn self_signed_note() -> &'static str {
    "自己架的 NAS 常是這樣。指紋和主機上看到的一樣，才按「信任並連線」。"
}

pub fn issued_to() -> &'static str {
    "發給"
}

pub fn issued_by() -> &'static str {
    "發行者"
}

pub fn valid_period() -> &'static str {
    "有效期間"
}

pub fn date_range(from: impl std::fmt::Display, to: impl std::fmt::Display) -> String {
    format!("{} 到 {}", from, to)
}

pub fn trust_cert_title() -> &'static str {
    "要信任這張憑證嗎？"
}

pub fn cancel() -> &'static str {
    "取消"
}

pub fn identity_changed_title() -> &'static str {
    "主機的身分變了，已經停下來"
}

pub fn identity_changed_body(name: impl std::fmt::Display) -> String {
    format!(
        "「{}」的身分和上次記下的不一樣。可能是主機重裝過，也可能有人冒充它。",
        name
    )
}

pub fn new_fingerprint() -> &'static str {
    "新的指紋"
}

pub fn identity_advice() -> &'static str {
    "先向管理者確認。確定沒問題，到「連線設定 → 進階」清除記住的主機身分，再連一次。"
}

pub fn open_settings() -> &'static str {
    "開啟連線設定"
}

pub fn close() -> &'static str {
    "關閉"
}

pub fn unfinished_title() -> &'static str {
    "還有傳輸沒做完"
}

pub fn keep_open() -> &'static str {
    "不關了"
}

pub fn stop_close() -> &'static str {
    "停止並關閉"
}

pub fn path_message(path: impl std::fmt::Display, message: impl std::fmt::Display) -> String {
    format!("{}：{}", path, message)
}

pub fn and_more(count: usize) -> String {
    format!("…還有 {} 個", count)
}

pub fn includes_folders(folders: usize) -> String {
    format!("其中 {folders} 個是資料夾，裡面的東西也會一起刪。")
}

pub fn delete_title(count: usize) -> String {
    format!("永久刪除 {count} 個項目？")
}

pub fn no_recycle_gone() -> &'static str {
    "遠端沒有資源回收筒，刪掉就不能復原。"
}

pub fn no_recycle() -> &'static str {
    "遠端沒有資源回收筒。"
}

pub fn delete_forever() -> &'static str {
    "永久刪除"
}

pub fn check_first() -> &'static str {
    "先看一下"
}

pub fn ask_continue() -> &'static str {
    "要繼續嗎？"
}

pub fn others_continue(count: usize) -> String {
    format!("其他 {} 個要繼續嗎？", count)
}

pub fn continue_button() -> &'static str {
    "繼續"
}

pub fn skip() -> &'static str {
    "略過"
}

pub fn keep_both() -> &'static str {
    "兩個都留"
}

pub fn replace() -> &'static str {
    "取代"
}

pub fn apply_all() -> &'static str {
    "全部套用："
}

pub fn replace_upload() -> &'static str {
    "取代：遠端原本的檔案會消失，不能復原。"
}

pub fn replace_download() -> &'static str {
    "取代：電腦裡原本的檔案會進資源回收筒。"
}

pub fn same_names(count: usize) -> String {
    format!("有 {count} 個同名的項目")
}

pub fn ok() -> &'static str {
    "確定"
}

pub fn quoted_size(name: impl std::fmt::Display, size: impl std::fmt::Display) -> String {
    format!("「{}」{}", name, size)
}

pub fn in_parentheses(size: impl std::fmt::Display) -> String {
    format!("（{}）", size)
}

pub fn ask_download() -> &'static str {
    "要下載嗎？"
}

pub fn download_to_folder(folder: impl std::fmt::Display) -> String {
    format!("下載到 {}", folder)
}

pub fn no_auto_open() -> &'static str {
    "下載好不會自動開啟。"
}

pub fn waiting_you() -> &'static str {
    "等你回答"
}

pub fn name_text(name: impl std::fmt::Display, text: impl std::fmt::Display) -> String {
    format!("{name}：{}", text)
}

pub fn edit_ask(name: impl std::fmt::Display) -> String {
    format!("「{name}」已修改，上傳回去？")
}

pub fn edit_carried(
    name: impl std::fmt::Display,
    site: impl std::fmt::Display,
    path: impl std::fmt::Display,
) -> String {
    format!("「{name}」的修改還沒上傳（來自 {site}：{path}）")
}

pub fn edit_upload() -> &'static str {
    "上傳"
}

pub fn edit_not_now() -> &'static str {
    "先不要"
}

pub fn edit_keep() -> &'static str {
    "另存"
}

pub fn edit_discard() -> &'static str {
    "丟掉"
}

pub fn edit_changed_title() -> &'static str {
    "遠端那份被改過"
}

pub fn edit_changed(name: impl std::fmt::Display) -> String {
    format!("伺服器上的「{name}」跟下載時不一樣了。")
}

pub fn edit_gone(name: impl std::fmt::Display) -> String {
    format!("伺服器上的「{name}」已經不在了。")
}

pub fn edit_overwrite() -> &'static str {
    "蓋過去"
}

pub fn edit_new_name() -> &'static str {
    "另存新名"
}

pub fn edit_uploaded(name: impl std::fmt::Display) -> String {
    format!("已把「{name}」上傳回去")
}

pub fn edit_saved(path: impl std::fmt::Display) -> String {
    format!("已另存到 {path}")
}

pub fn edit_discarded() -> &'static str {
    "修改過的副本已丟到資源回收筒"
}

pub fn edit_name() -> &'static str {
    "這個檔名在這台電腦上存不了原樣，不能編輯。"
}

pub fn edit_no_folder(why: impl std::fmt::Display) -> String {
    format!("存不了編輯用的副本：{why}")
}

pub fn edit_not_saved(why: impl std::fmt::Display) -> String {
    format!("沒做成：{why}")
}

pub fn edit_fetching(name: impl std::fmt::Display) -> String {
    format!("下載「{name}」來編輯")
}

pub fn edit_no_site(name: impl std::fmt::Display) -> String {
    format!("「{name}」已修改，但原本的連線已經刪掉了。")
}

pub fn copy_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("複製{}到 {}", what, into)
}

pub fn done_copied(n: u32) -> String {
    format!("已複製 {n} 個")
}

pub fn via_this_pc() -> &'static str {
    "經過這台電腦"
}

pub fn links_skipped_tail(n: usize) -> String {
    format!("，捷徑與類型不明的略過 {n} 個")
}
