//! fm-net（B）。

pub fn no_sftp_used_ftp() -> &'static str {
    "這台沒有開 SFTP，改用沒有加密的 FTP"
}

pub fn no_sftp_used_ftps() -> &'static str {
    "這台沒有開 SFTP，改用 FTPS"
}

pub fn cred_save_failed(code: i32) -> String {
    format!("密碼存不進 Windows 認證管理員（0x{:08X}）。", code)
}

pub fn cred_delete_failed(code: i32) -> String {
    format!("認證管理員裡的密碼刪不掉（0x{:08X}）。", code)
}

pub fn heard_ssh() -> &'static str {
    "是 SSH"
}

pub fn heard_ftp() -> &'static str {
    "是 FTP"
}

pub fn heard_silent() -> &'static str {
    "連得上但沒有回應"
}

pub fn heard_unreachable() -> &'static str {
    "連不上"
}

pub fn heard_dropped() -> &'static str {
    "連上就斷了"
}

pub fn heard_code(other: impl std::fmt::Display) -> String {
    format!("回了代碼 {other}")
}

pub fn heard_garbled() -> &'static str {
    "回的內容看不懂"
}

pub fn line_dropped() -> &'static str {
    "斷線了"
}

pub fn dropped_or_garbled() -> &'static str {
    "斷線了或回的內容看不懂"
}

pub fn no_answer() -> &'static str {
    "太久沒有回應"
}

pub fn ssh_only_login(port: impl std::fmt::Display) -> String {
    format!(
        "金鑰與 SSH 代理程式只能用在 SFTP，但這台的埠 {port} 開的是 FTP。請改用密碼登入，或在主機上打開 SFTP。"
    )
}

pub fn auth_tls_failed(why: impl std::fmt::Display) -> String {
    format!(
        "要求加密（AUTH TLS）的時候伺服器{why}，不能確定它有沒有加密，所以停下來。不會改用沒有加密的方式。"
    )
}

pub fn port_heard(port: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("埠 {port} {why}")
}

pub fn detect_failed(tried: impl std::fmt::Display) -> String {
    format!(
        "自動判斷找不到能用的服務。試過：{}。可以到連線設定自己選類型與埠。",
        tried
    )
}

pub fn tried_gap() -> &'static str {
    "、"
}

pub fn no_encrypted_answer() -> &'static str {
    "沒有回應加密連線"
}

pub fn no_settings() -> &'static str {
    "找不到這個連線的設定。"
}

pub fn internal_error() -> &'static str {
    "連線程式發生內部錯誤。"
}

pub fn check_expired() -> &'static str {
    "檢查結果已經失效，請重做一次。"
}

pub fn bad_start_folder() -> &'static str {
    "連線設定的起始資料夾寫法不對。"
}

pub fn too_many() -> &'static str {
    "伺服器說同時連線太多。"
}

pub fn not_bytes() -> &'static str {
    "不是位元組字串"
}

pub fn connection_dropped() -> &'static str {
    "連線已經中斷。"
}

pub fn server_silent() -> &'static str {
    "伺服器太久沒有回應。"
}

pub fn connection_dropped_kind(kind: impl std::fmt::Display) -> String {
    format!("連線中斷（{}）。", kind)
}

pub fn data_tls_failed(why: impl std::fmt::Display) -> String {
    format!("資料連線的加密談不成（{}）。", why)
}

pub fn server_closed(text: impl std::fmt::Display) -> String {
    format!("伺服器中斷了連線（{text}）。")
}

pub fn data_failed(text: impl std::fmt::Display) -> String {
    format!("資料連線失敗（{text}）。")
}

pub fn data_refused(text: impl std::fmt::Display) -> String {
    format!("伺服器不接受這條資料連線（{text}）。")
}

pub fn login_refused_530() -> &'static str {
    "伺服器不接受登入（代碼 530）。"
}

pub fn server_full(text: impl std::fmt::Display) -> String {
    format!("伺服器空間不足（{text}）。")
}

pub fn not_supported_text(text: impl std::fmt::Display) -> String {
    format!("伺服器不支援（{text}）。")
}

pub fn server_refused(text: impl std::fmt::Display) -> String {
    format!("伺服器拒絕（{text}）。")
}

pub fn server_error(text: impl std::fmt::Display) -> String {
    format!("伺服器回了錯誤（{text}）。")
}

pub fn ftp_garbled() -> &'static str {
    "伺服器回的內容看不懂。"
}

pub fn ftp_error(other: impl std::fmt::Display) -> String {
    format!("FTP 錯誤：{other}")
}

pub fn cant_connect(
    host: impl std::fmt::Display,
    port: impl std::fmt::Display,
    why: impl std::fmt::Display,
) -> String {
    format!("連不到 {host}:{}（{why}）。", port)
}

pub fn timed_out() -> &'static str {
    "逾時"
}

pub fn tls_failed(why: impl std::fmt::Display) -> String {
    format!("加密談不成（{why}）。不會改用沒有加密的方式。")
}

pub fn login_refused(code: impl std::fmt::Display) -> String {
    format!("伺服器不接受登入（代碼 {}）。", code)
}

pub fn cert_changed() -> &'static str {
    "伺服器的憑證跟剛才不同，已經停止連線。"
}

pub fn name_not_encodable() -> &'static str {
    "名稱裡有這個連線的編碼表示不了的字。"
}

pub fn name_unsendable() -> &'static str {
    "名稱裡有不能送出的字元。"
}

pub fn listing_unreadable() -> &'static str {
    "這個資料夾的列表格式看不懂，無法確認檔案在不在。"
}

pub fn info_unreadable() -> &'static str {
    "伺服器回的檔案資訊看不懂。"
}

pub fn unlisted_unsure() -> &'static str {
    "伺服器上有這個名稱的檔，但清單沒有列出它，無法確認是不是捷徑，沒有動手。"
}

pub fn parent_unlisted_unsure() -> &'static str {
    "上層資料夾的清單裡沒有它，無法確認是不是捷徑，沒有動手。"
}

pub fn denied_530() -> &'static str {
    "沒有權限（伺服器回代碼 530）。"
}

pub fn no_atomic_replace() -> &'static str {
    "FTP 沒有一步取代的指令。"
}

pub fn resume_out_of_range() -> &'static str {
    "續傳位置超出範圍。"
}

pub fn half_size_mismatch() -> &'static str {
    "伺服器上的半檔大小跟預期不同，不能接著傳。"
}

pub fn upload_dropped() -> &'static str {
    "上傳已經中斷。"
}

pub fn upload_dropped_kind(kind: impl std::fmt::Display) -> String {
    format!("上傳中斷（{}）。", kind)
}

pub fn connection_closed() -> &'static str {
    "連線已經關閉。"
}

pub fn cert_revoked(shown: impl std::fmt::Display) -> String {
    format!("伺服器的憑證已經被撤銷，停止連線（{}）。", shown)
}

pub fn cert_mismatch(shown: impl std::fmt::Display) -> String {
    format!(
        "伺服器的憑證跟之前確認過的不同，已經停止連線（現在是 {}）。",
        shown
    )
}

pub fn password_word() -> &'static str {
    "密碼"
}

pub fn bad_login_reason() -> &'static str {
    "帳號或密碼不對"
}

pub fn plain_not_accepted() -> &'static str {
    "一般 FTP 沒有加密，要先在連線設定確認過才會連。"
}

pub fn ftp_password_only() -> &'static str {
    "FTP 與 FTPS 只能用密碼登入。"
}

pub fn user_unsendable() -> &'static str {
    "帳號裡有不能送出的字元。"
}

pub fn cert_unreadable() -> &'static str {
    "（讀不出來）"
}

pub fn why_unknown_issuer() -> &'static str {
    "發行者不受 Windows 信任（例如 NAS 自簽憑證）"
}

pub fn why_expired() -> &'static str {
    "憑證已過期"
}

pub fn why_not_yet() -> &'static str {
    "憑證還沒生效"
}

pub fn why_name() -> &'static str {
    "憑證上的名稱跟主機不符"
}

pub fn why_revoked() -> &'static str {
    "憑證已被撤銷"
}

pub fn why_other_debug(other: impl std::fmt::Debug) -> String {
    format!("憑證驗證沒過（{other:?}）")
}

pub fn why_other(other: impl std::fmt::Display) -> String {
    format!("憑證驗證沒過（{other}）")
}

pub fn why_self_signed() -> &'static str {
    "自簽憑證"
}

pub fn why_gap() -> &'static str {
    "；"
}

pub fn cert_store_failed(e: impl std::fmt::Display) -> String {
    format!("讀不到 Windows 憑證庫（{e}）。")
}

pub fn why_not_confirmed() -> &'static str {
    "憑證跟確認過的那一張不同"
}

pub fn tls_setup_failed(e: impl std::fmt::Display) -> String {
    format!("加密設定失敗（{e}）。")
}

pub fn unknown_command() -> &'static str {
    "看不懂的指令。請確認 fm.exe 與 fm-net.exe 是同一版。"
}

pub fn internal_error_at(at: impl std::fmt::Display) -> String {
    format!("連線程式發生內部錯誤（{at}）。")
}

pub fn remote_start_failed(error: impl std::fmt::Display) -> String {
    format!("連線功能啟動失敗：{error}")
}

pub fn bin_check_silent() -> &'static str {
    "檢查資源回收筒沒有回應。"
}

pub fn not_recycled() -> &'static str {
    "沒有丟進資源回收筒。"
}

pub fn recycle_silent() -> &'static str {
    "丟進資源回收筒沒有回應。"
}

pub fn local_disk_full() -> &'static str {
    "本機磁碟空間不夠。清出空間後再做一次，會接著傳。"
}

pub fn local_denied() -> &'static str {
    "本機沒有權限寫入或讀取。"
}

pub fn local_in_use() -> &'static str {
    "檔案正在被別的程式使用。關掉它之後再試。"
}

pub fn local_not_found() -> &'static str {
    "本機找不到這個檔案或資料夾。"
}

pub fn local_exists() -> &'static str {
    "本機已經有同名的項目。"
}

pub fn local_io_failed(error: impl std::fmt::Display) -> String {
    format!("本機檔案讀寫失敗（{error}）。")
}

pub fn changed_since_listed() -> &'static str {
    "這個項目在畫面列出之後變了，請重新整理再試。"
}

pub fn target_not_folder() -> &'static str {
    "目的地不是資料夾。"
}

pub fn target_gone() -> &'static str {
    "目的地的資料夾不見了。"
}

pub fn already_gone() -> &'static str {
    "伺服器上已經沒有這個項目了。"
}

pub fn server_has_link() -> &'static str {
    "伺服器上同名的是捷徑連結，不跟進去；資料夾不能取代。"
}

pub fn folder_over_file() -> &'static str {
    "一邊是資料夾、一邊是檔案；資料夾不能取代。"
}

pub fn folder_not_replaced() -> &'static str {
    "資料夾不能取代。"
}

pub fn file_over_folder() -> &'static str {
    "一邊是檔案、一邊是資料夾；資料夾不能取代。"
}

pub fn not_regular_replace() -> &'static str {
    "那不是一般檔案，不能取代。"
}

pub fn link_not_replaced() -> &'static str {
    "那是捷徑連結或特殊檔案，不取代。"
}

pub fn bin_check_failed() -> &'static str {
    "檢查資源回收筒失敗。"
}

pub fn no_new_name() -> &'static str {
    "找不到可以用的新名稱。"
}

pub fn read_folder_failed() -> &'static str {
    "讀本機資料夾失敗。"
}

pub fn dup_first_only() -> &'static str {
    "選了兩個同名的項目，只能傳第一個。"
}

pub fn name_not_on_server() -> &'static str {
    "這個名稱不能用在伺服器上。"
}

pub fn too_deep_stop() -> &'static str {
    "資料夾層數太多，停止。"
}

pub fn bad_name_skipped() -> &'static str {
    "檔名解不出來或不安全，不下載。"
}

pub fn link_skipped() -> &'static str {
    "是捷徑連結，不跟進去。"
}

pub fn not_regular_skipped() -> &'static str {
    "不是一般檔案，不下載。"
}

pub fn local_target_gone() -> &'static str {
    "本機的目的地資料夾不見了。"
}

pub fn link_no_download() -> &'static str {
    "是捷徑連結，不下載。"
}

pub fn renamed_example(old: impl std::fmt::Display, new: impl std::fmt::Display) -> String {
    format!("「{old}」改成「{}」", new)
}

pub fn renamed_warning(count: usize, examples: impl std::fmt::Display) -> String {
    format!(
        "{count} 個檔名 Windows 不能用（或會互相撞名），會改成別的名稱，例如：{}。",
        examples
    )
}

pub fn list_gap() -> &'static str {
    "、"
}

pub fn cant_move() -> &'static str {
    "這個項目不能搬。"
}

pub fn move_into_self() -> &'static str {
    "不能搬到自己裡面。"
}

pub fn already_there() -> &'static str {
    "已經在這個資料夾了。"
}

pub fn dup_move_first() -> &'static str {
    "選了兩個同名的項目，只能搬第一個。"
}

pub fn too_deep() -> &'static str {
    "資料夾層數太多。"
}

pub fn unworkable_name() -> &'static str {
    "裡面有沒辦法操作的檔名。"
}

pub fn no_delete_root() -> &'static str {
    "最上層資料夾不能刪。"
}

pub fn incomplete_listing(message: impl std::fmt::Display) -> String {
    format!("裡面列不完整，整個不刪。{}", message)
}

pub fn delete_warning(files: usize, folders: usize) -> String {
    format!("會永久刪除 {files} 個檔案、{folders} 個資料夾，不能復原。")
}

pub fn bad_new_name() -> &'static str {
    "名稱不能是空白、「.」「..」，也不能有「/」。"
}

pub fn name_taken() -> &'static str {
    "已經有同名的項目。"
}

pub fn link_not_followed() -> &'static str {
    "是捷徑連結，不跟進去。"
}

pub fn name_not_sendable() -> &'static str {
    "這個名稱不能傳到伺服器。"
}

pub fn no_rename_root() -> &'static str {
    "最上層資料夾不能改名。"
}

pub fn lost_after_request() -> &'static str {
    "連線在送出要求之後中斷，不確定有沒有完成。請重新整理看看，沒有自動重送。"
}

pub fn was_cancelled() -> &'static str {
    "已經取消。"
}

pub fn lost_sentence() -> &'static str {
    "連線中斷。"
}

pub fn denied_sentence() -> &'static str {
    "沒有權限。"
}

pub fn not_transferred() -> &'static str {
    "沒有傳完。"
}

pub fn target_not_replaceable() -> &'static str {
    "要取代的位置現在是資料夾或特殊檔案，沒有取代。"
}

pub fn target_changed() -> &'static str {
    "要取代的檔案在詢問之後又變了，沒有取代。"
}

pub fn appeared_not_overwritten() -> &'static str {
    "目的地出現同名的項目，沒有覆蓋。"
}

pub fn replace_timeout_new(secs: impl std::fmt::Display) -> String {
    format!("取代超過 {} 秒沒有完成，不確定新檔有沒有就位。", secs)
}

pub fn no_backup_name() -> &'static str {
    "找不到放舊檔的暫時名稱，沒有取代。"
}

pub fn replace_timeout_old(secs: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!("取代超過 {} 秒沒有完成，舊檔現在可能叫 {kept}。", secs)
}

pub fn lost_old_maybe_renamed(kept: impl std::fmt::Display) -> String {
    format!("連線中斷，舊檔可能已經改名為 {kept}。")
}

pub fn lost_new_unsure(kept: impl std::fmt::Display) -> String {
    format!("連線中斷，不確定新檔有沒有就位。舊檔在 {kept}。")
}

pub fn replace_failed_rename_back(kept: impl std::fmt::Display) -> String {
    format!("取代失敗，舊檔現在叫 {kept}，請手動改回來。")
}

pub fn name_unusable() -> &'static str {
    "這個名稱不能用。"
}

pub fn moved_backup_stays(moved: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!("{}但舊檔的備份刪不掉，伺服器上還留著：{kept}", moved)
}

pub fn listing_unsure_not_deleted() -> &'static str {
    "這個資料夾的列表看不懂，無法確認，沒有刪除。"
}

pub fn partly_deleted(message: impl std::fmt::Display, removed: usize) -> String {
    format!(
        "{}已經刪掉裡面的 {removed} 個項目，資料夾還在，請重新列出確認剩下什麼。",
        message
    )
}

pub fn partly_deleted_unsure(message: impl std::fmt::Display, removed: usize) -> String {
    format!("{message}已經確定刪掉裡面的 {removed} 個項目，資料夾可能還在，請重新列出確認。")
}

pub fn cancelled_partly_deleted() -> &'static str {
    "已取消，只刪掉一部分。"
}

pub fn not_all_deleted(message: impl std::fmt::Display) -> String {
    format!("沒有全部刪掉。{}", message)
}

pub fn was_cancelled_short() -> &'static str {
    "已取消。"
}

pub fn no_sftp() -> &'static str {
    "這台開了 SSH，但沒有開 SFTP。請在主機上打開 SFTP，或到連線設定改選 FTPS。"
}

pub fn sftp_lost() -> &'static str {
    "跟伺服器的連線中斷了。檢查網路後再試一次。"
}

pub fn sftp_not_found() -> &'static str {
    "伺服器上找不到這個項目。"
}

pub fn sftp_denied() -> &'static str {
    "沒有權限。請確認這個帳號能讀寫這個位置。"
}

pub fn sftp_unsupported() -> &'static str {
    "這台伺服器不支援這個動作。"
}

pub fn sftp_failure(message: impl std::fmt::Display) -> String {
    format!(
        "伺服器回報失敗（{}）。常見原因：硬碟滿了或超過配額、已經有同名的項目、資料夾不是空的。",
        message
    )
}

pub fn sftp_timeout() -> &'static str {
    "伺服器太久沒有回應。檢查網路後再試一次。"
}

pub fn sftp_limited() -> &'static str {
    "超過這台伺服器的限制（例如同時開的檔案太多）。"
}

pub fn sftp_transfer_failed(message: impl std::fmt::Display) -> String {
    format!(
        "傳輸失敗，伺服器回報「{}」。常見原因是硬碟滿了、超過配額或沒有權限。",
        message
    )
}

pub fn old_crypto_only() -> &'static str {
    "這台伺服器只提供舊的、不安全的加密方式，沒辦法連。請更新伺服器的 SSH。"
}

pub fn refused_connect() -> &'static str {
    "伺服器拒絕連線。請確認埠號，以及 SFTP 服務有沒有打開。"
}

pub fn sftp_lost_or_not() -> &'static str {
    "跟伺服器的連線中斷了，或對方不是 SFTP 伺服器。"
}

pub fn unreachable_30s() -> &'static str {
    "連不上伺服器（等了 30 秒）。請確認主機名稱、埠號與網路。"
}

pub fn unreachable() -> &'static str {
    "連不上伺服器。請確認主機名稱、埠號與網路。"
}

pub fn host_key_changed(fingerprint: impl std::fmt::Display) -> String {
    format!(
        "這台主機的身分跟上次不一樣，已經停下來，沒有送出帳號密碼。可能是伺服器重灌過，也可能有人在中間冒充。確認沒問題的話，到連線設定清掉舊指紋再連（現在是 {fingerprint}）。"
    )
}

pub fn host_key_changed_again() -> &'static str {
    "確認指紋的時候主機的身分又變了，已經停下來，沒有送出帳號密碼。"
}

pub fn auth_retry() -> &'static str {
    "驗證沒有通過，請再試一次。"
}

pub fn password_refused() -> &'static str {
    "這台伺服器不接受密碼登入。請改用金鑰檔或 ssh-agent。"
}

pub fn second_step_failed() -> &'static str {
    "第二步驗證沒有通過。"
}

pub fn stored_password_wrong() -> &'static str {
    "記住的密碼不對，請重新輸入。"
}

pub fn wrong_password() -> &'static str {
    "密碼不對。"
}

pub fn wrong_login() -> &'static str {
    "帳號或密碼不對。"
}

pub fn key_then_failed() -> &'static str {
    "金鑰通過了，但伺服器要求的下一步驗證沒有通過。"
}

pub fn key_unreadable(shown: impl std::fmt::Display) -> String {
    format!("讀不到金鑰檔「{shown}」。請確認檔案還在、你有權限。")
}

pub fn key_not_text(shown: impl std::fmt::Display) -> String {
    format!("「{shown}」不是文字格式的金鑰檔。")
}

pub fn key_format() -> &'static str {
    "讀不懂這個金鑰檔。支援 OpenSSH、PEM 與 PuTTY（PPK）格式的 ed25519、ECDSA、RSA 金鑰。"
}

pub fn key_passphrase() -> &'static str {
    "金鑰通行碼"
}

pub fn wrong_passphrase() -> &'static str {
    "通行碼不對。"
}

pub fn wrong_key_passphrase() -> &'static str {
    "金鑰通行碼不對。"
}

pub fn key_rejected() -> &'static str {
    "伺服器不接受這把金鑰。請確認公鑰已經加到伺服器上，帳號也沒打錯。"
}

pub fn no_agent() -> &'static str {
    "連不到 Windows 的 ssh-agent。請確認「OpenSSH Authentication Agent」服務有啟動，而且用 ssh-add 加過金鑰。"
}

pub fn agent_rejected() -> &'static str {
    "ssh-agent 裡的金鑰伺服器都不接受（或 agent 裡沒有金鑰）。"
}

pub fn no_more_channels() -> &'static str {
    "伺服器不肯再開一條連線。"
}

pub fn unencodable_name() -> &'static str {
    "這個名稱裡有連線設定的檔名編碼寫不出來的字。"
}

pub fn start_unreadable() -> &'static str {
    "伺服器給的起始位置看不懂，請在連線設定填起始資料夾。"
}

pub fn no_direct_replace() -> &'static str {
    "這台伺服器不支援直接取代。"
}

pub fn again() -> &'static str {
    "這台伺服器不能改名，要直接蓋掉原檔請再上傳一次。"
}

pub fn again_one() -> &'static str {
    "伺服器不准用改名取代這個檔案，原檔沒有動；要直接蓋掉原檔請再上傳一次。"
}

pub fn failed_with_notices(
    failed: usize,
    first: impl std::fmt::Display,
    notices: impl std::fmt::Display,
) -> String {
    format!(
        "有 {} 個項目沒有成功。第一個原因：{} 另外：{notices}",
        failed, first
    )
}

pub fn cancelled_partly() -> &'static str {
    "已取消，只完成一部分。"
}

pub fn and_more(count: usize, rest: impl std::fmt::Display) -> String {
    format!(" 還有 {} 個：{}", count, rest)
}

pub fn failed_with_message(
    failed: usize,
    first: impl std::fmt::Display,
    message: impl std::fmt::Display,
) -> String {
    format!(
        "有 {} 個項目沒有成功。第一個原因：{first} 另外：{message}",
        failed
    )
}

pub fn failed_first(failed: usize, first: impl std::fmt::Display) -> String {
    format!("有 {} 個項目沒有成功。第一個原因：{first}", failed)
}

pub fn temp_is_folder() -> &'static str {
    "暫存檔的名稱被一個資料夾占住了。"
}

pub fn temp_in_use() -> &'static str {
    "另一個視窗或程式正在寫這個檔案的暫存檔，沒有動它。"
}

pub fn dest_busy() -> &'static str {
    "另一個傳輸正在寫這個目的地，等它做完再按「繼續」。"
}

pub fn source_not_file() -> &'static str {
    "本機的來源已經不是一般檔案了。"
}

pub fn sent_not_renamed(why: impl std::fmt::Display, part: impl std::fmt::Display) -> String {
    format!("檔案傳完了，但{why}，沒有換成正式名稱：{part}")
}

pub fn source_changed_not_replaced() -> &'static str {
    "上傳途中本機的檔案改變了，沒有換掉伺服器上的檔案。"
}

pub fn backup_stays(uploaded: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!("{}但舊檔的備份刪不掉，伺服器上還留著：{kept}", uploaded)
}

pub fn temp_may_remain(at: impl std::fmt::Display) -> String {
    format!("伺服器上可能還留著暫存檔：{at}")
}

pub fn part_or_other(part: impl std::fmt::Display, other: impl std::fmt::Display) -> String {
    format!("{part} 或 {other}")
}

pub fn temp_stays(part: impl std::fmt::Display) -> String {
    format!("暫存檔刪不掉，伺服器上還留著：{part}")
}

pub fn uploaded_left(uploaded: impl std::fmt::Display, left: impl std::fmt::Display) -> String {
    format!("{}但{left}", uploaded)
}

pub fn why_temp_stays(why: impl std::fmt::Display, part: impl std::fmt::Display) -> String {
    format!("{why}暫存檔刪不掉，伺服器上還留著：{part}")
}

pub fn link_no_replace() -> &'static str {
    "要取代的是捷徑連結，這台伺服器不能改名，沒有取代。"
}

pub fn unconfirmed() -> &'static str {
    "檔案已經傳完，但沒收到伺服器的完成回覆，還沒核對"
}

pub fn size_mismatch() -> &'static str {
    "伺服器上的大小跟本機對不上。"
}

pub fn source_changed() -> &'static str {
    "上傳途中本機的檔案改變了。"
}

pub fn source_unreadable(why: impl std::fmt::Display) -> String {
    format!("檔案已經傳完，但本機的來源讀不到，沒辦法核對（{}）", why)
}

pub fn missing_on_server() -> &'static str {
    "檔案已經傳完，但在伺服器上看不到它，可能已經被收走"
}

pub fn no_size_reply() -> &'static str {
    "檔案已經傳完，但伺服器沒有回大小，沒辦法核對"
}

pub fn cancelled_unverified() -> &'static str {
    "檔案已經傳完，還沒核對（已取消）"
}

pub fn server_unverifiable(why: impl std::fmt::Display) -> String {
    format!("檔案已經傳完，但沒辦法在伺服器上核對（{}）", why)
}

pub fn why_check_server(
    why: impl std::fmt::Display,
    check_server: impl std::fmt::Display,
    dest: impl std::fmt::Display,
) -> String {
    format!("{why}；{check_server}{dest}")
}

pub fn unsure_emptied() -> &'static str {
    "不確定伺服器上的原檔有沒有被清空。"
}

pub fn unsure_created() -> &'static str {
    "不確定伺服器上有沒有建立這個檔案，沒有刪任何東西。"
}

pub fn unsure_cleared(
    check_server: impl std::fmt::Display,
    dest: impl std::fmt::Display,
    original: impl std::fmt::Display,
) -> String {
    format!("不確定有沒有清掉，{check_server}{dest}{original}")
}

pub fn temp_invisible() -> &'static str {
    "在伺服器上看不到暫存檔"
}

pub fn temp_unverifiable(why: impl std::fmt::Display) -> String {
    format!("沒辦法在伺服器上核對暫存檔（{why}）")
}

pub fn size_mismatch_kept() -> &'static str {
    "伺服器上的大小跟本機對不上，沒有換掉原本的檔案。"
}

pub fn server_source_gone() -> &'static str {
    "伺服器上的來源不見了或不是一般檔案了。"
}

pub fn source_changed_redownload() -> &'static str {
    "下載途中來源改變了，請重新下載。"
}

pub fn temp_touched() -> &'static str {
    "暫存檔被別的程式改過，沒有換掉原本的檔案。"
}

pub fn not_recycled_not_replaced(why: impl std::fmt::Display) -> String {
    format!("舊檔進不了資源回收筒，所以沒有取代。{why}")
}

pub fn rename_internal() -> &'static str {
    "改名時發生內部錯誤。"
}

pub fn wrong_direction() -> &'static str {
    "傳輸方向不對。"
}

pub fn reconnecting() -> &'static str {
    "連線中斷，正在重新連線…"
}

pub fn name_not_local() -> &'static str {
    "這個名稱不能用在本機。"
}

pub fn preview_needs_login() -> &'static str {
    "閒置太久，連線已收掉，按 F5 重新連線。"
}

pub fn copy_into_self() -> &'static str {
    "資料夾不能複製到自己裡面。"
}

pub fn copy_one_connection() -> &'static str {
    "這台主機只准一條連線，沒辦法在主機上複製。"
}

pub fn copy_same_file() -> &'static str {
    "來源和目的是同一個檔案，沒有取代。"
}

pub fn copy_no_rename() -> &'static str {
    "這台主機不准改名，這個檔沒有複製，原本的檔案沒有動。"
}

pub fn copy_source_changed() -> &'static str {
    "複製途中來源改變了，沒有寫上去。"
}

pub fn copy_into_source() -> &'static str {
    "這個檔也在這次要複製的來源裡，不能取代。"
}

pub fn copy_size_mismatch() -> &'static str {
    "伺服器上暫存檔的大小跟來源對不上，沒有換掉原本的檔案。"
}

pub fn copy_not_renamed() -> &'static str {
    "連線在改名時中斷；重新連上看過，改名沒有做成，原本的檔案沒有變。"
}

pub fn copy_temp_left(part: impl std::fmt::Display) -> String {
    format!("暫存檔可能還留在伺服器上：{part}")
}

pub fn copy_backup_stays(kept: impl std::fmt::Display) -> String {
    format!("檔案已經複製好了，但舊檔的備份刪不掉，伺服器上還留著：{kept}")
}
