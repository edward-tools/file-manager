//! fm-core 的 tools、rename_many、ops（D）。

/// 清單之間的分隔。
pub fn list_sep() -> &'static str {
    "、"
}

pub fn cancelled() -> &'static str {
    "已取消。"
}

/// 句號；接句子前先拿掉原本的。
pub fn period() -> char {
    '。'
}

pub fn sentence(text: impl std::fmt::Display) -> String {
    format!("{text}。")
}

pub mod rename {
    pub fn listed_twice() -> &'static str {
        "同一個項目出現了兩次。"
    }

    pub fn same_as_selected() -> &'static str {
        "改完會跟另一個選取的項目同名。"
    }

    pub fn bad_pattern(why: &str) -> String {
        format!("規則運算式寫錯了：{why}")
    }

    pub fn line_count(lines: usize, items: usize) -> String {
        format!("行數不一樣：有 {lines} 行，要改的項目有 {items} 個")
    }

    pub fn no_taken_time() -> &'static str {
        "沒有拍攝時間"
    }

    pub fn no_modified_time() -> &'static str {
        "沒有修改時間"
    }

    pub fn already_exists() -> &'static str {
        "資料夾裡已經有同名的項目。"
    }

    pub fn swapping() -> &'static str {
        "幾個項目互相交換名稱，不支援；請分兩次改。"
    }

    pub fn empty() -> &'static str {
        "名稱不能是空白。"
    }

    pub fn too_long(longest: usize) -> String {
        format!("名稱太長，最多 {longest} 個字。")
    }

    pub fn bad_characters() -> &'static str {
        r#"名稱不能包含 \ / : * ? " < > | 這些字元。"#
    }

    pub fn control_characters() -> &'static str {
        "名稱不能包含控制字元。"
    }

    pub fn bad_ending() -> &'static str {
        "名稱結尾不能是空白或點。"
    }

    pub fn reserved(text: impl std::fmt::Display) -> String {
        format!("「{text}」是 Windows 保留的名稱，不能使用。")
    }
}

pub mod encoding {
    pub fn utf8_bom() -> &'static str {
        "UTF-8（含 BOM）"
    }

    pub fn big5() -> &'static str {
        "Big5（繁中）"
    }

    pub fn gbk() -> &'static str {
        "GBK（簡中）"
    }

    pub fn shift_jis() -> &'static str {
        "Shift-JIS（日文）"
    }

    pub fn western() -> &'static str {
        "西歐（1252）"
    }
}

pub mod newline {
    pub fn keep() -> &'static str {
        "不變"
    }

    pub fn crlf() -> &'static str {
        "CRLF（Windows）"
    }

    pub fn lf() -> &'static str {
        "LF（Unix）"
    }

    pub fn none() -> &'static str {
        "沒有換行"
    }

    pub fn mixed() -> &'static str {
        "混用"
    }
}

pub mod make {
    pub fn images() -> &'static str {
        "轉換圖片"
    }

    pub fn text() -> &'static str {
        "轉換編碼"
    }

    pub fn split() -> &'static str {
        "分割"
    }

    pub fn join() -> &'static str {
        "合併"
    }
}

pub mod git {
    pub fn changed() -> &'static str {
        "改"
    }

    pub fn added() -> &'static str {
        "新"
    }

    pub fn untracked() -> &'static str {
        "未追蹤"
    }

    pub fn inside() -> &'static str {
        "內有改動"
    }
}
