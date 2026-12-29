//! 真的中斷連線：本機 docker 裡的測試 Samba（`fmlab-smb`，只綁 127.0.0.1:44445）。
//! 只用目前沒人用的磁碟代號，只中斷自己建的連線。跑法：
//!   bash crates/fm-win/tests/smb-docker/up.sh
//!   cargo test -p fm-win --test smb_real -- --ignored --test-threads=1 --nocapture
//!   bash crates/fm-win/tests/smb-docker/down.sh
#![cfg(windows)]

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use fm_core::api::{Backend, ErrorKind, FmError, Location, PlaceKind};
use fm_win::WindowsBackend;

const SHARE: &str = r"\\127.0.0.1\fmshare";

fn run(program: &str, args: &[&str]) -> Output {
    Command::new(program).args(args).output().unwrap()
}

/// `net use` 的清單（沒有密碼）。
fn listed() -> String {
    String::from_utf8_lossy(&run("net", &["use"]).stdout).into_owned()
}

/// 「下次登入自動連」的登記還在不在。
fn registered(letter: char) -> bool {
    run("reg", &["query", &format!(r"HKCU\Network\{letter}")])
        .status
        .success()
}

fn credentials() -> (String, String) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fmlab-smb/creds.env");
    let text = std::fs::read_to_string(file).expect("先跑 smb-docker/up.sh");
    let value = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key));
        line.expect("帳密檔不完整").to_owned()
    };
    (value("FM_USER="), value("FM_PASS="))
}

/// 測試建的連線；結束時（不管成敗）全部中斷，`net use /persistent` 的預設值放回原樣。
struct Lab {
    letter: char,
    remember: &'static str,
    backend: WindowsBackend,
}

impl Lab {
    fn new() -> Self {
        let now = listed();
        assert!(!now.contains(SHARE), "上次的測試連線還在：{now}");
        let letter = ('P'..='Y')
            .rev()
            .find(|l| {
                !Path::new(&format!("{l}:\\")).exists()
                    && !now.contains(&format!("{l}:"))
                    && !registered(*l)
            })
            .expect("沒有空的磁碟代號");
        let saved = run(
            "reg",
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Network\Persistent Connections",
                "/v",
                "SaveConnections",
            ],
        );
        let saved = String::from_utf8_lossy(&saved.stdout).into_owned();
        Self {
            letter,
            remember: if saved.split_whitespace().last() == Some("no") {
                "/persistent:no"
            } else {
                "/persistent:yes"
            },
            backend: WindowsBackend::new(),
        }
    }

    fn drive(&self) -> String {
        format!("{}:", self.letter)
    }

    fn root(&self) -> PathBuf {
        format!("{}:\\", self.letter).into()
    }

    fn connect(&self, device: Option<&str>) {
        let (user, password) = credentials();
        let user = format!("/user:{user}");
        let mut args = vec!["use"];
        args.extend(device);
        args.extend([SHARE, &password, &user, "/tcpport:44445"]);
        if device.is_some() {
            args.push("/persistent:yes");
        }
        let done = run("net", &args);
        assert!(
            done.status.success(),
            "連不上測試共用：{}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    fn map(&self) {
        self.connect(Some(&self.drive()));
        assert!(listed().contains(&self.drive()));
        assert!(registered(self.letter), "要有自動重連的登記才算數");
        assert!(self.root().join("open.txt").is_file());
    }

    fn disconnect(&self, root: &Path, force: bool) -> (Result<(), FmError>, Duration) {
        let started = Instant::now();
        let reply = self.backend.disconnect(root, force);
        (reply.recv_blocking().unwrap(), started.elapsed())
    }

    /// 側欄上有沒有這個網路位置。
    fn in_sidebar(&self, root: &Path) -> bool {
        let places = self.backend.places(0).recv_blocking().unwrap().unwrap();
        places.iter().any(|p| {
            p.kind == PlaceKind::Network && p.location == Location::Folder(root.to_owned())
        })
    }

    fn assert_gone(&self) {
        let now = listed();
        assert!(!now.contains(&self.drive()), "{now}");
        assert!(!now.contains(SHARE), "{now}");
        assert!(!registered(self.letter), "自動重連的登記還在");
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        run("docker", &["unpause", "fmlab-smb"]);
        let now = listed();
        if now.contains(&self.drive()) || registered(self.letter) {
            run("net", &["use", &self.drive(), "/delete", "/y"]);
        }
        if listed().contains(SHARE) {
            run("net", &["use", SHARE, "/delete", "/y"]);
        }
        run("net", &["use", self.remember]);
    }
}

#[test]
#[ignore = "需要本機 docker 的 fmlab-smb"]
fn mapped_drive_is_disconnected_and_forgotten() {
    let lab = Lab::new();
    lab.map();
    assert!(lab.in_sidebar(&lab.root()));
    // 畫面放掉監看後馬上中斷，跟程式裡的順序一樣。
    let watching = lab.backend.watch(&lab.root());
    std::thread::sleep(Duration::from_millis(500));
    drop(watching);
    let (result, took) = lab.disconnect(&lab.root(), false);
    println!("有代號：{result:?}（{took:?}）");
    result.unwrap();
    lab.assert_gone();
    assert!(!lab.in_sidebar(&lab.root()));
}

#[test]
#[ignore = "需要本機 docker 的 fmlab-smb"]
fn share_without_a_letter_is_disconnected() {
    let lab = Lab::new();
    lab.connect(None);
    let share = Path::new(SHARE);
    assert!(listed().contains(SHARE));
    assert!(lab.in_sidebar(share), "側欄要列得出沒有代號的共用");
    let (result, took) = lab.disconnect(share, false);
    println!("沒代號：{result:?}（{took:?}）");
    result.unwrap();
    lab.assert_gone();
    assert!(!lab.in_sidebar(share));
}

#[test]
#[ignore = "需要本機 docker 的 fmlab-smb"]
fn open_files_refuse_until_forced() {
    let lab = Lab::new();
    lab.map();
    let open = std::fs::File::open(lab.root().join("open.txt")).unwrap();
    let (result, took) = lab.disconnect(&lab.root(), false);
    println!("有代號、檔案開著：{result:?}（{took:?}）");
    assert_eq!(result.unwrap_err().kind, ErrorKind::InUse);
    assert!(listed().contains(&lab.drive()), "問之前什麼都不動");
    assert!(registered(lab.letter));
    let (result, took) = lab.disconnect(&lab.root(), true);
    println!("有代號、強制：{result:?}（{took:?}）");
    result.unwrap();
    lab.assert_gone();
    drop(open);
}

/// Windows 不會回報沒有代號的共用有檔案開著：強不強制都直接回成功、`net use` 上消失，
/// 所以畫面一定先問。在這個測試共用上，已經開著的那個檔案之後仍讀寫得到。
#[test]
#[ignore = "需要本機 docker 的 fmlab-smb"]
fn share_with_open_files_is_cut_without_a_warning_from_windows() {
    let lab = Lab::new();
    let share = Path::new(SHARE);
    for force in [false, true] {
        lab.connect(None);
        let mut open = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(share.join("open.txt"))
            .unwrap();
        let (result, took) = lab.disconnect(share, force);
        println!("沒代號、檔案開著、force={force}：{result:?}（{took:?}）");
        result.unwrap();
        lab.assert_gone();
        let read = open.read_to_end(&mut Vec::new());
        println!("斷掉之後讀開著的檔案：{read:?}");
        let write = std::io::Write::write_all(&mut open, b"x").and_then(|()| open.sync_all());
        println!("斷掉之後寫開著的檔案：{write:?}");
        assert!(read.is_ok() && write.is_ok(), "Windows 的行為變了");
    }
}

#[test]
#[ignore = "需要本機 docker 的 fmlab-smb"]
fn an_offline_host_can_still_be_disconnected() {
    let lab = Lab::new();
    lab.map();
    assert!(run("docker", &["pause", "fmlab-smb"]).status.success());
    let (result, took) = lab.disconnect(&lab.root(), false);
    println!("主機離線、有代號：{result:?}（{took:?}）");
    result.unwrap();
    lab.assert_gone();
    assert!(run("docker", &["unpause", "fmlab-smb"]).status.success());

    lab.connect(None);
    let share = Path::new(SHARE);
    assert!(run("docker", &["pause", "fmlab-smb"]).status.success());
    let (result, took) = lab.disconnect(share, false);
    println!("主機離線、沒代號：{result:?}（{took:?}）");
    result.unwrap();
    lab.assert_gone();
}
