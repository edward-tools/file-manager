//! fm-app 的工具箱、批次改名、Git（D）。

pub fn changed_since_scan(count: usize) -> String {
    format!("有 {count} 個檔案在掃描之後改過或不見了，沒有動它們。")
}

pub fn cancel() -> &'static str {
    "取消"
}

pub fn close() -> &'static str {
    "關閉"
}

pub fn name_why(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{name}（{why}）")
}

pub mod batch {
    pub fn find() -> &'static str {
        "要找的字"
    }

    pub fn replace_with() -> &'static str {
        "換成（可以留空）"
    }

    pub fn prefix() -> &'static str {
        "加在前面"
    }

    pub fn suffix() -> &'static str {
        "加在後面"
    }

    pub fn new_name() -> &'static str {
        "新名稱（可以留空）"
    }

    pub fn preset_name() -> &'static str {
        "組合名稱"
    }

    pub fn reading_taken() -> &'static str {
        "正在讀拍攝時間…"
    }
}

pub mod git {
    pub fn detached(branch: impl std::fmt::Display) -> String {
        format!("Git：分離於 {branch}")
    }

    pub fn branch(branch: impl std::fmt::Display) -> String {
        format!("Git：{branch}")
    }

    pub fn changed() -> &'static str {
        "改"
    }

    pub fn added() -> &'static str {
        "新"
    }

    pub fn untracked() -> &'static str {
        "未追蹤"
    }

    pub fn deleted() -> &'static str {
        "刪"
    }

    pub fn clean() -> &'static str {
        "沒有改動"
    }
}

pub mod drive {
    pub fn connect_failed(why: impl std::fmt::Display) -> String {
        format!("連線網路磁碟機失敗：{why}")
    }

    pub fn busy(jobs: usize, name: impl std::fmt::Display) -> String {
        format!("還有 {jobs} 個工作在用「{name}」，做完再退出。")
    }

    pub fn ejecting() -> &'static str {
        "正在退出…"
    }

    pub fn ejected(name: impl std::fmt::Display) -> String {
        format!("已退出「{name}」，可以拔掉了。")
    }

    pub fn no_answer() -> &'static str {
        "沒有回應。"
    }

    pub fn eject_failed(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("沒有退出「{name}」：{why}")
    }

    pub fn disconnecting() -> &'static str {
        "正在中斷…"
    }

    pub fn disconnected(name: impl std::fmt::Display) -> String {
        format!("已中斷連線：{name}")
    }

    pub fn disconnect_failed(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("沒有中斷「{name}」：{why}")
    }

    pub fn disconnect_no_answer(name: impl std::fmt::Display) -> String {
        format!("沒有中斷「{name}」：沒有回應。")
    }
}

pub mod image {
    pub fn quality_hint() -> &'static str {
        "1～100"
    }

    pub fn percent() -> &'static str {
        "百分比"
    }

    pub fn width_hint() -> &'static str {
        "寬（可留空）"
    }

    pub fn height_hint() -> &'static str {
        "高（可留空）"
    }

    pub fn bad_quality() -> &'static str {
        "JPG 品質要填 1 到 100。"
    }

    pub fn bad_percent() -> &'static str {
        "百分比要填大於 0 的整數。"
    }

    pub fn need_side() -> &'static str {
        "寬或高至少填一個。"
    }

    pub fn bad_size() -> &'static str {
        "寬高要填大於 0 的整數。"
    }

    pub fn title_one(name: impl std::fmt::Display) -> String {
        format!("圖片：{name}")
    }

    pub fn title_many(count: usize) -> String {
        format!("圖片：{count} 張一起處理")
    }

    pub fn same_format() -> &'static str {
        "跟原本一樣"
    }

    pub fn keep_size() -> &'static str {
        "原大小"
    }

    pub fn fit() -> &'static str {
        "指定長寬（維持比例）"
    }

    pub fn no_turn() -> &'static str {
        "不轉"
    }

    pub fn turn_right() -> &'static str {
        "右轉 90°"
    }

    pub fn turn_left() -> &'static str {
        "左轉 90°"
    }

    pub fn flip_horizontal() -> &'static str {
        "左右翻轉"
    }

    pub fn flip_vertical() -> &'static str {
        "上下翻轉"
    }

    pub fn save_as() -> &'static str {
        "存成"
    }

    pub fn quality() -> &'static str {
        "JPG 品質"
    }

    pub fn size() -> &'static str {
        "大小"
    }

    pub fn width() -> &'static str {
        "寬（像素）"
    }

    pub fn height() -> &'static str {
        "高（像素）"
    }

    pub fn rotate() -> &'static str {
        "旋轉"
    }

    pub fn flip() -> &'static str {
        "翻轉"
    }

    pub fn note() -> &'static str {
        "另存新檔在原檔旁邊，原檔不變；同名時加編號。手機照片會照拍攝方向擺正。"
    }

    pub fn webp_note() -> &'static str {
        "WebP 只能存成無損，檔案可能比 JPG 大。"
    }

    pub fn start() -> &'static str {
        "開始"
    }
}

pub mod shell {
    pub fn failed(what: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("{what}：{why}")
    }

    pub fn putty_key() -> &'static str {
        "PPK 金鑰 Windows 的 ssh 讀不了，請轉成 OpenSSH 格式。"
    }

    pub fn terminal() -> &'static str {
        "開不了終端機"
    }

    pub fn window() -> &'static str {
        "開不了新視窗"
    }

    pub fn open() -> &'static str {
        "開啟失敗"
    }

    pub fn not_run() -> &'static str {
        "沒有執行"
    }

    pub fn properties() -> &'static str {
        "打不開內容"
    }

    pub fn shortcuts_made(count: usize) -> String {
        format!("已建立 {count} 個捷徑")
    }

    pub fn no_shortcuts() -> &'static str {
        "沒有建立捷徑"
    }

    pub fn sent(name: impl std::fmt::Display) -> String {
        format!("已傳送到「{name}」")
    }

    pub fn not_sent() -> &'static str {
        "傳送失敗"
    }

    pub fn wallpaper_set() -> &'static str {
        "已設成桌布"
    }

    pub fn no_wallpaper() -> &'static str {
        "沒有設成桌布"
    }

    pub fn names_copied(count: usize) -> String {
        format!("已複製 {count} 個檔名")
    }
}

pub mod hash {
    pub fn paste() -> &'static str {
        "貼上要比對的 SHA-256"
    }

    pub fn copied() -> &'static str {
        "已複製 SHA-256"
    }

    pub fn computing() -> &'static str {
        "計算中…"
    }

    pub fn progress(
        percent: f64,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("計算中… {percent:.0}%（{done}／{total}）")
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("算不出來：{why}")
    }

    pub fn matches() -> &'static str {
        "相符"
    }

    pub fn differs() -> &'static str {
        "不相符"
    }

    pub fn not_sha() -> &'static str {
        "貼上的不是 SHA-256"
    }

    pub fn copy() -> &'static str {
        "複製"
    }
}

pub mod holders {
    pub fn see_in_task_manager() -> &'static str {
        "在工作管理員 TM 看是誰"
    }

    pub fn no_task_manager() -> &'static str {
        "無法打開工作管理員 TM"
    }

    pub fn no_answer() -> &'static str {
        "查詢沒有回應。"
    }

    pub fn title() -> &'static str {
        "誰占用這個檔案"
    }

    pub fn looking() -> &'static str {
        "查詢中…"
    }

    pub fn none() -> &'static str {
        "沒有程式占用這個檔案。"
    }

    pub fn holder(name: impl std::fmt::Display, pid: impl std::fmt::Display) -> String {
        format!("{name}（PID {pid}）")
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("查不到：{why}")
    }

    pub fn note() -> &'static str {
        "只列出來，不會結束任何程式。別的使用者或系統的程式可能看不到。"
    }

    pub fn again() -> &'static str {
        "重新查詢"
    }
}

pub mod progress {
    pub fn preparing() -> &'static str {
        "準備中…"
    }

    pub fn of(
        text: impl std::fmt::Display,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("{text}　{done}／{total}")
    }

    pub fn done(text: impl std::fmt::Display, done: impl std::fmt::Display) -> String {
        format!("{text}　{done}")
    }

    pub fn bytes(
        text: impl std::fmt::Display,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("{text}（{done}／{total}）")
    }
}

pub mod dup {
    pub fn selected(count: usize) -> String {
        format!("選取的 {count} 個項目")
    }

    pub fn title() -> &'static str {
        "找重複檔案"
    }

    pub fn none(scanned: u64) -> String {
        format!("看了 {scanned} 個檔案，沒有內容重複的。")
    }

    pub fn found(scanned: u64, groups: usize, wasted: impl std::fmt::Display) -> String {
        format!("看了 {scanned} 個檔案，{groups} 組重複，多佔 {wasted}。預設都不勾。")
    }

    pub fn hard_links(count: u64) -> String {
        format!("另有 {count} 個硬連結（同一個檔案的其他名字），不算重複。")
    }

    pub fn skipped(
        count: usize,
        names: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        format!("有 {count} 個項目沒有比到：{names}{more}")
    }

    pub fn emptied(count: usize) -> String {
        format!("有 {count} 組全部勾了：那些內容一份都不會留下。")
    }

    pub fn chosen(count: usize, size: impl std::fmt::Display) -> String {
        format!("勾了 {count} 個（{size}）")
    }

    pub fn nothing() -> &'static str {
        "還沒有勾任何檔案"
    }

    pub fn check_newer() -> &'static str {
        "勾選每組較新的"
    }

    pub fn check_none() -> &'static str {
        "全部不勾"
    }

    pub fn recycle() -> &'static str {
        "丟到資源回收筒"
    }

    pub fn group(number: usize, count: usize, size: impl std::fmt::Display) -> String {
        format!("第 {number} 組：{count} 個相同的檔案，各 {size}")
    }
}

pub mod compare {
    pub fn side(label: impl std::fmt::Display, path: impl std::fmt::Display) -> String {
        format!("{label}：{path}")
    }

    pub fn title() -> &'static str {
        "比較兩邊資料夾"
    }

    pub fn left() -> &'static str {
        "左"
    }

    pub fn right() -> &'static str {
        "右"
    }

    pub fn contents() -> &'static str {
        "比對內容（不打勾只比大小與修改時間）"
    }

    pub fn left_only() -> &'static str {
        "只在左"
    }

    pub fn right_only() -> &'static str {
        "只在右"
    }

    pub fn different() -> &'static str {
        "內容不同"
    }

    pub fn same() -> &'static str {
        "相同"
    }

    pub fn skipped(count: usize, names: impl std::fmt::Display) -> String {
        format!("有 {count} 個項目沒有比到：{names}")
    }

    pub fn nothing() -> &'static str {
        "兩邊都沒有可以比的項目。"
    }

    pub fn filtered_out() -> &'static str {
        "勾選的分類裡沒有項目。"
    }

    pub fn to_left() -> &'static str {
        "← 複製到左邊"
    }

    pub fn to_right() -> &'static str {
        "複製到右邊 →"
    }

    pub fn checked(count: usize) -> String {
        format!("勾了 {count} 個")
    }

    pub fn all() -> &'static str {
        "全選"
    }

    pub fn none() -> &'static str {
        "全不選"
    }

    pub fn folder() -> &'static str {
        "資料夾"
    }

    pub fn size_time(size: impl std::fmt::Display, time: impl std::fmt::Display) -> String {
        format!("{size}　{time}")
    }

    pub fn differs() -> &'static str {
        "不同"
    }
}

pub mod diff {
    pub fn title(pair: impl std::fmt::Display) -> String {
        format!("比對檔案：{pair}")
    }

    pub fn identical() -> &'static str {
        "兩個檔案完全相同。"
    }

    pub fn not_identical() -> &'static str {
        "兩個檔案內容不同。"
    }

    pub fn binary(same: impl std::fmt::Display) -> String {
        format!("{same}（不是文字檔，不顯示內容）")
    }

    pub fn too_large(same: impl std::fmt::Display, limit: impl std::fmt::Display) -> String {
        format!("{same}（{limit}，太大不逐行顯示）")
    }

    pub fn same_text() -> &'static str {
        "文字相同，但編碼、換行或結尾不同。"
    }

    pub fn differences(count: usize, at: usize) -> String {
        format!("有 {count} 處不同，目前第 {at} 處。")
    }

    pub fn head(
        name: impl std::fmt::Display,
        encoding: impl std::fmt::Display,
        newline: impl std::fmt::Display,
    ) -> String {
        format!("{name}　{encoding}　{newline}")
    }

    pub fn previous() -> &'static str {
        "↑ 上一處"
    }

    pub fn next() -> &'static str {
        "↓ 下一處"
    }
}

pub mod encode {
    pub fn auto() -> &'static str {
        "自動"
    }

    pub fn auto_detected(encoding: impl std::fmt::Display) -> String {
        format!("自動（{encoding}）")
    }

    pub fn title(name: impl std::fmt::Display) -> String {
        format!("文字編碼轉換：{name}")
    }

    pub fn from() -> &'static str {
        "原本是"
    }

    pub fn to() -> &'static str {
        "轉成"
    }

    pub fn newlines() -> &'static str {
        "換行"
    }

    pub fn save() -> &'static str {
        "另存新檔"
    }

    pub fn lines(lines: impl std::fmt::Display, newlines: impl std::fmt::Display) -> String {
        format!("共 {lines} 行，原本的換行：{newlines}")
    }

    pub fn save_anyway() -> &'static str {
        "仍然另存"
    }

    pub fn unreadable(encoding: impl std::fmt::Display, count: u64) -> String {
        format!("用 {encoding} 讀，有 {count} 處讀不出來（顯示成 �）。請確認原本的編碼。")
    }

    pub fn place(
        line: impl std::fmt::Display,
        column: impl std::fmt::Display,
        ch: impl std::fmt::Display,
    ) -> String {
        format!("第 {line} 行第 {column} 字「{ch}」")
    }

    pub fn unmappable(
        encoding: impl std::fmt::Display,
        count: u64,
        places: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        format!("{encoding} 沒有其中 {count} 個字，存檔後會變成「?」：{places}{more}")
    }

    pub fn preview_cut() -> &'static str {
        "\n…（只預覽開頭）"
    }

    pub fn note() -> &'static str {
        "另存新檔在原檔旁邊，原檔不變。"
    }
}

pub mod split {
    pub fn custom() -> &'static str {
        "自訂"
    }

    pub fn title(name: impl std::fmt::Display) -> String {
        format!("分割：{name}")
    }

    pub fn file_size(size: impl std::fmt::Display) -> String {
        format!("檔案大小 {size}")
    }

    pub fn each() -> &'static str {
        "每片"
    }

    pub fn size_mb() -> &'static str {
        "大小（MB）"
    }

    pub fn need_number() -> &'static str {
        "請填 1 以上的整數（MB）。"
    }

    pub fn not_needed() -> &'static str {
        "檔案不比一片大，不需要分割。"
    }

    pub fn parts(count: u64) -> String {
        format!("會分成 {count} 片（.001、.002…），另存一個 .sha256 供合併時核對。原檔不變。")
    }

    pub fn ok() -> &'static str {
        "分割"
    }

    pub fn fat32() -> &'static str {
        "4 GB（FAT32）"
    }
}

pub mod join {
    pub fn title(name: impl std::fmt::Display) -> String {
        format!("合併：{name}")
    }

    pub fn summary(
        name: impl std::fmt::Display,
        parts: u32,
        size: impl std::fmt::Display,
    ) -> String {
        format!("合併成「{name}」：{parts} 片，共 {size}")
    }

    pub fn will_verify() -> &'static str {
        "有 .sha256，合併後會核對；不符就不留下檔案。"
    }

    pub fn cannot_verify() -> &'static str {
        "沒有核對：旁邊沒有 .sha256，尾端的分割片有沒有少、內容對不對都無法確認。"
    }

    pub fn missing(
        count: u32,
        names: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        format!("缺 {count} 片，不能合併：{names}{more}")
    }

    pub fn no_overwrite() -> &'static str {
        "同名的檔案不會被蓋掉，會加編號。"
    }

    pub fn ok() -> &'static str {
        "合併"
    }
}
