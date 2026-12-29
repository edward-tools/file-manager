//! 真的 Dropbear（沒有 sftp-server：先回 `SUCCESS`，馬上 `EOF`／`CLOSE`），透過 `fm-net.exe`。
//! 跑法見 `dropbear-docker/up.sh`。

mod client;

use std::path::Path;
use std::process::Command as Run;
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{Command, Protocol, Question, Servers, Site};

/// 別台開的那一組（見 `remote.sh`）：位址與帳密資料夾跟著 `FMNET_HOST`。
fn site(id: &str, port: u16, user: &str) -> Site {
    let mut site = client::site(id, port, user);
    if let Ok(host) = std::env::var("FMNET_HOST") {
        site.host = host;
    }
    site
}

fn creds() -> (String, String) {
    let second = std::env::var("FMNET_HOST").map_or(String::new(), |h| format!("-{h}"));
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/fmdropbear{second}/creds.env"));
    let text = std::fs::read_to_string(file).expect("先跑 tests/dropbear-docker/up.sh");
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key).and_then(|l| l.strip_prefix('=')))
            .unwrap()
            .to_owned()
    };
    (get("FM_USER"), get("FM_PASS"))
}

fn docker(args: &[&str]) {
    let out = Run::new("docker").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "要 Dropbear 容器"]
fn auto_ends_up_on_ftps_when_dropbear_has_no_sftp_server() {
    let _home = fake_home();
    let (user, password) = creds();
    // 容器裡真的沒有 sftp-server。
    docker(&[
        "exec",
        "fmnet-dropbear",
        "sh",
        "-c",
        "! find / -xdev -name 'sftp-server*' | grep -q .",
    ]);

    let mut client = Client::new({
        let mut site = site("fmnet-test-dropbear", 0, &user);
        site.protocol = Protocol::Auto;
        site
    });
    client.secrets = vec![password.clone(); 2];
    let started = Instant::now();
    client.list(None).unwrap();
    println!("自動：{:?}", started.elapsed());
    assert_eq!(
        (client.site.protocol, client.site.port),
        (Protocol::FtpsExplicit, 21)
    );
    assert!(
        matches!(
            client.asked.as_slice(),
            [
                Question::HostKey { .. },
                Question::Secrets { reason: None, .. },
                Question::Certificate { .. },
                Question::Secrets {
                    reason: Some(_),
                    ..
                },
            ]
        ),
        "{:?}",
        client.asked
    );
    // 之後直接連 FTPS。
    let asked = client.asked.len();
    client.servers.send(Command::Disconnect {
        site: client.site.id.clone(),
    });
    client.secrets = vec![password.clone()];
    client.list(None).unwrap();
    assert!(
        client.asked[asked..]
            .iter()
            .all(|q| matches!(q, Question::Secrets { .. }))
    );
    client.shut_down();

    // 手動 SFTP、或「自動」但有填埠：只說明。
    for protocol in [Protocol::Sftp, Protocol::Auto] {
        let mut site = site("fmnet-test-dropbear", 22, &user);
        site.protocol = protocol;
        let mut client = Client::new(site);
        client.secrets = vec![password.clone()];
        let started = Instant::now();
        let (_, message) = client.list(None).unwrap_err();
        println!("{protocol:?}：{:?} {message}", started.elapsed());
        assert!(message.contains("開了 SSH，但沒有開 SFTP"), "{message}");
        assert!(started.elapsed() < Duration::from_secs(30));
        client.shut_down();
    }
}
