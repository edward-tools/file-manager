//! 上傳的資料夾併進同名資料夾，對真的 OpenSSH 與 vsftpd（容器），透過 `fm-net.exe`。
//!
//! 容器開在另一台（見 `remote.sh`），中間接一層本機轉送（127.0.0.3、127.0.0.4）用來斷線。
//!   FMNET_SSH=帳號@主機 bash crates/fm-net/tests/remote.sh up
//!   FMNET_HOST=127.0.0.2 DOCKER_HOST=ssh://帳號@主機 cargo test -p fm-net --test merge_real -- --ignored --test-threads=1 --nocapture

mod client;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command as Run;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{Clash, Command, Decision, Event, Login, Protocol, RemotePath, Servers, Work};

const SFTP: u16 = 43122;
const FTP: u16 = 42104;
/// vsftpd 這一組的被動埠。
const FTP_PASSIVE: std::ops::RangeInclusive<u16> = 42225..=42229;
const MB: u64 = 1 << 20;
const BIG: u64 = 80 * MB;

fn host() -> String {
    std::env::var("FMNET_HOST").expect("先照檔頭設 FMNET_HOST")
}

fn lab(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/{name}-{}", host()))
}

fn value(dir: &str, key: &str) -> String {
    std::fs::read_to_string(lab(dir).join("creds.env"))
        .expect("先跑 remote.sh up")
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(str::to_owned))
        .unwrap()
}

/// 傳過幾個位元組之後整台「斷線」，直到叫它恢復。
#[derive(Default)]
struct Wire {
    down: AtomicBool,
    /// 還能傳多少；`u64::MAX` 是不限。
    budget: AtomicU64,
    /// 每秒位元組；0 是不限。
    rate: AtomicU64,
    open: Mutex<Vec<TcpStream>>,
}

impl Wire {
    fn new(near: &'static str, ports: impl IntoIterator<Item = u16>) -> Arc<Self> {
        let wire = Arc::new(Self::default());
        wire.budget.store(u64::MAX, Ordering::SeqCst);
        for port in ports {
            let listener = TcpListener::bind((near, port)).unwrap();
            let wire = wire.clone();
            std::thread::spawn(move || {
                for near in listener.incoming() {
                    let near = near.unwrap();
                    if wire.down.load(Ordering::SeqCst) {
                        continue;
                    }
                    let Ok(far) = TcpStream::connect((host().as_str(), port)) else {
                        continue;
                    };
                    wire.open
                        .lock()
                        .unwrap()
                        .extend([near.try_clone().unwrap(), far.try_clone().unwrap()]);
                    let back = (far.try_clone().unwrap(), near.try_clone().unwrap());
                    for (from, to) in [(near, far), back] {
                        let wire = wire.clone();
                        std::thread::spawn(move || wire.pump(from, to));
                    }
                }
            });
        }
        wire
    }

    fn pump(&self, mut from: TcpStream, mut to: TcpStream) {
        let mut buffer = vec![0u8; 16 * 1024];
        while let Ok(n) = from.read(&mut buffer) {
            if n == 0 {
                break;
            }
            let left = self.budget.load(Ordering::SeqCst);
            if left != u64::MAX {
                if left <= n as u64 {
                    self.cut();
                    break;
                }
                self.budget.fetch_sub(n as u64, Ordering::SeqCst);
            }
            let rate = self.rate.load(Ordering::SeqCst);
            if rate > 0 {
                std::thread::sleep(Duration::from_secs_f64(n as f64 / rate as f64));
            }
            if to.write_all(&buffer[..n]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Write);
    }

    fn cut(&self) {
        self.down.store(true, Ordering::SeqCst);
        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn restore(&self) {
        self.budget.store(u64::MAX, Ordering::SeqCst);
        self.rate.store(0, Ordering::SeqCst);
        self.down.store(false, Ordering::SeqCst);
    }
}

struct Server {
    name: &'static str,
    container: &'static str,
    user: String,
    client: Client,
    wire: Arc<Wire>,
}

impl Server {
    /// 在容器裡以測試帳號跑指令。
    fn inside(&self, script: &str) -> String {
        let home = format!("/home/{}", self.user);
        let out = Run::new("docker")
            .args(["exec", "-u", &self.user, "-w", &home, self.container])
            .args(["sh", "-c", script])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// 遠端先放一份舊的 `proj`，回它的上一層。
    fn fresh(&self) -> String {
        self.inside(
            "rm -rf merge && mkdir -p merge/proj/sub merge/proj/remote-only && cd merge/proj \
             && printf old > same.txt && printf old > sub/same2.txt && printf keep > keep.txt \
             && printf keep > sub/keep2.txt && printf keep > remote-only/keep3.txt",
        );
        format!("/home/{}/merge", self.user)
    }

    /// 遠端 `merge/proj` 底下每個檔的「路徑 內容或大小」。
    fn tree(&self) -> String {
        self.inside(
            "cd merge/proj && find . -type f | LC_ALL=C sort | while read -r f; do \
             s=$(stat -c %s \"$f\"); if [ $s -lt 100 ]; then echo \"$f $(cat \"$f\")\"; \
             else echo \"$f $s\"; fi; done",
        )
    }

    fn prepare(&mut self, work: Work) -> (u64, Vec<Clash>) {
        let id = self.client.id();
        let site = self.client.site.id.clone();
        self.client.servers.send(Command::Prepare {
            id,
            site,
            work,
            by_ai: false,
            grant: Vec::new(),
            exact: Vec::new(),
        });
        loop {
            match self.client.next() {
                Event::Prepared { id: i, clashes, .. } if i == id => return (id, clashes),
                Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
                _ => {}
            }
        }
    }

    fn run(&mut self, id: u64, decisions: Vec<Decision>) -> Finished {
        let started = Instant::now();
        self.client.servers.send(Command::Start { id, decisions });
        self.client.finish(id, started)
    }
}

/// `near`：這個測試自己的轉送位址（同一個行程裡兩個測試不能聽同一個埠）。
fn servers(near: &'static str) -> Vec<Server> {
    fake_home();
    // SFTP：金鑰登入。
    let user = value("fmnet-sftp", "FM_USER");
    let keys = lab("fmnet-sftp").join("keys");
    let wire = Wire::new(near, [SFTP]);
    let mut at = site("fmnet-test-merge-sftp", SFTP, &user);
    at.host = near.into();
    at.login = Login::Key(keys.join("ed"));
    at.trusted = Some(
        std::fs::read_to_string(keys.join("hostfp"))
            .unwrap()
            .trim()
            .to_owned(),
    );
    let sftp = Server {
        name: "SFTP",
        container: "fmnet-sshd",
        user,
        client: Client::new(at),
        wire,
    };
    // FTP：密碼登入、不加密。
    let user = value("fmlab", "FM_USER");
    let wire = Wire::new(near, std::iter::once(FTP).chain(FTP_PASSIVE));
    let mut at = site("fmnet-test-merge-ftp", FTP, &user);
    at.host = near.into();
    at.protocol = Protocol::Ftp;
    at.plain_accepted = true;
    let mut client = Client::new(at);
    client.secrets = vec![value("fmlab", "FM_PASS"); 40];
    let ftp = Server {
        name: "FTP",
        container: "fmnet-vsftpd",
        user,
        client,
        wire,
    };
    vec![sftp, ftp]
}

/// 本機要上傳的 `proj`。
fn local_tree(big: u64) -> PathBuf {
    let tree = temp("merge").join("proj");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    for (name, text) in [
        ("same.txt", "new"),
        ("add.txt", "new"),
        ("sub/same2.txt", "new"),
        ("sub/add2.txt", "new"),
    ] {
        std::fs::write(tree.join(name), text).unwrap();
    }
    if big > 0 {
        std::fs::write(tree.join("sub/zz-big.bin"), vec![7u8; big as usize]).unwrap();
    }
    tree
}

fn upload(tree: &Path, into: &str) -> Work {
    Work::Upload {
        items: vec![tree.to_path_buf()],
        into: RemotePath::parse(into).unwrap(),
    }
}

/// 只有 `same.txt` 取代，其他同名的略過。
fn replace_only_top(clashes: &[Clash]) -> Vec<Decision> {
    clashes
        .iter()
        .map(|c| match c.existing.path.ends_with("/proj/same.txt") {
            true => Decision::Replace,
            false => Decision::Skip,
        })
        .collect()
}

#[test]
#[ignore = "需要 remote.sh 開的容器"]
fn merge_ask_cancel_and_continue() {
    for mut server in servers("127.0.0.3") {
        let name = server.name;

        // 併進去，同名的檔逐一詢問：一個取代、一個略過。
        let into = server.fresh();
        let tree = local_tree(0);
        server.client.list(Some(&into)).unwrap();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        let asked: Vec<&str> = clashes.iter().map(|c| c.existing.path.as_str()).collect();
        println!("{name} 詢問：{asked:?}");
        assert_eq!(clashes.len(), 2, "{clashes:?}");
        assert!(
            clashes
                .iter()
                .all(|c| !c.existing.folder && c.cannot_replace.is_none())
        );
        let done = server.run(id, replace_only_top(&clashes));
        println!("{name} 合併結果：{:?}", done.items);
        let tree_now = server.tree();
        println!("{name} 合併後：\n{tree_now}");
        assert_eq!(
            tree_now,
            "./add.txt new\n./keep.txt keep\n./remote-only/keep3.txt keep\n./same.txt new\n\
             ./sub/add2.txt new\n./sub/keep2.txt keep\n./sub/same2.txt old"
        );

        // 問到一半按取消：遠端一個位元組都不動。
        let into = server.fresh();
        let before = server.tree();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        assert_eq!(clashes.len(), 2);
        server.client.servers.send(Command::Cancel { id });
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(server.tree(), before, "{name}：取消詢問後");

        // 傳到一半按取消：舊檔還在，再做一次補得完。
        let into = server.fresh();
        let tree = local_tree(BIG);
        server.client.list(Some(&into)).unwrap();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        server.wire.rate.store(2 * MB, Ordering::SeqCst);
        let started = Instant::now();
        server.client.servers.send(Command::Start {
            id,
            decisions: replace_only_top(&clashes),
        });
        let done = loop {
            match server.client.next() {
                Event::Progress { id: i, progress } if i == id && progress.bytes_done > 3 * MB => {
                    server.client.servers.send(Command::Cancel { id });
                    break server.client.finish(id, started);
                }
                Event::Finished { id: i, .. } if i == id => panic!("{name}：還沒取消就做完了"),
                _ => {}
            }
        };
        server.wire.restore();
        println!(
            "{name} 傳到一半取消：cancelled={} resumable={} items={:?}",
            done.cancelled, done.resumable, done.items
        );
        println!("{name} 取消後：\n{}", server.tree());
        assert!(done.cancelled, "{done:?}");
        assert_eq!(server.inside("cat merge/proj/sub/same2.txt"), "old");
        assert_eq!(server.inside("cat merge/proj/keep.txt"), "keep");

        // 中途斷線，接回來再做一次。
        let into = server.fresh();
        server.client.list(Some(&into)).unwrap();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        server.wire.budget.store(30 * MB, Ordering::SeqCst);
        let done = server.run(id, replace_only_top(&clashes));
        println!(
            "{name} 斷線：resumable={} items={:?}",
            done.resumable, done.items
        );
        assert!(!done.all_done() && done.resumable, "{done:?}");
        println!("{name} 斷線後：\n{}", server.tree());
        server.wire.restore();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        let asked: Vec<&str> = clashes.iter().map(|c| c.existing.path.as_str()).collect();
        println!("{name} 再做一次時詢問：{asked:?}");
        let decisions = replace_only_top(&clashes);
        let done = server.run(id, decisions);
        println!("{name} 再做一次：{:?}（{:?}）", done.items, done.took);
        let tree_now = server.tree();
        println!("{name} 完成後：\n{tree_now}");
        assert!(done.all_done(), "{done:?}");
        assert!(
            tree_now.contains(&format!("./sub/zz-big.bin {BIG}")),
            "{tree_now}"
        );
        assert!(tree_now.contains("./sub/same2.txt old"));
        assert!(!tree_now.contains(".fmpart"), "{tree_now}");
    }
}

#[test]
#[ignore = "需要 remote.sh 開的容器"]
fn a_copy_already_sent_is_not_sent_again_after_an_outage() {
    for mut server in servers("127.0.0.4") {
        let name = server.name;
        let into = server.fresh();
        let tree = local_tree(BIG);
        server.client.list(Some(&into)).unwrap();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        server.wire.budget.store(30 * MB, Ordering::SeqCst);
        let done = server.run(id, vec![Decision::KeepBoth; clashes.len()]);
        assert!(!done.all_done() && done.resumable, "{done:?}");
        server.wire.restore();
        let (id, clashes) = server.prepare(upload(&tree, &into));
        println!("{name} 再做一次時詢問：{} 項", clashes.len());
        let done = server.run(id, vec![Decision::KeepBoth; clashes.len()]);
        assert!(done.all_done(), "{done:?}");
        let tree_now = server.tree();
        println!("{name} 完成後：\n{tree_now}");
        assert!(tree_now.contains("./sub/same2 (2).txt new"), "{tree_now}");
        assert!(tree_now.contains("./sub/same2.txt old"), "{tree_now}");
        assert!(!tree_now.contains("(3)"), "{tree_now}");
    }
}
