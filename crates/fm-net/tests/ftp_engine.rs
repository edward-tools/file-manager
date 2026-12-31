//! 整個引擎（`fm-net.exe`）對真的 vsftpd／ProFTPD：切斷後接著傳、資料夾按「繼續」、
//! 只准一條連線的伺服器、刪除不跟著捷徑走。先跑 `bash crates/fm-net/tests/ftp-docker/up.sh`，再
//! `cargo test -p fm-net --test ftp_engine -- --ignored --test-threads=1`。

mod client;

use std::path::{Path, PathBuf};
use std::process::Command as Run;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use client::*;
use fm_core::net::{
    Command, Decision, Event, ItemState, Protocol, RemoteKind, RemotePath, RemoteTarget, Servers,
    Site, Work,
};
use sha2::{Digest, Sha256};

/// 測試伺服器在哪：沒設 `FMNET_HOST` 就是本機這一組（見 `remote.sh`）。
fn host() -> String {
    std::env::var("FMNET_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

/// 別台的那一組，帳密、金鑰依位址放在另一個資料夾。
fn lab(name: &str) -> PathBuf {
    let second = std::env::var("FMNET_HOST").map_or(String::new(), |h| format!("-{h}"));
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/{name}{second}"))
}

fn site(id: &str, port: u16, user: &str) -> Site {
    Site {
        host: host(),
        ..client::site(id, port, user)
    }
}

const VSFTPD: &str = "fmnet-vsftpd";
const PROFTPD: &str = "fmnet-proftpd";

fn creds(key: &str) -> String {
    let file = lab("fmlab").join("creds.env");
    let text = std::fs::read_to_string(file).expect("先跑 tests/ftp-docker/up.sh");
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap()
        .to_owned()
}

fn inside(container: &str, script: &str) -> String {
    let out = Run::new("docker")
        .args(["exec", container, "sh", "-c", script])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// 帳號家目錄裡一個全新的資料夾。
fn fresh(container: &str, name: &str) -> String {
    let user = creds("FM_USER");
    let folder = format!("{}/{name}", inside(container, &format!("echo ~{user}")));
    inside(
        container,
        &format!("rm -rf '{folder}'; mkdir '{folder}'; chown {user}: '{folder}'"),
    );
    folder
}

fn client(protocol: Protocol, port: u16) -> Client {
    let mut site = site("fmnet-test-ftp", port, &creds("FM_USER"));
    site.protocol = protocol;
    site.plain_accepted = protocol == Protocol::Ftp;
    let mut client = Client::new(site);
    // 每次重新連線都會再問一次密碼。
    client.secrets = vec![creds("FM_PASS"); 12];
    client
}

fn data(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn remote_sha(container: &str, path: &str) -> String {
    inside(container, &format!("sha256sum '{path}' | cut -d' ' -f1"))
}

/// 半檔長到指定大小就把伺服器上那個帳號的工作階段砍掉（容器裡面），每個門檻一次。
fn cutter(
    container: &'static str,
    folder: String,
    at: Vec<u64>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<usize> {
    let user = creds("FM_USER");
    std::thread::spawn(move || {
        let mut done = 0;
        while done < at.len() && !stop.load(Ordering::SeqCst) {
            let size = inside(
                container,
                &format!("stat -c %s '{folder}'/*.fmpart 2>/dev/null || echo 0"),
            );
            if size.parse::<u64>().unwrap_or(0) >= at[done] {
                inside(container, &format!("pkill -9 -u {user}; true"));
                done += 1;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        done
    })
}

#[test]
#[ignore = "需要容器"]
fn a_cut_upload_is_continued_with_the_same_bytes() {
    const MB: u64 = 1 << 20;
    let local = temp("ftp-cut");
    let bytes = data(3, 120 << 20);
    let source = local.join("big.bin");
    std::fs::write(&source, &bytes).unwrap();
    for (container, protocol, port) in [
        (VSFTPD, Protocol::Ftp, 42104),
        (VSFTPD, Protocol::FtpsExplicit, 42101),
        (PROFTPD, Protocol::FtpsExplicit, 42111),
    ] {
        let folder = fresh(container, "enginecut");
        let remote = format!("{folder}/big.bin");
        let mut client = client(protocol, port);
        client.list(Some(&folder)).unwrap();

        // 切一次：自動重連接著傳。
        let stop = Arc::new(AtomicBool::new(false));
        let cuts = cutter(container, folder.clone(), vec![20 * MB], stop.clone());
        let up = client.upload(&[&source], &folder);
        stop.store(true, Ordering::SeqCst);
        assert_eq!(cuts.join().unwrap(), 1, "{container} 沒切到");
        assert!(up.all_done(), "{container} {protocol:?} {up:?}");
        assert_eq!(remote_sha(container, &remote), hex(&bytes));

        // 切兩次：失敗；按「繼續」接著傳完。
        inside(container, &format!("rm '{remote}'"));
        let stop = Arc::new(AtomicBool::new(false));
        let cuts = cutter(
            container,
            folder.clone(),
            vec![20 * MB, 50 * MB],
            stop.clone(),
        );
        let up = client.upload(&[&source], &folder);
        stop.store(true, Ordering::SeqCst);
        assert_eq!(cuts.join().unwrap(), 2, "{container} 沒切到兩次");
        assert!(!up.all_done() && up.resumable, "{container} {up:?}");
        let part: u64 = inside(
            container,
            &format!("stat -c %s '{folder}'/big.bin.*.fmpart"),
        )
        .parse()
        .unwrap();
        assert!(part >= 50 * MB && part < bytes.len() as u64, "{part}");
        let up = client.upload(&[&source], &folder);
        assert!(up.all_done(), "{container} {protocol:?} {up:?}");
        assert_eq!(remote_sha(container, &remote), hex(&bytes));
        assert_eq!(inside(container, &format!("ls -A '{folder}'")), "big.bin");
        println!("{container} {protocol:?}：切斷後接著傳，SHA-256 相同");
    }
}

/// 轉接控制連線：第一次上傳的 `226` 不轉給引擎，兩邊直接切斷（防火牆收掉閒著的
/// 控制連線時就是這樣）。回本機的埠，與「還沒切」的旗標。
fn drop_the_first_reply(port: u16) -> (u16, Arc<AtomicBool>) {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};

    let listener = TcpListener::bind((host().as_str(), 0)).unwrap();
    let local = listener.local_addr().unwrap().port();
    let armed = Arc::new(AtomicBool::new(true));
    let flag = armed.clone();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let client = client.unwrap();
            let server = TcpStream::connect((host().as_str(), port)).unwrap();
            let storing = Arc::new(AtomicBool::new(false));
            for up in [true, false] {
                let (mut from, mut to) = if up {
                    (client.try_clone().unwrap(), server.try_clone().unwrap())
                } else {
                    (server.try_clone().unwrap(), client.try_clone().unwrap())
                };
                let (storing, armed) = (storing.clone(), armed.clone());
                std::thread::spawn(move || {
                    let mut buffer = [0; 4096];
                    while let Ok(n @ 1..) = from.read(&mut buffer) {
                        let text = String::from_utf8_lossy(&buffer[..n]);
                        if up && text.contains("STOR ") {
                            storing.store(true, Ordering::SeqCst);
                        }
                        let done = text.starts_with("226") || text.contains("\n226");
                        if !up
                            && done
                            && storing.load(Ordering::SeqCst)
                            && armed.swap(false, Ordering::SeqCst)
                        {
                            break;
                        }
                        if to.write_all(&buffer[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = from.shutdown(Shutdown::Both);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
        }
    });
    (local, flag)
}

/// 檔案整個送完、完成回覆沒收到：重連查大小，一樣就是成功。
#[test]
#[ignore = "需要容器"]
fn a_lost_completion_reply_is_checked_on_a_new_connection() {
    let local = temp("ftp-lost-reply");
    let bytes = data(5, 8 << 20);
    let source = local.join("a.bin");
    std::fs::write(&source, &bytes).unwrap();
    for direct in [true, false] {
        let folder = fresh(VSFTPD, "lostreply");
        let remote = format!("{folder}/a.bin");
        let (port, armed) = drop_the_first_reply(42104);
        let mut client = client(Protocol::Ftp, port);
        client.site.direct = direct;
        client.servers.send(Command::Site {
            site: Box::new(client.site.clone()),
        });
        client.list(Some(&folder)).unwrap();
        let up = client.upload(&[&source], &folder);
        assert!(!armed.load(Ordering::SeqCst), "沒切到");
        assert!(up.all_done(), "{direct} {up:?}");
        assert_eq!(remote_sha(VSFTPD, &remote), hex(&bytes));
        assert_eq!(inside(VSFTPD, &format!("ls -A '{folder}'")), "a.bin");
        client.shut_down();
        inside(VSFTPD, &format!("rm -rf '{folder}'"));
    }
    std::fs::remove_dir_all(local).unwrap();
}

/// 沒有 `MLSD`（vsftpd）的清單只有大概時間。傳到一半斷掉、按「繼續」時，傳好的不能變成衝突。
#[test]
#[ignore = "需要容器"]
fn a_folder_is_continued_without_asking_about_finished_files() {
    const MB: u64 = 1 << 20;
    for (protocol, port) in [(Protocol::Ftp, 42104), (Protocol::FtpsExplicit, 42101)] {
        // 伺服器限速（之後的新連線才算）：加密連線的小檔一個約一秒，大檔要傳得比前二十幾個小檔久。
        inside(
            VSFTPD,
            "for n in exp plain; do echo local_max_rate=3000000 >> /etc/vsftpd-$n.conf; done; \
             pkill -HUP vsftpd; sleep 1",
        );
        let folder = fresh(VSFTPD, "enginefolder");
        let local = temp("ftp-folder");
        let tree = local.join("tree");
        std::fs::create_dir(&tree).unwrap();
        for i in 0..60u64 {
            std::fs::write(tree.join(format!("f{i}")), data(i, 1000 + i as usize)).unwrap();
        }
        let big = data(77, 120 << 20);
        std::fs::write(tree.join("zbig"), &big).unwrap();
        let mut client = client(protocol, port);
        client.list(Some(&folder)).unwrap();
        let work = Work::Upload {
            items: vec![tree.clone()],
            into: RemotePath::parse(&folder).unwrap(),
        };
        let remote_tree = format!("{folder}/tree");
        // 有幾個小檔傳好（含下面要看的 f1～f3）、大檔傳到一半時整個伺服器停掉（自動重試也連不上）。
        // 看大小與停掉在容器裡一次做完。
        let tree_there = remote_tree.clone();
        let stopper = std::thread::spawn(move || {
            inside(
                VSFTPD,
                &format!(
                    "i=0; while [ $i -lt 3000 ]; do s=$(stat -c %s '{tree_there}'/zbig.*.fmpart 2>/dev/null); \
                     n=$(ls '{tree_there}' 2>/dev/null | grep -c '^f[0-9]*$'); \
                     if [ \"${{s:-0}}\" -ge {} ] && [ $n -ge 5 ] && [ -e '{tree_there}'/f1 ] && [ -e '{tree_there}'/f2 ] && [ -e '{tree_there}'/f3 ]; then pkill -9 vsftpd; echo cut; break; fi; \
                     i=$((i+1)); sleep 0.02; done",
                    20 * MB
                ),
            )
        });
        let up = client.work(work.clone(), Decision::Skip);
        assert_eq!(stopper.join().unwrap(), "cut", "伺服器沒停到 {up:?}");
        assert!(!up.all_done() && up.resumable, "{up:?}");
        inside(VSFTPD, "sh /fmlab/start.sh");
        wait_for_server(port);
        let done: u64 = inside(VSFTPD, &format!("ls '{remote_tree}' | grep -c '^f'"))
            .parse()
            .unwrap();
        assert!(done >= 5, "{done}");
        println!(
            "{}",
            inside(
                VSFTPD,
                &format!("cd '{remote_tree}' && ls -l --time-style=+%s f1 f2 f3 zbig* ; true")
            )
        );
        println!(
            "{:?}",
            std::fs::metadata(tree.join("f3"))
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        );
        // 傳好的裡面改兩個：只有這兩個要問，取代也要成功。
        for i in [1u64, 2] {
            std::fs::write(tree.join(format!("f{i}")), data(99 + i, 500)).unwrap();
        }
        let (id, _, clashes) = client.prepare(work);
        assert_eq!(
            clashes,
            2,
            "{protocol:?} {:?}",
            client.log.iter().rev().find(|l| l.starts_with("Prepared"))
        );
        let started = std::time::Instant::now();
        client.start(id, Decision::Replace, clashes);
        let up = client.finish(id, started);
        assert!(up.all_done(), "取代失敗：{up:?}");
        assert_eq!(
            remote_sha(VSFTPD, &format!("{remote_tree}/f1")),
            hex(&data(100, 500))
        );
        assert_eq!(
            remote_sha(VSFTPD, &format!("{remote_tree}/zbig")),
            hex(&big)
        );

        // 下載到一半整個伺服器停掉（自動重試也連不上），開回來再繼續，一樣不問。
        let out = local.join("out");
        std::fs::create_dir(&out).unwrap();
        let item = client.target(&folder, "tree");
        let work = Work::Download {
            items: vec![item],
            into: out.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopper = stop_server_at(out.join("tree"), 5 * MB, stop.clone());
        let down = client.work(work.clone(), Decision::Skip);
        stop.store(true, Ordering::SeqCst);
        assert!(stopper.join().unwrap(), "伺服器沒停到");
        assert!(!down.all_done() && down.resumable, "{down:?}");
        assert!(!out.join("tree/zbig").exists(), "{down:?}");
        assert!(
            std::fs::read_dir(out.join("tree")).unwrap().any(|e| e
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "fmpart")),
            "半檔不見了：{down:?}"
        );
        inside(VSFTPD, "sh /fmlab/start.sh");
        wait_for_server(port);
        let (id, _, clashes) = client.prepare(work);
        assert_eq!(
            clashes,
            0,
            "{protocol:?} {:?}",
            client.log.iter().rev().find(|l| l.starts_with("Prepared"))
        );
        let started = std::time::Instant::now();
        client.start(id, Decision::Skip, 0);
        let down = client.finish(id, started);
        assert!(down.all_done(), "{down:?}");
        assert_eq!(std::fs::read(out.join("tree/f7")).unwrap(), data(7, 1007));
        assert_eq!(std::fs::read(out.join("tree/zbig")).unwrap(), big);
    }
}

/// 本機的半檔長到 `at` 就把伺服器整個停掉。回有沒有停到。
fn stop_server_at(
    folder: std::path::PathBuf,
    at: u64,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<bool> {
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let size = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(".fmpart"))
                .filter_map(|e| std::fs::metadata(e.path()).ok())
                .map(|m| m.len())
                .max()
                .unwrap_or(0);
            if size >= at {
                inside(VSFTPD, "pkill -9 vsftpd; true");
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    })
}

/// 等伺服器開始打招呼。
fn wait_for_server(port: u16) {
    for _ in 0..50 {
        let greeted = std::net::TcpStream::connect((host().as_str(), port)).is_ok_and(|mut s| {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            std::io::Read::read(&mut s, &mut [0; 1]).is_ok_and(|n| n > 0)
        });
        if greeted {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("伺服器沒開起來");
}

#[test]
#[ignore = "需要容器"]
fn a_server_with_one_connection_still_does_everything() {
    let folder = fresh(VSFTPD, "engineone");
    let local = temp("ftp-one");
    let source = local.join("one.bin");
    let bytes = data(5, 3 << 20);
    std::fs::write(&source, &bytes).unwrap();
    let mut client = client(Protocol::Ftp, 42109);
    client.list(Some(&folder)).unwrap();
    for round in 0..2 {
        let up = client.upload(&[&source], &folder);
        assert!(up.all_done(), "第 {round} 次上傳：{up:?}");
        let listed = client
            .list(Some(&folder))
            .unwrap_or_else(|e| panic!("重新整理：{e:?}"));
        assert_eq!(listed.len(), 1);
        let out = local.join(format!("out{round}"));
        std::fs::create_dir(&out).unwrap();
        let down = client.download(&folder, "one.bin", &out);
        assert!(down.all_done(), "第 {round} 次下載：{down:?}");
        assert_eq!(std::fs::read(out.join("one.bin")).unwrap(), bytes);
    }
}

fn delete(client: &mut Client, folder: &str, names: &[&str]) {
    let items = names.iter().map(|n| client.target(folder, n)).collect();
    let done = client.work(Work::Delete { items }, Decision::Skip);
    assert!(
        done.items
            .iter()
            .all(|i| matches!(i.state, ItemState::Done { .. })),
        "{done:?}"
    );
}

const LINKS: &str = "mkdir outside box box/sub && echo keep > outside/keep \
 && echo keep > outside.txt && chmod 755 outside && chmod 644 outside.txt outside/keep \
 && ln -s ../outside linkdir && ln -s outside.txt linkfile \
 && ln -s ../outside box/innerdir && ln -s ../../outside.txt box/sub/innerfile \
 && ln -s ../../outside box/sub/deep && echo x > box/sub/real";

fn links(container: &str) -> String {
    let folder = fresh(container, "enginelinks");
    let user = creds("FM_USER");
    inside(
        container,
        &format!("cd '{folder}' && {LINKS} && chown -R -h {user}: ."),
    );
    folder
}

fn tree_of(container: &str, folder: &str) -> String {
    inside(
        container,
        &format!("cd '{folder}' && find . | sort | tr '\\n' ' '"),
    )
}

fn outside_is_intact(container: &str, folder: &str) {
    assert_eq!(
        inside(
            container,
            &format!("cat '{folder}/outside/keep' '{folder}/outside.txt'")
        ),
        "keep\nkeep"
    );
}

#[test]
#[ignore = "需要容器"]
fn deleting_never_follows_a_link() {
    // vsftpd（`LIST`）看得到所有捷徑：刪掉的只有捷徑本身。
    let folder = links(VSFTPD);
    let mut vsftpd = client(Protocol::Ftp, 42104);
    vsftpd.list(Some(&folder)).unwrap();
    delete(&mut vsftpd, &folder, &["linkdir", "linkfile"]);
    delete(&mut vsftpd, &folder, &["box"]);
    assert_eq!(
        tree_of(VSFTPD, &folder),
        ". ./outside ./outside.txt ./outside/keep"
    );
    outside_is_intact(VSFTPD, &folder);

    // ProFTPD 的 `MLSD` 不列出指向資料夾的捷徑，`MLST` 又說它是資料夾：一律不動手。
    let folder = links(PROFTPD);
    let mut proftpd = client(Protocol::FtpsExplicit, 42111);
    let listed = proftpd.list(Some(&folder)).unwrap();
    assert!(listed.iter().all(|e| e.name != "linkdir"), "{listed:?}");
    delete(&mut proftpd, &folder, &["linkfile"]);
    for kind in [RemoteKind::Folder, RemoteKind::Link] {
        let item = RemoteTarget {
            path: RemotePath::parse(&format!("{folder}/linkdir")).unwrap(),
            kind,
            size: None,
            modified: None,
        };
        let (id, ready, _) = proftpd.prepare(Work::Delete { items: vec![item] });
        assert_eq!(ready, 0);
        proftpd.start(id, Decision::Skip, 0);
    }
    // 裡面有看不到的捷徑：清得掉的清掉，外面的不動。
    let item = proftpd.target(&folder, "box");
    proftpd.work(Work::Delete { items: vec![item] }, Decision::Skip);
    assert!(tree_of(PROFTPD, &folder).contains("./linkdir"));
    outside_is_intact(PROFTPD, &folder);
}

/// 沒有 `MLST`、清單不列點開頭的檔（vsftpd 的 `hide_file`）：上傳同名檔要先問，不能直接蓋掉。
#[test]
#[ignore = "需要容器"]
fn a_hidden_file_is_asked_about_and_never_overwritten() {
    let folder = fresh(VSFTPD, "enginehidden");
    let user = creds("FM_USER");
    inside(
        VSFTPD,
        &format!(
            "cd '{folder}' && echo server > .htaccess && echo x > seen && chown {user}: .htaccess seen"
        ),
    );
    let local = temp("ftp-hidden");
    let source = local.join(".htaccess");
    std::fs::write(&source, b"local content").unwrap();
    let mut client = client(Protocol::Ftp, 42110);
    let listed = client.list(Some(&folder)).unwrap();
    assert_eq!(listed.len(), 1, "清單不該有點開頭的檔：{listed:?}");

    let work = || Work::Upload {
        items: vec![source.clone()],
        into: RemotePath::parse(&folder).unwrap(),
    };
    // 「取代」做不到（認不出是不是捷徑），原檔不動。
    let (id, _, clashes) = client.prepare(work());
    assert_eq!(clashes, 1);
    client.start(id, Decision::Replace, clashes);
    let done = client.finish(id, std::time::Instant::now());
    assert!(
        matches!(done.items[0].state, ItemState::Skipped),
        "{done:?}"
    );
    assert_eq!(
        inside(VSFTPD, &format!("cat '{folder}/.htaccess'")),
        "server"
    );

    // 「都留」可以用，重做一次再取一個新名字。
    for name in [".htaccess (2)", ".htaccess (3)"] {
        let done = client.work(work(), Decision::KeepBoth);
        assert!(done.all_done(), "{done:?}");
        assert_eq!(
            inside(VSFTPD, &format!("cat '{folder}/{name}'")),
            "local content"
        );
    }
    assert_eq!(
        inside(VSFTPD, &format!("cat '{folder}/.htaccess'")),
        "server"
    );

    // 改名蓋上去也不行。
    let item = client.target(&folder, "seen");
    let to = Work::Rename {
        item,
        name: ".htaccess".into(),
    };
    let id = client.id();
    client.servers.send(fm_core::net::Command::Prepare {
        id,
        site: client.site.id.clone(),
        work: to,
        by_ai: false,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    loop {
        match client.next() {
            fm_core::net::Event::Prepared { id: i, .. } if i == id => break,
            fm_core::net::Event::Failed { id: i, .. } if i == id => break,
            _ => {}
        }
    }
    client.start(id, Decision::Replace, 0);
    let done = client.finish(id, std::time::Instant::now());
    assert!(!done.all_done(), "{done:?}");
    assert_eq!(
        inside(VSFTPD, &format!("cat '{folder}/.htaccess'")),
        "server"
    );
}

/// 不准改名與刪除的 vsftpd：第一次就選取代不會蓋掉；設定記住後重開，事前警告、直接蓋掉；
/// 取代途中停下來要講出留下不完整的檔案。
#[test]
#[ignore = "需要容器"]
fn a_server_that_cannot_rename_is_not_overwritten_without_a_warning() {
    const AGAIN: &str = "這台伺服器不能改名，要直接蓋掉原檔請再上傳一次。";
    let folder = fresh(VSFTPD, "norename");
    let remote = format!("{folder}/doc.bin");
    let user = creds("FM_USER");
    inside(
        VSFTPD,
        &format!("echo original > '{remote}'; chown {user}: '{remote}'"),
    );
    let original = remote_sha(VSFTPD, &remote);
    let local = temp("ftp-norename");
    let source = local.join("doc.bin");
    let bytes = data(9, 2 << 20);
    std::fs::write(&source, &bytes).unwrap();
    let failed = |done: &Finished| match &done.items[0].state {
        ItemState::Failed { message, .. } => message.clone(),
        other => panic!("{other:?}"),
    };
    let upload = |client: &mut Client, source: &std::path::Path| {
        let work = Work::Upload {
            items: vec![source.to_path_buf()],
            into: RemotePath::parse(&folder).unwrap(),
        };
        let (id, _, clashes) = client.prepare(work);
        let warned = client
            .log
            .iter()
            .rev()
            .find(|l| l.starts_with("Prepared"))
            .is_some_and(|l| l.contains("取代時會直接蓋掉原檔"));
        let started = std::time::Instant::now();
        client.start(id, Decision::Replace, clashes);
        (warned, client.finish(id, started))
    };

    let mut first = client(Protocol::Ftp, 42107);
    first.list(Some(&folder)).unwrap();
    let (warned, done) = upload(&mut first, &source);
    let message = failed(&done);
    assert!(!warned && message.starts_with(AGAIN), "{message}");
    assert!(message.contains(".fmpart"), "{message}");
    assert_eq!(remote_sha(VSFTPD, &remote), original);
    assert_eq!(first.no_rename, 1);
    assert!(first.site.direct);
    first.shut_down();

    // 重開：用存下來的設定。
    let mut again = client(Protocol::Ftp, 42107);
    again.site.direct = true;
    again.servers.send(Command::Site {
        site: Box::new(again.site.clone()),
    });
    again.list(Some(&folder)).unwrap();
    let (warned, done) = upload(&mut again, &source);
    assert!(warned && done.all_done(), "{done:?}");
    assert_eq!(remote_sha(VSFTPD, &remote), hex(&bytes));
    assert_eq!(again.no_rename, 0);

    // 取代途中停下來。
    std::fs::write(&source, data(10, 40 << 20)).unwrap();
    let work = Work::Upload {
        items: vec![source.clone()],
        into: RemotePath::parse(&folder).unwrap(),
    };
    let (id, _, clashes) = again.prepare(work);
    let started = std::time::Instant::now();
    again.start(id, Decision::Replace, clashes);
    loop {
        if let Event::Progress { progress, .. } = again.next()
            && progress.bytes_done > 8 << 20
        {
            break;
        }
    }
    again.servers.send(Command::Cancel { id });
    let done = again.finish(id, started);
    let message = failed(&done);
    assert!(
        done.cancelled && message.contains(&format!("伺服器上留下不完整的檔案：{remote}")),
        "{message}"
    );
    again.shut_down();
    inside(VSFTPD, &format!("rm -rf '{folder}'"));
    std::fs::remove_dir_all(local).unwrap();
}

/// 能改名、不能刪除的 vsftpd：取代成功，但舊檔的備份要寫出名稱。只差大小寫的是另一個檔。
#[test]
#[ignore = "需要容器"]
fn a_backup_that_stays_is_named_and_case_still_matters() {
    let folder = fresh(VSFTPD, "nodelete");
    let user = creds("FM_USER");
    inside(
        VSFTPD,
        &format!("echo original > '{folder}/A.txt'; chown {user}: '{folder}/A.txt'"),
    );
    let local = temp("ftp-nodelete");
    let lower = local.join("a.txt");
    std::fs::write(&lower, "new one").unwrap();
    let mut client = client(Protocol::Ftp, 42120);
    client.list(Some(&folder)).unwrap();
    let work = |source: &std::path::Path| Work::Upload {
        items: vec![source.to_path_buf()],
        into: RemotePath::parse(&folder).unwrap(),
    };
    let (id, _, clashes) = client.prepare(work(&lower));
    assert_eq!(clashes, 0);
    client.start(id, Decision::Skip, clashes);
    client.finish(id, std::time::Instant::now());
    assert_eq!(inside(VSFTPD, &format!("cat '{folder}/A.txt'")), "original");
    assert_eq!(inside(VSFTPD, &format!("cat '{folder}/a.txt'")), "new one");

    // 兩個名稱都在時，清單找得到一模一樣的那個。
    std::fs::write(&lower, "newer one").unwrap();
    let done = client.work(work(&lower), Decision::Replace);
    let message = match &done.items[0].state {
        ItemState::Failed { message, .. } => message.clone(),
        other => panic!("{other:?}"),
    };
    assert!(
        message.starts_with("檔案已經傳好了。")
            && message.contains(&format!("{folder}/a.txt.fmold1")),
        "{message}"
    );
    assert_eq!(
        inside(VSFTPD, &format!("cat '{folder}/a.txt'")),
        "newer one"
    );
    assert_eq!(
        inside(VSFTPD, &format!("cat '{folder}/a.txt.fmold1'")),
        "new one"
    );
    client.shut_down();
    inside(VSFTPD, &format!("rm -rf '{folder}'"));
    std::fs::remove_dir_all(local).unwrap();
}

/// 真的 vsftpd（分大小寫、`SIZE` 找不到只回籠統的 550）：只差大小寫的上傳、改名、
/// 建資料夾都照做，不詢問。
#[test]
#[ignore = "需要容器"]
fn names_that_differ_only_in_case_are_different_on_vsftpd() {
    let folder = fresh(VSFTPD, "casing");
    let user = creds("FM_USER");
    inside(
        VSFTPD,
        &format!(
            "echo original > '{folder}/A.txt'; mkdir '{folder}/Dir'; chown -R {user}: '{folder}'"
        ),
    );
    let local = temp("ftp-casing");
    let lower = local.join("a.txt");
    std::fs::write(&lower, "new one").unwrap();
    let mut client = client(Protocol::Ftp, 42104);
    client.list(Some(&folder)).unwrap();
    let into = RemotePath::parse(&folder).unwrap();

    let upload = Work::Upload {
        items: vec![lower.clone()],
        into: into.clone(),
    };
    let (id, _, clashes) = client.prepare(upload);
    assert_eq!(clashes, 0);
    client.start(id, Decision::Skip, clashes);
    client.finish(id, std::time::Instant::now());
    assert_eq!(inside(VSFTPD, &format!("cat '{folder}/a.txt'")), "new one");
    assert_eq!(inside(VSFTPD, &format!("cat '{folder}/A.txt'")), "original");

    let make = Work::CreateFolder {
        parent: into.clone(),
        name: "dir".into(),
    };
    let done = client.work(make, Decision::Skip);
    assert!(done.all_done(), "{done:?}");

    inside(VSFTPD, &format!("rm '{folder}/a.txt'"));
    let rename = Work::Rename {
        item: RemoteTarget {
            path: into.join("A.txt").unwrap(),
            kind: RemoteKind::File,
            size: Some(9),
            modified: None,
        },
        name: "a.txt".into(),
    };
    let done = client.work(rename, Decision::Skip);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(
        inside(VSFTPD, &format!("LC_ALL=C ls '{folder}'")),
        "Dir\na.txt\ndir"
    );
    client.shut_down();
    inside(VSFTPD, &format!("rm -rf '{folder}'"));
    std::fs::remove_dir_all(local).unwrap();
}
