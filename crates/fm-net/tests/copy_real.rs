//! 同一台主機內複製，整個引擎（`fm-net.exe`）對真的 OpenSSH 與 vsftpd。
//! 先跑 `bash crates/fm-net/tests/copy-docker/up.sh`，再
//! `cargo test -p fm-net --test copy_real -- --ignored --test-threads=1 --nocapture`。

mod client;

use std::path::Path;
use std::process::Command as Run;
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{
    Command, Decision, Event, ItemState, Protocol, RemotePath, Servers, Work, WorkProgress,
};

const BOX: &str = "fmit-copy";
const FULL: u16 = 44122;
const BASIC: u16 = 44123;
const NO_RENAME: u16 = 44125;
const FTP: u16 = 44221;
const FTPS: u16 = 44222;
const FTP_ONE: u16 = 44223;
const FTP_NO_RENAME: u16 = 44224;
const FTP_SLOW: u16 = 44225;
const MB: u64 = 1 << 20;

fn creds(key: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fmit-copy/creds.env");
    let text = std::fs::read_to_string(file).expect("先跑 tests/copy-docker/up.sh");
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap()
        .to_owned()
}

fn docker(args: &[&str]) -> String {
    let out = Run::new("docker").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn inside(script: &str) -> String {
    docker(&["exec", BOX, "sh", "-c", script])
}

fn client(protocol: Protocol, port: u16) -> Client {
    let mut site = site("fmit-copy", port, &creds("FM_USER"));
    site.protocol = protocol;
    site.plain_accepted = protocol == Protocol::Ftp;
    let mut client = Client::new(site);
    client.secrets = vec![creds("FM_PASS"); 30];
    client
}

fn home() -> String {
    format!("/home/{}", creds("FM_USER"))
}

/// 全新的 `src` 與 `dst`；`src` 裡一個大檔與一個 1,000 個小檔的資料夾。
fn fresh(name: &str, big: u64) -> (String, String) {
    let base = format!("{}/{name}", home());
    let user = creds("FM_USER");
    inside(&format!(
        "rm -rf {base} && mkdir -p {base}/src '{base}/src/中文 資料夾/空的' {base}/dst && \
         head -c {big} /dev/urandom > '{base}/src/大 檔.bin' && \
         cd '{base}/src/中文 資料夾' && \
         for i in $(seq 1 1000); do echo 內容$i > 檔案$i.txt; done && \
         chmod 640 檔案1.txt && touch -d '2020-03-04 05:06:00' 檔案1.txt && \
         chown -R {user}: {base}"
    ));
    (format!("{base}/src"), format!("{base}/dst"))
}

/// 資料夾裡全部檔案的名稱與內容。
fn digest(folder: &str) -> String {
    inside(&format!(
        "cd '{folder}' && find . -type f -print0 | LC_ALL=C sort -z | xargs -0r sha256sum | sha256sum"
    ))
}

fn exists(path: &str) -> bool {
    inside(&format!("[ -e '{path}' ] && echo y || echo n")) == "y"
}

fn leftovers(folder: &str) -> String {
    inside(&format!(
        "find '{folder}' -name '*.fmpart' -o -name '*.fmold*'"
    ))
}

fn copy(client: &mut Client, from: &str, names: &[&str], into: &str) -> Work {
    Work::Copy {
        items: names.iter().map(|n| client.target(from, n)).collect(),
        into: RemotePath::parse(into).unwrap(),
    }
}

fn everything(client: &mut Client, from: &str, into: &str) -> Work {
    copy(client, from, &["大 檔.bin", "中文 資料夾"], into)
}

fn whole(protocol: Protocol, port: u16, name: &str, relayed: bool) {
    let mut client = client(protocol, port);
    let (src, dst) = fresh(name, 300 * MB);
    let before = digest(&src);

    let work = everything(&mut client, &src, &dst);
    let done = client.work(work, Decision::Skip);
    assert!(done.all_done() && !done.resumable, "{done:?}");
    assert_eq!(done.last.relayed, relayed, "{done:?}");
    assert_eq!(digest(&dst), before);
    assert_eq!(digest(&src), before, "來源不動");
    assert!(exists(&format!("{dst}/中文 資料夾/空的")));
    let kept = inside(&format!("stat -c '%a %Y' '{dst}/中文 資料夾/檔案1.txt'"));
    println!(
        "{name}：整批 {:.1} 秒，經過本機 {relayed}，權限與時間 {kept}",
        done.took.as_secs_f32()
    );

    // 同名取代：大小不同的舊檔。
    inside(&format!(
        "echo old > '{dst}/大 檔.bin'; echo old > '{dst}/中文 資料夾/檔案7.txt'"
    ));
    let work = everything(&mut client, &src, &dst);
    let done = client.work(work, Decision::Replace);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(digest(&dst), before);
    assert_eq!(leftovers(&dst), "");
    println!("{name}：取代後內容相同、沒有暫存檔與備份");

    // 同一個資料夾。
    let work = everything(&mut client, &src, &src);
    let done = client.work(work, Decision::Skip);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(digest(&format!("{src}/中文 資料夾 (2)")), {
        digest(&format!("{src}/中文 資料夾"))
    });
    inside(&format!("cmp '{src}/大 檔.bin' '{src}/大 檔 (2).bin'"));
    client.shut_down();
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn openssh_with_copy_data() {
    whole(Protocol::Sftp, FULL, "full", false);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn sftp_without_extensions() {
    whole(Protocol::Sftp, BASIC, "basic", true);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn ftp() {
    whole(Protocol::Ftp, FTP, "ftp", true);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn ftps() {
    whole(Protocol::FtpsExplicit, FTPS, "ftps", true);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn a_link_to_the_source_folder_never_replaces_the_source() {
    for (protocol, port) in [(Protocol::Sftp, FULL), (Protocol::Ftp, FTP)] {
        let mut client = client(protocol, port);
        let (src, _) = fresh("link", MB);
        let alias = format!("{}/link/alias", home());
        inside(&format!("ln -s {src} {alias}"));
        let before = digest(&src);
        let work = copy(&mut client, &src, &["大 檔.bin"], &alias);
        let done = client.work(work, Decision::Replace);
        println!("{protocol:?} 捷徑指到來源：{:?}", done.items);
        // 來源原封不動（SFTP 另取新名，FTP 明說沒有取代）。
        inside(&format!("cd '{src}' && rm -f '大 檔 (2).bin'"));
        assert_eq!(digest(&src), before);
        assert_eq!(leftovers(&src), "");
        client.shut_down();
    }
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn hosts_that_cannot_rename_keep_the_old_file() {
    for (protocol, port) in [(Protocol::Sftp, NO_RENAME), (Protocol::Ftp, FTP_NO_RENAME)] {
        let mut client = client(protocol, port);
        let (src, dst) = fresh("norename", 2 * MB);
        inside(&format!(
            "echo old > '{dst}/大 檔.bin' && chmod 666 '{dst}/大 檔.bin'"
        ));
        let work = copy(&mut client, &src, &["大 檔.bin"], &dst);
        let done = client.work(work, Decision::Replace);
        println!("{protocol:?} 不能改名：{:?}", done.items);
        assert!(matches!(done.items[0].state, ItemState::Failed { .. }));
        assert_eq!(inside(&format!("cat '{dst}/大 檔.bin'")), "old");
        assert_eq!(leftovers(&dst), "");
        assert!(exists(&format!("{src}/大 檔.bin")));
        client.shut_down();
    }
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn ftp_with_one_connection_says_so() {
    let mut client = client(Protocol::Ftp, FTP_ONE);
    let (src, dst) = fresh("one", MB);
    let work = everything(&mut client, &src, &dst);
    let started = Instant::now();
    let done = client.work(work, Decision::Skip);
    println!(
        "只准一條連線：{:.1} 秒 {:?}",
        started.elapsed().as_secs_f32(),
        done.items
    );
    assert!(started.elapsed() < Duration::from_secs(60));
    for item in &done.items {
        assert!(
            matches!(&item.state, ItemState::Failed { message, .. } if message.contains("只准一條連線")),
            "{done:?}"
        );
    }
    assert_eq!(inside(&format!("ls -A '{dst}'")), "");
    client.shut_down();
}

/// 開始做、傳到一部分時做 `act`，回結果。
fn midway(client: &mut Client, work: Work, act: impl FnOnce(&mut Client, u64)) -> Finished {
    let (id, _, clashes) = client.prepare(work);
    let started = Instant::now();
    client.start(id, Decision::Replace, clashes);
    loop {
        match client.next() {
            Event::Progress { progress, .. } if progress.bytes_done > 0 => break,
            Event::Finished { items, .. } => panic!("太快做完了：{items:?}"),
            _ => {}
        }
    }
    act(client, id);
    client.finish(id, started)
}

fn slow_cases() -> [(Protocol, u16, u64); 3] {
    [
        (Protocol::Sftp, FULL, 2048 * MB),
        (Protocol::Sftp, BASIC, 600 * MB),
        (Protocol::Ftp, FTP_SLOW, 60 * MB),
    ]
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn cancel_midway_leaves_the_old_file() {
    for (protocol, port, size) in slow_cases() {
        let mut client = client(protocol, port);
        let (src, dst) = fresh("cancel", size);
        inside(&format!(
            "echo old > '{dst}/大 檔.bin' && chmod 666 '{dst}/大 檔.bin'"
        ));
        let work = copy(&mut client, &src, &["大 檔.bin"], &dst);
        let mut asked = Instant::now();
        let done = midway(&mut client, work, |client, id| {
            asked = Instant::now();
            client.servers.send(Command::Cancel { id });
        });
        println!(
            "{protocol:?}:{port} 取消：{:.1} 秒停下，已傳 {} / {}，{:?}",
            asked.elapsed().as_secs_f32(),
            done.last.bytes_done,
            size,
            done.items
        );
        assert!(done.cancelled && !done.resumable, "{done:?}");
        assert_eq!(inside(&format!("cat '{dst}/大 檔.bin'")), "old");
        assert_eq!(leftovers(&dst), "", "{done:?}");
        assert_eq!(
            inside(&format!("stat -c %s '{src}/大 檔.bin'")),
            size.to_string()
        );
        client.shut_down();
        inside(&format!("rm -rf {}/cancel", home()));
    }
}

/// 斷一次（伺服器上這個帳號的工作階段全部砍掉）：重新連上整個檔重來。
#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn a_single_drop_is_retried() {
    for (protocol, port, size) in slow_cases() {
        let mut client = client(protocol, port);
        let (src, dst) = fresh("drop", size);
        let work = copy(&mut client, &src, &["大 檔.bin"], &dst);
        let user = creds("FM_USER");
        let done = midway(&mut client, work, |_, _| {
            inside(&format!(
                "uid=$(id -u {user}); for p in /proc/[0-9]*; do \
                 [ \"$(stat -c %u $p 2>/dev/null)\" = \"$uid\" ] && kill -9 ${{p#/proc/}}; done; true"
            ));
        });
        println!("{protocol:?}:{port} 斷一次：{:?}", done.items);
        println!(
            "  {:.1} 秒，dst：{}，問過 {}",
            done.took.as_secs_f32(),
            inside(&format!("ls '{dst}'")),
            client.asked.len()
        );
        assert!(done.all_done(), "{done:?}");
        inside(&format!("cmp '{src}/大 檔.bin' '{dst}/大 檔.bin'"));
        assert_eq!(leftovers(&dst), "");
        client.shut_down();
        inside(&format!("rm -rf {}/drop", home()));
    }
}

/// 整台不見：正式名稱底下還是舊檔，留下的暫時檔要寫出路徑。
#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn a_server_that_goes_away_keeps_the_old_file_and_names_the_temp() {
    for (protocol, port, size) in slow_cases() {
        let mut client = client(protocol, port);
        let (src, dst) = fresh("gone", size);
        inside(&format!(
            "echo old > '{dst}/大 檔.bin' && chmod 666 '{dst}/大 檔.bin'"
        ));
        let work = copy(&mut client, &src, &["大 檔.bin"], &dst);
        let done = midway(&mut client, work, |_, _| {
            docker(&["kill", BOX]);
        });
        println!("{protocol:?}:{port} 整台不見：{:?}", done.items);
        docker(&["start", BOX]);
        docker(&["exec", BOX, "sh", "/start.sh"]);
        assert!(!done.all_done() && !done.resumable, "{done:?}");
        assert_eq!(inside(&format!("cat '{dst}/大 檔.bin'")), "old");
        let left = leftovers(&dst);
        let text = format!("{:?}", done.items);
        println!("  伺服器上留下：{left}");
        for part in left.lines() {
            let name = part.rsplit('/').next().unwrap();
            assert!(text.contains(name), "沒寫出 {part}");
        }
        assert_eq!(
            inside(&format!("stat -c %s '{src}/大 檔.bin'")),
            size.to_string()
        );
        client.shut_down();
        inside(&format!("rm -rf {}/gone", home()));
    }
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn pause_holds_a_server_side_copy() {
    let mut client = client(Protocol::Sftp, FULL);
    let (src, dst) = fresh("pause", 2048 * MB);
    let work = copy(&mut client, &src, &["大 檔.bin"], &dst);
    let done = midway(&mut client, work, |client, id| {
        client.servers.send(Command::Pause { id, paused: true });
        let mut last = WorkProgress::default();
        let until = Instant::now() + Duration::from_secs(8);
        let mut settled = None;
        while Instant::now() < until {
            if let Some(Event::Progress { progress, .. }) = client.event(Duration::from_millis(100))
            {
                last = progress;
            }
            if settled.is_none() && until - Instant::now() < Duration::from_secs(4) {
                settled = Some(last.bytes_done);
            }
        }
        println!("暫停停在 {} / {}", last.bytes_done, last.bytes_total);
        assert_eq!(settled, Some(last.bytes_done));
        client.servers.send(Command::Pause { id, paused: false });
    });
    assert!(done.all_done(), "{done:?}");
    inside(&format!("cmp '{src}/大 檔.bin' '{dst}/大 檔.bin'"));
    client.shut_down();
    inside(&format!("rm -rf {}/pause", home()));
}
