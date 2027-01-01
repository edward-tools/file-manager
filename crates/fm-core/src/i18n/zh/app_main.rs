//! 1.5 主畫面的新功能：分頁、拖放、快速前往、大檔案、暫存籃。

pub mod tabs {
    pub fn reopen() -> &'static str {
        "找回剛關掉的分頁"
    }
}

pub mod quick {
    pub fn title() -> &'static str {
        "快速前往"
    }
    pub fn hint() -> &'static str {
        "打幾個字找資料夾、連線或磁碟"
    }
    pub fn none() -> &'static str {
        "找不到符合的地方"
    }
    pub fn keys() -> &'static str {
        "Enter 前往　Ctrl+Enter 開新分頁　Esc 取消"
    }
    pub fn tab() -> &'static str {
        "分頁"
    }
    pub fn pinned() -> &'static str {
        "釘選"
    }
    pub fn recent() -> &'static str {
        "最近"
    }
    pub fn remote() -> &'static str {
        "遠端連線"
    }
    pub fn drive() -> &'static str {
        "磁碟"
    }
}

pub mod palette {
    pub fn title() -> &'static str {
        "找功能"
    }
    pub fn hint() -> &'static str {
        "打幾個字找功能、釘選的資料夾或分頁"
    }
    pub fn keys() -> &'static str {
        "Enter 執行　分頁與資料夾按 Ctrl+Enter 開新分頁　Esc 取消"
    }
    pub fn kind() -> &'static str {
        "功能"
    }
    pub fn under(menu: &str, item: &str) -> String {
        format!("{menu}：{item}")
    }
    pub fn back() -> &'static str {
        "上一頁"
    }
    pub fn forward() -> &'static str {
        "下一頁"
    }
    pub fn up() -> &'static str {
        "上一層"
    }
    pub fn refresh() -> &'static str {
        "重新整理"
    }
    pub fn new_tab() -> &'static str {
        "新分頁"
    }
    pub fn dual() -> &'static str {
        "雙欄"
    }
    pub fn new_window() -> &'static str {
        "開新視窗"
    }
    pub fn quick_go() -> &'static str {
        "快速前往"
    }
    pub fn next_tab() -> &'static str {
        "下一個分頁"
    }
    pub fn previous_tab() -> &'static str {
        "上一個分頁"
    }
    pub fn view() -> &'static str {
        "檢視"
    }
    pub fn thumb_size() -> &'static str {
        "縮圖大小"
    }
    pub fn search_in() -> &'static str {
        "搜尋"
    }
    pub fn not_mounted(name: &str) -> String {
        format!("「{name}」已經沒有掛載")
    }
    pub fn preview() -> &'static str {
        "開關預覽"
    }
    pub fn hidden() -> &'static str {
        "顯示或收起隱藏檔"
    }
    pub fn address() -> &'static str {
        "輸入路徑"
    }
    pub fn filter() -> &'static str {
        "篩選目前的清單"
    }
    pub fn search() -> &'static str {
        "搜尋整台電腦"
    }
    pub fn select_all() -> &'static str {
        "全選"
    }
    pub fn undo() -> &'static str {
        "復原"
    }
}

pub mod largest {
    pub fn menu() -> &'static str {
        "找最大的檔案"
    }

    pub fn title() -> &'static str {
        "找最大的檔案"
    }

    pub fn found(scanned: u64, listed: usize) -> String {
        format!("看了 {scanned} 個檔案，下面是最大的 {listed} 個。")
    }

    pub fn skipped(count: usize) -> String {
        format!("有 {count} 個項目沒有看到（打不開、連結或只在雲端）。")
    }

    pub fn open() -> &'static str {
        "開啟所在位置"
    }
}

pub mod shelf {
    pub fn title() -> &'static str {
        "暫存籃"
    }

    pub fn add() -> &'static str {
        "加到暫存籃"
    }

    pub fn count(count: usize) -> String {
        format!("暫存籃（{count}）")
    }

    pub fn copy() -> &'static str {
        "全部複製到這裡"
    }

    pub fn move_here() -> &'static str {
        "搬到這裡"
    }

    pub fn compress() -> &'static str {
        "壓縮…"
    }

    pub fn clear() -> &'static str {
        "全部移出"
    }

    pub fn hint() -> &'static str {
        "拖到這裡放進暫存籃"
    }

    pub fn drop(count: usize) -> String {
        format!("把 {count} 個項目放進暫存籃")
    }

    pub fn missing(name: &str) -> String {
        format!("{name}（找不到）")
    }

    pub fn skipped(missing: usize, unsupported: usize) -> String {
        match (missing, unsupported) {
            (0, n) => format!("有 {n} 個項目這裡不能這樣做，已略過。"),
            (n, 0) => format!("有 {n} 個項目找不到，已略過。"),
            (m, n) => format!("略過 {m} 個找不到的、{n} 個這裡不能這樣做的項目。"),
        }
    }
}

/// 查空間紀錄（AI 連線視窗）。
pub mod space_records {
    pub fn kept(count: usize, size: &str) -> String {
        format!("查空間的紀錄：{count} 筆（{size}），只有資料夾路徑與大小")
    }
    pub fn clear() -> &'static str {
        "清除紀錄"
    }
}
