//! 1 萬個檔案。單獨一個測試檔，避免跟別的測試搶時間。

mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::{TestDir, folder};
use fm_win::WindowsBackend;

#[test]
fn ten_thousand_files() {
    let dir = TestDir::new("speed");
    for i in 0..10_000 {
        fs::write(dir.path().join(format!("檔案 {i}.txt")), b"").unwrap();
    }
    let backend = WindowsBackend::new();
    let listing = folder(&backend, dir.path());
    listing.result.clone().unwrap();
    assert_eq!(listing.entries.len(), 10_000);
    let sorting = Instant::now();
    let mut entries = listing.entries;
    entries.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
    let first = listing.first_batch_at.unwrap();
    println!(
        "1 萬檔：第一批 {first:?}，列完 {:?}，排序 {:?}",
        listing.finished_at,
        sorting.elapsed()
    );
    assert!(first < Duration::from_millis(500));
    assert!(listing.finished_at + sorting.elapsed() < Duration::from_secs(2));
}
