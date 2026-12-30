//! 每條連線限速固定時，8、32 條要有理論加速的 80%。單獨一個測試檔，不跟別的測試搶。
#![cfg(windows)]

mod common;

use std::fs;
use std::sync::Arc;
use std::time::Instant;

use common::*;
use fm_core::download::{Command, Connections, ItemState};
use fm_dl::disk::RealDisk;
use fm_dl::job::Tuning;

const SIZE: usize = 128 << 20;

/// 每條連線的限速。要求的倍數不變；GitHub 的機器起停連線的固定時間比較長，
/// 限速調低讓理論時間變長（32 條從 1 秒變 4 秒），固定時間才不會主導結果。
fn per_connection() -> u64 {
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        1 << 20
    } else {
        4 << 20
    }
}

fn run(server: &Server, data: &[u8], connections: Connections) -> f64 {
    let folder = Folder::new();
    // 用正式的數字（每段至少 1 MB、每 2 秒量一次）。
    let mut engine = Harness::with(folder.state(), Arc::new(RealDisk), Tuning::default());
    let new = new_download("a", server.url("big.bin"), &folder, connections);
    let started = Instant::now();
    engine.send(Command::Start(new));
    let item = engine.settled();
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    assert!(fs::read(item.file.unwrap()).unwrap() == data);
    seconds
}

#[test]
fn more_connections_are_proportionally_faster() {
    let data = payload(SIZE);
    let mut site = Site::new(data.clone());
    let rate = per_connection();
    site.rate = Some(rate);
    let server = Server::start(site);
    let one = run(&server, &data, Connections::Fixed(1));
    let eight = run(&server, &data, Connections::Fixed(8));
    let many = run(&server, &data, Connections::Fixed(32));
    let auto = run(&server, &data, Connections::Auto);
    println!(
        "128 MB、每條 {} MB/s：1 條 {one:.2} 秒、8 條 {eight:.2} 秒、32 條 {many:.2} 秒、自動 {auto:.2} 秒",
        rate >> 20
    );
    assert!(eight <= one / (8.0 * 0.8), "8 條只有 {:.1} 倍", one / eight);
    assert!(many <= one / (32.0 * 0.8), "32 條只有 {:.1} 倍", one / many);
    assert!(auto < one / 4.0, "自動比固定 4 條還慢");
}
