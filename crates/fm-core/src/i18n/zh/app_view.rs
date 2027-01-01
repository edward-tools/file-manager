//! 清單欄位與檢視的文字（1.7）。

pub mod columns {
    /// 功能搜尋框裡「欄位：建立日期」的前半。
    pub fn menu() -> &'static str {
        "欄位"
    }

    pub fn created() -> &'static str {
        "建立日期"
    }

    pub fn taken() -> &'static str {
        "拍攝日期"
    }

    pub fn dimensions() -> &'static str {
        "圖片尺寸"
    }

    pub fn duration() -> &'static str {
        "影片長度"
    }

    pub fn reading() -> &'static str {
        "讀取中"
    }
}

pub mod select {
    pub fn menu() -> &'static str {
        "選取"
    }

    pub fn invert() -> &'static str {
        "反向選取"
    }

    pub fn same_type() -> &'static str {
        "選取同類型"
    }
}

pub mod sync {
    pub fn button() -> &'static str {
        "同步瀏覽"
    }

    pub fn no_folder(name: &str) -> String {
        format!("另一邊沒有「{name}」資料夾")
    }
}
