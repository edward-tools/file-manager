//! fm-archive（C）：壓縮、解壓、光碟。也給 `fm-core::archive` 與 `fm-win` 的壓縮、光碟部分用。

// fm-core

pub fn changed() -> &'static str {
    "壓縮檔已經變了，請重新操作"
}

pub fn default_name() -> &'static str {
    "壓縮檔"
}

pub fn disc_stopped() -> &'static str {
    "已取消，沒有動手。"
}

// fm-archive：壓縮

pub fn disk_full() -> &'static str {
    "磁碟空間不足"
}

pub fn cannot_write(error: &str) -> String {
    format!("寫不進去：{error}")
}

pub fn whole_disk() -> &'static str {
    "整個磁碟不能直接壓，請選裡面的項目"
}

pub fn cannot_read(error: &str) -> String {
    format!("讀不到：{error}")
}

pub fn link_not_followed() -> &'static str {
    "是連結，沒有跟進去"
}

pub fn unrepresentable_name() -> &'static str {
    "名稱含有無法表示的字元"
}

pub fn cannot_open_folder(error: &str) -> String {
    format!("打不開資料夾：{error}")
}

pub fn in_use() -> &'static str {
    "被別的程式使用中"
}

pub fn cannot_compress(error: &str) -> String {
    format!("壓不了：{error}")
}

pub fn no_winrar() -> &'static str {
    "這台電腦沒有安裝 WinRAR"
}

pub fn rar_cannot_start(error: &str) -> String {
    format!("Rar.exe 開不起來：{error}")
}

pub fn rar_cannot_wait(error: &str) -> String {
    format!("等不到 Rar.exe：{error}")
}

pub fn rar_cannot_write() -> &'static str {
    "寫不進去（磁碟空間不足？）"
}

pub fn rar_failed(code: &str) -> String {
    format!("Rar.exe 失敗（代碼 {code}）")
}

pub fn verify_unexpected() -> &'static str {
    "驗證沒過：RAR 有非預期的項目"
}

pub fn verify_size() -> &'static str {
    "RAR 內的大小與來源不符"
}

pub fn verify_missing() -> &'static str {
    "RAR 內找不到這個項目"
}

pub fn verify_fewer() -> &'static str {
    "驗證沒過：項目變少了"
}

pub fn verify_failed(why: &str) -> String {
    format!("驗證沒過：{why}")
}

pub fn password_formats() -> &'static str {
    "只有 ZIP 與 7z 可以設密碼"
}

pub fn nothing_to_pack() -> &'static str {
    "沒有可以壓的項目"
}

pub fn temp_exists() -> &'static str {
    "暫存檔已經存在"
}

pub fn cannot_read_source(error: &str) -> String {
    format!("讀不到來源：{error}")
}

// fm-archive：解壓與清單

pub fn same_place_taken() -> &'static str {
    "同一個位置已經有東西"
}

pub fn no_open_file() -> &'static str {
    "沒有開著的檔案"
}

pub fn more_than_declared() -> &'static str {
    "解出來的資料比壓縮檔宣告的多"
}

pub fn no_content() -> &'static str {
    "壓縮檔裡讀不到內容"
}

pub fn extract_fallback() -> &'static str {
    "解壓縮"
}

pub fn network_path() -> &'static str {
    "是網路路徑"
}

pub fn absolute_path() -> &'static str {
    "是絕對路徑"
}

pub fn drive_letter() -> &'static str {
    "帶磁碟代號"
}

pub fn climbs_out() -> &'static str {
    "含有「..」，會跑到目的資料夾外面"
}

pub fn colon_name() -> &'static str {
    "名稱帶冒號"
}

pub fn not_normal() -> &'static str {
    "正常的壓縮檔不會這樣，來路不明的話不要用。"
}

pub fn bad_part(part: &str, problem: &str) -> String {
    format!("「{part}」不能用：{problem}")
}

pub fn no_name() -> &'static str {
    "沒有名稱"
}

pub fn unsupported_method() -> &'static str {
    "這種壓縮法不支援"
}

pub fn link_not_created() -> &'static str {
    "是連結，不建立"
}

pub fn not_a_file() -> &'static str {
    "不是一般的檔案或資料夾"
}

pub fn duplicate_entry() -> &'static str {
    "壓縮檔裡有完全同名的項目，只解得出其中一份"
}

pub fn cannot_open(error: &str) -> String {
    format!("打不開：{error}")
}

pub fn unknown_format() -> &'static str {
    "不是認得的壓縮檔"
}

pub fn damaged(error: &str) -> String {
    format!("壓縮檔損壞或不完整（{error}）")
}

pub fn use_mount() -> &'static str {
    "這種光碟（UDF 2.50 之類）沒辦法直接解開，請改用「掛載」。"
}

pub fn iso_outside() -> &'static str {
    "指到映像外面"
}

pub fn iso_file_entry(tag: u16) -> String {
    format!("不認得的 File Entry {tag}")
}

pub fn iso_descriptor_range() -> &'static str {
    "配置描述子超出範圍"
}

pub fn iso_embedded_short() -> &'static str {
    "內嵌資料比宣告的短"
}

pub fn iso_allocation(kind: u16) -> String {
    format!("不支援的配置方式 {kind}")
}

pub fn iso_descriptor_loop() -> &'static str {
    "描述子繞圈"
}

pub fn iso_descriptor_next() -> &'static str {
    "描述子接續錯誤"
}

pub fn iso_descriptor_next_range() -> &'static str {
    "描述子接續超出範圍"
}

pub fn iso_too_many_runs() -> &'static str {
    "區段太多"
}

pub fn iso_incomplete() -> &'static str {
    "檔案內容不完整"
}

pub fn iso_too_many_items() -> &'static str {
    "項目太多"
}

pub fn iso_too_deep() -> &'static str {
    "資料夾層數太深或繞圈"
}

pub fn iso_no_directory() -> &'static str {
    "找不到目錄"
}

pub fn rar_unsupported(error: &str) -> String {
    format!("這個 RAR 解不了（{error}）")
}

pub fn rar_resources(error: &str) -> String {
    format!("解開需要的資源太多（{error}）")
}

pub fn list_mismatch() -> &'static str {
    "清單對不起來"
}

pub fn sevenz_method(method: &str) -> String {
    format!("7z 裡用了不支援的壓縮法（{method}）")
}

pub fn too_much_memory() -> &'static str {
    "解開需要的記憶體太多"
}

pub fn less_than_declared() -> &'static str {
    "資料比宣告的少"
}

pub fn zip_unsupported(what: &str) -> String {
    format!("這種 ZIP 解不了（{what}）")
}

pub fn not_staging() -> &'static str {
    "不是壓縮或解壓的暫存資料夾"
}

pub fn no_work() -> &'static str {
    "沒有工作"
}

// fm-win：工作行程與清單

pub fn line_too_long() -> &'static str {
    "一行太長"
}

pub fn is_folder() -> &'static str {
    "這是資料夾，不是壓縮檔。"
}

pub fn bad_list() -> &'static str {
    "處理壓縮檔的程式送回不合理的清單，已停止。"
}

pub fn bad_summary() -> &'static str {
    "處理壓縮檔的程式送回不一致的清單摘要，已停止。"
}

pub fn crashed() -> &'static str {
    "處理壓縮檔的程式意外結束了（檔案可能有問題，或需要的記憶體太多）。"
}

pub fn cancelled() -> &'static str {
    "已取消。"
}

pub fn wrong_password() -> &'static str {
    "密碼不對。"
}

pub fn need_password() -> &'static str {
    "需要密碼。"
}

// fm-win：光碟

pub fn iso_corrupt() -> &'static str {
    "這個 ISO 檔是壞的（或不是光碟映像），掛不起來。"
}

pub fn mounted_unreadable() -> &'static str {
    "光碟掛上了，但讀不到內容。"
}

pub fn mounted_no_letter() -> &'static str {
    "光碟掛上了，但 Windows 沒有給它磁碟代號。"
}

pub fn rollback_failed(reason: &str, error: &str) -> String {
    format!("{reason} 收回失敗，ISO 仍掛載：{error}")
}

pub fn disc_busy(shown: &str) -> String {
    format!("{shown}上還有檔案或視窗開著，先關掉再退出。沒有退出。")
}

pub fn not_a_disc_drive() -> &'static str {
    "這不是光碟機。"
}

pub fn not_an_iso() -> &'static str {
    "無法確認這是掛載的 ISO，沒有退出。"
}

pub fn iso_not_mounted() -> &'static str {
    "這個 ISO 沒有掛載。"
}

pub fn drive_changed() -> &'static str {
    "光碟機已換成別的裝置，沒有退出。"
}

pub fn this_disc() -> &'static str {
    "這個光碟"
}

// fm-win：解壓、壓縮

pub fn network_no_replace() -> &'static str {
    "網路位置上不可以取代。"
}

pub fn extract_label(name: &str) -> String {
    format!("解壓縮「{name}」")
}

pub fn case_clash() -> &'static str {
    "壓縮檔裡有只差大小寫的同名項目，Windows 上放不進同一個位置。"
}

pub fn target_is_link() -> &'static str {
    "目的地的是連結，不能併進去。"
}

pub fn file_folder_clash() -> &'static str {
    "一邊是檔案、一邊是資料夾，不能取代。"
}

pub fn no_room(need: u64, free: u64) -> String {
    format!("空間不夠：需要 {need} MB，只剩 {free} MB。")
}

pub fn zone_warning() -> &'static str {
    "目的磁碟存不了「來自網際網路」的標記，解出來的檔案不會帶著它。"
}

pub fn recycle_nearly_full() -> &'static str {
    "資源回收筒快滿了：如果選「取代」，Windows 會永久清掉回收筒裡最舊的項目。"
}

pub fn only_zip_7z_password() -> &'static str {
    "只有 ZIP 與 7z 可以設密碼。"
}

pub fn no_winrar_for_rar() -> &'static str {
    "這台電腦沒有安裝 WinRAR，不能壓成 RAR。"
}

pub fn compress_label(name: &str) -> String {
    format!("壓縮成「{name}」")
}

pub fn unanswered() -> &'static str {
    "還有問題沒回答，什麼都沒有做。"
}

pub fn leftovers(error: &str) -> String {
    format!("暫存檔清不掉，下次開啟時會再試：{error}")
}

pub fn all_skipped() -> &'static str {
    "沒有解開任何檔案（全部略過）"
}

pub fn extracted(files: u64) -> String {
    format!("解開了 {files} 個檔案")
}

pub fn stopped_because(why: &str) -> String {
    format!("停下來的原因：{why}")
}

pub fn zone_lost() -> &'static str {
    "目的磁碟存不了「來自網際網路」的標記"
}

pub fn not_replaced_partial() -> &'static str {
    "沒有解完整，所以舊的沒有被取代，新的另外取名"
}

pub fn cancelled_replacing(done: u64, left: u64) -> String {
    format!("已取消：取代了 {done} 個，{left} 個沒有取代（舊檔沒有動）")
}

pub fn extract_done_label(name: &str) -> String {
    format!("解壓縮 {name}")
}

pub fn one_file_one_folder() -> &'static str {
    "一邊是檔案、一邊是資料夾"
}

pub fn target_link() -> &'static str {
    "目的地的是連結"
}

pub fn not_replaced_saved_as(why: &str, other: &str) -> String {
    format!("沒有取代（{why}），新的另存為「{other}」")
}

pub fn replace_note(path: &str) -> String {
    format!("取代：準備把舊的 {path} 丟到資源回收筒")
}

pub fn new_saved_as(name: &str) -> String {
    format!("，新的另存為「{name}」")
}

pub fn new_not_placed() -> &'static str {
    "，新的沒有放進去"
}

/// `new` 是 [`new_saved_as`] 或 [`new_not_placed`]。
pub fn appeared_while_replacing(aside: &str, new: &str) -> String {
    format!("取代途中目的地出現了同名檔，沒有動它；舊檔放回為「{aside}」{new}。")
}

pub fn changed_while_packing() -> &'static str {
    "壓的途中內容改了，壓縮檔裡的那一份可能不完整。"
}

pub fn same_name_folder() -> &'static str {
    "同名的是資料夾或連結。"
}

pub fn no_free_name() -> &'static str {
    "找不到可以用的名稱。"
}

pub fn old_not_recycled() -> &'static str {
    "舊的沒有進回收筒"
}

pub fn old_not_replaced(why: &str) -> String {
    format!("沒有取代舊檔：{why}")
}

pub fn item_done() -> &'static str {
    "完成"
}

pub fn item_not_done() -> &'static str {
    "沒有完成"
}

pub fn packed(name: &str, files: u64) -> String {
    format!("壓好了「{name}」（{files} 個檔案）")
}

pub fn not_packed(why: &str) -> String {
    format!("沒有壓進去：{why}")
}

pub fn skipped_count(count: usize) -> String {
    format!("有 {count} 個項目沒壓進去")
}

pub fn changed_count(count: usize, first: &str) -> String {
    format!("壓的途中有 {count} 個來源改了（例如 {first}）")
}

pub fn compress_done_label(name: &str) -> String {
    format!("壓縮 {name}")
}
