//! 類型「自動」對真的 OpenSSH、vsftpd、ProFTPD，透過 `fm-net.exe`。
//! 要三組容器：`docker/up.sh`、`ftp-docker/up.sh`、`auto-docker/up.sh`。

mod client;

use std::path::Path;
use std::process::Command as Run;
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{Command, FailKind, Protocol, Question, Servers};
use fm_net::cred::{CredentialManager, Vault};

/// `(帳號, 密碼)`。
fn creds(folder: &str) -> (String, String) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(folder)
        .join("creds.env");
    let text = std::fs::read_to_string(file).expect("先起測試容器（見 auto-docker/up.sh）");
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key).and_then(|l| l.strip_prefix('=')))
            .unwrap()
            .to_owned()
    };
    (get("FM_USER"), get("FM_PASS"))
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

fn sshd(mode: &str) {
    docker(&["exec", "fmnet-auto", "sh", "/fmlab/sshd.sh", mode]);
}

fn ftp(mode: &str) {
    docker(&["exec", "fmnet-auto", "sh", "/fmlab/ftp.sh", mode]);
}

fn auto(id: &str, port: u16, user: &str, password: &str) -> Client {
    let mut site = site(id, port, user);
    site.protocol = Protocol::Auto;
    let mut client = Client::new(site);
    client.secrets = vec![password.to_owned(); 2];
    client
}

fn resolved(client: &Client) -> (Protocol, u16) {
    (client.site.protocol, client.site.port)
}

fn changes(client: &Client) -> usize {
    client
        .log
        .iter()
        .filter(|l| l.starts_with("SiteChanged"))
        .count()
}

fn disconnect(client: &Client) {
    client.servers.send(Command::Disconnect {
        site: client.site.id.clone(),
    });
}

fn connections(log: &str) -> usize {
    docker(&[
        "exec",
        "fmnet-sshd",
        "sh",
        "-c",
        &format!("grep -c 'Connection from' /var/log/fm/{log}.log || true"),
    ])
    .parse()
    .unwrap()
}

#[test]
#[ignore = "要測試容器"]
fn openssh_is_found_and_not_probed_again() {
    let _home = fake_home();
    let (user, password) = creds("fmnet-sftp");
    let before = connections("main");
    let mut client = auto("fmnet-test-auto-ssh", 43122, &user, &password);
    client.list(None).unwrap();
    assert_eq!(resolved(&client), (Protocol::Sftp, 43122));
    assert!(client.site.trusted.is_some());
    std::thread::sleep(Duration::from_millis(500));
    let first = connections("main") - before;

    let seen = changes(&client);
    disconnect(&client);
    client.list(None).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let second = connections("main") - before - first;
    println!("第一次 {first} 條連線、重連 {second} 條");
    // 第一次：判斷、看指紋、登入。之後只剩登入那一條。
    assert_eq!((first, second), (3, 1));
    assert_eq!(changes(&client), seen);
    client.shut_down();
}

#[test]
#[ignore = "要測試容器"]
fn ftp_servers_are_found_with_a_filled_port() {
    let _home = fake_home();
    let (user, password) = creds("fmlab");
    for (port, protocol) in [
        (42101, Protocol::FtpsExplicit),
        (42102, Protocol::FtpsImplicit),
        (42104, Protocol::Ftp),
        (42111, Protocol::FtpsExplicit),
        (42112, Protocol::FtpsImplicit),
    ] {
        let started = Instant::now();
        let mut client = auto("fmnet-test-auto-ftp", port, &user, &password);
        client.list(None).unwrap();
        let first = started.elapsed();
        assert_eq!(resolved(&client), (protocol, port));
        let asked_plain = client
            .asked
            .iter()
            .any(|q| matches!(q, Question::PlainOnly { .. }));
        assert_eq!(asked_plain, protocol == Protocol::Ftp, "{port}");
        assert_eq!(client.site.plain_accepted, protocol == Protocol::Ftp);

        let (seen, asked) = (changes(&client), client.asked.len());
        disconnect(&client);
        let started = Instant::now();
        client.secrets = vec![password.clone()];
        client.list(None).unwrap();
        let second = started.elapsed();
        println!("{port} {protocol:?}：第一次 {first:?}、重連 {second:?}");
        assert_eq!(changes(&client), seen, "{port}");
        assert!(
            !client.asked[asked..]
                .iter()
                .any(|q| !matches!(q, Question::Secrets { .. })),
            "{port}"
        );
        // 隱含式放在別的埠：判斷要等 10 秒，重連不用。
        assert!(second < Duration::from_secs(5), "{port} {second:?}");
        client.shut_down();
    }
}

#[test]
#[ignore = "要測試容器"]
fn blank_port_prefers_sftp_and_falls_back_to_ftps_without_it() {
    let _home = fake_home();
    let (user, password) = creds("fmauto");

    sshd("on");
    let mut client = auto("fmnet-test-auto", 0, &user, &password);
    client.list(None).unwrap();
    assert_eq!(resolved(&client), (Protocol::Sftp, 22));
    client.shut_down();

    sshd("off");
    let mut client = auto("fmnet-test-auto", 0, &user, &password);
    client.list(None).unwrap();
    assert_eq!(resolved(&client), (Protocol::FtpsExplicit, 21));
    // SSH 指紋、SSH 密碼、FTPS 憑證、FTPS 密碼（附原因）。
    match client.asked.as_slice() {
        [
            Question::HostKey { .. },
            Question::Secrets { reason: None, .. },
            Question::Certificate { .. },
            Question::Secrets {
                reason: Some(reason),
                ..
            },
        ] => assert_eq!(reason, "這台沒有開 SFTP，改用 FTPS"),
        other => panic!("{other:?}"),
    }
    let trusted = client.site.trusted.clone().unwrap();
    assert!(
        trusted.contains(':') && trusted.len() > 80,
        "是憑證指紋：{trusted}"
    );
    client.shut_down();

    // 有填埠、或手動選 SFTP：只說明，不改類型。
    for protocol in [Protocol::Auto, Protocol::Sftp] {
        let mut site = site("fmnet-test-auto", 22, &user);
        site.protocol = protocol;
        let mut client = Client::new(site);
        client.secrets = vec![password.clone()];
        let (_, message) = client.list(None).unwrap_err();
        assert!(message.contains("開了 SSH，但沒有開 SFTP"), "{message}");
        assert!(message.contains("FTPS"), "{message}");
        assert_eq!(resolved(&client), (Protocol::Sftp, 22));
        client.shut_down();
    }
    sshd("on");
}

#[test]
#[ignore = "要測試容器"]
fn without_sftp_and_without_tls_it_still_asks_first() {
    let _home = fake_home();
    let (user, password) = creds("fmauto");
    sshd("off");
    ftp("plain");

    let mut client = auto("fmnet-test-auto", 0, &user, &password);
    client.refuse_plain = true;
    let (kind, _) = client.list(None).unwrap_err();
    assert_eq!(kind, FailKind::Cancelled);
    // 沒答應：回到「自動」，SSH 那邊認出的東西不留。
    assert_eq!(resolved(&client), (Protocol::Auto, 0));
    assert_eq!(client.site.trusted, None);
    assert!(!client.site.plain_accepted);
    assert!(matches!(
        client.asked.last(),
        Some(Question::PlainOnly { port: 21 })
    ));
    client.shut_down();

    let mut client = auto("fmnet-test-auto", 0, &user, &password);
    client.list(None).unwrap();
    assert_eq!(resolved(&client), (Protocol::Ftp, 21));
    assert!(client.site.plain_accepted);
    assert!(matches!(
        client.asked.as_slice(),
        [
            Question::HostKey { .. },
            Question::Secrets { .. },
            Question::PlainOnly { .. },
            Question::Secrets {
                reason: Some(_),
                ..
            },
        ]
    ));
    client.shut_down();
    ftp("tls");
    sshd("on");
}

#[test]
#[ignore = "要測試容器"]
fn a_remembered_password_works_after_a_restart() {
    let _home = fake_home();
    let (user, password) = creds("fmauto");
    let id = "fmnet-test-auto-remember";
    let _ = CredentialManager.delete(id);
    sshd("on");
    let mut client = auto(id, 0, &user, &password);
    client.remember = true;
    client.list(None).unwrap();
    client.shut_down();
    let mut saved = client.site.clone();
    saved.remember = true;
    assert_eq!((saved.protocol, saved.port), (Protocol::Sftp, 22));

    let mut again = Client::new(saved);
    let listed = again.list(None);
    let asked = again.asked.clone();
    again.shut_down();
    CredentialManager.delete(id).unwrap();
    listed.unwrap();
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(changes(&again), 0);
}
