//! 清單這一區的英文（A）：代表性的句子、單複數、兩種語言的地名。

use std::path::PathBuf;

use fm_core::api::Location;
use fm_core::fileops::{self, Summary};
use fm_core::i18n::{Lang, pin};
use fm_core::ops::{ItemResult, Outcome, Request, Target};
use fm_core::path;

fn copy(names: &[&str]) -> Request {
    Request::Copy {
        items: names
            .iter()
            .map(|name| Target {
                path: PathBuf::from(format!(r"C:\a\{name}")),
                id: None,
            })
            .collect(),
        into: PathBuf::from(r"D:\b"),
    }
}

#[test]
fn english_sentences_and_plurals() {
    let _en = pin(Lang::En);
    assert_eq!(fileops::describe(&copy(&["x"])), r"Copy “x” to D:\b");
    assert_eq!(
        fileops::describe(&copy(&["x", "y"])),
        r"Copy 2 items to D:\b"
    );
    assert_eq!(
        fileops::free_folder_name(&["New folder".into()]),
        "New folder (2)"
    );

    let request = copy(&["x"]);
    let outcome = Outcome {
        items: vec![fm_core::ops::ItemOutcome {
            source: PathBuf::from(r"C:\a\x"),
            result: ItemResult::Done { now: None },
        }],
        notes: Vec::new(),
        cancelled: false,
        undo: None,
    };
    let Summary::Done(text) = fileops::summarize(&request, &outcome, &[]) else {
        panic!("應該成功");
    };
    assert_eq!(text, "Copied 1 item");
}

#[test]
fn place_names_parse_in_both_languages() {
    let env = |_: &str| None;
    for lang in [Lang::Zh, Lang::En] {
        let _pin = pin(lang);
        for text in ["本機", "This PC"] {
            assert_eq!(path::parse(text, env), Ok(Location::ThisPc));
        }
        for text in ["最近", "Recent"] {
            assert_eq!(path::parse(text, env), Ok(Location::Recent));
        }
        for text in ["資源回收筒", "Recycle Bin"] {
            assert_eq!(path::parse(text, env), Ok(Location::RecycleBin));
        }
    }
    let _en = pin(Lang::En);
    assert_eq!(path::title(&Location::ThisPc), "This PC");
}
