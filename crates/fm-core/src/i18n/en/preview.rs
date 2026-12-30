//! fm-preview（D）。

pub fn open_instead(reason: impl std::fmt::Display) -> String {
    format!("{reason}. Press Enter to open it in its own app")
}

pub fn no_preview() -> &'static str {
    "No preview for this type of file."
}

pub fn rtf() -> &'static str {
    "This is actually an RTF file, which can't be previewed"
}

pub fn old_word() -> &'static str {
    "This version of Word file can't be previewed"
}

pub fn old_powerpoint() -> &'static str {
    "Files older than PowerPoint 95 can't be previewed"
}

pub fn no_slides() -> &'static str {
    "This presentation has no slides"
}

pub fn old_slide_no_text() -> &'static str {
    "This slide has no text (only text is shown for old formats)"
}

pub fn damaged() -> &'static str {
    "This file is damaged and can't be previewed"
}

pub fn password() -> &'static str {
    "This file is password protected"
}

pub fn too_large_unpacked() -> &'static str {
    "Too large to preview after unpacking"
}

pub fn too_deep() -> &'static str {
    "Too deeply nested to preview"
}

pub fn picture() -> &'static str {
    "[Picture]"
}

pub fn pdf_password() -> &'static str {
    "This PDF is password protected"
}

pub fn pdf_encryption() -> &'static str {
    "This PDF's encryption isn't supported"
}

pub fn pdf_damaged() -> &'static str {
    "This PDF is damaged and can't be previewed"
}

pub fn pdf_page_size() -> &'static str {
    "This page has an invalid size and can't be shown"
}

pub fn slide_empty() -> &'static str {
    "This slide has no text or pictures"
}

pub fn too_big() -> &'static str {
    "The preview result is over the limit"
}

pub fn unknown_text() -> &'static str {
    "Can't tell this file's text encoding"
}
