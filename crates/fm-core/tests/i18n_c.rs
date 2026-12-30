//! C 部分的英文：單複數與組句。

use fm_core::i18n::{Lang, pin};
use fm_core::t;

#[test]
fn counts_are_singular_or_plural() {
    let _pinned = pin(Lang::En);
    assert_eq!(t!(app_archive::footer(1)), "1 item");
    assert_eq!(t!(app_archive::footer(3)), "3 items");
    assert_eq!(t!(app_archive::compress_title(1)), "Compress 1 item");
    assert_eq!(
        t!(app_archive::chain_left(2)),
        "2 remaining archives weren't extracted."
    );
    assert_eq!(t!(win_ai::title_images(1)), "Convert 1 image");
}

#[test]
fn a_refusal_ends_the_same_way_in_each_language() {
    for (language, name, end) in [
        (Lang::Zh, "看本機檔案", "不要重試。"),
        (Lang::En, "View local files", "Don't retry."),
    ] {
        let _pinned = pin(language);
        let refusal = t!(core_ai::not_opened(&[t!(core_ai::switch_look)]));
        assert!(refusal.contains(name), "{refusal}");
        assert!(refusal.ends_with(end), "{refusal}");
    }
}

#[test]
fn the_next_step_is_joined_as_a_sentence() {
    let _pinned = pin(Lang::En);
    let joined = t!(ai::joined("The folder is busy", "Try again."));
    assert_eq!(joined, "The folder is busy. Try again.");
    assert_eq!(t!(ai::joined("Stopped.", "")), "Stopped.");
}
