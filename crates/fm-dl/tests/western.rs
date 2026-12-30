//! 西歐語系 Windows（ANSI 字碼頁 1252）：沒標編碼的檔名照原來的字。
//! 字碼頁是整個行程共用的，所以跟繁體中文的情境分開放。
#![cfg(windows)]

mod common;

use common::*;
use fm_core::download::{Command, Connections, Item, ItemState};

fn name_of(disposition: Option<&[u8]>, path: &str) -> String {
    fm_dl::name::set_code_page(1252);
    let mut site = Site::new(payload(10));
    site.raw = disposition
        .map(|d| {
            [
                b"Content-Disposition: attachment; filename=\"".as_slice(),
                d,
                b"\"",
            ]
            .concat()
        })
        .into_iter()
        .collect();
    let server = Server::start(site);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url(path), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    let item: Item = engine.settled();
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    item.name
}

#[test]
fn western_names_stay_western() {
    for (bytes, name) in [
        (b"caf\xe9_menu.pdf".as_slice(), "café_menu.pdf"),
        (b"\xc4rger.txt", "Ärger.txt"),
        (b"r\xe9sum\xe9 \xfcber.doc", "résumé über.doc"),
    ] {
        assert_eq!(name_of(Some(bytes), "x.bin"), name);
    }
    assert_eq!(name_of(None, "caf%E9_menu.pdf"), "café_menu.pdf");
}
