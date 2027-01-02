//! 遠端預覽對真的伺服器（容器），透過 `fm-net.exe`。先跑 `tests/docker/up.sh` 與
//! `tests/ftp-docker/up.sh`，再
//! `cargo test -p fm-net --test preview_real -- --ignored --test-threads=1 --nocapture`。

mod client;

use std::path::Path;
use std::process::Command as Run;
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use client::*;
use fm_core::net::{Command, Decision, Event, Login, Protocol, RemotePath, Servers as _, Work};

fn lab(file: &str) -> String {
    let at = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::read_to_string(at.join(file)).expect("先跑 up.sh")
}

fn value(creds: &str, key: &str) -> String {
    creds
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap()
        .to_owned()
}

/// 在容器裡的家目錄放好測試檔（Big5 文字、700 KB、5 GB 的稀疏記錄檔），回家目錄。
fn files(container: &str, user: &str) -> String {
    let script = format!(
        "h=$(echo ~{user}); d=\"$h/preview\"; rm -rf \"$d\"; mkdir \"$d\"; cd \"$d\"; \
         printf '\\244\\244\\244\\345' > big5.txt; \
         head -c 716800 /dev/urandom > picture.jpg; \
         truncate -s 5G huge.log; chown -R {user}: \"$d\"; echo \"$d\"; sha256sum picture.jpg"
    );
    let out = Run::new("docker")
        .args(["exec", container, "sh", "-c", &script])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap()
        .to_owned()
}

fn preview(client: &mut Client, at: &str, limit: u64) -> (Vec<u8>, bool) {
    let id = client.id();
    client.servers.send(Command::Preview {
        id,
        site: client.site.id.clone(),
        path: RemotePath::parse(at).unwrap(),
        limit,
    });
    let mut got = Vec::new();
    loop {
        match client.next() {
            Event::PreviewData { id: i, data } if i == id => {
                got.extend(BASE64.decode(data).unwrap());
            }
            Event::Previewed { id: i, more } if i == id => return (got, more),
            Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
            _ => {}
        }
    }
}

fn check(client: &mut Client, folder: &str) {
    client.list(Some(folder)).unwrap();
    let asked = client.asked.len();
    // 換著讀幾輪：FTP 讀一半就丟掉那條線，下一次要自己重新接上。
    for round in 0..3 {
        let began = Instant::now();
        let text = preview(client, &format!("{folder}/big5.txt"), 256 * 1024);
        assert_eq!(text, (b"\xa4\xa4\xa4\xe5".to_vec(), false));
        let picture = preview(client, &format!("{folder}/picture.jpg"), 20 << 20);
        assert_eq!((picture.0.len(), picture.1), (716_800, false));
        let (head, more) = preview(client, &format!("{folder}/huge.log"), 256 * 1024);
        assert_eq!((head.len(), more), (256 * 1024, true));
        println!("第 {round} 輪：{:?}", began.elapsed());
    }
    assert_eq!(client.asked.len(), asked, "預覽不可以再問帳密或指紋");
    assert!(client.list(Some(folder)).is_ok());
}

#[test]
#[ignore = "需要容器"]
fn sftp() {
    fake_home();
    let creds = lab("fmnet-sftp/creds.env");
    let user = value(&creds, "FM_USER");
    let folder = files("fmnet-sshd", &user);
    for login in [
        Login::Password,
        Login::Key(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fmnet-sftp/keys/ed")),
    ] {
        let mut at = site("fmnet-test-preview", 43122, &user);
        at.login = login.clone();
        let mut client = Client::new(at);
        if login == Login::Password {
            client.secrets = vec![value(&creds, "FM_PASS")];
        }
        check(&mut client, &folder);
        // 大檔下載中也看得到預覽。
        let into = temp("preview-down");
        let item = client.target(&folder, "huge.log");
        let (id, _, clashes) = client.prepare(Work::Download {
            items: vec![item],
            into: into.clone(),
        });
        client.start(id, Decision::KeepBoth, clashes);
        let began = Instant::now();
        let text = preview(&mut client, &format!("{folder}/big5.txt"), 256 * 1024);
        assert_eq!(text.0.len(), 4);
        println!("下載中預覽：{:?}", began.elapsed());
        client.shut_down();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(into);
    }
}

#[test]
#[ignore = "需要容器"]
fn ftp_and_ftps() {
    fake_home();
    let creds = lab("fmlab/creds.env");
    let user = value(&creds, "FM_USER");
    for (container, protocol, port) in [
        ("fmnet-vsftpd", Protocol::Ftp, 42104),
        ("fmnet-vsftpd", Protocol::FtpsExplicit, 42101),
        ("fmnet-vsftpd", Protocol::FtpsImplicit, 42102),
        ("fmnet-proftpd", Protocol::FtpsExplicit, 42111),
    ] {
        println!("{container} {protocol:?}");
        let folder = files(container, &user);
        let mut at = site("fmnet-test-preview", port, &user);
        at.protocol = protocol;
        at.plain_accepted = protocol == Protocol::Ftp;
        let mut client = Client::new(at);
        client.secrets = vec![value(&creds, "FM_PASS")];
        check(&mut client, &folder);
        client.shut_down();
    }
}
