//! fm-app 的右鍵選單與下拉（A）。

pub mod menu {
    pub fn extract_to() -> &'static str {
        "解壓縮到"
    }

    pub fn compress_menu() -> &'static str {
        "壓縮"
    }

    pub fn tools() -> &'static str {
        "工具"
    }

    pub fn custom() -> &'static str {
        "自訂指令"
    }

    pub fn send_to() -> &'static str {
        "傳送到"
    }

    pub fn copy_path_menu() -> &'static str {
        "複製路徑"
    }

    pub fn sort_by() -> &'static str {
        "排序方式"
    }

    pub fn group_by() -> &'static str {
        "分組方式"
    }

    pub fn new() -> &'static str {
        "新增"
    }

    pub fn more_options() -> &'static str {
        "顯示其他選項"
    }

    pub fn archive_name() -> &'static str {
        "壓縮檔"
    }

    pub fn manual() -> &'static str {
        "使用說明"
    }

    pub fn whats_new() -> &'static str {
        "這一版更新了什麼"
    }

    pub fn about() -> &'static str {
        "關於"
    }

    pub fn duplicate_tab() -> &'static str {
        "複製分頁"
    }

    pub fn close_tab() -> &'static str {
        "關閉分頁"
    }

    pub fn close_other_tabs() -> &'static str {
        "關閉其他分頁"
    }

    pub fn close_tabs_right() -> &'static str {
        "關閉右側的分頁"
    }

    pub fn expand_to_current() -> &'static str {
        "展開到目前資料夾"
    }

    pub fn edit() -> &'static str {
        "編輯"
    }

    pub fn open() -> &'static str {
        "開啟"
    }

    pub fn open_new_tab() -> &'static str {
        "在新分頁開啟"
    }

    pub fn empty_bin() -> &'static str {
        "清空資源回收筒"
    }

    pub fn disconnect() -> &'static str {
        "中斷連線"
    }

    pub fn eject() -> &'static str {
        "退出"
    }

    pub fn view_everywhere() -> &'static str {
        "所有資料夾都用這個顯示方式"
    }

    pub fn restore() -> &'static str {
        "還原"
    }

    pub fn cut() -> &'static str {
        "剪下"
    }

    pub fn copy() -> &'static str {
        "複製"
    }

    pub fn rename() -> &'static str {
        "改名"
    }

    pub fn delete_forever() -> &'static str {
        "永久刪除"
    }

    /// 選單上排那一格（窄）用的。
    pub fn quick_delete_forever() -> &'static str {
        "永久刪除"
    }

    pub fn open_location() -> &'static str {
        "開啟所在資料夾"
    }

    pub fn copy_path() -> &'static str {
        "複製路徑"
    }

    pub fn paste() -> &'static str {
        "貼上"
    }

    pub fn download_other() -> &'static str {
        "下載到另一欄"
    }

    pub fn download_downloads() -> &'static str {
        "下載到「下載」資料夾"
    }

    pub fn new_folder() -> &'static str {
        "新增資料夾"
    }

    pub fn terminal() -> &'static str {
        "在終端機開啟"
    }

    pub fn properties() -> &'static str {
        "內容"
    }

    pub fn extract() -> &'static str {
        "解壓縮"
    }

    pub fn extract_each() -> &'static str {
        "各自解壓縮"
    }

    pub fn unpack_iso(name: &str) -> String {
        format!("解開到「{name}」資料夾")
    }

    pub fn open_disc() -> &'static str {
        "開啟光碟"
    }

    pub fn mount() -> &'static str {
        "掛載"
    }

    pub fn unpin_sidebar() -> &'static str {
        "從側欄取消釘選"
    }

    pub fn pin_sidebar() -> &'static str {
        "釘選到側欄"
    }

    pub fn open_with() -> &'static str {
        "用其他程式開啟"
    }

    pub fn run_as_admin() -> &'static str {
        "以系統管理員身分執行"
    }

    pub fn new_window() -> &'static str {
        "開新視窗"
    }

    pub fn upload_other() -> &'static str {
        "上傳到另一欄"
    }

    pub fn copy_other() -> &'static str {
        "複製到另一欄"
    }

    pub fn move_other() -> &'static str {
        "搬移到另一欄"
    }

    pub fn recycle() -> &'static str {
        "丟到資源回收筒"
    }

    pub fn compress_named(name: &str) -> String {
        format!("壓縮成「{name}.zip」")
    }

    pub fn compress_ask() -> &'static str {
        "壓縮…"
    }

    pub fn name() -> &'static str {
        "名稱"
    }

    pub fn size() -> &'static str {
        "大小"
    }

    pub fn ascending() -> &'static str {
        "遞增"
    }

    pub fn descending() -> &'static str {
        "遞減"
    }

    pub fn deleted_date() -> &'static str {
        "刪除日期"
    }

    pub fn opened_time() -> &'static str {
        "開啟時間"
    }

    pub fn modified_date() -> &'static str {
        "修改日期"
    }

    pub fn original_location() -> &'static str {
        "原位置"
    }

    pub fn location() -> &'static str {
        "位置"
    }

    pub fn kind() -> &'static str {
        "類型"
    }

    pub fn no_group() -> &'static str {
        "（不分組）"
    }

    pub fn collapse_here() -> &'static str {
        "收合目前這一組"
    }

    pub fn collapse_all() -> &'static str {
        "全部收合"
    }

    pub fn expand_all() -> &'static str {
        "全部展開"
    }

    pub fn expand(title: &str) -> String {
        format!("展開「{title}」")
    }

    pub fn to_named(name: &str) -> String {
        format!("到「{name}」資料夾")
    }

    pub fn extract_here() -> &'static str {
        "到這裡"
    }

    pub fn extract_other() -> &'static str {
        "到另一欄"
    }

    pub fn choose_location() -> &'static str {
        "選擇位置…"
    }

    pub fn browse() -> &'static str {
        "看內容"
    }

    pub fn calc_size() -> &'static str {
        "計算大小"
    }

    pub fn calc_all_sizes() -> &'static str {
        "計算這裡所有資料夾的大小"
    }

    pub fn stop_sizes() -> &'static str {
        "停止計算大小"
    }

    pub fn compare_files() -> &'static str {
        "比對這兩個檔案"
    }

    pub fn compare_folders() -> &'static str {
        "比較兩邊資料夾"
    }

    pub fn duplicates() -> &'static str {
        "找重複檔案"
    }

    pub fn holders() -> &'static str {
        "誰占用這個檔案"
    }

    pub fn images() -> &'static str {
        "圖片轉檔、縮放、旋轉…"
    }

    pub fn wallpaper() -> &'static str {
        "設成桌布"
    }

    pub fn encoding() -> &'static str {
        "文字編碼轉換…"
    }

    pub fn split() -> &'static str {
        "分割…"
    }

    pub fn join() -> &'static str {
        "合併…"
    }

    pub fn shortcut() -> &'static str {
        "建立捷徑"
    }

    pub fn new_folder_item() -> &'static str {
        "資料夾"
    }

    pub fn new_text_document() -> &'static str {
        "文字文件"
    }

    pub fn full_path() -> &'static str {
        "完整路徑"
    }

    pub fn file_name() -> &'static str {
        "檔名"
    }

    pub fn file_stem() -> &'static str {
        "不含副檔名"
    }

    pub fn loading() -> &'static str {
        "載入中…"
    }

    pub fn send_to_empty() -> &'static str {
        "「傳送到」沒有項目"
    }

    pub fn unreadable(why: &str) -> String {
        format!("讀不到：{why}")
    }

    pub fn quick_delete() -> &'static str {
        "刪除"
    }
}

pub mod others {
    pub fn timeout() -> &'static str {
        "其他程式沒有回應"
    }

    pub fn crashed() -> &'static str {
        "某個程式的右鍵外掛當掉了"
    }

    pub fn changed() -> &'static str {
        "檔案已經變了，請重新打開選單"
    }

    pub fn loading() -> &'static str {
        "讀取中…"
    }

    pub fn retry() -> &'static str {
        "重試"
    }

    pub fn nothing_more() -> &'static str {
        "沒有其他項目"
    }

    pub fn not_run(why: &str) -> String {
        format!("沒有執行：{why}")
    }
}

pub mod popup {
    pub fn no_remote_complete() -> &'static str {
        "遠端（SFTP、FTP）資料夾不支援自動完成"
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

    pub fn scope_content() -> &'static str {
        "檔案內容"
    }

    pub fn reading() -> &'static str {
        "讀取中…"
    }

    pub fn waiting() -> &'static str {
        "等待回應…"
    }

    pub fn unreadable(why: &str) -> String {
        format!("讀不到：{why}")
    }
}
