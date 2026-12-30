//! 掛載、退出 ISO。只掛自己做的映像，做完一定退掉。

mod archive_support;
mod ops_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use archive_support::*;
use fm_core::api::{Backend as _, ErrorKind, FmError, Location, PlaceKind};
use fm_core::archive::{Discs, Release, disc_stopped};
use fm_win::{WindowsBackend, WindowsDiscs};

const CHILD: &str = "FM_TEST_MOUNT";

fn ready<T>(reply: fm_core::api::Reply<T>) -> Result<T, FmError> {
    reply.recv_blocking().unwrap()
}

fn release(called: Arc<AtomicBool>) -> Release {
    Box::new(move |_: &Path| {
        called.store(true, Ordering::SeqCst);
        let (send, receive) = async_channel::bounded(1);
        let _ = send.send_blocking(());
        receive
    })
}

fn quiet() -> Release {
    release(Arc::default())
}

/// 測試中途失敗也要把光碟退掉。
struct Ejected(PathBuf);

impl Drop for Ejected {
    fn drop(&mut self) {
        let discs = WindowsDiscs;
        if ready(discs.mounted(&self.0)).ok().flatten().is_some() {
            let _ = ready(discs.eject(&self.0, quiet()));
        }
    }
}

/// 只在被下面的測試當子行程叫起來時做事：掛載後直接結束。
#[test]
fn child_mounts_and_exits() {
    if let Some(image) = std::env::var_os(CHILD) {
        ready(WindowsDiscs.mount(Path::new(&image))).unwrap();
    }
}

#[test]
fn mount_stays_and_eject_refuses_while_in_use() {
    let sandbox = sandbox("c-mount");
    let source = sandbox.folder("src");
    tree(&source);
    let image = sandbox.dir.join("光碟 映像.iso");
    iso(&source, &image, 4, 0x250);
    let discs = WindowsDiscs;
    let _guard = Ejected(image.clone());
    assert_eq!(ready(discs.mounted(&image)).unwrap(), None);

    // C2：掛它的行程結束後光碟還在。
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["child_mounts_and_exits", "--exact"])
        .env(CHILD, &image)
        .status()
        .unwrap();
    assert!(status.success());
    let root = ready(discs.mounted(&image)).unwrap().expect("還掛著");
    println!("掛在 {}", root.display());
    // 側欄與「本機」靠這個分辨能不能「退出」。
    let places = ready(WindowsBackend::new().places(u32::MAX)).unwrap();
    let place = places
        .iter()
        .find(|p| p.location == Location::Folder(root.clone()));
    assert_eq!(place.expect("常用位置要列出光碟").kind, PlaceKind::Disc);

    // C1：內容正確（這份是 UDF 2.50，直接解開讀不了、掛載讀得到）。
    for file in [
        "a.txt",
        "資料夾\\深一層\\random.bin",
        "資料夾\\報告 2026.txt",
    ] {
        assert!(fs::read(root.join(file)).unwrap() == fs::read(source.join(file)).unwrap());
    }

    // C3：重複掛載回原本那個。
    let started = std::time::Instant::now();
    assert_eq!(ready(discs.mount(&image)).unwrap(), root);
    println!("再掛一次 {:?}", started.elapsed());

    // 有檔案開著：說明原因、不退。
    let held = fs::File::open(root.join("a.txt")).unwrap();
    let called = Arc::new(AtomicBool::new(false));
    let failure = ready(discs.eject(&image, release(called.clone()))).unwrap_err();
    assert_eq!(failure.kind, ErrorKind::InUse, "{}", failure.message);
    println!("{}", failure.message);
    assert!(called.load(Ordering::SeqCst), "要先讓畫面放掉監看");
    assert!(ready(discs.mounted(&image)).unwrap().is_some());
    assert!(fs::read(root.join("a.txt")).is_ok());
    drop(held);

    ready(discs.eject(&image, quiet())).unwrap();
    assert_eq!(ready(discs.mounted(&image)).unwrap(), None);
    assert!(fs::read(root.join("a.txt")).is_err());
    assert_eq!(
        ready(discs.eject(&image, quiet())).unwrap_err().kind,
        ErrorKind::NotFound
    );

    // 從磁碟那一邊退出（畫面在光碟機上按右鍵）。
    let first = discs.mount(&image);
    let second = discs.mount(&image);
    let root = ready(first).unwrap();
    assert_eq!(ready(second).unwrap(), root);
    let called = Arc::new(AtomicBool::new(false));
    ready(discs.eject(&root, release(called.clone()))).unwrap();
    assert!(called.load(Ordering::SeqCst));
    std::thread::sleep(std::time::Duration::from_secs(1));
    println!(
        "用磁碟代號退出後：mounted={:?}，根目錄讀得到={}",
        ready(discs.mounted(&image)).unwrap(),
        fs::read_dir(&root).is_ok()
    );
    assert!(fs::read(root.join("a.txt")).is_err());
}

#[test]
fn a_broken_image_says_so() {
    let sandbox = sandbox("c-broken");
    let discs = WindowsDiscs;
    for (name, content) in [("junk.iso", noise(1 << 20)), ("empty.iso", Vec::new())] {
        let image = sandbox.dir.join(name);
        put(&image, &content);
        let _guard = Ejected(image.clone());
        let failure = ready(discs.mount(&image)).unwrap_err();
        println!("{name}: {:?} {}", failure.kind, failure.message);
    }
    let not_a_drive = ready(discs.eject(Path::new(r"C:\"), quiet())).unwrap_err();
    assert_eq!(not_a_drive.kind, ErrorKind::Unsupported);
}

/// 已經取消的要求不可以再掛上去或退出來。
#[test]
fn a_cancelled_request_neither_mounts_nor_ejects() {
    let sandbox = sandbox("c-stop");
    let source = sandbox.folder("src");
    put(&source.join("a.txt"), b"x");
    let image = sandbox.dir.join("stop.iso");
    iso(&source, &image, 4, 0x102);
    let discs = WindowsDiscs;
    let _guard = Ejected(image.clone());

    let stopped = ready(discs.mount_unless(&image, Box::new(|| true))).unwrap_err();
    assert_eq!(stopped.message, disc_stopped());
    assert_eq!(ready(discs.mounted(&image)).unwrap(), None);

    ready(discs.mount(&image)).unwrap();
    let stopped = ready(discs.eject_unless(&image, quiet(), Box::new(|| true))).unwrap_err();
    assert_eq!(stopped.message, disc_stopped());
    assert!(
        ready(discs.mounted(&image)).unwrap().is_some(),
        "不可以退掉"
    );
    ready(discs.eject_unless(&image, quiet(), Box::new(|| false))).unwrap();
}
