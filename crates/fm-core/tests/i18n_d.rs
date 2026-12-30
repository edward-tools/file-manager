//! D 份（Windows 檔案操作、預覽、工具箱）的英文：代表性的句子與單複數。

use std::ffi::OsString;

use fm_core::i18n::{Lang, pin};
use fm_core::rename_many;
use fm_core::t;
use fm_core::tools::{Newline, TextEncoding, ToolError};

#[test]
fn labels_follow_the_language() {
    assert_eq!(TextEncoding::Big5.label(), "Big5（繁中）");
    assert_eq!(Newline::Keep.label(), "不變");
    let _en = pin(Lang::En);
    assert_eq!(TextEncoding::Big5.label(), "Big5 (Trad. Chinese)");
    assert_eq!(Newline::Keep.label(), "Keep");
    assert_eq!(ToolError::Cancelled.message(), "Canceled.");
    let reserved = rename_many::name_problem(&OsString::from("CON")).unwrap();
    assert_eq!(
        reserved,
        "\"CON\" is a name reserved by Windows and can't be used."
    );
}

#[test]
fn english_counts_are_singular_or_plural() {
    let _en = pin(Lang::En);
    assert_eq!(t!(win::undo::recycle(1)), "Delete 1 item");
    assert_eq!(t!(win::undo::recycle(3)), "Delete 3 items");
    assert_eq!(
        t!(app_tools::dup::found(1, 1, "2 KB")),
        "Checked 1 file: 1 set of duplicates, 2 KB extra. Nothing is selected."
    );
    assert_eq!(
        t!(app_tools::dup::found(5, 2, "2 KB")),
        "Checked 5 files: 2 sets of duplicates, 2 KB extra. Nothing is selected."
    );
    assert_eq!(
        t!(app_tools::join::missing(1, "a.002", "")),
        "1 part is missing, so they can't be joined: a.002"
    );
}

/// 進度上會接在「…: 1 done」前面，所以英文用進行式。
#[test]
fn progress_verbs_are_ing_forms() {
    use fm_core::tools::Make;
    let join = Make::Join {
        first: "a.001".into(),
    };
    assert_eq!(join.verb(), "合併");
    let _en = pin(Lang::En);
    assert_eq!(join.verb(), "Joining");
}

#[test]
fn chinese_counts_are_unchanged() {
    assert_eq!(t!(win::undo::recycle(1)), "丟到資源回收筒 1 個項目");
    assert_eq!(
        t!(app_tools::dup::found(5, 2, "2 KB")),
        "看了 5 個檔案，2 組重複，多佔 2 KB。預設都不勾。"
    );
}
