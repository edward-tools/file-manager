//! 含子資料夾搜尋，整個引擎（`fm-net.exe`）對真的 OpenSSH 與 vsftpd。
//! 先跑 `bash crates/fm-net/tests/copy-docker/up.sh`，再
//! `cargo test -p fm-net --test search_real -- --ignored --test-threads=1 --nocapture`。

mod client;

use std::path::Path;
use std::process::Command as Run;
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{Command, Decision, Event, Protocol, RemotePath, Servers, Work};
use fm_core::search::{KindFilter, SizeFilter};

const BOX: &str = "fmit-copy";

fn creds(key: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fmit-copy/creds.env");
    let text = std::fs::read_to_string(file).expect("先跑 tests/copy-docker/up.sh");
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap()
        .to_owned()
}

fn inside(script: &str) -> String {
    let out = Run::new("docker")
        .args(["exec", BOX, "sh", "-c", script])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn client(protocol: Protocol, port: u16) -> Client {
    let mut site = site("fmit-copy", port, &creds("FM_USER"));
    site.protocol = protocol;
    site.plain_accepted = protocol == Protocol::Ftp;
    let mut client = Client::new(site);
    client.secrets = vec![creds("FM_PASS"); 30];
    client
}

/// 5,000 個資料夾，每個一個 `找我` 檔；另有一個進不去的與一個指回上層的捷徑。
fn tree() -> String {
    let user = creds("FM_USER");
    let base = format!("/home/{user}/tree");
    inside(&format!(
        "[ -d {base} ] || {{ mkdir -p {base} && cd {base} && \
         for a in $(seq 1 50); do for b in $(seq 1 99); do mkdir -p d$a/e$b; \
         echo x > d$a/e$b/找我$a-$b.txt; done; done && \
         mkdir 進不去 && echo x > 進不去/找我.txt && chmod 000 進不去 && ln -s {base} 迴圈 && \
         chown -Rh {user}: d* 迴圈 {base}; }}"
    ));
    base
}

fn send(client: &mut Client, folder: &str, text: &str) -> u64 {
    let id = client.id();
    client.servers.send(Command::Search {
        id,
        site: client.site.id.clone(),
        folder: RemotePath::parse(folder).unwrap(),
        text: text.into(),
        kind: KindFilter::Any,
        size: SizeFilter::Any,
        after: None,
        before: None,
        show_hidden: false,
    });
    id
}

fn whole(protocol: Protocol, port: u16) {
    let base = tree();
    let mut client = client(protocol, port);
    client.list(Some(&base)).unwrap();
    let started = Instant::now();
    let id = send(&mut client, &base, "找我");
    let (mut count, mut first) = (0, None);
    let (folders, skipped) = loop {
        match client.next() {
            Event::Hits { id: i, entries } if i == id => {
                first.get_or_insert_with(|| started.elapsed());
                count += entries.len();
            }
            Event::Searched {
                id: i,
                folders,
                skipped,
                truncated,
            } if i == id => {
                assert!(!truncated);
                break (folders, skipped);
            }
            Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
            _ => {}
        }
    };
    println!(
        "{protocol:?}：{count} 筆、{folders} 個資料夾、略過 {skipped}，第一筆 {:.2} 秒、全部 {:.1} 秒",
        first.unwrap().as_secs_f32(),
        started.elapsed().as_secs_f32()
    );
    assert_eq!((count, folders, skipped), (4950, 5001, 1));

    // 停止：之後一秒內就沒有結果了。
    let id = send(&mut client, &base, "找我");
    loop {
        if matches!(client.next(), Event::Hits { id: i, .. } if i == id) {
            break;
        }
    }
    client.servers.send(Command::Cancel { id });
    let cancelled = Instant::now();
    let mut last = Duration::ZERO;
    while let Some(event) = client.event(Duration::from_secs(2)) {
        if matches!(event, Event::Hits { id: i, .. } | Event::Searched { id: i, .. } if i == id) {
            last = cancelled.elapsed();
        }
    }
    println!(
        "{protocol:?}：停止後最後一批在 {:.3} 秒",
        last.as_secs_f32()
    );
    assert!(last < Duration::from_secs(1));

    // 一邊搜尋一邊傳輸。
    let home = format!("/home/{}", creds("FM_USER"));
    let user = creds("FM_USER");
    inside(&format!(
        "rm -rf {home}/from {home}/to && mkdir {home}/from {home}/to && \
         head -c 100000000 /dev/urandom > {home}/from/big.bin && chown -R {user}: {home}/from {home}/to"
    ));
    let work = Work::Copy {
        items: vec![client.target(&format!("{home}/from"), "big.bin")],
        into: RemotePath::parse(&format!("{home}/to")).unwrap(),
    };
    let search = send(&mut client, &base, "找我");
    let (copy, _, clashes) = client.prepare(work);
    let copying = Instant::now();
    client.start(copy, Decision::Skip, clashes);
    let done = client.finish(copy, copying);
    assert!(done.all_done(), "{done:?}");
    inside(&format!("cmp {home}/from/big.bin {home}/to/big.bin"));
    // 瀏覽也照常。
    let listing = Instant::now();
    client.list(Some(&home)).unwrap();
    println!(
        "{protocol:?}：搜尋中複製 100 MB {:.1} 秒完成、列資料夾 {:.2} 秒",
        done.took.as_secs_f32(),
        listing.elapsed().as_secs_f32()
    );
    client.servers.send(Command::Cancel { id: search });
    client.shut_down();
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn openssh() {
    whole(Protocol::Sftp, 44122);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn vsftpd() {
    whole(Protocol::Ftp, 44221);
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn a_server_with_one_connection_waits_and_keeps_browsing() {
    let base = tree();
    let mut client = client(Protocol::Ftp, 44223);
    client.list(Some(&base)).unwrap();
    let id = send(&mut client, &format!("{base}/d1"), "找我");
    let waited = Instant::now();
    while let Some(event) = client.event(Duration::from_secs(5)) {
        println!(
            "一條連線：{:.1} 秒 {event:?}",
            waited.elapsed().as_secs_f32()
        );
    }
    let listing = Instant::now();
    client.list(Some(&base)).unwrap();
    println!(
        "一條連線：等的時候列資料夾 {:.2} 秒",
        listing.elapsed().as_secs_f32()
    );
    client.servers.send(Command::Cancel { id });
    client.shut_down();
}

#[test]
#[ignore = "要先跑 tests/copy-docker/up.sh"]
fn size_equals_the_hosts_own_sum() {
    let base = tree();
    let expected: u64 = inside(&format!(
        "find {base} -path '{base}/進不去' -prune -o -type f -printf '%s\\n' | awk '{{s+=$1}} END {{print s}}'"
    ))
    .parse()
    .unwrap();
    for (protocol, port) in [(Protocol::Sftp, 44122), (Protocol::Ftp, 44221)] {
        let mut client = client(protocol, port);
        client.list(Some(&base)).unwrap();
        let id = client.id();
        let started = Instant::now();
        client.servers.send(Command::Size {
            id,
            site: client.site.id.clone(),
            folder: RemotePath::parse(&base).unwrap(),
        });
        let size = loop {
            match client.next() {
                Event::Sized {
                    id: i,
                    size,
                    done: true,
                } if i == id => break size,
                Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
                _ => {}
            }
        };
        println!(
            "{protocol:?}：大小 {}（主機自己加總 {expected}）、進不去 {}、{:.1} 秒",
            size.bytes,
            size.unreadable,
            started.elapsed().as_secs_f32()
        );
        assert_eq!((size.bytes, size.unreadable), (expected, 1));
        client.shut_down();
    }
}
