//! 連不上的伺服器。192.0.2.0/24 是文件用的保留位址，不會連到任何人。

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{TestDir, drain, folder, reply};
use fm_core::api::{Backend, ErrorKind, Location, WatchEvent};
use fm_win::WindowsBackend;

#[test]
fn slow_then_unreachable_while_local_keeps_working() {
    let dir = TestDir::new("offline");
    std::fs::write(dir.path().join("a"), b"").unwrap();
    let backend = WindowsBackend::new();
    let start = Instant::now();
    let shares = backend.list(&Location::Server("192.0.2.1".into()));
    let remote = backend.list(&Location::Folder(PathBuf::from(r"\\192.0.2.1\x")));
    let preview = backend.preview(&PathBuf::from(r"\\192.0.2.1\x\a.txt"), 100);
    let watch = backend.watch(&PathBuf::from(r"\\192.0.2.1\x"));
    let called = start.elapsed();
    assert!(called < Duration::from_millis(100), "呼叫花了 {called:?}");

    // 本機照常。
    let local = folder(&backend, dir.path());
    assert!(local.result.is_ok() && local.finished_at < Duration::from_secs(1));

    let remote = std::thread::spawn(move || drain(remote, start));
    for (name, listing) in [
        ("伺服器", drain(shares, start)),
        ("共用資料夾", remote.join().unwrap()),
    ] {
        let failure = listing.result.unwrap_err();
        println!(
            "{name}：Slow {:?}，失敗 {:?}，{:?} {}",
            listing.slow_at, listing.finished_at, failure.kind, failure.message
        );
        assert!(listing.finished_at <= Duration::from_secs(22));
        // Windows 有時很快就回報失敗；超過 1 秒才會有 Slow。
        if listing.finished_at > Duration::from_millis(1500) {
            let slow = listing.slow_at.expect("應該先送 Slow");
            assert!(slow >= Duration::from_secs(1) && slow < Duration::from_secs(2));
        }
        assert_eq!(failure.kind, ErrorKind::Unreachable);
    }
    let failure = reply(preview).map(|_| ()).unwrap_err();
    println!("預覽：{:?}，{:?}", start.elapsed(), failure.kind);
    assert!(start.elapsed() <= Duration::from_secs(22));
    assert!(matches!(watch.recv_blocking(), Ok(WatchEvent::Lost)));
}
