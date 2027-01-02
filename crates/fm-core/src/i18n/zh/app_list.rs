//! fm-app 的清單、工具列、側欄、搜尋、預覽面板、對話框（A）。

pub mod actions {
    pub fn no_reply() -> &'static str {
        "超過時間沒有回應"
    }

    pub fn cannot_open(name: &str, reason: &str) -> String {
        format!("開不了「{name}」：{reason}")
    }

    pub fn waiting(place: &str) -> String {
        format!("等待回應：{place}")
    }

    pub fn no_remote_window() -> &'static str {
        "遠端連線的資料夾不能開在新視窗。"
    }

    pub fn no_remote_properties() -> &'static str {
        "遠端的項目沒有「內容」。"
    }

    pub fn open_failed(why: &str) -> String {
        format!("開啟失敗：{why}")
    }

    pub fn copied_paths(count: usize) -> String {
        format!("已複製 {count} 個路徑")
    }
}

pub mod external {
    pub fn and_more(count: usize) -> String {
        format!("等 {count} 個項目")
    }

    pub fn already_gone(name: &str, more: &str) -> String {
        format!("「{name}」{more}已經不在了，沒有拖出去。")
    }

    pub fn not_added(why: &str) -> String {
        format!("沒有放進來：{why}")
    }

    pub fn receiving(count: usize) -> String {
        format!("接收 {count} 個項目")
    }

    pub fn receive_interrupted() -> &'static str {
        "接收中斷了。"
    }

    pub fn receiving_paste() -> &'static str {
        "接收要貼上的內容"
    }

    pub fn cancelled() -> &'static str {
        "已取消。"
    }

    pub fn clipboard_empty() -> &'static str {
        "剪貼簿裡沒有檔案。"
    }

    pub fn not_pasted(why: &str) -> String {
        format!("沒有貼上：{why}")
    }
}

pub mod files {
    pub fn unavailable() -> &'static str {
        "這個版本還不能改動檔案，沒有做任何事。"
    }

    pub fn jobs_using(count: usize) -> String {
        format!("還有 {count} 個工作正在用這個位置，中斷後會失敗。")
    }

    pub fn open_files() -> &'static str {
        "還有檔案開著，強制中斷可能遺失還沒存的內容。"
    }

    pub fn maybe_open() -> &'static str {
        "如果有程式正開著這裡的檔案，還沒存的內容可能會遺失。"
    }

    pub fn stopping() -> &'static str {
        "正在停止並關閉，不開始新的動作。"
    }

    pub fn clipboard_failed(why: &str) -> String {
        format!("放不進剪貼簿：{why}")
    }

    pub fn cut_count(count: usize) -> String {
        format!("已剪下 {count} 個，貼上後才會搬移")
    }

    pub fn copied_count(count: usize) -> String {
        format!("已複製 {count} 個")
    }

    pub fn clipboard_unreadable() -> &'static str {
        "讀不到剪貼簿，沒有貼上。"
    }

    pub fn not_pasted(why: &str) -> String {
        format!("沒有貼上：{why}")
    }

    pub fn no_permanent_delete() -> &'static str {
        "這個程式不會永久刪除檔案"
    }

    pub fn text_document() -> &'static str {
        "文字文件"
    }

    pub fn wait_before_undo() -> &'static str {
        "還有動作在做，做完再復原。"
    }

    pub fn journal_unreadable(why: &str) -> String {
        format!("讀不到上次的操作紀錄：{why}")
    }
}

pub mod groups {
    pub fn view_everywhere_done() -> &'static str {
        "之後所有資料夾都用這個顯示方式。"
    }
}

pub mod loading {
    pub fn lost() -> &'static str {
        "這個資料夾已經看不到了，停止自動更新。"
    }

    pub fn shortcut_gone(place: &str) -> String {
        format!("捷徑指向的資料夾找不到了：{place}")
    }

    pub fn read_interrupted() -> &'static str {
        "讀取中斷。"
    }

    pub fn waiting(place: &str) -> String {
        format!("等待回應：{place}")
    }

    pub fn cannot_open(place: &str, why: &str) -> String {
        format!("開不了「{place}」：{why}")
    }

    pub fn places_unreadable(why: &str) -> String {
        format!("常用位置讀不到：{why}")
    }
}

pub mod window {
    pub fn settings_unreadable(error: &str) -> String {
        format!("讀不到設定檔（{error}），這次不會儲存任何設定。")
    }

    pub fn sites_unreadable(error: &str) -> String {
        format!("讀不到連線清單（{error}），這次不會儲存任何設定。")
    }

    pub fn address_hint() -> &'static str {
        "輸入路徑後按 Enter"
    }

    pub fn filter_hint() -> &'static str {
        "過濾（Ctrl+F）"
    }

    pub fn search_computer_hint() -> &'static str {
        "搜尋整台電腦"
    }

    pub fn search_under_hint() -> &'static str {
        "搜尋含子資料夾"
    }

    pub fn search_content_hint() -> &'static str {
        "搜尋檔案內容"
    }

    pub fn title(place: &str) -> String {
        format!("{place} - 檔案總管")
    }

    pub fn save_failed(error: &str) -> String {
        format!("設定存不進去：{error}")
    }
}

pub mod recent {
    pub fn clear_failed(error: &str) -> String {
        format!("清除「最近」失敗：{error}")
    }

    pub fn remote_entry(connection: &str, text: &str) -> String {
        format!("{connection}：{text}")
    }
}

pub mod recycle {
    pub fn not_in_bin() -> &'static str {
        "資源回收筒裡的項目要先還原才能用。"
    }

    pub fn reading() -> &'static str {
        "正在讀資源回收筒…"
    }

    pub fn unfinished() -> &'static str {
        "資源回收筒沒有讀完。"
    }

    pub fn empty() -> &'static str {
        "資源回收筒是空的。"
    }
}

pub mod rename {
    pub fn target_gone() -> &'static str {
        "要改名的項目已經不在了，沒有改名。"
    }
}

pub mod search {
    pub fn no_changes_here() -> &'static str {
        "搜尋結果不能這樣做，請先「開啟所在資料夾」。"
    }

    pub fn no_changes_in_recent() -> &'static str {
        "「最近」不能這樣做，請先開啟所在的資料夾。"
    }

    pub fn under_remote() -> &'static str {
        "遠端（SFTP、FTP）資料夾不能搜尋檔案內容。"
    }

    pub fn under_nowhere() -> &'static str {
        "先打開一個資料夾，才能搜尋它和子資料夾。"
    }

    pub fn any_date() -> &'static str {
        "任何日期"
    }

    pub fn today() -> &'static str {
        "今天"
    }

    pub fn yesterday() -> &'static str {
        "昨天"
    }

    pub fn this_week() -> &'static str {
        "本週"
    }

    pub fn last_week() -> &'static str {
        "上週"
    }

    pub fn this_month() -> &'static str {
        "本月"
    }

    pub fn last_month() -> &'static str {
        "上個月"
    }

    pub fn this_year() -> &'static str {
        "今年"
    }

    pub fn last_year() -> &'static str {
        "去年"
    }

    pub fn no_answer() -> &'static str {
        "搜尋沒有回應。"
    }

    pub fn gone_from_list(name: &str) -> String {
        format!("「{name}」已經不在了，已從清單拿掉。")
    }

    pub fn gone_from_results(name: &str) -> String {
        format!("「{name}」已經不在了，已從搜尋清單拿掉。")
    }

    pub fn failed() -> &'static str {
        "搜尋失敗"
    }

    pub fn searching() -> &'static str {
        "搜尋中…"
    }

    pub fn found(total: &str) -> String {
        format!("找到 {total} 個")
    }

    pub fn first_listed(shown: &str) -> String {
        format!("，列出前 {shown} 個")
    }

    pub fn still_searching() -> &'static str {
        "　搜尋中…"
    }

    pub fn usable_now() -> &'static str {
        "現在就可以搜，結果還不完整"
    }

    pub fn usable_soon() -> &'static str {
        "等一下就可以搜"
    }

    pub fn scanning(items: &str, can: &str) -> String {
        format!("正在建立清單，已掃 {items} 個；{can}")
    }

    pub fn index_failed(why: &str) -> String {
        format!("清單建不起來：{why}")
    }

    pub fn shown(shown: &str) -> String {
        format!("，顯示 {shown} 個")
    }

    pub fn folders_seen(folders: &str) -> String {
        format!("（已看 {folders} 個資料夾）")
    }

    pub fn stopped_incomplete() -> &'static str {
        "　已停止，結果不完整"
    }

    pub fn over_limit(limit: &str) -> String {
        format!("　超過 {limit} 個，只列出前面的")
    }

    pub fn unreadable_folders(count: u64, shown: &str) -> String {
        let _ = count;
        format!("　{shown} 個資料夾讀不到，已略過")
    }

    pub fn skipped_large(count: u64) -> String {
        format!("　略過 {count} 個太大的檔案（文字檔 64 MB、Office 與 PDF 256 MB）")
    }

    pub fn skipped_cloud(count: u64) -> String {
        format!("　{count} 個雲端檔案沒下載，沒有找")
    }

    pub fn skipped_unreadable(count: u64) -> String {
        format!("　略過 {count} 個打不開的檔案（壞掉、有密碼或讀不到）")
    }

    pub fn skipped_no_text(count: u64) -> String {
        format!("　{count} 個 PDF 沒有文字（例如掃描的圖片），找不到裡面的字")
    }

    pub fn hit_page(number: u32, text: &str) -> String {
        format!("第 {number} 頁：{text}")
    }

    pub fn hit_line(line: u32, text: &str) -> String {
        format!("第 {line} 行：{text}")
    }

    pub fn hit_paragraph(number: u32, text: &str) -> String {
        format!("第 {number} 段：{text}")
    }

    pub fn hit_row(sheet: &str, row: u32, text: &str) -> String {
        format!("{sheet} 第 {row} 列：{text}")
    }

    pub fn hit_slide(number: u32, text: &str) -> String {
        format!("第 {number} 張投影片：{text}")
    }
}

pub mod sizes {
    pub fn at_least() -> &'static str {
        "至少 "
    }

    pub fn incomplete(size: &str) -> String {
        format!("{size}（未完成）")
    }

    pub fn calculating() -> &'static str {
        "計算中…"
    }

    pub fn failed() -> &'static str {
        "算不出來"
    }

    pub fn cannot(name: &str, why: &str) -> String {
        format!("算不出「{name}」的大小：{why}")
    }
}

pub mod tree {
    pub fn no_answer() -> &'static str {
        "沒有回應。"
    }

    pub fn not_in_sidebar() -> &'static str {
        "目前的位置不在側欄可以展開的資料夾裡。"
    }
}

pub mod chrome {
    pub fn new_tab() -> &'static str {
        "新分頁 (Ctrl+T)"
    }

    pub fn back() -> &'static str {
        "上一頁 (Alt+←)"
    }

    pub fn forward() -> &'static str {
        "下一頁 (Alt+→)"
    }

    pub fn up() -> &'static str {
        "上一層 (Alt+↑)"
    }

    pub fn refresh() -> &'static str {
        "重新整理 (F5)"
    }

    pub fn unpin_current() -> &'static str {
        "取消釘選目前資料夾"
    }

    pub fn pin_current() -> &'static str {
        "把目前資料夾釘選到常用位置"
    }

    pub fn dual() -> &'static str {
        "雙欄 (F9)"
    }

    pub fn downloads() -> &'static str {
        "下載"
    }

    pub fn ai() -> &'static str {
        "AI 連線"
    }

    pub fn help() -> &'static str {
        "說明（F1）"
    }

    pub fn scope_folder_short() -> &'static str {
        "資料夾"
    }

    pub fn scope_under_short() -> &'static str {
        "子資料夾"
    }

    pub fn scope_content_short() -> &'static str {
        "內容"
    }

    pub fn scope_content() -> &'static str {
        "檔案內容"
    }

    pub fn search_content_tip() -> &'static str {
        "找目前資料夾和子資料夾裡，檔案內容有這些字的檔案"
    }

    pub fn scope_computer_short() -> &'static str {
        "整台"
    }

    pub fn scope_tip() -> &'static str {
        "搜尋範圍"
    }

    pub fn search_under_remote() -> &'static str {
        "搜尋子資料夾"
    }

    pub fn search_under_tip() -> &'static str {
        "搜尋這個資料夾和子資料夾"
    }

    pub fn scope_folder() -> &'static str {
        "這個資料夾"
    }

    pub fn scope_under() -> &'static str {
        "含子資料夾"
    }

    pub fn scope_computer() -> &'static str {
        "整台電腦"
    }

    pub fn new_folder_tip() -> &'static str {
        "新增資料夾 (Ctrl+Shift+N)"
    }

    pub fn undo_tip(label: &str) -> String {
        format!("復原：{label} (Ctrl+Z)")
    }

    pub fn nothing_to_undo() -> &'static str {
        "沒有可以復原的動作"
    }

    pub fn quick_access() -> &'static str {
        "常用位置"
    }

    pub fn move_up() -> &'static str {
        "往上移"
    }

    pub fn move_down() -> &'static str {
        "往下移"
    }

    pub fn unpin() -> &'static str {
        "取消釘選"
    }

    pub fn local_disks() -> &'static str {
        "本機磁碟"
    }

    pub fn network_places() -> &'static str {
        "網路位置"
    }

    pub fn map_drive() -> &'static str {
        "連線網路磁碟機"
    }

    pub fn server_hint() -> &'static str {
        "在網址列輸入 \\\\伺服器 再按圖釘"
    }

    pub fn waiting() -> &'static str {
        "等待回應…"
    }

    pub fn reading() -> &'static str {
        "讀取中…"
    }

    pub fn unreadable(message: &str) -> String {
        format!("讀不到：{message}")
    }

    pub fn retry() -> &'static str {
        "重試"
    }

    pub fn selected_count(count: usize) -> String {
        format!("，選取 {count} 個")
    }

    pub fn items(count: usize) -> String {
        format!("{count} 個項目")
    }

    pub fn shown_of(shown: usize, total: usize) -> String {
        format!("顯示 {shown}／{total} 個項目")
    }

    pub fn selected_size(size: &str) -> String {
        format!("（{size}）")
    }

    pub fn status_loading() -> &'static str {
        "　載入中…"
    }

    pub fn status_waiting() -> &'static str {
        "　等待回應…"
    }

    pub fn status_incomplete() -> &'static str {
        "　清單不完整"
    }

    pub fn thumb_small() -> &'static str {
        "小"
    }

    pub fn thumb_medium() -> &'static str {
        "中"
    }

    pub fn thumb_large() -> &'static str {
        "大"
    }

    pub fn free(size: &str) -> String {
        format!("可用 {size}")
    }

    pub fn ai_connected() -> &'static str {
        "AI 已連線"
    }

    pub fn ai_ready() -> &'static str {
        "AI 可連線"
    }

    pub fn hidden_files() -> &'static str {
        "隱藏檔"
    }

    pub fn show_hidden_tip() -> &'static str {
        "顯示隱藏檔 (Ctrl+H)"
    }

    pub fn view_details() -> &'static str {
        "詳細"
    }

    pub fn view_compact() -> &'static str {
        "精簡"
    }

    pub fn view_list() -> &'static str {
        "清單"
    }

    pub fn view_thumbs() -> &'static str {
        "縮圖"
    }
}

pub mod mass_rename {
    pub fn found(count: usize, extension: &str) -> String {
        format!(
            "這個資料夾在 1 分鐘內有 {count} 個檔案的名稱變成 .{extension}，不是檔案總管做的。不是你或你的程式做的話，先拔掉網路線，再找人看。"
        )
    }
}

pub mod common {
    pub fn got_it() -> &'static str {
        "知道了"
    }
}

pub mod dialogs {
    pub fn batch_replace() -> &'static str {
        "取代文字"
    }

    pub fn batch_affix() -> &'static str {
        "加在前面或後面"
    }

    pub fn batch_date() -> &'static str {
        "加日期"
    }

    pub fn batch_text() -> &'static str {
        "整批編輯"
    }

    pub fn batch_presets() -> &'static str {
        "常用組合"
    }

    pub fn regex() -> &'static str {
        "規則運算式"
    }

    pub fn date_source() -> &'static str {
        "日期來源"
    }

    pub fn date_modified() -> &'static str {
        "修改時間"
    }

    pub fn date_taken() -> &'static str {
        "拍攝時間"
    }

    pub fn date_place() -> &'static str {
        "放在"
    }

    pub fn date_before() -> &'static str {
        "名稱前面"
    }

    pub fn date_after() -> &'static str {
        "名稱後面"
    }

    pub fn date_whole() -> &'static str {
        "取代名稱"
    }

    pub fn date_format() -> &'static str {
        "日期格式"
    }

    pub fn separator() -> &'static str {
        "分隔字元"
    }

    pub fn text_hint() -> &'static str {
        "一行一個名稱，順序照下面的清單；可以從 Excel 貼一整欄。"
    }

    pub fn preset_save() -> &'static str {
        "儲存目前設定"
    }

    pub fn preset_none() -> &'static str {
        "還沒有存任何組合。"
    }

    pub fn preset_hint() -> &'static str {
        "按名稱套用；同名會蓋掉舊的。"
    }

    pub fn preset_full() -> &'static str {
        "最多存 20 個組合，先刪掉一個。"
    }

    pub fn preset_no_text() -> &'static str {
        "「整批編輯」打的名稱只屬於這一批，不能存成組合。"
    }

    pub fn batch_number() -> &'static str {
        "編號"
    }

    pub fn find() -> &'static str {
        "要找的字"
    }

    pub fn replace_with() -> &'static str {
        "換成"
    }

    pub fn prefix() -> &'static str {
        "前面加"
    }

    pub fn suffix() -> &'static str {
        "後面加"
    }

    pub fn new_name() -> &'static str {
        "新名稱"
    }

    pub fn start_number() -> &'static str {
        "起始號碼"
    }

    pub fn digits() -> &'static str {
        "位數"
    }

    pub fn stem_only() -> &'static str {
        "只改主檔名（副檔名不動）"
    }

    pub fn ignore_case() -> &'static str {
        "不分大小寫"
    }

    pub fn batch_problems(count: usize) -> String {
        format!("有 {count} 個有問題，改好才能按確定")
    }

    pub fn batch_changes(count: usize) -> String {
        format!("會改 {count} 個，沒變的略過")
    }

    pub fn batch_title(count: usize) -> String {
        format!("批次改名 {count} 個項目")
    }

    pub fn ok() -> &'static str {
        "確定"
    }

    pub fn ai_allow() -> &'static str {
        "讓 AI 連線："
    }

    pub fn ai_off() -> &'static str {
        "關閉"
    }

    pub fn ai_on() -> &'static str {
        "開啟"
    }

    pub fn ai_title() -> &'static str {
        "AI 連線"
    }

    pub fn ai_local_note() -> &'static str {
        "勾選的才可以做。本機檔案：AI 只能用這些資料夾裡的檔案：看名稱與內容、解壓縮、壓縮、掛載 ISO。它做的事會列在工作列，可以取消；刪除、改名、搬移只能提議（預設關），你按確定才做。"
    }

    pub fn ai_remote_note() -> &'static str {
        "遠端伺服器：AI 可以列出、下載、上傳；要改名、刪除、搬移或覆蓋時會跳視窗，你按確定才做。"
    }

    pub fn ai_error(error: &str) -> String {
        format!("開不起來：{error}")
    }

    pub fn ai_close() -> &'static str {
        "關閉視窗"
    }

    pub fn can_do() -> &'static str {
        "可以做："
    }

    pub fn remove() -> &'static str {
        "移除"
    }

    pub fn no_folders() -> &'static str {
        "還沒有允許的資料夾，AI 看不到這台電腦的檔案。"
    }

    pub fn folder_already() -> &'static str {
        "目前的資料夾已經在清單裡。"
    }

    pub fn folder_not_allowed() -> &'static str {
        "目前這一頁不能加入（例如「本機」）。先關掉這個視窗，切到要開放的資料夾再來。"
    }

    pub fn allowed_folders() -> &'static str {
        "允許的資料夾"
    }

    pub fn add_current() -> &'static str {
        "加入目前資料夾"
    }

    pub fn ai_mounted(root: &str, iso: &str) -> String {
        format!("AI 掛載中（退出前也可以用）：{root}　{iso}")
    }

    pub fn paste_command() -> &'static str {
        "在 Claude Code 貼上這個指令"
    }

    pub fn copy() -> &'static str {
        "複製"
    }

    pub fn denied(why: &str) -> String {
        format!("沒給：{why}")
    }

    pub fn no_requests() -> &'static str {
        "還沒有任何要求。"
    }

    pub fn open_log() -> &'static str {
        "開啟紀錄"
    }

    pub fn clear_log() -> &'static str {
        "清除紀錄"
    }

    pub fn recent_requests() -> &'static str {
        "最近的要求"
    }

    pub fn connections() -> &'static str {
        "連線數"
    }

    pub fn auto() -> &'static str {
        "自動"
    }

    pub fn fixed() -> &'static str {
        "指定"
    }

    pub fn connection_range() -> &'static str {
        "1～32 條"
    }

    pub fn download_title() -> &'static str {
        "下載檔案"
    }

    pub fn url() -> &'static str {
        "網址"
    }

    pub fn save_to() -> &'static str {
        "存到哪"
    }

    pub fn sha_note() -> &'static str {
        "SHA-256 是檔案的核對碼，網站有提供才需要填。下載好的檔案不會自動開啟。"
    }

    pub fn start_download() -> &'static str {
        "開始下載"
    }

    pub fn downloading_all_resume(count: usize) -> String {
        format!("還有 {count} 個在下載。關閉後進度會保留，下次打開按「繼續」就能接著下載。")
    }

    pub fn downloading_none_resume(count: usize) -> String {
        format!("還有 {count} 個在下載，不能續傳。下次打開按「繼續」會從頭下載。")
    }

    pub fn downloading_some_resume(count: usize, single: usize) -> String {
        format!(
            "還有 {count} 個在下載。下次打開按「繼續」就能接著下載；其中 {single} 個不能續傳，會從頭下載。"
        )
    }

    pub fn still_downloading() -> &'static str {
        "還有檔案在下載"
    }

    pub fn stay() -> &'static str {
        "不關了"
    }

    pub fn close_app() -> &'static str {
        "關閉程式"
    }
}

pub mod overlay {
    pub fn folder() -> &'static str {
        "資料夾"
    }

    pub fn size_unknown() -> &'static str {
        "大小不明"
    }

    pub fn facts(size: &str, time: &str) -> String {
        format!("{size}　{time}")
    }

    pub fn empty_bin_title() -> &'static str {
        "清空資源回收筒？"
    }

    pub fn empty_ok() -> &'static str {
        "清空"
    }

    pub fn purge_title() -> &'static str {
        "永久刪除？"
    }

    pub fn purge_ok() -> &'static str {
        "永久刪除"
    }

    pub fn purge_one(name: &str, size: &str) -> String {
        format!("「{name}」（{size}）")
    }

    pub fn purge_many(count: usize, size: &str) -> String {
        format!("{count} 個項目，共 {size}")
    }

    pub fn no_way_back() -> &'static str {
        "刪掉之後救不回來。"
    }

    pub fn missing_not_included(why: &str) -> String {
        format!("{why}那裡的項目不包含在內。")
    }

    pub fn cancel() -> &'static str {
        "取消"
    }

    pub fn look_first() -> &'static str {
        "先看一下"
    }

    pub fn some_blocked() -> &'static str {
        "有些項目不能處理"
    }

    pub fn found(name: &str, text: &str) -> String {
        format!("{name}：{text}")
    }

    pub fn continue_question() -> &'static str {
        "要繼續嗎？"
    }

    pub fn extract_rest_question() -> &'static str {
        "其他的要繼續解嗎？"
    }

    pub fn rest_question(count: usize) -> String {
        format!("其他 {count} 個要繼續嗎？")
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

    pub fn conflicts_title(count: usize) -> String {
        format!("有 {count} 個同名的項目")
    }

    pub fn replace_note_extract() -> &'static str {
        "取代：舊的檔案會進資源回收筒。資料夾只換掉同名的檔案，其他檔案不動。"
    }

    pub fn replace_note() -> &'static str {
        "取代：舊的會進資源回收筒。資料夾是整個換掉，不會合併。"
    }

    pub fn extension_title() -> &'static str {
        "改副檔名？"
    }

    pub fn extension_warning() -> &'static str {
        "改了副檔名，這個檔案可能會打不開。確定要改嗎？"
    }

    pub fn extension_back() -> &'static str {
        "回去修改"
    }

    pub fn extension_confirm() -> &'static str {
        "確定要改"
    }

    pub fn closing_title() -> &'static str {
        "還有動作沒做完"
    }

    pub fn closing_count(count: usize) -> String {
        format!("還有 {count} 個動作在做，要怎麼關？")
    }

    /// 沒有一件正在跑：都暫停或排隊中。
    pub fn closing_unfinished(count: usize, paused: usize, queued: usize) -> String {
        let parts: Vec<String> = [(paused, "暫停"), (queued, "排隊中")]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} 個{what}"))
            .collect();
        format!("{count} 個動作還沒做完（{}），要怎麼關？", parts.join("、"))
    }

    pub fn stalled() -> &'static str {
        "有動作沒有回應。直接關閉的話，還不確定有沒有做完，下次打開會列出來。"
    }

    pub fn close_now() -> &'static str {
        "直接關閉"
    }

    pub fn stay() -> &'static str {
        "不關了"
    }

    pub fn stop_close() -> &'static str {
        "停止後關閉"
    }

    pub fn resume_close() -> &'static str {
        "繼續並做完"
    }

    pub fn wait_close() -> &'static str {
        "等它做完"
    }

    pub fn unfinished_line(time: &str, label: &str) -> String {
        format!("{time}　{label}")
    }

    pub fn more(count: usize) -> String {
        format!("…還有 {count} 個")
    }

    pub fn unfinished_title() -> &'static str {
        "上次有動作沒做完"
    }

    pub fn unfinished_note() -> &'static str {
        "這個程式不會自動重做。請自己看一下兩邊的檔案。"
    }

    pub fn got_it() -> &'static str {
        "知道了"
    }

    pub fn side_folder(label: &str, folder: &str) -> String {
        format!("　{label}：{folder}")
    }

    pub fn folder_mark() -> &'static str {
        "（資料夾）"
    }

    pub fn remote_old_gone() -> &'static str {
        "舊的遠端檔案會消失"
    }

    pub fn same_names_replaced() -> &'static str {
        "同名的檔案會被取代，其他檔案不動"
    }

    pub fn folder_swapped() -> &'static str {
        "整個換掉，舊的進回收筒"
    }

    pub fn old_to_bin() -> &'static str {
        "舊的會進資源回收筒"
    }

    pub fn incoming(facts: &str) -> String {
        format!("要放進去的：{facts}")
    }

    pub fn from() -> &'static str {
        "來自"
    }

    pub fn existing(facts: &str) -> String {
        format!("已經有的：{facts}")
    }

    pub fn at() -> &'static str {
        "位置"
    }
}

pub mod pane {
    pub fn find_name(text: &str) -> String {
        format!("找檔名：{text}")
    }

    pub fn offline() -> &'static str {
        "已中斷"
    }

    pub fn reconnect() -> &'static str {
        "重新連線"
    }

    pub fn incomplete() -> &'static str {
        "清單不完整"
    }

    pub fn retry() -> &'static str {
        "重試"
    }

    pub fn banner(head: &str, why: &str) -> String {
        format!("{head}：{why}")
    }

    pub fn search_failed() -> &'static str {
        "搜尋失敗"
    }

    pub fn searching() -> &'static str {
        "搜尋中…"
    }

    pub fn search_stopped() -> &'static str {
        "已停止搜尋"
    }

    pub fn no_match_search(text: &str) -> String {
        format!("找不到符合「{text}」的項目")
    }

    pub fn no_recent() -> &'static str {
        "還沒有最近的項目"
    }

    pub fn recording_off() -> &'static str {
        "目前不記錄"
    }

    pub fn not_connected() -> &'static str {
        "還沒有連線"
    }

    pub fn loading() -> &'static str {
        "載入中…"
    }

    pub fn waiting() -> &'static str {
        "等待回應…"
    }

    pub fn unreachable() -> &'static str {
        "連不上"
    }

    pub fn access_denied() -> &'static str {
        "沒有權限"
    }

    pub fn not_found() -> &'static str {
        "找不到"
    }

    pub fn server_busy() -> &'static str {
        "這台伺服器正忙"
    }

    pub fn unreadable() -> &'static str {
        "讀不到"
    }

    pub fn folder_empty() -> &'static str {
        "這個資料夾是空的"
    }

    pub fn no_match_filter(text: &str) -> String {
        format!("沒有符合「{text}」的項目")
    }

    pub fn click_connect() -> &'static str {
        "按這裡連線"
    }

    pub fn kind() -> &'static str {
        "類型"
    }

    pub fn name() -> &'static str {
        "名稱"
    }

    pub fn size() -> &'static str {
        "大小"
    }

    pub fn date_modified() -> &'static str {
        "修改日期"
    }

    pub fn busy() -> &'static str {
        "處理中…"
    }
}

pub mod marks {
    pub fn program() -> &'static str {
        "程式"
    }

    pub fn program_tip() -> &'static str {
        "名稱看起來像文件或圖片，其實是程式或指令檔，打開可能會執行。"
    }

    pub fn shortcut() -> &'static str {
        "捷徑"
    }

    pub fn shortcut_tip() -> &'static str {
        "這是捷徑，打開的是它指向的東西，不一定是名稱裡寫的那種檔案。"
    }

    pub fn hidden() -> &'static str {
        "名稱有隱藏字元"
    }

    pub fn hidden_tip() -> &'static str {
        "名稱裡有左右反轉字元，看到的順序可能是假的。⟨U+…⟩ 是那個字元的位置。"
    }
}

pub mod shortcut {
    pub fn target() -> &'static str {
        "目標"
    }

    pub fn arguments() -> &'static str {
        "參數"
    }

    pub fn no_target() -> &'static str {
        "（沒有一般的路徑）"
    }

    pub fn no_arguments() -> &'static str {
        "（沒有）"
    }

    pub fn elsewhere() -> &'static str {
        "在別台電腦"
    }

    pub fn runs_command() -> &'static str {
        "注意：這個捷徑會執行指令"
    }

    pub fn many_blanks() -> &'static str {
        "注意：參數裡藏了大量空白"
    }

    pub fn long_arguments() -> &'static str {
        "注意：參數特別長"
    }
}

pub mod drive {
    pub fn usage() -> &'static str {
        "使用比例"
    }

    pub fn free_total() -> &'static str {
        "可用／總共"
    }

    pub fn format() -> &'static str {
        "格式"
    }

    pub fn disk() -> &'static str {
        "硬碟"
    }

    pub fn space(free: &str, total: &str) -> String {
        format!("{free}／{total}")
    }

    pub fn free_of(free: &str, total: &str) -> String {
        format!("可用 {free}，共 {total}")
    }

    pub fn model_and_kind(model: &str, kind: &str) -> String {
        format!("{model}，{kind}")
    }

    pub fn and() -> &'static str {
        "；"
    }

    pub fn network() -> &'static str {
        "網路磁碟"
    }

    pub fn hdd() -> &'static str {
        "傳統硬碟"
    }

    pub fn spaces() -> &'static str {
        "儲存空間"
    }

    pub fn model() -> &'static str {
        "型號"
    }

    pub fn bus() -> &'static str {
        "接法"
    }

    pub fn capacity() -> &'static str {
        "實際容量"
    }

    pub fn others() -> &'static str {
        "同一顆上的其他磁碟"
    }

    pub fn none() -> &'static str {
        "無"
    }

    pub fn health() -> &'static str {
        "健康狀態"
    }

    pub fn healthy() -> &'static str {
        "正常"
    }

    pub fn warning() -> &'static str {
        "需要注意"
    }

    pub fn unreadable() -> &'static str {
        "讀不到"
    }

    pub fn reading() -> &'static str {
        "讀取中…"
    }

    pub fn nth(n: usize, count: usize) -> String {
        format!("{n}／{count}")
    }
}

pub mod preview {
    pub fn folded() -> &'static str {
        "拉寬看預覽"
    }

    pub fn word() -> &'static str {
        "只顯示內容，版面以 Word 為準"
    }

    pub fn cut() -> &'static str {
        "檔案較大，只顯示開頭一部分。"
    }

    pub fn page_cut() -> &'static str {
        "網頁太大，只顯示一部分。"
    }

    pub fn web() -> &'static str {
        "這個檔案其實是網頁"
    }

    pub fn kind() -> &'static str {
        "類型"
    }

    pub fn bytes(size: &str, bytes: &str) -> String {
        format!("{size}（{bytes} 位元組）")
    }

    pub fn size() -> &'static str {
        "大小"
    }

    pub fn modified() -> &'static str {
        "修改日期"
    }

    pub fn remote_folder() -> &'static str {
        "遠端資料夾"
    }

    pub fn location() -> &'static str {
        "位置"
    }

    pub fn remote_large(size: &str) -> String {
        format!("圖片有 {size}，沒有自動抓下來。")
    }

    pub fn fetch() -> &'static str {
        "抓來看"
    }

    pub fn stop() -> &'static str {
        "取消"
    }

    pub fn offline() -> &'static str {
        "連線中斷了，沒辦法預覽。"
    }

    pub fn no_kind() -> &'static str {
        "這種檔案沒有預覽。"
    }

    pub fn too_large() -> &'static str {
        "超過 256 MB，請下載後看。"
    }

    pub fn no_remote() -> &'static str {
        "到檔案所在的資料夾就能預覽。"
    }

    pub fn no_folder() -> &'static str {
        "資料夾沒有內容預覽。"
    }

    pub fn cloud_only() -> &'static str {
        "這個檔案只在雲端，預覽不會下載它。"
    }

    pub fn encoding() -> &'static str {
        "編碼"
    }

    pub fn web_failed() -> &'static str {
        "網頁畫不出來"
    }

    pub fn source_shown(why: &str) -> String {
        format!("{why}，顯示原始碼。")
    }

    pub fn bad_picture() -> &'static str {
        "圖片資料有問題。"
    }

    pub fn empty_sheet() -> &'static str {
        "這張工作表沒有資料。"
    }

    pub fn dimensions() -> &'static str {
        "尺寸"
    }

    pub fn page_previous() -> &'static str {
        "上一頁"
    }

    pub fn page_next() -> &'static str {
        "下一頁"
    }

    pub fn slide_previous() -> &'static str {
        "上一張"
    }

    pub fn slide_next() -> &'static str {
        "下一張"
    }

    pub fn page_of(page: usize, pages: usize) -> String {
        format!("第 {page}／{pages} 頁")
    }

    pub fn slide_of(page: usize, pages: usize) -> String {
        format!("第 {page}／{pages} 張")
    }

    pub fn tab_web() -> &'static str {
        "網頁"
    }

    pub fn tab_source() -> &'static str {
        "原始碼"
    }

    pub fn close_tip() -> &'static str {
        "關閉預覽 (空白鍵)"
    }

    pub fn title() -> &'static str {
        "預覽"
    }

    pub fn pick() -> &'static str {
        "選一個檔案來預覽"
    }

    pub fn log_top() -> &'static str {
        "開頭"
    }

    pub fn log_end() -> &'static str {
        "跳到結尾"
    }

    pub fn loading() -> &'static str {
        "載入預覽…"
    }

    pub fn load() -> &'static str {
        "載入預覽"
    }
}

pub mod search_bar {
    pub fn kind() -> &'static str {
        "類型"
    }

    pub fn modified() -> &'static str {
        "修改日期"
    }

    pub fn size() -> &'static str {
        "大小"
    }

    pub fn stop() -> &'static str {
        "停止"
    }

    pub fn stop_tip() -> &'static str {
        "停止搜尋，找到的留著"
    }

    pub fn clear_recent_title() -> &'static str {
        "清除「最近」？"
    }

    pub fn clear_recent_note() -> &'static str {
        "清掉最近開過的檔案與去過的資料夾紀錄。檔案本身不會動。"
    }

    pub fn clear() -> &'static str {
        "清除"
    }

    pub fn bin_empty() -> &'static str {
        "資源回收筒是空的"
    }

    pub fn bin_hint() -> &'static str {
        "刪掉的檔案在這裡，可以放回原位置"
    }

    pub fn restore() -> &'static str {
        "還原"
    }

    pub fn purge() -> &'static str {
        "永久刪除"
    }

    pub fn empty_bin() -> &'static str {
        "清空資源回收筒"
    }

    pub fn recent_note() -> &'static str {
        "最近開過的檔案與去過的資料夾，只存在這台電腦"
    }

    pub fn record() -> &'static str {
        "記錄"
    }

    pub fn record_tip() -> &'static str {
        "要不要繼續記錄"
    }

    pub fn clear_all_tip() -> &'static str {
        "整個清除"
    }
}
