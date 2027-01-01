//! 1,000 張照片：列出清單與背景讀拍攝日期各花多久。
//! `FM_PHOTOS=<放 jpg 的資料夾> cargo test --release -p fm-win --test media_perf -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use fm_core::api::{Backend, ListEvent, Location};
use fm_win::WindowsBackend;

#[test]
#[ignore = "量測用，要自己準備照片資料夾"]
fn list_first_then_read_the_dates() {
    let folder = PathBuf::from(std::env::var_os("FM_PHOTOS").expect("FM_PHOTOS"));
    let backend = WindowsBackend::new();
    let start = Instant::now();
    let events = backend.list(&Location::Folder(folder));
    let mut files = Vec::new();
    while let Ok(event) = events.recv_blocking() {
        match event {
            ListEvent::Batch(entries) => files.extend(entries.into_iter().map(|e| e.location)),
            _ => break,
        }
    }
    println!("清單 {} 項：{:?}", files.len(), start.elapsed());
    let count = files.len();
    let start = Instant::now();
    let media = backend.media(files);
    let (mut read, mut dated) = (0, 0);
    while let Ok((_, found)) = media.recv_blocking() {
        read += 1;
        dated += usize::from(found.taken.is_some() && found.dimensions.is_some());
        if read == 1 {
            println!("第一筆：{:?}", start.elapsed());
        }
    }
    println!(
        "讀完 {read} 項（有日期與尺寸 {dated}）：{:?}",
        start.elapsed()
    );
    assert_eq!(read, count);
}
