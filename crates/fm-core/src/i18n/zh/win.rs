//! fm-win 的其他部分（D）。

pub fn thumbnail_pixels() -> &'static str {
    "無法讀取縮圖的像素。"
}

pub fn ssh_missing() -> &'static str {
    "這台電腦沒有 ssh。請到 Windows 的「選用功能」加裝「OpenSSH 用戶端」。"
}
pub fn unsupported_path() -> &'static str {
    "不支援這種路徑。"
}

pub fn trailing_space() -> &'static str {
    "名稱結尾有空白或點。"
}

pub fn changed_while_hashing() -> &'static str {
    "檔案在計算途中有變動"
}

pub fn type_file() -> &'static str {
    "檔案"
}

pub fn files_still_open(code: u32) -> String {
    format!("還有檔案開著（錯誤 {code}）")
}

pub fn open_trailing_space() -> &'static str {
    "名稱結尾有空白或點，一般程式會開到別的檔案，所以不開。"
}

pub fn new_file_of(extension: impl std::fmt::Display) -> String {
    format!("{extension} 檔案")
}

pub fn size_crashed() -> &'static str {
    "計算大小的工作意外中止。"
}

pub mod device {
    pub fn not_ejectable() -> &'static str {
        "這不是可以退出的裝置。"
    }

    pub fn not_found() -> &'static str {
        "找不到這個裝置，沒有退出。"
    }

    pub fn dismount_failed() -> &'static str {
        "卸下磁碟區失敗。"
    }

    pub fn not_ejected() -> &'static str {
        "裝置沒有退出。"
    }

    pub fn in_use() -> &'static str {
        "還有程式在用這個裝置，關掉開著上面檔案的程式後再試一次。"
    }
}

pub mod error {
    pub fn batch_line_break() -> &'static str {
        "批次檔沒辦法原樣收到含換行的參數，沒有執行。"
    }

    pub fn command_too_long() -> &'static str {
        "命令太長（批次檔最多 8191 字，其他最多 32767），沒有執行。少選幾個檔再試。"
    }

    pub fn with_code(text: impl std::fmt::Display, code: impl std::fmt::Display) -> String {
        format!("{text}（錯誤 {code}）")
    }

    pub fn hresult(hresult: u32, message: impl std::fmt::Display) -> String {
        format!("Windows 回報錯誤（0x{hresult:08X}）：{message}")
    }

    pub fn read_failed(error: impl std::fmt::Display) -> String {
        format!("讀取失敗：{error}")
    }

    pub fn still_waiting() -> &'static str {
        "這個位置還有太多要求在等待回應，這次沒有送出，請稍後重試。"
    }

    pub fn server_timeout() -> &'static str {
        "伺服器超過時間沒有回應，連不上。"
    }

    pub fn program_missing(path: impl std::fmt::Display) -> String {
        format!("找不到檔案：{path}")
    }

    pub fn file_not_found() -> &'static str {
        "找不到檔案"
    }

    pub fn path_not_found() -> &'static str {
        "找不到路徑"
    }

    pub fn access_denied() -> &'static str {
        "沒有權限存取"
    }

    pub fn write_protected() -> &'static str {
        "磁碟有防寫保護"
    }

    pub fn not_ready() -> &'static str {
        "裝置尚未就緒（磁碟機裡可能沒有媒體）"
    }

    pub fn file_in_use() -> &'static str {
        "檔案正被其他程式使用中"
    }

    pub fn computer_silent() -> &'static str {
        "網路上的電腦沒有回應"
    }

    pub fn network_path() -> &'static str {
        "找不到網路路徑，伺服器可能沒開或名稱不對"
    }

    pub fn resource_gone() -> &'static str {
        "網路資源已經不存在"
    }

    pub fn network_lost() -> &'static str {
        "網路連線中斷"
    }

    pub fn no_share() -> &'static str {
        "伺服器上沒有這個共用資料夾"
    }

    pub fn bad_login() -> &'static str {
        "帳號或密碼不對，或尚未登入這台伺服器"
    }

    pub fn network_timeout() -> &'static str {
        "網路作業逾時"
    }

    pub fn bad_name() -> &'static str {
        "名稱或路徑的格式不正確"
    }

    pub fn not_a_folder() -> &'static str {
        "這不是資料夾"
    }

    pub fn unknown_filesystem() -> &'static str {
        "無法辨識這個磁碟的檔案系統"
    }

    pub fn no_program() -> &'static str {
        "沒有可以開啟這種檔案的程式"
    }

    pub fn not_connected() -> &'static str {
        "裝置沒有連接"
    }

    pub fn unreachable() -> &'static str {
        "網路連不上這個位置"
    }

    pub fn other_account() -> &'static str {
        "已經用另一組帳號連到這台伺服器"
    }

    pub fn user_cancelled() -> &'static str {
        "使用者取消了"
    }

    pub fn no_domain() -> &'static str {
        "找不到可以登入的網域伺服器"
    }

    pub fn system_denied() -> &'static str {
        "系統無法存取這個檔案"
    }

    pub fn bad_link() -> &'static str {
        "連結資料夾的內容無法解讀"
    }

    pub fn windows() -> &'static str {
        "Windows 回報錯誤"
    }

    pub fn at_path(path: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("{path}：{why}")
    }
}

pub mod icon {
    pub fn folder() -> &'static str {
        "資料夾不在這裡取圖示。"
    }

    pub fn cloud_only() -> &'static str {
        "檔案只在雲端，不為了圖示下載。"
    }

    pub fn none_in_file() -> &'static str {
        "這個檔案裡沒有圖示。"
    }

    pub fn target_cloud_only() -> &'static str {
        "目標只在雲端。"
    }

    pub fn no_own() -> &'static str {
        "沒有自己的圖示。"
    }

    pub fn unavailable() -> &'static str {
        "取不到圖示。"
    }
}

pub mod holders {
    pub fn folder() -> &'static str {
        "資料夾查不到占用的程式，只能查檔案。"
    }

    pub fn path_too_long() -> &'static str {
        "路徑超過 260 個字元，Windows 查不出占用的程式。"
    }

    pub fn unsettled() -> &'static str {
        "占用的程式一直在變動，這次查不出來。"
    }
}

pub mod preview {
    pub fn web_failed() -> &'static str {
        "網頁畫不出來"
    }

    pub fn link() -> &'static str {
        "這是連結，不提供預覽。"
    }

    pub fn cloud_only() -> &'static str {
        "檔案只在雲端，不為了預覽下載。"
    }

    pub fn unsupported() -> &'static str {
        "這種檔案沒有預覽。"
    }

    pub fn bad_image(code: i32) -> String {
        format!("這張圖片無法解讀（0x{code:08X}）。")
    }

    pub fn too_many_pixels() -> &'static str {
        "圖片超過 2 億像素，不預覽。"
    }

    pub fn cloud_only_session() -> &'static str {
        "這個檔案只在雲端，預覽不會下載它。"
    }

    pub fn too_large() -> &'static str {
        "檔案超過 256 MB，不預覽"
    }

    pub fn network_large() -> &'static str {
        "檔案在網路上，比較大"
    }

    pub fn unreadable() -> &'static str {
        "讀不到這個檔案"
    }

    pub fn cannot_start() -> &'static str {
        "無法啟動預覽"
    }

    pub fn timed_out() -> &'static str {
        "預覽太久（超過 10 秒），已停止"
    }

    pub fn cannot_show() -> &'static str {
        "這個檔案看不了"
    }

    pub fn stalled() -> &'static str {
        "網路上的檔案太久沒有回應，換個檔案再回來就會再試一次"
    }
}

pub mod search {
    pub fn no_disks() -> &'static str {
        "沒有可以搜尋的本機磁碟。"
    }

    pub fn cannot_start() -> &'static str {
        "無法開始搜尋。"
    }
}

pub mod list {
    pub fn no_remote() -> &'static str {
        "這裡讀不到遠端資料夾。"
    }

    pub fn no_recent() -> &'static str {
        "這裡沒有「最近」清單。"
    }

    pub fn crashed() -> &'static str {
        "列目錄的工作意外中止。"
    }

    pub fn bad_server() -> &'static str {
        "伺服器名稱不正確。"
    }
}

pub mod ops {
    pub fn template_too_large() -> &'static str {
        "範本太大"
    }

    pub fn destination_exists() -> &'static str {
        "目的地已經有同名的，沒有動它。"
    }

    pub fn would_delete() -> &'static str {
        "Windows 表示這個項目不會進資源回收筒，所以沒有刪除。"
    }

    pub fn bin_unconfirmed() -> &'static str {
        "原位置已經沒有了，但無法確認它在資源回收筒裡，請打開資源回收筒看一下。"
    }

    pub fn no_free_name() -> &'static str {
        "找不到可以用的名稱。"
    }

    pub fn cannot_replace_each_other() -> &'static str {
        "同名的另一個也是這次要處理的，不能互相取代。"
    }

    pub fn parent_is_file() -> &'static str {
        "原位置的上層現在是一個檔案，放不回去。"
    }

    pub fn unknown_origin() -> &'static str {
        "看不懂原位置。"
    }

    pub fn and_more(count: usize) -> String {
        format!(" 等 {count} 個")
    }

    pub fn partly_placed(at: impl std::fmt::Display) -> String {
        format!("沒有全部放進去，原本的檔案沒有動。放到一半的在 {at}。")
    }

    pub fn originals_left(at: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("已經放到 {at}；原本的沒有刪乾淨，還留著（{why}）。")
    }

    pub fn originals_split(
        at: impl std::fmt::Display,
        binned: impl std::fmt::Display,
        kept: impl std::fmt::Display,
        why: impl std::fmt::Display,
    ) -> String {
        format!(
            "已經放到 {at}。原本的沒有刪乾淨：{binned} 已經在資源回收筒；{kept} 還留著（{why}）。這一項不能復原。"
        )
    }

    pub fn unverified(at: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("Windows 回報已經放到 {at}，但沒辦法核對（{why}），請看一下兩邊。")
    }

    pub fn lost_source() -> &'static str {
        "來源已經不在原位置，但找不到它的新位置，請到目的地看一下。"
    }

    pub fn cancelled() -> &'static str {
        "已取消"
    }

    pub fn partly_done(
        reason: impl std::fmt::Display,
        files: impl std::fmt::Display,
        done: impl std::fmt::Display,
        at: impl std::fmt::Display,
    ) -> String {
        format!("{reason}：{files} 個檔案裡有 {done} 個完成，在 {at}。")
    }

    pub fn maybe_incomplete(reason: impl std::fmt::Display, at: impl std::fmt::Display) -> String {
        format!("{reason}：{at} 可能不完整。")
    }

    pub fn rest_stays(at: impl std::fmt::Display) -> String {
        format!("還沒搬走的留在 {at}。")
    }

    pub fn not_replaced(why: impl std::fmt::Display) -> String {
        format!("舊的沒辦法丟到資源回收筒，所以沒有取代。{why}")
    }

    pub fn old_restored() -> &'static str {
        "舊的已經放回原位。"
    }

    pub fn old_in_bin(original: impl std::fmt::Display) -> String {
        format!("舊的現在在資源回收筒（原位置 {original}）。")
    }

    pub fn cancelled_sentence() -> &'static str {
        "已取消。"
    }

    pub fn contains_link() -> &'static str {
        "裡面有連結，沒有放進來"
    }

    pub fn not_the_root() -> &'static str {
        "磁碟或共用資料夾本身不能這樣操作。"
    }

    pub fn has_links(count: usize, first: impl std::fmt::Display) -> String {
        format!("資料夾裡有 {count} 個連結（第一個是 {first}），不能複製或搬到別的磁碟。")
    }

    pub fn has_bad_names(count: usize) -> String {
        format!("資料夾裡有 {count} 個名稱結尾是空白或點的項目，Windows 會弄錯，所以不做。")
    }

    pub fn into_itself() -> &'static str {
        "不能把資料夾放進它自己或它裡面。"
    }

    pub fn long_path() -> &'static str {
        "路徑超過 260 字，Windows 的複製引擎做不了（同一顆磁碟內可以搬移或改名）。"
    }

    pub fn trailing_space() -> &'static str {
        "名稱結尾有空白或點，Windows 會動到別的檔案，所以不做。"
    }

    pub fn no_longer_same() -> &'static str {
        "這裡現在已經不是原本看到的那一個，沒有動它。"
    }

    pub fn missing_parts(names: impl std::fmt::Display) -> String {
        format!("缺少分割片：{names}")
    }

    pub fn not_for_folders() -> &'static str {
        "資料夾不能這樣處理。"
    }

    pub fn copy_suffix() -> &'static str {
        " - 複製"
    }

    pub fn copy_suffix_numbered(n: impl std::fmt::Display) -> String {
        format!(" - 複製 ({n})")
    }

    pub fn not_handled_here() -> &'static str {
        "不是這裡處理的動作。"
    }

    pub fn name_taken(name: impl std::fmt::Display) -> String {
        format!("已經有叫「{name}」的了。")
    }

    pub fn count_mismatch() -> &'static str {
        "項目與新名稱的數量對不起來。"
    }

    pub fn batch_blocked() -> &'static str {
        "同一批裡有項目不能改，整批都沒有動。"
    }

    pub fn batch_one_folder() -> &'static str {
        "批次改名只能改同一個資料夾裡的項目。"
    }

    pub fn nothing_to_rename() -> &'static str {
        "沒有要改名的項目。"
    }

    pub fn bin_nearly_full() -> &'static str {
        "資源回收筒快滿了，丟進這些之後，Windows 會永久清掉裡面最舊的項目。"
    }

    pub fn already_here() -> &'static str {
        "已經在這個資料夾裡了。"
    }

    pub fn no_network_move() -> &'static str {
        "網路位置不支援搬移，請改用複製。"
    }

    pub fn no_link_across_disks() -> &'static str {
        "連結不能複製或搬到別的磁碟。"
    }

    pub fn no_network_replace() -> &'static str {
        "網路位置上不可以取代。"
    }

    pub fn replace_source() -> &'static str {
        "要取代的是來源自己，或裝著來源的資料夾。"
    }

    pub fn no_space(need: impl std::fmt::Display, free: impl std::fmt::Display) -> String {
        format!("空間不夠：需要 {need} MB，只剩 {free} MB。")
    }

    pub fn no_streams(count: usize) -> String {
        format!(
            "目的磁碟不支援附加資料流，{count} 個檔案的附加資料（主要內容以外的部分）不會帶過去。"
        )
    }

    pub fn not_touched() -> &'static str {
        "沒有動。"
    }

    pub fn stopped(name: impl std::fmt::Display, done: usize) -> String {
        format!("「{name}」沒有改成，所以停在那裡（已改好 {done} 個），這一個沒有動。")
    }

    pub fn not_started() -> &'static str {
        "沒有開始動作。"
    }

    pub fn target_refuses() -> &'static str {
        "這個目標不接受選取的項目。"
    }

    pub fn check_cancelled() -> &'static str {
        "已取消檢查。"
    }

    pub fn not_told() -> &'static str {
        "回收筒快滿了，Windows 會清掉最舊的項目；再做一次會先問你。"
    }

    pub fn replace_purges() -> &'static str {
        "資源回收筒快滿了：如果選「取代」，Windows 會永久清掉回收筒裡最舊的項目。"
    }

    pub fn not_a_folder() -> &'static str {
        "這不是資料夾。"
    }
}

pub mod drop {
    pub fn bad_name() -> &'static str {
        "名稱不對。"
    }

    pub fn no_files() -> &'static str {
        "沒有檔案。"
    }

    pub fn unreadable(why: impl std::fmt::Display) -> String {
        format!("拿不到拖進來的內容：{why}")
    }

    pub fn bad_format() -> &'static str {
        "資料格式不對。"
    }

    pub fn no_memory() -> &'static str {
        "讀不到記憶體。"
    }

    pub fn attachment() -> &'static str {
        "附件"
    }

    pub fn escaping_name() -> &'static str {
        "名稱不對（想寫到別的資料夾）。"
    }

    pub fn short_list() -> &'static str {
        "清單不完整。"
    }

    pub fn empty() -> &'static str {
        "內容是空的。"
    }

    pub fn incomplete() -> &'static str {
        "內容不完整。"
    }

    pub fn too_big() -> &'static str {
        "附件比暫存磁碟剩下的空間大，沒有放進來。"
    }

    pub fn changed_after(path: impl std::fmt::Display) -> String {
        format!("{path} 放下之後改過了")
    }

    pub fn not_binned(path: impl std::fmt::Display) -> String {
        format!("{path} 沒有丟進資源回收筒")
    }
}

pub mod bin {
    pub fn network() -> &'static str {
        "網路位置沒有資源回收筒，丟掉就找不回來，所以不刪。"
    }

    pub fn no_bin() -> &'static str {
        "這個磁碟沒有資源回收筒，丟掉就找不回來，所以不刪。"
    }

    pub fn set_to_delete() -> &'static str {
        "這個磁碟的資源回收筒設成「直接刪除」，丟掉就找不回來，所以不刪。"
    }

    pub fn path_too_long() -> &'static str {
        "路徑太長，進不了資源回收筒，所以不刪。"
    }

    pub fn unknown_limit() -> &'static str {
        "讀不到資源回收筒的大小上限，超過 1 GB 的不敢丟，所以不刪。"
    }

    pub fn over_limit() -> &'static str {
        "比資源回收筒的上限還大，丟掉會直接消失，所以不刪。"
    }

    pub fn over_total() -> &'static str {
        "跟這次其他項目加起來超過資源回收筒上限，先丟的會被清掉，所以這個不刪。"
    }

    pub fn not_in_bin() -> &'static str {
        "這不是資源回收筒裡的項目。"
    }

    pub fn no_record() -> &'static str {
        "讀不到它的刪除紀錄。"
    }

    pub fn unknown_origin() -> &'static str {
        "看不懂它的原位置。"
    }

    pub fn unreadable(drives: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("讀不到 {drives} 的資源回收筒：{why}。")
    }
}

pub mod clipboard {
    pub fn busy() -> &'static str {
        "剪貼簿正被別的程式使用，請再試一次。"
    }

    pub fn not_written() -> &'static str {
        "剛才的剪下／複製沒有寫進剪貼簿，裡面還是舊的內容，請重新剪下或複製一次。"
    }

    pub fn nothing() -> &'static str {
        "沒有可以放進剪貼簿的項目。"
    }
}

pub mod summary {
    pub fn done_at(path: impl std::fmt::Display) -> String {
        format!("完成：{path}")
    }

    pub fn done() -> &'static str {
        "完成"
    }

    pub fn skipped() -> &'static str {
        "略過"
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("沒有完成：{why}")
    }

    pub fn uncertain(why: impl std::fmt::Display) -> String {
        format!("不確定：{why}")
    }
}

pub mod undo {
    pub fn new_folder(count: usize) -> String {
        format!("新增資料夾 {count} 個項目")
    }

    pub fn new_file(count: usize) -> String {
        format!("新增檔案 {count} 個項目")
    }

    pub fn rename(count: usize) -> String {
        format!("改名 {count} 個項目")
    }

    pub fn recycle(count: usize) -> String {
        format!("丟到資源回收筒 {count} 個項目")
    }

    pub fn restore(count: usize) -> String {
        format!("還原 {count} 個項目")
    }

    pub fn purge(count: usize) -> String {
        format!("永久刪除 {count} 個項目")
    }

    pub fn moving(count: usize) -> String {
        format!("搬移 {count} 個項目")
    }

    pub fn copying(count: usize) -> String {
        format!("複製 {count} 個項目")
    }

    pub fn occupied() -> &'static str {
        "原位置已經有東西了，不動。"
    }

    pub fn copy_changed() -> &'static str {
        "複製出來之後被改過了，不動。"
    }

    pub fn folder_gone() -> &'static str {
        "原本的資料夾不見了，不動。"
    }

    pub fn not_all_back(
        reason: impl std::fmt::Display,
        now: impl std::fmt::Display,
        at: impl std::fmt::Display,
    ) -> String {
        format!("沒有全部搬回去（{reason}），請看一下 {now} 和 {at}。")
    }

    pub fn to_bin_instead(name: impl std::fmt::Display) -> String {
        format!("原本的資料夾已經不在了，所以 {name} 改丟到資源回收筒")
    }

    pub fn folder_not_empty() -> &'static str {
        "資料夾裡已經有東西了，不動。"
    }

    pub fn new_removed() -> &'static str {
        "新的已經撤掉，舊的還在資源回收筒。"
    }

    pub fn no_longer_binned() -> &'static str {
        "已經不在資源回收筒裡了。"
    }

    pub fn gone() -> &'static str {
        "這個動作已經不能復原了。"
    }

    pub fn would_purge() -> &'static str {
        "資源回收筒快滿了：復原要先把新的丟進去，Windows 會清掉舊項目，要救回的舊檔可能就在裡面，所以整項不動。"
    }

    pub fn purge_warning() -> &'static str {
        "資源回收筒快滿了，復原之後，Windows 會永久清掉回收筒裡最舊的項目。"
    }
}

pub mod shell {
    pub fn no_reason() -> &'static str {
        "Windows 沒有完成這個動作，也沒有說原因。"
    }

    pub fn denied() -> &'static str {
        "沒有權限"
    }

    pub fn read_only() -> &'static str {
        "唯讀，沒有權限"
    }

    pub fn needs_admin() -> &'static str {
        "需要系統管理員權限，這個程式不提升權限"
    }

    pub fn in_use() -> &'static str {
        "別的程式正在使用"
    }

    pub fn no_space() -> &'static str {
        "磁碟空間不夠"
    }

    pub fn not_recyclable() -> &'static str {
        "進不了資源回收筒"
    }

    pub fn with_code(text: impl std::fmt::Display, code: i32) -> String {
        format!("{text}（0x{code:08X}）")
    }

    pub fn target_busy() -> &'static str {
        "這個傳送目標還在處理"
    }

    pub fn trailing_space() -> &'static str {
        "名稱結尾有空白或點，一般程式會指到別的檔案，所以不做。"
    }

    pub fn no_items() -> &'static str {
        "沒有項目。"
    }

    pub fn no_properties() -> &'static str {
        "Windows 沒有打開內容視窗。"
    }

    pub fn still_checking() -> &'static str {
        "這個檔案還在查詢，請稍後重試。"
    }
}

pub mod shortcut {
    pub fn path_too_long() -> &'static str {
        "路徑超過 260 個字元，Windows 建立不了指向它的捷徑。"
    }

    pub fn drive() -> &'static str {
        "磁碟機不能在旁邊建立捷徑。"
    }

    pub fn too_many() -> &'static str {
        "同名的捷徑太多了。"
    }

    /// 捷徑檔名後面接的字（跟檔案總管一樣照目前語言）。
    pub fn suffix() -> &'static str {
        " - 捷徑"
    }
}

pub mod places {
    pub fn network_drive() -> &'static str {
        "網路磁碟機"
    }

    pub fn removable() -> &'static str {
        "卸除式磁碟"
    }

    pub fn optical() -> &'static str {
        "光碟機"
    }

    pub fn local() -> &'static str {
        "本機磁碟"
    }

    pub fn desktop() -> &'static str {
        "桌面"
    }

    pub fn downloads() -> &'static str {
        "下載"
    }

    pub fn documents() -> &'static str {
        "文件"
    }

    pub fn pictures() -> &'static str {
        "圖片"
    }

    pub fn music() -> &'static str {
        "音樂"
    }

    pub fn videos() -> &'static str {
        "影片"
    }
}

pub mod menu {
    pub fn refused(why: impl std::fmt::Display) -> String {
        format!("Windows 不給這份選單（{why}）")
    }

    pub fn no_folder() -> &'static str {
        "沒有資料夾"
    }

    pub fn no_item() -> &'static str {
        "沒有項目"
    }

    pub fn no_worker(why: impl std::fmt::Display) -> String {
        format!("開不了工作行程：{why}")
    }

    pub fn no_such_item() -> &'static str {
        "沒有這個項目"
    }

    pub fn no_selection() -> &'static str {
        "沒有選取"
    }

    pub fn program_error(why: impl std::fmt::Display) -> String {
        format!("那個程式回報錯誤（{why}）")
    }

    pub fn proxy_title() -> &'static str {
        "檔案總管"
    }
}

pub mod thumbnail {
    pub fn shortcut() -> &'static str {
        "捷徑檔不取縮圖。"
    }

    pub fn folder() -> &'static str {
        "資料夾沒有縮圖。"
    }

    pub fn cloud_only() -> &'static str {
        "檔案只在雲端，不為了縮圖下載。"
    }

    pub fn network_large() -> &'static str {
        "網路上超過 50 MB 的檔案不取縮圖。"
    }

    pub fn trailing_space() -> &'static str {
        "名稱結尾有空白或點，Windows 無法產生縮圖。"
    }

    pub fn none() -> &'static str {
        "這個檔案沒有縮圖。"
    }
}

pub mod journal {
    pub fn new_folder(name: &str) -> String {
        format!("新增資料夾「{name}」")
    }

    pub fn new_file(name: &str) -> String {
        format!("新增「{name}」")
    }

    pub fn rename(name: &str) -> String {
        format!("改名為「{name}」")
    }

    pub fn rename_many(count: usize) -> String {
        format!("批次改名 {count} 個項目")
    }

    pub fn transfer(moving: bool, count: usize, into: &str) -> String {
        let verb = if moving { "搬移" } else { "複製" };
        format!("{verb} {count} 個項目到 {into}")
    }

    pub fn undo(of: &str) -> String {
        format!("復原：{of}")
    }

    pub fn replace_prepare(old: &str) -> String {
        format!("取代：準備把舊的 {old} 丟到資源回收筒")
    }

    pub fn replace_in_bin(old: &str, bin: &str) -> String {
        format!("取代：舊的 {old} 現在在資源回收筒（{bin}）")
    }

    pub fn undo_replace_in_bin(old: &str, bin: &str) -> String {
        format!("復原取代：舊的 {old} 還在資源回收筒（{bin}）")
    }

    pub fn no_file_id() -> &'static str {
        "無法確認暫存項目的檔案代號"
    }

    pub fn no_real_path() -> &'static str {
        "查不到暫存資料夾的真正位置"
    }

    pub fn cannot_write(cause: impl std::fmt::Display) -> String {
        format!("寫不進操作紀錄，所以不動手：{cause}")
    }

    pub fn unknown_record() -> &'static str {
        "找不到這筆操作紀錄。"
    }

    pub fn temp_stuck(path: impl std::fmt::Display) -> String {
        format!("暫存檔清不掉：{path}")
    }
}
