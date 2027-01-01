//! List columns and view text (1.7).

pub mod columns {
    /// 功能搜尋框裡「欄位：建立日期」的前半。
    pub fn menu() -> &'static str {
        "Column"
    }

    pub fn created() -> &'static str {
        "Date created"
    }

    pub fn taken() -> &'static str {
        "Date taken"
    }

    pub fn dimensions() -> &'static str {
        "Dimensions"
    }

    pub fn duration() -> &'static str {
        "Length"
    }

    pub fn reading() -> &'static str {
        "Reading…"
    }
}

pub mod select {
    pub fn menu() -> &'static str {
        "Select"
    }

    pub fn invert() -> &'static str {
        "Invert selection"
    }

    pub fn same_type() -> &'static str {
        "Select same type"
    }
}

pub mod sync {
    pub fn button() -> &'static str {
        "Browse both panes together"
    }

    pub fn no_folder(name: &str) -> String {
        format!("The other pane has no folder named “{name}”")
    }
}
