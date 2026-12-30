//! 遠端、傳輸、下載的英文：代表性的句子、單複數、存代號的說明。

use fm_core::download::{Note, render};
use fm_core::i18n::{Lang, pin};
use fm_core::t;

#[test]
fn english_sentences_and_plurals() {
    let _en = pin(Lang::En);
    assert_eq!(t!(app_remote::copied_paths(1)), "Copied 1 path");
    assert_eq!(t!(app_remote::copied_paths(3)), "Copied 3 paths");
    assert_eq!(t!(app_remote::done_deleted(1)), "Deleted 1 item");
    assert_eq!(t!(app_downloads::connections(2)), "2 connections");
    assert_eq!(
        t!(app_remote::includes_folders(1)),
        "1 of them is a folder; everything inside is deleted too."
    );
    assert_eq!(
        t!(net::delete_warning(1, 2)),
        "1 file and 2 folders will be permanently deleted and can't be restored."
    );
    assert!(t!(net::renamed_warning(1, "x")).contains("it gets a different name"));
    assert!(t!(net::partly_deleted("", 2)).contains("2 items inside have been"));
    // 單複數的寫法都換掉了。
    assert!(!t!(net::partly_deleted_unsure("", 1)).contains('['));
    // C 的 AI 端用這兩個字認出「沒有權限」。
    for denied in [t!(net::sftp_denied), t!(net::denied_530)] {
        assert!(denied.to_lowercase().contains("denied"), "{denied}");
    }
    // 詢問畫面靠這個字認出要的是通行碼。
    let passphrase = t!(net::key_passphrase).to_lowercase();
    assert!(passphrase.contains(t!(app_remote::passphrase_word)));
}

#[test]
fn stored_codes_follow_the_language() {
    let stored = Note::Retried {
        times: 3,
        message: Note::TimedOut.code(),
    }
    .code();
    let two = Note::OneAtATime.code() + &Note::SizeUnknown.code();
    assert_eq!(render(&stored), "重試 3 次仍然失敗：連線逾時。");
    assert_eq!(
        render(&two),
        "這顆磁碟只能從頭一段一段寫，所以只用一條連線。伺服器沒說大小，無法確認完整。"
    );
    let _en = pin(Lang::En);
    assert_eq!(
        render(&stored),
        "Still failing after 3 retries: The connection timed out."
    );
    assert!(render(&two).contains("is used. The server didn't give a size"));
    assert_eq!(render("舊紀錄的整句。"), "舊紀錄的整句。");
}
