//! fm-win/src/remote（C）：AI 介面伺服器給 AI 的話、紀錄與工作列上的字。

// 每個指令（answer）

pub fn indexing() -> &'static str {
    "搜尋清單還在建立，結果可能不完整；過一下再查一次，先不要說找不到。NAS、USB、光碟不在清單裡，改用 list。"
}

pub fn not_allowed() -> &'static str {
    "不在允許的資料夾。"
}

pub fn no_app() -> &'static str {
    "檔案總管沒有在回應。"
}

pub fn timed_out() -> &'static str {
    "超過時間沒有完成。"
}

pub fn bad_search() -> &'static str {
    "要找的文字是空的或太長。"
}

pub fn open_unsure() -> &'static str {
    "檔案總管沒有回應，不確定有沒有切過去。"
}

// 紀錄上寫的那一行

pub fn log_state() -> &'static str {
    "查看狀態"
}

pub fn log_list(folder: &str) -> String {
    format!("列出：{folder}")
}

pub fn log_search(text: &str) -> String {
    format!("搜尋：{text}")
}

pub fn log_search_under(text: &str, under: &str) -> String {
    format!("搜尋：{text}（{under}）")
}

pub fn log_open(path: &str) -> String {
    format!("開啟：{path}")
}

pub fn log_archive_list(archive: &str) -> String {
    format!("看壓縮檔：{archive}")
}

pub fn log_hash(path: &str) -> String {
    format!("雜湊：{path}")
}

pub fn log_compare(first: &str, second: &str) -> String {
    format!("比對：{first}、{second}")
}

pub fn log_duplicates(folder: &str) -> String {
    format!("找重複檔案：{folder}")
}

pub fn log_git_status(folder: &str) -> String {
    format!("Git 狀態：{folder}")
}

pub fn log_who_locks(file: &str) -> String {
    format!("誰占用：{file}")
}

pub fn log_image(sources: &[String]) -> String {
    format!("轉換圖片：{}", sources.join("、"))
}

pub fn log_encode(file: &str, to: &str) -> String {
    format!("轉換編碼：{file}（{to}）")
}

pub fn log_split(file: &str) -> String {
    format!("分割：{file}")
}

pub fn log_join(file: &str) -> String {
    format!("合併：{file}")
}

pub fn log_extract(archive: &str) -> String {
    format!("解壓縮：{archive}")
}

pub fn log_extract_into(archive: &str, into: &str) -> String {
    format!("解壓縮：{archive}（到 {into}）")
}

pub fn log_compress(output: &str) -> String {
    format!("壓縮：{output}")
}

pub fn log_mount(iso: &str) -> String {
    format!("掛載：{iso}")
}

pub fn log_unmount(iso: &str) -> String {
    format!("退出光碟：{iso}")
}

pub fn log_job(id: u64) -> String {
    format!("查工作 {id}")
}

pub fn log_cancel_job(id: u64) -> String {
    format!("取消工作 {id}")
}

pub fn log_remote_sites() -> &'static str {
    "查看遠端連線"
}

pub fn log_remote_add(name: &str, user: &str, host: &str, direct: bool) -> String {
    let how = if direct {
        "，直接用正式名稱上傳"
    } else {
        ""
    };
    format!("新增遠端連線：{name}（{user}@{host}）{how}")
}

pub fn log_remote_list(connection: &str, folder: Option<&str>) -> String {
    format!("列出遠端：{connection} {}", folder.unwrap_or("起始資料夾"))
}

pub fn log_remote_download(connection: &str, paths: &[String], into: &str) -> String {
    format!("從遠端下載：{connection} {}（到 {into}）", paths.join("、"))
}

pub fn log_remote_upload(
    connection: &str,
    sources: &[String],
    into: &str,
    replace: bool,
) -> String {
    format!(
        "上傳到遠端{}：{}（到 {connection} {into}）",
        if replace { "並覆蓋" } else { "" },
        sources.join("、")
    )
}

pub fn log_remote_rename(connection: &str, path: &str, name: &str) -> String {
    format!("遠端改名：{connection} {path}（改成 {name}）")
}

pub fn log_remote_delete(connection: &str, paths: &[String]) -> String {
    format!("遠端刪除：{connection} {}", paths.join("、"))
}

pub fn log_remote_move(connection: &str, paths: &[String], into: &str) -> String {
    format!("遠端搬移：{connection} {}（到 {into}）", paths.join("、"))
}

// 其他指令（tools、extra）

pub fn too_many_jobs() -> &'static str {
    "還沒做完的工作太多，請等一下。"
}

pub fn need_file() -> &'static str {
    "這是資料夾，需要的是檔案。"
}

pub fn no_thread() -> &'static str {
    "開不了執行緒。"
}

pub fn title_archive_list(name: &str) -> String {
    format!("看「{name}」的內容")
}

pub fn title_hash(name: &str) -> String {
    format!("SHA-256「{name}」")
}

pub fn hash_interrupted() -> &'static str {
    "雜湊中斷了。"
}

pub fn same_kind() -> &'static str {
    "兩個都要是檔案，或兩個都要是資料夾。"
}

pub fn title_compare(first: &str, second: &str) -> String {
    format!("比對「{first}」與「{second}」")
}

pub fn title_extract(name: &str) -> String {
    format!("解壓縮「{name}」")
}

pub fn bad_output_name() -> &'static str {
    "輸出檔名要以 .zip、.7z、.tar.gz、.tgz 或 .rar 結尾。"
}

pub fn nothing_to_compress() -> &'static str {
    "沒有要壓縮的項目。"
}

pub fn title_compress(name: &str) -> String {
    format!("壓縮成「{name}」")
}

pub fn title_disc(eject: bool, name: &str) -> String {
    let verb = if eject { "退出" } else { "掛載" };
    format!("{verb}「{name}」")
}

pub fn no_such_job() -> &'static str {
    "沒有這個工作編號（可能太舊，或檔案總管重開過）。"
}

pub fn listing_interrupted() -> &'static str {
    "讀清單中斷了。"
}

pub fn too_many_items() -> &'static str {
    "裡面超過 10 萬個項目，清單沒有列出來；解壓時檔案總管會問使用者。"
}

pub fn very_large() -> &'static str {
    "解開後特別大，清單可能沒有列完；解壓時檔案總管會問使用者。"
}

pub fn diff_too_big() -> &'static str {
    "檔案超過 2 MB，只比是否相同。"
}

pub fn diff_not_text() -> &'static str {
    "不是文字檔，只比是否相同。"
}

pub fn diff_same_text() -> &'static str {
    "文字內容相同，只有編碼或換行以外的位元組不同。"
}

pub fn diff_too_long() -> &'static str {
    "差異太長，只列出前面的部分。"
}

pub fn interrupted() -> &'static str {
    "中斷了。"
}

pub fn bad_encoding() -> &'static str {
    "編碼只能是 utf-8、utf-8-bom、utf-16le、utf-16be、big5、gbk、shift-jis、windows-1252。"
}

pub fn bad_image_format() -> &'static str {
    "to 只能是 jpg、png、webp、bmp、gif、tif、ico、tga、qoi。"
}

pub fn bad_size() -> &'static str {
    "百分比與寬高要是大於 0 的整數。"
}

pub fn percent_or_size() -> &'static str {
    "percent 與 width、height 只能給一種。"
}

pub fn bad_rotate() -> &'static str {
    "rotate 只能是 90、180、270（順時針）。"
}

pub fn bad_flip() -> &'static str {
    "flip 只能是 horizontal、vertical、both。"
}

pub fn bad_quality() -> &'static str {
    "quality 要是 1 到 100。"
}

pub fn nothing_to_do() -> &'static str {
    "沒有指定要做什麼（to、percent、width、height、rotate、flip、quality）。"
}

pub fn title_duplicates(name: &str) -> String {
    format!("找「{name}」裡的重複檔案")
}

pub fn title_compare_folders(first: &str, second: &str) -> String {
    format!("比較「{first}」與「{second}」")
}

pub fn title_git(name: &str) -> String {
    format!("「{name}」的 Git 狀態")
}

pub fn title_who(name: &str) -> String {
    format!("查誰占用「{name}」")
}

pub fn no_images() -> &'static str {
    "沒有要轉換的圖片。"
}

pub fn title_images(count: usize) -> String {
    format!("轉換 {count} 張圖片")
}

pub fn bad_split_size() -> &'static str {
    "mb 要是大於 0 的整數。"
}

pub fn title_split(name: &str) -> String {
    format!("分割「{name}」")
}

pub fn need_part() -> &'static str {
    "要給分割片（檔名結尾是 .001、.002…）。"
}

pub fn title_join(name: &str) -> String {
    format!("合併「{name}」")
}

pub fn bad_newline() -> &'static str {
    "newline 只能是 crlf、lf、cr。"
}

pub fn title_encode(name: &str) -> String {
    format!("轉換「{name}」的編碼")
}

// 管道伺服器

pub fn cannot_start() -> &'static str {
    "AI 連線沒辦法啟動。"
}

pub fn cannot_start_because(what: &str) -> String {
    format!("AI 連線沒辦法啟動：{what}")
}

pub fn no_mark() -> &'static str {
    "無法建立記號。"
}

pub fn bad_pipe_name() -> &'static str {
    "管道名稱不對。"
}

pub fn no_user() -> &'static str {
    "查不到目前使用者。"
}

pub fn no_event() -> &'static str {
    "無法建立事件。"
}

pub fn name_taken(reason: &str) -> String {
    format!("管道名稱可能已經被使用。{reason}")
}

pub fn request_too_big() -> &'static str {
    "要求太大（超過 64 KB）。"
}

pub fn log_too_big() -> &'static str {
    "太大的要求"
}

pub fn just_turned_off() -> &'static str {
    "「AI 連線」剛剛關掉了，沒有提供結果。"
}

pub fn folders_changed() -> &'static str {
    "允許的資料夾剛剛改過，沒有提供結果；請再試一次。"
}

pub fn log_unknown() -> &'static str {
    "看不懂的要求"
}

pub fn unknown_request() -> &'static str {
    "看不懂這個要求，請重新開啟檔案總管。"
}

pub fn disk_waiting() -> &'static str {
    "還有太多要求在等磁碟回應。"
}

pub fn processing_interrupted() -> &'static str {
    "處理中斷了。"
}

// 遠端連線（sites）

pub fn bad_remote_path() -> &'static str {
    "遠端路徑要用 / 開頭，而且不能有「..」。"
}

pub fn bad_protocol() -> &'static str {
    "protocol 只能是 auto、sftp、ftps_explicit、ftps_implicit、ftp。"
}

pub fn need_connection() -> &'static str {
    "要給連線的名稱或 id；用 remote_sites 查。"
}

pub fn not_the_root() -> &'static str {
    "不能整個處理根目錄，請指定裡面的項目。"
}

pub fn nothing_to_handle() -> &'static str {
    "沒有要處理的項目。"
}

pub fn title_remote_list(to: &str) -> String {
    format!("列出遠端資料夾（{to}）")
}

pub fn no_root_download() -> &'static str {
    "不能整個下載根目錄，請指定裡面的項目。"
}

pub fn nothing_to_download() -> &'static str {
    "沒有要下載的項目。"
}

pub fn title_download(to: &str) -> String {
    format!("從遠端下載（{to}）")
}

pub fn nothing_to_upload() -> &'static str {
    "沒有要上傳的項目。"
}

pub fn title_upload(to: &str) -> String {
    format!("上傳到遠端（{to}）")
}

pub fn root_rename() -> &'static str {
    "根目錄不能改名。"
}

pub fn bad_new_name() -> &'static str {
    "新名稱不能是空白、「.」「..」，也不能有「/」。"
}

pub fn title_rename(to: &str) -> String {
    format!("遠端改名（{to}）")
}

pub fn too_many_deletes(most: usize) -> String {
    format!("一次最多刪 {most} 項，請分次。")
}

pub fn title_delete(to: &str) -> String {
    format!("遠端刪除（{to}）")
}

pub fn title_move(to: &str) -> String {
    format!("遠端搬移（{to}）")
}

pub fn keep_out() -> &'static str {
    "AI 不能寫進這個位置：檔案總管的設定資料夾、%LOCALAPPDATA%\\Programs 與檔案總管程式所在的資料夾；「啟動」資料夾本身和裡面原有的東西也不能搬走或丟掉，解壓縮到別處的項目不能跑進去（要放東西進去就把它指定成目的地，使用者會收到詢問）。不要重試。"
}

pub fn too_many_proposed(most: usize) -> String {
    format!("一次最多提議 {most} 項。")
}

pub fn overlapping() -> &'static str {
    "同一項提了兩次，或其中一項裝著另一項。"
}

pub fn bad_url() -> &'static str {
    "網址要以 http:// 或 https:// 開頭，不能帶帳號密碼或空白。"
}

pub fn download_local_only() -> &'static str {
    "只能下載到本機的資料夾。"
}

pub fn title_propose_rename(count: usize) -> String {
    format!("提議改名 {count} 項")
}

pub fn title_propose_move(count: usize) -> String {
    format!("提議搬移 {count} 項")
}

pub fn title_propose_trash(count: usize) -> String {
    format!("提議丟回收筒 {count} 項")
}

pub fn title_download_url(host: &str) -> String {
    format!("從 {host} 下載")
}

pub fn log_propose_rename(count: usize) -> String {
    format!("提議改名 {count} 項")
}

pub fn log_propose_move(count: usize, into: &str) -> String {
    format!("提議搬移 {count} 項到 {into}")
}

pub fn log_propose_trash(count: usize) -> String {
    format!("提議把 {count} 項丟到回收筒")
}

pub fn log_download_url(what: &str, into: &str) -> String {
    format!("要求下載 {what} 到 {into}")
}

pub fn propose_bad_name(name: &str) -> String {
    format!("「{name}」不能當新名稱：只給名稱，不含路徑。")
}

pub fn download_needs_name() -> &'static str {
    "網址裡看不出檔名，不能下載到「啟動」資料夾。"
}

pub fn bad_task() -> &'static str {
    "task 要是 1～40 個英數字、- 或 _。"
}

pub fn log_space(folder: &str) -> String {
    format!("查空間 {folder}")
}

pub fn log_overview(folder: &str) -> String {
    format!("資料夾總覽 {folder}")
}

pub fn title_space(name: &str) -> String {
    format!("查空間 {name}")
}

pub fn title_overview(name: &str) -> String {
    format!("總覽 {name}")
}

pub fn bad_limit() -> &'static str {
    "limit 要是 1～50。"
}

pub fn log_undo_list() -> &'static str {
    "列出可以復原的 AI 動作"
}

pub fn log_undo(id: u64) -> String {
    format!("復原 AI 動作 {id}")
}

pub fn title_undo(what: &str, name: &str) -> String {
    format!("復原{what}（{name}）")
}

pub fn no_such_undo() -> &'static str {
    "沒有這個可以復原的 AI 動作。先用 undo_list 看目前有哪些。"
}

pub fn undo_note() -> &'static str {
    "只列得出 AI 自己做、還能復原的本機動作；遠端的上傳、下載、改名、刪除，以及回收筒已經清空的，不能復原。"
}

pub fn log_propose_plan(n: usize) -> String {
    format!("提議一個 {n} 步的計畫")
}

pub fn title_propose_plan(n: usize) -> String {
    format!("照計畫做（{n} 步）")
}

pub fn plan_step_count(most: usize) -> String {
    format!("一個計畫要有 1 到 {most} 步。")
}

pub fn plan_step_bad(n: usize, why: &str) -> String {
    format!("第 {n} 步：{why}")
}

pub fn plan_not_folder(path: &str) -> String {
    format!("「{path}」到這一步是檔案，不是資料夾，不能放東西進去。")
}

pub fn plan_missing(path: &str) -> String {
    format!("找不到 {path}，前面的步驟也不會做出它。")
}

pub fn plan_gone(path: &str) -> String {
    format!("{path} 在前面的步驟已經移走或丟掉了。")
}

pub fn plan_name_taken(name: &str) -> String {
    format!("已經有同名的「{name}」。")
}

pub fn plan_into_itself(path: &str) -> String {
    format!("{path} 不能搬進自己裡面。")
}

pub fn plan_not_listed() -> &'static str {
    "計畫的表上沒有這一項，沒有做。"
}
