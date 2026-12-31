//! fm-core 的 tools、rename_many、ops（D）。

/// 清單之間的分隔。
pub fn list_sep() -> &'static str {
    ", "
}

pub fn cancelled() -> &'static str {
    "Canceled."
}

/// 句號；接句子前先拿掉原本的。
pub fn period() -> char {
    '.'
}

pub fn sentence(text: impl std::fmt::Display) -> String {
    format!("{text}.")
}

pub mod rename {
    pub fn listed_twice() -> &'static str {
        "The same item appears twice."
    }

    pub fn same_as_selected() -> &'static str {
        "The new name is the same as another selected item."
    }

    pub fn bad_pattern(why: &str) -> String {
        format!("Invalid regular expression: {why}")
    }

    pub fn line_count(lines: usize, items: usize) -> String {
        let l = if lines == 1 { "line" } else { "lines" };
        let i = if items == 1 { "item" } else { "items" };
        format!("Line count differs: {lines} {l} for {items} {i}")
    }

    pub fn no_taken_time() -> &'static str {
        "No date taken"
    }

    pub fn no_modified_time() -> &'static str {
        "No modified date"
    }

    pub fn already_exists() -> &'static str {
        "The folder already has an item with that name."
    }

    pub fn swapping() -> &'static str {
        "Swapping names between items isn't supported. Rename them in two steps."
    }

    pub fn empty() -> &'static str {
        "The name can't be blank."
    }

    pub fn too_long(longest: usize) -> String {
        format!("The name is too long. The limit is {longest} characters.")
    }

    pub fn bad_characters() -> &'static str {
        r#"A name can't contain any of these characters: \ / : * ? " < > |"#
    }

    pub fn control_characters() -> &'static str {
        "A name can't contain control characters."
    }

    pub fn bad_ending() -> &'static str {
        "A name can't end with a space or a period."
    }

    pub fn reserved(text: impl std::fmt::Display) -> String {
        format!(r#""{text}" is a name reserved by Windows and can't be used."#)
    }
}

pub mod encoding {
    pub fn utf8_bom() -> &'static str {
        "UTF-8 with BOM"
    }

    pub fn big5() -> &'static str {
        "Big5 (Trad. Chinese)"
    }

    pub fn gbk() -> &'static str {
        "GBK (Simpl. Chinese)"
    }

    pub fn shift_jis() -> &'static str {
        "Shift-JIS (Japanese)"
    }

    pub fn western() -> &'static str {
        "Western (1252)"
    }
}

pub mod newline {
    pub fn keep() -> &'static str {
        "Keep"
    }

    pub fn crlf() -> &'static str {
        "CRLF (Windows)"
    }

    pub fn lf() -> &'static str {
        "LF (Unix)"
    }

    pub fn none() -> &'static str {
        "No line breaks"
    }

    pub fn mixed() -> &'static str {
        "Mixed"
    }
}

pub mod make {
    pub fn images() -> &'static str {
        "Converting images"
    }

    pub fn text() -> &'static str {
        "Converting encoding"
    }

    pub fn split() -> &'static str {
        "Splitting"
    }

    pub fn join() -> &'static str {
        "Joining"
    }
}

pub mod git {
    pub fn changed() -> &'static str {
        "Modified"
    }

    pub fn added() -> &'static str {
        "Added"
    }

    pub fn untracked() -> &'static str {
        "Untracked"
    }

    pub fn inside() -> &'static str {
        "Changes inside"
    }
}
