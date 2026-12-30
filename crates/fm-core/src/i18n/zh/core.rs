//! fm-core 的清單、路徑、拖放、搜尋、分組、檔案動作、預覽文字（A）。

pub mod path {
    pub fn this_pc() -> &'static str {
        "本機"
    }

    pub fn recent() -> &'static str {
        "最近"
    }

    pub fn recycle_bin() -> &'static str {
        "資源回收筒"
    }

    pub fn enter_path() -> &'static str {
        "請輸入路徑"
    }

    pub fn enter_server() -> &'static str {
        "請輸入伺服器名稱"
    }

    pub fn missing_backslash(text: &str, drive: char) -> String {
        format!("「{text}」不是完整路徑，{drive}: 後面要接 \\")
    }

    pub fn not_full(text: &str) -> String {
        format!("「{text}」不是完整路徑")
    }

    pub fn remote() -> &'static str {
        "遠端"
    }
}

pub mod fileops {
    pub fn new_folder() -> &'static str {
        "新增資料夾"
    }

    pub fn new_file(kind: &str, extension: &str) -> String {
        format!("新增 {kind}{extension}")
    }

    pub fn new_file_numbered(kind: &str, number: u32, extension: &str) -> String {
        format!("新增 {kind} ({number}){extension}")
    }

    pub fn one(name: &str) -> String {
        format!("「{name}」")
    }

    pub fn many(count: usize) -> String {
        format!(" {count} 個項目")
    }

    pub fn create_folder(name: &str) -> String {
        format!("新增資料夾「{name}」")
    }

    pub fn create_file(name: &str) -> String {
        format!("新增「{name}」")
    }

    pub fn rename(from: &str, to: &str) -> String {
        format!("把「{from}」改名為「{to}」")
    }

    pub fn copy(what: &str, into: &str) -> String {
        format!("複製{what}到 {into}")
    }

    pub fn move_to(what: &str, into: &str) -> String {
        format!("搬移{what}到 {into}")
    }

    pub fn recycle(what: &str) -> String {
        format!("把{what}丟到資源回收筒")
    }

    pub fn restore(count: usize) -> String {
        format!("還原 {count} 個項目")
    }

    pub fn purge(count: usize) -> String {
        format!("永久刪除 {count} 個項目")
    }

    pub fn rename_many(what: &str) -> String {
        format!("批次改名{what}")
    }

    pub fn extract(name: &str, into: &str) -> String {
        format!("解壓縮「{name}」到 {into}")
    }

    pub fn compress(what: &str, name: &str) -> String {
        format!("把{what}壓縮成「{name}」")
    }

    pub fn undo(label: &str) -> String {
        format!("復原：{label}")
    }

    pub fn convert_one(name: &str) -> String {
        format!("轉換「{name}」")
    }

    pub fn convert_many(count: usize) -> String {
        format!("轉換 {count} 張圖片")
    }

    pub fn save_as(name: &str, to: &str) -> String {
        format!("把「{name}」另存成 {to}")
    }

    pub fn split(name: &str) -> String {
        format!("分割「{name}」")
    }

    pub fn join(name: &str) -> String {
        format!("合併「{name}」")
    }

    pub fn done_create_folder(name: &str) -> String {
        format!("已新增資料夾「{name}」")
    }

    pub fn done_create_file(name: &str) -> String {
        format!("已新增「{name}」")
    }

    pub fn done_rename(name: &str) -> String {
        format!("已改名為「{name}」")
    }

    pub fn done_copy(count: usize) -> String {
        format!("已複製 {count} 個")
    }

    pub fn done_move(count: usize) -> String {
        format!("已搬移 {count} 個")
    }

    pub fn done_recycle(count: usize) -> String {
        format!("已丟到資源回收筒 {count} 個")
    }

    pub fn done_restore(count: usize) -> String {
        format!("已還原 {count} 個")
    }

    pub fn done_purge(count: usize) -> String {
        format!("已永久刪除 {count} 個")
    }

    pub fn done_rename_many(count: usize) -> String {
        format!("已改名 {count} 個")
    }

    pub fn done_extract() -> &'static str {
        "已解壓縮"
    }

    pub fn done_compress() -> &'static str {
        "已壓縮"
    }

    pub fn done_images(count: usize) -> String {
        format!("已轉換 {count} 張，原檔沒有變")
    }

    pub fn done_text_file() -> &'static str {
        "已另存新檔，原檔沒有變"
    }

    pub fn done_split() -> &'static str {
        "已分割"
    }

    pub fn done_join() -> &'static str {
        "已合併"
    }

    pub fn done_undo(label: &str) -> String {
        format!("已復原：{label}")
    }

    pub fn verb_create_folder() -> &'static str {
        "新增資料夾"
    }

    pub fn verb_create_file() -> &'static str {
        "新增檔案"
    }

    pub fn verb_rename() -> &'static str {
        "改名"
    }

    pub fn verb_copy() -> &'static str {
        "複製"
    }

    pub fn verb_move() -> &'static str {
        "搬移"
    }

    pub fn verb_recycle() -> &'static str {
        "丟到資源回收筒"
    }

    pub fn verb_restore() -> &'static str {
        "還原"
    }

    pub fn verb_purge() -> &'static str {
        "永久刪除"
    }

    pub fn verb_extract() -> &'static str {
        "解壓縮"
    }

    pub fn verb_compress() -> &'static str {
        "壓縮"
    }

    pub fn verb_undo() -> &'static str {
        "復原"
    }

    pub fn inside(inside: &str, text: &str) -> String {
        format!("{inside}：{text}")
    }

    pub fn to_folder(folder: &str) -> String {
        format!("到 {folder}")
    }

    pub fn to_original() -> &'static str {
        "到原位置"
    }

    pub fn not_done_cancelled() -> &'static str {
        "已取消，沒有做"
    }

    pub fn skipped_untouched() -> &'static str {
        "略過，沒有動"
    }

    pub fn uncertain(detail: &str) -> String {
        format!("不確定有沒有做完：{detail}")
    }

    pub fn with_skipped(text: &str, skipped: usize) -> String {
        format!("{text}，略過 {skipped} 個")
    }

    pub fn sentences(parts: &[String]) -> String {
        parts.join("。")
    }

    pub fn list(parts: &[String]) -> String {
        parts.join("，")
    }

    pub fn count_done(done: usize) -> String {
        format!("{done} 個完成")
    }

    pub fn count_skipped(skipped: usize) -> String {
        format!("{skipped} 個照你的選擇略過")
    }

    pub fn count_rest(rest: usize) -> String {
        format!("{rest} 個沒有完成")
    }

    pub fn count_unsure(unsure: usize) -> String {
        format!("{unsure} 個不確定有沒有做完")
    }

    pub fn no_results() -> &'static str {
        "沒有收到任何結果，請自己看一下"
    }

    pub fn cancelled() -> &'static str {
        "（已取消）"
    }

    pub fn not_all_done(verb: &str, cancelled: &str) -> String {
        format!("{verb}{cancelled}沒有全部完成")
    }

    pub fn summary(verb: &str, cancelled: &str, parts: &str) -> String {
        format!("{verb}{cancelled}：{parts}")
    }
}

pub mod group {
    pub fn today() -> &'static str {
        "今天"
    }

    pub fn yesterday() -> &'static str {
        "昨天"
    }

    pub fn this_week() -> &'static str {
        "本週稍早"
    }

    pub fn last_week() -> &'static str {
        "上週"
    }

    pub fn this_month() -> &'static str {
        "本月稍早"
    }

    pub fn last_month() -> &'static str {
        "上個月"
    }

    pub fn this_year() -> &'static str {
        "今年稍早"
    }

    pub fn long_ago() -> &'static str {
        "很久以前"
    }

    pub fn no_date() -> &'static str {
        "沒有日期"
    }

    pub fn empty() -> &'static str {
        "空 (0 KB)"
    }

    pub fn tiny() -> &'static str {
        "極小 (0-16KB)"
    }

    pub fn small() -> &'static str {
        "小 (16 KB-1 MB)"
    }

    pub fn medium() -> &'static str {
        "中 (1-128 MB)"
    }

    pub fn large() -> &'static str {
        "大 (128 MB-1 GB)"
    }

    pub fn huge() -> &'static str {
        "超大 (1-4 GB)"
    }

    pub fn gigantic() -> &'static str {
        "非常大 (>4 GB)"
    }

    pub fn unspecified() -> &'static str {
        "未指定"
    }

    pub fn han() -> &'static str {
        "中文"
    }

    pub fn other() -> &'static str {
        "其他"
    }
}

pub mod search {
    pub fn all_kinds() -> &'static str {
        "所有類型"
    }

    pub fn folder() -> &'static str {
        "資料夾"
    }

    pub fn document() -> &'static str {
        "文件"
    }

    pub fn picture() -> &'static str {
        "圖片"
    }

    pub fn video() -> &'static str {
        "影片"
    }

    pub fn audio() -> &'static str {
        "音樂"
    }

    pub fn archive() -> &'static str {
        "壓縮檔"
    }

    pub fn program() -> &'static str {
        "程式"
    }

    pub fn all_sizes() -> &'static str {
        "所有大小"
    }
}

pub mod drag {
    pub fn blocked() -> &'static str {
        "遠端項目不能從這裡拖放"
    }

    pub fn items(count: usize) -> String {
        format!("{count} 個項目")
    }

    pub fn recycle(count: usize) -> String {
        format!("把 {count} 個項目丟進資源回收筒")
    }

    pub fn remote_no_bin() -> &'static str {
        "遠端項目不能拖到資源回收筒"
    }

    pub fn not_here() -> &'static str {
        "不能放到這裡"
    }

    pub fn not_connected() -> &'static str {
        "還沒連線，不能放"
    }

    pub fn between_hosts() -> &'static str {
        "兩台主機之間不能直接傳"
    }

    pub fn open_first() -> &'static str {
        "先開啟這個連線再拖進來"
    }

    pub fn upload() -> &'static str {
        "上傳"
    }

    pub fn download() -> &'static str {
        "下載"
    }

    pub fn move_verb() -> &'static str {
        "搬移"
    }

    pub fn copy_verb() -> &'static str {
        "複製"
    }

    pub fn to(verb: &str, count: usize, name: &str) -> String {
        format!("{verb} {count} 個項目到 {name}")
    }
}

pub mod misc {
    pub fn error_code(message: &str, code: u32) -> String {
        format!("{message}（錯誤碼 {code}）")
    }

    pub fn image_open() -> &'static str {
        "［圖片："
    }

    pub fn image_close() -> &'static str {
        "］"
    }

    pub fn settings_unreadable(kept: &str) -> String {
        format!("設定檔讀不懂，已改用預設值；原檔保留在 {kept}")
    }

    pub fn lock_timeout() -> &'static str {
        "等候設定檔鎖定逾時"
    }

    pub fn sites_unreadable(kept: &str) -> String {
        format!("連線清單讀不懂，原檔保留在 {kept}")
    }

    pub fn encrypt_failed() -> &'static str {
        "加密失敗"
    }
}
