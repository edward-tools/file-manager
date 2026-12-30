//! AI 在允許的資料夾底下，要寫進受保護的位置的工具一開始就拒絕；讀取照常。
//! 設定資料夾照實登記（`follow`），「啟動」資料夾用假的，不碰真的。

mod common;

use common::*;
use fm_core::remote::{Answer, Ask, Refusal};

fn kept_out(answer: Answer) -> bool {
    matches!(answer, Answer::Error { code: Refusal::NotAllowed, message }
        if message == fm_core::t!(win_ai::keep_out))
}

#[test]
fn every_tool_that_writes_refuses_protected_folders() {
    let f = Fixture::new("keep-out");
    f.file("work/out.txt", "a");
    f.file("work/cfg/a.txt", "a");
    f.file("work/cfg/a.zip.001", "a");
    f.file("work/start/b.bmp", "b");
    f.folder("work/free");
    f.remote.follow(f.path("work/cfg"));
    fm_win::keep_out::protect(&f.path("work/start"));
    f.junction("work/free/link", "work/start");
    f.allow(&["work"]);

    let compress = |output: &str| Ask::Compress {
        output: f.text(output),
        sources: vec![f.text("work/out.txt")],
        replace: true,
    };
    for output in ["work/cfg/x.zip", "work/start/x.zip", "work/free/link/x.zip"] {
        let answer = f.ask(compress(output));
        assert!(kept_out(answer.clone()), "{output}: {answer:?}");
    }
    let extract = |into: &str| Ask::Extract {
        archive: f.text("work/out.txt"),
        into: Some(f.text(into)),
        replace: true,
    };
    assert!(kept_out(f.ask(extract("work/cfg"))));
    assert!(kept_out(f.ask(extract("work/free/link"))));
    // 解到壓縮檔所在的資料夾（沒給目的地）。
    assert!(kept_out(f.ask(Ask::Extract {
        archive: f.text("work/cfg/a.txt"),
        into: None,
        replace: false,
    })));
    let file = f.text("work/cfg/a.txt");
    assert!(kept_out(f.ask(Ask::Split {
        file: file.clone(),
        mb: 1
    })));
    assert!(kept_out(f.ask(Ask::Join {
        file: f.text("work/cfg/a.zip.001")
    })));
    assert!(kept_out(f.ask(Ask::Encode {
        file: file.clone(),
        to: "utf-8".into(),
        from: None,
        newline: None,
    })));
    assert!(kept_out(f.ask(Ask::Image {
        sources: vec![f.text("work/start/b.bmp")],
        to: Some("png".into()),
        percent: None,
        width: None,
        height: None,
        rotate: None,
        flip: None,
        quality: None,
    })));
    assert!(kept_out(f.ask(Ask::RemoteDownload {
        connection: "x".into(),
        paths: vec!["/a".into()],
        into: f.text("work/start"),
    })));
    // 讀取不變。
    let listed = f.list(&f.text("work/cfg"));
    assert!(matches!(listed, Answer::Items(_)), "{listed:?}");
    assert!(matches!(f.ask(Ask::Hash { path: file }), Answer::Hash(_)));
    // 別處照常交給畫面。
    assert!(!kept_out(f.ask(compress("work/free/x.zip"))));
}
