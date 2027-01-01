//! fm-app 的 AI 要求與紀錄（C）。

pub fn closing() -> &'static str {
    "檔案總管正在關閉，沒有做任何事。"
}

pub fn no_file_ops() -> &'static str {
    "這個檔案總管不能做檔案動作。"
}

pub fn no_mount() -> &'static str {
    "這個檔案總管不能掛載 ISO。"
}

pub fn mounted(prefix: &str, name: &str, drive: &str) -> String {
    format!("{prefix}已掛載「{name}」到 {drive}")
}

pub fn not_mounted(why: &str) -> String {
    format!("沒有掛載：{why}")
}

pub fn mount_interrupted() -> &'static str {
    "掛載中斷了。"
}

pub fn no_eject() -> &'static str {
    "這個檔案總管不能退出光碟。"
}

pub fn not_ejected(why: &str) -> String {
    format!("沒有退出：{why}")
}

pub fn password() -> &'static str {
    "密碼"
}

pub fn named_reason(name: &str, reason: &str) -> String {
    format!("{name}：{reason}")
}

pub fn nothing_to_do() -> &'static str {
    "沒有可以做的項目。"
}

pub fn did_nothing(why: &[String]) -> String {
    format!("沒有做任何事。{}", why.join("；"))
}

pub fn moved_before_start() -> &'static str {
    "要處理的位置在開始前被換掉了，沒有做任何事。"
}

pub fn not_done() -> &'static str {
    "沒有做"
}

pub fn all_failed(count: usize, why: &[String]) -> String {
    format!("沒有做成（{count} 個項目）。{}", why.join("；"))
}

pub fn unknown_job() -> &'static str {
    "不認得的工作。"
}

pub fn command_copied() -> &'static str {
    "已複製指令"
}

pub fn user_busy() -> &'static str {
    "使用者正在操作檔案總管，這次沒有切換。"
}

pub fn no_service() -> &'static str {
    "這個版本沒有遠端連線。"
}

pub fn changed_after() -> &'static str {
    "確認之後伺服器或電腦上的內容變了，沒有做任何事。請重新列出再要求一次。"
}

pub fn site_changed() -> &'static str {
    "連線設定變了，沒有做任何事。請重新要求一次。"
}

pub fn stopped_by_change() -> &'static str {
    "這條連線的設定改了，做到一半停下來。不確定做到哪裡，請重新列出再要求一次。"
}

pub fn unsure() -> &'static str {
    "不確定做到哪裡，請重新列出。"
}

pub fn try_again() -> &'static str {
    "可以再試一次；還是不行請使用者在檔案總管查看原因。"
}

pub fn connection_lost(why: &str) -> String {
    format!("連線中斷了。{why}")
}

pub fn protocol_auto() -> &'static str {
    "自動"
}

pub fn protocol_ftps_implicit() -> &'static str {
    "FTPS（隱含式）"
}

pub fn protocol_ftp() -> &'static str {
    "FTP，沒有加密"
}

pub fn server_line(protocol: &str, user: &str, host: &str, port: u16) -> String {
    format!("{protocol}　{user}@{host}:{port}")
}

pub fn verb_rename() -> &'static str {
    "改名"
}

pub fn verb_delete() -> &'static str {
    "刪除"
}

pub fn verb_move() -> &'static str {
    "搬移"
}

pub fn verb_overwrite() -> &'static str {
    "覆蓋"
}

pub fn same_folder(moving: bool) -> String {
    let verb = if moving { "搬到" } else { "上傳到" };
    format!("已經有同名資料夾，不能取代；可以改成把裡面的項目{verb}那個資料夾")
}

pub fn goes_with_folder(path: &dyn std::fmt::Display, parent: &dyn std::fmt::Display) -> String {
    format!("「{path}」在要刪的資料夾「{parent}」裡，跟著那個資料夾一起處理。")
}

pub fn unreadable_names(count: u64) -> String {
    format!("有 {count} 個名稱讀不出來的項目沒有列出。")
}

pub fn one_item(name: &str) -> String {
    format!("「{name}」")
}

pub fn many_items(count: usize) -> String {
    format!(" {count} 個項目")
}

pub fn title_list(name: &str) -> String {
    format!("列出「{name}」的資料夾")
}

pub fn title_download(what: &str, into: &str) -> String {
    format!("下載{what}到 {into}")
}

pub fn title_rename(from: &str, to: &str) -> String {
    format!("把「{from}」改名為「{to}」")
}

pub fn title_delete(what: &str) -> String {
    format!("刪除{what}")
}

pub fn title_move(what: &str, into: &dyn std::fmt::Display) -> String {
    format!("搬移{what}到 {into}")
}

pub fn site_closed(name: &str) -> String {
    format!(
        "使用者沒有開放「{name}」這個連線給 AI，沒有做任何事。要用的話請使用者在側欄這個連線的編輯視窗打開「AI 可以用」；不要重試。"
    )
}

pub fn site_bad_folder(name: &str) -> String {
    format!(
        "「{name}」這個連線的「AI 只能用這個資料夾底下」寫的不是遠端路徑，沒有做任何事。請使用者到這個連線的編輯視窗改好；不要重試。"
    )
}

pub fn outside_folder(path: &dyn std::fmt::Display, root: &str) -> String {
    format!(
        "「{path}」不在 AI 可以用的範圍：這個連線只開放「{root}」底下。沒有做任何事；要改請使用者到這個連線的編輯視窗，不要重試。"
    )
}

pub fn fact_folder() -> &'static str {
    "資料夾"
}

pub fn fact_size_unknown() -> &'static str {
    "大小不明"
}

pub fn fact_line(size: &str, time: &str) -> String {
    format!("{size}　{time}")
}

pub fn card_connection(name: &str, server: &str) -> String {
    format!("連線：{name}（{server}）")
}

pub fn card_from_name(path: &dyn std::fmt::Display) -> String {
    format!("原本：{path}")
}

pub fn card_to_name(path: &dyn std::fmt::Display) -> String {
    format!("改成：{path}")
}

pub fn card_rename() -> &'static str {
    "AI 要求改名"
}

pub fn button_rename() -> &'static str {
    "改名"
}

pub fn card_folder_counts(files: u64, folders: u64) -> String {
    format!("（資料夾，裡面有 {files} 個檔案、{folders} 個資料夾，一起刪）")
}

pub fn card_folder_contents() -> &'static str {
    "（資料夾，裡面的東西一起刪）"
}

pub fn card_link_only() -> &'static str {
    "（捷徑，只刪捷徑本身）"
}

pub fn card_no_recycle() -> &'static str {
    "伺服器上沒有資源回收筒，刪掉救不回來。"
}

pub fn card_delete(count: usize) -> String {
    format!("AI 要求永久刪除 {count} 個項目")
}

pub fn button_delete() -> &'static str {
    "永久刪除"
}

pub fn card_skip_same() -> &'static str {
    "（目的地已經有同名的，略過）"
}

pub fn card_from(path: &dyn std::fmt::Display, note: &str) -> String {
    format!("從：{path}{note}")
}

pub fn card_move_to(into: &dyn std::fmt::Display) -> String {
    format!("搬到：{into}")
}

pub fn card_move(count: usize) -> String {
    format!("AI 要求搬移 {count} 個項目")
}

pub fn button_move() -> &'static str {
    "搬移"
}

pub fn card_upload(item: &str) -> String {
    format!("上傳：{item}")
}

pub fn card_upload_to(into: &dyn std::fmt::Display) -> String {
    format!("到：{into}")
}

pub fn card_direct() -> &'static str {
    "上傳方式：直接用正式名稱上傳"
}

pub fn card_no_clash() -> &'static str {
    "遠端沒有同名的項目，不會蓋掉任何東西。"
}

pub fn card_overwrite() -> &'static str {
    "AI 要求上傳並覆蓋"
}

pub fn button_overwrite() -> &'static str {
    "覆蓋"
}

pub fn card_other() -> &'static str {
    "AI 要求"
}

pub fn button_ok() -> &'static str {
    "確定"
}

pub fn card_first_use() -> &'static str {
    "AI 新增的連線，第一次使用"
}

pub fn button_allow() -> &'static str {
    "允許"
}

/// 還沒填埠、類型是自動的連線。
pub fn server_line_auto(protocol: &str, user: &str, host: &str) -> String {
    format!("{protocol}　{user}@{host}（埠自動判斷）")
}

pub fn card_will_overwrite(path: &dyn std::fmt::Display) -> String {
    format!("會蓋掉：{path}")
}

pub fn card_existing(facts: &str) -> String {
    format!("　現在的：{facts}")
}

pub fn card_incoming(facts: &str) -> String {
    format!("　換成的：{facts}")
}

pub fn card_skip(path: &dyn std::fmt::Display, why: &str) -> String {
    format!("略過：{path}（{why}）")
}

pub fn card_cannot_restore() -> &'static str {
    "蓋掉的檔案不能復原。"
}

pub fn card_refused(path: &str, why: &str) -> String {
    format!("不能做：{path}（{why}）")
}

pub fn sites_closed(count: usize) -> String {
    format!("另有 {count} 個連線使用者沒有開放給 AI（在連線的編輯視窗設定）。")
}

pub fn key_or_agent() -> &'static str {
    "key 與 agent 只能擇一。"
}

pub fn password_only() -> &'static str {
    "FTP 與 FTPS 只能用密碼登入，不能給 key 或 agent。"
}

pub fn ai_turned_off() -> &'static str {
    "「AI 連線」已經關掉，沒有做任何事。"
}

pub fn not_added() -> &'static str {
    "連線沒有加上。"
}

pub fn no_connection(connection: &str) -> String {
    format!("找不到連線「{connection}」。先用 remote_sites 查有哪些連線。")
}

pub fn ambiguous_connection(connection: &str) -> String {
    format!("有兩個以上叫「{connection}」的連線，請改用 id（用 remote_sites 查）。")
}

pub fn site_gone() -> &'static str {
    "這筆連線已經不在了。"
}

pub fn folder_is_link(folder: &dyn std::fmt::Display) -> String {
    format!("「{folder}」是捷徑連結，可能指到開放範圍以外；這個連線限定了資料夾，沒有做任何事。")
}

pub fn folder_not_listed(folder: &dyn std::fmt::Display) -> String {
    format!("伺服器的清單裡沒有「{folder}」這個資料夾（不存在，或清單不列它），沒有做任何事。")
}

pub fn same_name_exists() -> &'static str {
    "已經有同名的項目。"
}

pub fn not_on_server() -> &'static str {
    "伺服器上沒有這個項目。"
}

pub fn identity_not_accepted(why: &str) -> String {
    format!("{why}沒有連線，AI 不能接受。")
}

pub fn item_cancelled() -> &'static str {
    "已經取消，這一項沒有做。"
}

pub fn new_location(said: &str, new: &dyn std::fmt::Display) -> String {
    format!("{said}　新位置：{new}")
}

pub fn account_cannot(verb: &str, said: &str) -> String {
    format!("這個帳號不能{verb}。{said}")
}

pub fn maybe_not_done(said: &str) -> String {
    format!("不確定有沒有完成：{said}")
}

pub fn maybe_deleted() -> &'static str {
    "不確定有沒有刪掉。"
}

pub fn still_there() -> &'static str {
    "還在，沒有刪掉。"
}

pub fn resumable() -> &'static str {
    "有做到一半的檔案留著，再做一次同樣的要求會接著傳。"
}

pub fn from_start() -> &'static str {
    "直接上傳的檔案要從頭傳。"
}

pub fn closed_unfinished(unsure: &str) -> String {
    format!("關閉檔案總管時還沒做完。{unsure}")
}

pub fn log_empty() -> &'static str {
    "還沒有 AI 動作紀錄。"
}

pub fn uploading_notice(since: &str, files: u64, name: &dyn std::fmt::Display) -> String {
    format!("AI 在 {since} 開始上傳 {files} 個檔案到「{name}」")
}

pub fn notice_title() -> &'static str {
    "檔案總管"
}

pub fn view_log() -> &'static str {
    "看紀錄"
}

pub fn close_notice() -> &'static str {
    "關閉"
}

pub fn log_cleared() -> &'static str {
    "已清除 AI 動作紀錄。"
}

pub fn log_not_cleared(why: &str) -> String {
    format!("清不掉 AI 動作紀錄：{why}")
}

pub fn ask_gone() -> &'static str {
    "這一項已經不在了。"
}

pub fn ask_changed() -> &'static str {
    "視窗開著的時候被改過了，不做。"
}

pub fn ask_same_name() -> &'static str {
    "名稱沒有變。"
}

pub fn ask_name_taken() -> &'static str {
    "新名稱已經有人用了，不能改。"
}

pub fn ask_name_twice() -> &'static str {
    "跟另一項改成同一個名稱。"
}

pub fn ask_already_there() -> &'static str {
    "已經在目的地。"
}

pub fn ask_replaces() -> &'static str {
    "會取代目的地的同名檔（舊的丟資源回收筒）。"
}

pub fn ask_keep_both() -> &'static str {
    "目的地有同名，會另外取名。"
}

pub fn ask_timed_out() -> &'static str {
    "使用者太久沒回答，當作沒同意。"
}

pub fn ask_expired() -> &'static str {
    "AI 的要求太久沒回答，已當作沒同意。"
}

pub fn ask_declined() -> &'static str {
    "使用者按了取消。"
}

pub fn ask_folder_removed() -> &'static str {
    "資料夾已經不在「AI 連線」允許的清單裡，沒有做任何事。"
}

pub fn no_downloads() -> &'static str {
    "這個視窗不能下載。"
}

pub fn fetch_started(host: &str) -> String {
    format!("AI：開始從 {host} 下載")
}

pub fn ask_rename_title(count: usize) -> String {
    format!("AI 提議改名（{count} 項）")
}

pub fn ask_move_title(count: usize) -> String {
    format!("AI 提議搬移（{count} 項）")
}

pub fn ask_trash_title(count: usize) -> String {
    format!("AI 提議丟到資源回收筒（{count} 項）")
}

pub fn ask_fetch_title() -> &'static str {
    "AI 要求下載"
}

pub fn ask_by_ai() -> &'static str {
    "這是 AI 提出的。按「確定」才會做；沒勾的不做。"
}

pub fn ask_fetch_by_ai() -> &'static str {
    "這是 AI 提出的。按「確定」才會下載。"
}

pub fn ask_undo_by_ai() -> &'static str {
    "這是 AI 提出的。按「確定」才會復原。"
}

pub fn ask_move_to(into: &str) -> String {
    format!("搬到：{into}")
}

pub fn ask_count(chosen: usize, total: usize) -> String {
    format!("已勾選 {chosen} / {total} 項")
}

pub fn ask_ok() -> &'static str {
    "確定"
}

pub fn ask_url(url: &str) -> String {
    format!("網址：{url}")
}

pub fn ask_host(host: &str) -> String {
    format!("主機：{host}")
}

pub fn ask_file(name: &str) -> String {
    format!("檔名：{name}（伺服器可能改名）")
}

pub fn ask_file_unknown() -> &'static str {
    "由伺服器決定"
}

pub fn ask_size_unknown() -> &'static str {
    "大小：下載開始後才知道（按確定前不連線）"
}

pub fn ask_save_to(folder: &str) -> String {
    format!("存到：{folder}")
}

pub fn startup_title() -> &'static str {
    "AI 要求放進「啟動」資料夾"
}

pub fn startup_by_ai() -> &'static str {
    "這是 AI 要求的。按「允許這一次」才會做。"
}

pub fn startup_warning() -> &'static str {
    "放在這裡的檔案，下次登入 Windows 會自動執行。"
}

pub fn startup_warning_all() -> &'static str {
    "放在這裡的檔案，任何人登入都會自動執行。"
}

pub fn startup_ok() -> &'static str {
    "允許這一次"
}

pub fn startup_not_allowed() -> &'static str {
    "使用者沒有允許寫進「啟動」資料夾，沒有做任何事。"
}

pub fn startup_unlisted() -> &'static str {
    "看不到壓縮檔裡有什麼，不能解壓縮到「啟動」資料夾。"
}

pub fn startup_by_ai_rows() -> &'static str {
    "這是 AI 提議的。按「允許這一次」才會做；沒勾的項目不會動。"
}

pub fn ask_name_swap() -> &'static str {
    "跟別的項目互相對調名稱，做不到"
}

pub fn items_busy() -> &'static str {
    "這些項目都還有別的動作在處理，沒有做。"
}

pub fn fetch_paused() -> &'static str {
    "使用者暫停了這個下載。"
}

pub fn fetch_left_in_list() -> &'static str {
    "檔案總管關閉時還沒下載完；項目還在下載清單裡，沒有取消。"
}

pub fn ask_file_exact(name: &str) -> String {
    format!("檔名：{name}")
}

pub fn ask_more(count: usize) -> String {
    format!("還有 {count} 項")
}

pub fn ask_undo_title(what: &str) -> String {
    format!("AI 要求復原：{what}")
}

pub fn no_longer_undoable() -> &'static str {
    "這件動作已經不能復原了。"
}

pub fn plan_title(count: usize) -> String {
    format!("AI 想照這個計畫做（{count} 步）")
}

pub fn plan_count(chosen: usize, total: usize) -> String {
    format!("會做 {chosen} 步，共 {total} 步")
}

pub fn plan_step(number: usize, what: &str, items: usize) -> String {
    format!("{number}. {what}（{items} 項）")
}

pub fn plan_new_folder() -> &'static str {
    "建立資料夾"
}

pub fn plan_rename() -> &'static str {
    "改名"
}

pub fn plan_move() -> &'static str {
    "搬移"
}

pub fn plan_trash() -> &'static str {
    "丟資源回收筒"
}

pub fn plan_compress() -> &'static str {
    "壓縮"
}

pub fn plan_extract() -> &'static str {
    "解壓縮"
}

pub fn plan_upload() -> &'static str {
    "上傳"
}

pub fn plan_download() -> &'static str {
    "下載"
}

pub fn plan_extract_to(into: &str) -> String {
    format!("解到：{into}")
}

pub fn plan_replaces_inside(count: usize, names: &str) -> String {
    format!("會取代裡面的 {count} 個檔：{names}")
}

pub fn plan_unknown(name: &str) -> String {
    format!("裡面有什麼要做到這一步才知道：解到新資料夾「{name}」，不取代任何檔。")
}

pub fn plan_unknown_replace(name: &str) -> String {
    format!(
        "裡面有什麼要做到這一步才知道：解到新資料夾「{name}」；那時有要取代的，會先停下來列給你看再問。"
    )
}

pub fn plan_unlisted(name: &str) -> String {
    format!("看不到裡面有什麼：解到新資料夾「{name}」，不取代任何檔。")
}

pub fn plan_merged(names: &str) -> String {
    format!("併進已經有的「{names}」資料夾。")
}

pub fn plan_existing() -> &'static str {
    "這個資料夾已經有了，直接用它。"
}

pub fn plan_swap() -> &'static str {
    "這幾項互相交換名稱，做不成；要先改成別的名稱，再分步改"
}

pub fn plan_impossible() -> &'static str {
    "照現在的勾選，這一項不用做或做不成"
}

pub fn plan_name_used(name: &str) -> String {
    format!("「{name}」這個名稱已經有人用。")
}

pub fn plan_saved_as(names: &str) -> String {
    format!("同名，另外取名存成「{names}」。")
}

pub fn plan_means_unpacked(step: usize) -> String {
    format!("指第 {step} 步解壓出來的。")
}

pub fn plan_means_original() -> &'static str {
    "指原本就在的那一個。"
}

pub fn plan_ask_saved(names: &str) -> String {
    format!("照做會存成「{names}」。")
}

pub fn plan_ask_no_replace() -> &'static str {
    "照做的話，這一步整步一個檔都不取代，同名的（含資料夾）另外取名。"
}

pub fn plan_folder_removed_after(done: usize) -> String {
    format!("資料夾已經不在「AI 連線」允許的清單裡，停在這一步；前面做完的 {done} 步留著。")
}

pub fn plan_moved_after(done: usize) -> String {
    format!("這一步要用的位置被換掉了，停在這一步；前面做完的 {done} 步留著。")
}

pub fn plan_compress_to(path: &str) -> String {
    format!("壓成 {path}")
}

pub fn plan_upload_to(connection: &str, path: &str) -> String {
    format!("上傳到「{connection}」的 {path}")
}

pub fn plan_download_to(connection: &str, path: &str) -> String {
    format!("從「{connection}」下載到 {path}")
}

pub fn plan_replaces(name: &str) -> String {
    format!("會取代：{name}")
}

pub fn plan_blocked(steps: &str) -> String {
    format!("第 {steps} 步取消了，這一項也跟著取消")
}

pub fn plan_blocked_impossible(steps: &str) -> String {
    format!("第 {steps} 步有做不成的項目，這一項要用它的結果，跟著不做")
}

pub fn plan_strayed(wanted: &str, real: &str) -> String {
    format!("表上寫的「{wanted}」實際放到「{real}」。")
}

pub fn plan_ask_strayed() -> &'static str {
    "照做會從實際的位置接著做後面的步驟。"
}

pub fn plan_running(done: usize, total: usize) -> String {
    format!("AI 的計畫：做完 {done}／{total} 步")
}

pub fn plan_done(done: usize) -> String {
    format!("AI 的計畫：{done} 步都做完了")
}

pub fn plan_stopped(done: usize, total: usize) -> String {
    format!("AI 的計畫停下了：做完 {done}／{total} 步")
}

pub fn plan_waiting() -> &'static str {
    "等待中"
}

pub fn plan_doing() -> &'static str {
    "進行中"
}

pub fn plan_asking() -> &'static str {
    "等你回答"
}

pub fn plan_step_done() -> &'static str {
    "做完"
}

pub fn plan_failed() -> &'static str {
    "沒做成"
}

pub fn plan_skipped() -> &'static str {
    "沒勾"
}

pub fn plan_not_run() -> &'static str {
    "沒做"
}

pub fn plan_go_on() -> &'static str {
    "照做"
}

pub fn plan_stop() -> &'static str {
    "停在這裡"
}

pub fn plan_halt() -> &'static str {
    "停下"
}

pub fn plan_stopping() -> &'static str {
    "正在停下…"
}

pub fn plan_ask_changed(names: &str) -> String {
    format!("「{names}」在你按確定之後被改過。照做會用它現在的內容做這一步。")
}

pub fn plan_ask_replaced(names: &str) -> String {
    format!("要被取代的「{names}」在你按確定之後被改過。照做會另外取名，不會取代它。")
}

pub fn plan_ask_appeared(names: &str) -> String {
    format!("目的地已經有「{names}」。照做會另外取名，不會取代。")
}

pub fn plan_ask_archive(name: &str) -> String {
    format!("壓縮檔「{name}」在你按確定之後被改過，照做會解它現在的內容。")
}

pub fn plan_ask_late(count: usize, names: &str) -> String {
    format!(
        "現在看得到壓縮檔裡有什麼了，解開會取代 {count} 個檔：{names}。照做就取代它們（舊的丟資源回收筒）。"
    )
}

pub fn plan_ask_from(names: &str) -> String {
    format!("這一步要用的東西現在是「{names}」。照做就用它。")
}

pub fn plan_ask_later(step: usize, names: &str) -> String {
    format!("後面第 {step} 步也會跟著改用「{names}」。")
}

pub fn plan_ask_later_replaces(step: usize, names: &str) -> String {
    format!("後面第 {step} 步因此會多取代「{names}」。")
}

pub fn plan_ask_later_off(step: usize) -> String {
    format!("後面第 {step} 步會因此做不成。")
}

pub fn plan_ask_folder(names: &str) -> String {
    format!("「{names}」資料夾已經有了。照做會直接用現有的資料夾。")
}

pub fn plan_ask_taken(names: &str) -> String {
    format!(
        "目的地已經有「{names}」。改名和建資料夾不會取代、也不會另外取名：要先把它移開再按照做，不然這一步做不成。"
    )
}

pub fn plan_ask_remote(names: &str) -> String {
    format!("遠端已經有「{names}」。照做會另外取名上傳，不會取代。")
}

pub fn plan_ask_join() -> &'static str {
    ""
}

pub fn plan_source_gone(name: &str) -> String {
    format!("{name} 已經不在了。")
}

pub fn plan_exists() -> &'static str {
    "目的地已經有同名的，沒有傳。"
}

pub fn plan_cancelled() -> &'static str {
    "取消了。"
}

pub fn plan_no_answer() -> &'static str {
    "等太久沒有回答，停在這裡。"
}

pub fn plan_said_stop() -> &'static str {
    "使用者選擇停在這裡。"
}

pub fn plan_why(line: &str, why: &str) -> String {
    format!("{line}：{why}")
}
