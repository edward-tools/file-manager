//! 對真的 vsftpd／ProFTPD（容器）。先跑 `bash crates/fm-net/tests/ftp-docker/up.sh`，再
//! `cargo test -p fm-net --test ftp_servers -- --ignored --test-threads=1`。
//! 帳密在 `target/fmlab/creds.env`（每次新建，不進 git）。

mod ftp_common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fm_core::net::{FailKind, NameEncoding, Protocol, Question, RemoteKind, Site, TlsVersion};
use fm_net::session::{Link, Session};
use ftp_common::*;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// 測試伺服器在哪：沒設 `FMNET_HOST` 就是本機這一組（見 `remote.sh`）。
fn host() -> String {
    std::env::var("FMNET_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

/// 別台的那一組，帳密、金鑰依位址放在另一個資料夾。
fn lab(name: &str) -> PathBuf {
    let second = std::env::var("FMNET_HOST").map_or(String::new(), |h| format!("-{h}"));
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/{name}{second}"))
}

struct Creds {
    user: String,
    password: String,
}

fn creds() -> Creds {
    let file = lab("fmlab").join("creds.env");
    let text = std::fs::read_to_string(file).expect("先跑 tests/ftp-docker/up.sh");
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap()
            .to_owned()
    };
    Creds {
        user: value("FM_USER"),
        password: value("FM_PASS"),
    }
}

/// 在容器裡跑一段 sh，回標準輸出。
fn inside(container: &str, script: &str) -> String {
    let output = Command::new("docker")
        .args(["exec", container, "sh", "-c", script])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn home(container: &str) -> String {
    inside(container, &format!("echo ~{}", creds().user))
        .trim()
        .to_owned()
}

/// 清掉上次的，回一個空資料夾（遠端路徑）。
fn workspace(container: &str, name: &str) -> String {
    let folder = format!("{}/{name}", home(container));
    let user = creds().user;
    inside(
        container,
        &format!("rm -rf '{folder}'; mkdir '{folder}'; chown {user}: '{folder}'"),
    );
    folder
}

async fn open(site: Site) -> (Arc<dyn Link>, Box<dyn Session>, Arc<Screen>) {
    let screen = screen(&creds().password);
    let link = connect(site, &screen).await.unwrap();
    let session = link.open().await.unwrap();
    (link, session, screen)
}

fn server(protocol: Protocol, port: u16) -> Site {
    Site {
        host: host(),
        ..site(protocol, port, &creds().user)
    }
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

fn hash(bytes: &[u8]) -> String {
    format!("{:x?}", Sha256::digest(bytes).as_slice())
}

async fn upload(
    session: &mut Box<dyn Session>,
    remote: &str,
    bytes: &[u8],
    offset: u64,
) -> fm_net::session::Result<()> {
    let mut writer = session.writer(&path(remote), offset).await?;
    for chunk in bytes[offset as usize..].chunks(64 * 1024) {
        writer.write(chunk).await?;
    }
    writer.finish().await
}

/// 從 `offset` 讀到底，接在 `into` 後面。中途出錯時已經讀到的留著。
async fn download(
    session: &mut Box<dyn Session>,
    remote: &str,
    offset: u64,
    into: &mut Vec<u8>,
) -> fm_net::session::Result<()> {
    let mut reader = session.reader(&path(remote), offset).await?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        into.extend_from_slice(&buffer[..n]);
    }
    reader.finish().await
}

/// 20 個上傳、20 個下載，同一條控制連線，全部核對 SHA-256。
async fn twenty(container: &str, site: Site, folder: &str) -> (Box<dyn Session>, Arc<Screen>) {
    let folder = workspace(container, folder);
    let (_link, mut session, screen) = open(site).await;
    let sizes = |i: u64| [0, 1, 4096, 300_000, 2_500_000][(i % 5) as usize];
    for i in 0..20 {
        upload(
            &mut session,
            &format!("{folder}/{i}"),
            &data(i, sizes(i)),
            0,
        )
        .await
        .unwrap_or_else(|e| panic!("上傳 {i}：{}", e.message));
    }
    let sums = inside(container, &format!("cd '{folder}' && sha256sum *"));
    for i in 0..20 {
        let expected = data(i, sizes(i));
        let line = sums
            .lines()
            .find(|l| l.ends_with(&format!("  {i}")))
            .unwrap();
        let text: String = Sha256::digest(&expected)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(line.starts_with(&text), "上傳 {i} 內容不同");
        let mut got = Vec::new();
        download(&mut session, &format!("{folder}/{i}"), 0, &mut got)
            .await
            .unwrap_or_else(|e| panic!("下載 {i}：{}", e.message));
        assert_eq!(hash(&got), hash(&expected), "下載 {i}");
    }
    assert_eq!(entries(&mut session, &path(&folder)).await.len(), 20);
    (session, screen)
}

#[tokio::test]
#[ignore = "需要容器"]
async fn vsftpd_requiring_reuse_keeps_tls13() {
    for (protocol, port) in [
        (Protocol::FtpsExplicit, 42101),
        (Protocol::FtpsImplicit, 42102),
    ] {
        let (_, screen) = twenty("fmnet-vsftpd", server(protocol, port), "twenty").await;
        // 自簽憑證：問一次、接受後釘住
        let asked = screen.asked.lock().unwrap().clone();
        assert!(matches!(asked[0], Question::Certificate { .. }));
        let changed = screen.changed.lock().unwrap().clone();
        assert!(changed.iter().all(|s| s.tls == TlsVersion::Auto));
        assert!(
            changed[0]
                .trusted
                .as_deref()
                .unwrap()
                .starts_with("SHA256:")
        );
    }
}

#[tokio::test]
#[ignore = "需要容器"]
async fn proftpd_falls_back_to_tls12_and_says_so() {
    for (protocol, port) in [
        (Protocol::FtpsExplicit, 42111),
        (Protocol::FtpsImplicit, 42112),
    ] {
        let (_, screen) = twenty("fmnet-proftpd", server(protocol, port), "twenty").await;
        let changed = screen.changed.lock().unwrap().clone();
        assert_eq!(changed.last().unwrap().tls, TlsVersion::Only12);
        assert_eq!(
            changed
                .iter()
                .filter(|s| s.tls == TlsVersion::Only12)
                .count(),
            1
        );
        // 記住之後直接用 1.2，不再回報
        let remembered = changed.last().unwrap().clone();
        let (_, _session, screen) = open(remembered).await;
        assert!(screen.asked.lock().unwrap().len() == 1);
        assert!(screen.changed.lock().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "需要容器"]
async fn plain_ftp_and_the_private_address_in_pasv() {
    twenty("fmnet-vsftpd", server(Protocol::Ftp, 42104), "plain").await;
}

#[tokio::test]
#[ignore = "需要容器"]
async fn two_at_once() {
    for (container, protocol, port) in [
        ("fmnet-vsftpd", Protocol::FtpsExplicit, 42101),
        ("fmnet-proftpd", Protocol::FtpsExplicit, 42111),
    ] {
        let folder = workspace(container, "two");
        let (link, mut first, _) = open(server(protocol, port)).await;
        let mut second = link.open().await.unwrap();
        let (a, b) = (data(1, 8 << 20), data(2, 8 << 20));
        let (name_a, name_b) = (format!("{folder}/a"), format!("{folder}/b"));
        let (x, y) = tokio::join!(
            upload(&mut first, &name_a, &a, 0),
            upload(&mut second, &name_b, &b, 0)
        );
        x.unwrap();
        y.unwrap();
        let (mut got_a, mut got_b) = (Vec::new(), Vec::new());
        let (x, y) = tokio::join!(
            download(&mut first, &name_b, 0, &mut got_b),
            download(&mut second, &name_a, 0, &mut got_a)
        );
        x.unwrap();
        y.unwrap();
        assert_eq!((hash(&got_a), hash(&got_b)), (hash(&a), hash(&b)));
        link.close().await;
    }
}

#[tokio::test]
#[ignore = "需要容器"]
async fn too_many_connections() {
    let (link, _first, _) = open(server(Protocol::Ftp, 42105)).await;
    let _second = link.open().await.unwrap();
    let error = link.open().await.err().unwrap();
    assert_eq!((error.kind, error.lost), (FailKind::Other, false));
    assert!(error.message.contains("同時連線太多"), "{}", error.message);
}

#[tokio::test]
#[ignore = "需要容器"]
async fn a_changed_certificate_sends_no_credentials() {
    // 先拿到 a 的指紋，再拿它去連用 b 的那一台
    let (_, _, screen) = open(server(Protocol::FtpsExplicit, 42101)).await;
    let pin = screen.changed.lock().unwrap()[0].trusted.clone();
    let mut other = server(Protocol::FtpsExplicit, 42103);
    other.trusted = pin;
    inside("fmnet-vsftpd", ": > /var/log/fm/vsftpd-other.log");
    let screen = ftp_common::screen(&creds().password);
    let error = connect(other, &screen).await.err().unwrap();
    assert_eq!(error.kind, FailKind::IdentityChanged, "{}", error.message);
    assert!(screen.asked.lock().unwrap().is_empty());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let log = inside("fmnet-vsftpd", "cat /var/log/fm/vsftpd-other.log");
    assert!(log.contains("CONNECT"), "{log}");
    assert!(!log.contains("USER") && !log.contains("PASS"), "{log}");
}

/// 檔案操作與名稱；`MLSD`（ProFTPD）與 `LIST`（vsftpd）兩條路都走。
async fn operations(container: &str, site: Site) {
    let folder = workspace(container, "ops");
    let user = creds().user;
    inside(
        container,
        &format!(
            "cd '{folder}' && printf abc > ' lead' && printf abcd > 'trail ' && printf x > .hidden \
             && printf x > 中文檔名.txt && ln -s ' lead' link && mkdir sub && ln -s sub dirlink && chown -R -h {user}: ."
        ),
    );
    let (_link, mut session, _) = open(site).await;
    assert_eq!(session.home().await.unwrap().as_str(), home(container));
    let mut all = entries(&mut session, &path(&folder)).await;
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<_> = all.iter().map(|e| (e.name.as_str(), e.kind)).collect();
    use RemoteKind::{File, Folder, Link as Shortcut};
    assert_eq!(
        seen,
        [
            (" lead", File),
            (".hidden", File),
            ("dirlink", Shortcut),
            ("link", Shortcut),
            ("sub", Folder),
            ("trail ", File),
            ("中文檔名.txt", File),
        ]
    );
    assert!(all.iter().all(|e| e.path.is_some()));

    let at = |name: &str| path(&format!("{folder}/{name}"));
    let stat = session.stat(&at("trail ")).await.unwrap().unwrap();
    assert_eq!((stat.kind, stat.size), (File, Some(4)));
    assert!(stat.modified.is_some());
    let stat = session.stat(&at("link")).await.unwrap().unwrap();
    assert_eq!(stat.kind, Shortcut);
    let stat = session.stat(&at("dirlink")).await.unwrap().unwrap();
    assert_eq!(stat.kind, Shortcut);
    let stat = session.stat(&at("sub")).await.unwrap().unwrap();
    assert_eq!(stat.kind, Folder);
    assert!(session.stat(&at("missing")).await.unwrap().is_none());

    session.make_folder(&at("新資料夾 a")).await.unwrap();
    session
        .rename(&at(" lead"), &at("新資料夾 a/ 改名 "))
        .await
        .unwrap();
    assert!(session.remove_folder(&at("新資料夾 a")).await.is_err());
    session.remove_file(&at("新資料夾 a/ 改名 ")).await.unwrap();
    session.remove_folder(&at("新資料夾 a")).await.unwrap();
    session.remove_file(&at("link")).await.unwrap();
    assert!(session.stat(&at("新資料夾 a")).await.unwrap().is_none());
    let error = session.remove_file(&at("missing")).await.err().unwrap();
    assert!(!error.lost, "{}", error.message);
    let error = session.reader(&at("missing"), 0).await.err().unwrap();
    assert!(!error.lost, "{}", error.message);
    // 上面的錯誤之後這條線還能用
    assert!(session.stat(&at("sub")).await.unwrap().is_some());
}

#[tokio::test]
#[ignore = "需要容器"]
async fn operations_over_list() {
    operations("fmnet-vsftpd", server(Protocol::FtpsExplicit, 42101)).await;
}

#[tokio::test]
#[ignore = "需要容器"]
async fn operations_over_mlsd_and_times() {
    operations("fmnet-proftpd", server(Protocol::FtpsExplicit, 42111)).await;
    let folder = workspace("fmnet-proftpd", "times");
    let (_link, mut session, _) = open(server(Protocol::FtpsExplicit, 42111)).await;
    let file = format!("{folder}/t");
    upload(&mut session, &file, b"123", 0).await.unwrap();
    session
        .set_modified(&path(&file), 1_700_000_000)
        .await
        .unwrap();
    let stat = session.stat(&path(&file)).await.unwrap().unwrap();
    assert_eq!(stat.modified, Some(1_700_000_000));
    let listed = entries(&mut session, &path(&folder)).await;
    assert_eq!(listed[0].modified, Some(1_700_000_000));
    assert!(!listed[0].approximate_time);
}

#[tokio::test]
#[ignore = "需要容器"]
async fn big5_and_gbk_names() {
    // 「中文」在 Big5 是 A4 A4 A4 E5，在 GBK 是 D6 D0 CE C4
    for (encoding, octal) in [
        (NameEncoding::Big5, r"\244\244\244\345"),
        (NameEncoding::Gbk, r"\326\320\316\304"),
    ] {
        let folder = workspace("fmnet-vsftpd", "legacy");
        let user = creds().user;
        inside(
            "fmnet-vsftpd",
            &format!(
                "cd '{folder}' && printf hello > \"$(printf '{octal}')\" \
                 && printf x > \"$(printf 'bad\\377')\" && chown {user}: *"
            ),
        );
        let mut site = server(Protocol::Ftp, 42104);
        site.encoding = encoding;
        let (_link, mut session, _) = open(site).await;
        let all = entries(&mut session, &path(&folder)).await;
        let good = all.iter().find(|e| e.name == "中文").unwrap();
        assert!(good.path.is_some());
        // 解不回原樣的名稱只能看
        let bad = all.iter().find(|e| e.name.starts_with("bad")).unwrap();
        assert!(bad.path.is_none(), "{}", bad.name);

        let renamed = format!("{folder}/中文2");
        session
            .rename(good.path.as_ref().unwrap(), &path(&renamed))
            .await
            .unwrap();
        let mut got = Vec::new();
        download(&mut session, &renamed, 0, &mut got).await.unwrap();
        assert_eq!(got, b"hello");
        let listed = inside(
            "fmnet-vsftpd",
            &format!("cd '{folder}' && ls | od -An -to1"),
        );
        let flat = listed.split_whitespace().collect::<Vec<_>>().join("\\");
        assert!(flat.contains(&format!("{}\\062", &octal[1..])), "{flat}");
        let error = session
            .make_folder(&path(&format!("{folder}/😀")))
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, FailKind::Unsupported);
    }
}

/// 把一段被動埠接到容器（4224x → 4324x），中間可以限速、切斷。
struct Relay {
    /// 每個方向每秒幾個位元組；0 是不限。
    rate: AtomicU64,
    /// 再通過這麼多位元組就切斷；0 是不切。
    budget: AtomicUsize,
}

async fn relay(ports: std::ops::RangeInclusive<u16>) -> Arc<Relay> {
    let relay = Arc::new(Relay {
        rate: AtomicU64::new(0),
        budget: AtomicUsize::new(0),
    });
    for port in ports {
        let listener = TcpListener::bind((host().as_str(), port)).await.unwrap();
        let relay = relay.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let relay = relay.clone();
                tokio::spawn(async move {
                    let Ok(server) = TcpStream::connect((host().as_str(), port + 1000)).await
                    else {
                        return;
                    };
                    let (mut cr, mut cw) = client.into_split();
                    let (mut sr, mut sw) = server.into_split();
                    let cut = tokio::sync::Notify::new();
                    let pipes = async {
                        tokio::join!(
                            pump(&mut cr, &mut sw, &relay, &cut),
                            pump(&mut sr, &mut cw, &relay, &cut)
                        )
                    };
                    // 切斷＝兩邊的連線一起丟掉
                    tokio::select! {
                        _ = pipes => {}
                        () = cut.notified() => {}
                    }
                });
            }
        });
    }
    relay
}

async fn pump(
    from: &mut tokio::net::tcp::OwnedReadHalf,
    to: &mut tokio::net::tcp::OwnedWriteHalf,
    relay: &Relay,
    cut: &tokio::sync::Notify,
) {
    let mut buffer = vec![0; 8 * 1024];
    while let Ok(n) = from.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        let left = relay.budget.load(Ordering::SeqCst);
        if left > 0 {
            if left <= n {
                relay.budget.store(0, Ordering::SeqCst);
                cut.notify_one();
                return;
            }
            relay.budget.fetch_sub(n, Ordering::SeqCst);
        }
        if to.write_all(&buffer[..n]).await.is_err() {
            break;
        }
        let rate = relay.rate.load(Ordering::SeqCst);
        if rate > 0 {
            tokio::time::sleep(Duration::from_secs_f64(n as f64 / rate as f64)).await;
        }
    }
    let _ = to.shutdown().await;
}

/// 上傳、下載各切斷一次，接著傳完，核對 SHA-256。
async fn cut_and_resume(site: Site, ports: std::ops::RangeInclusive<u16>) {
    let folder = workspace("fmnet-vsftpd", "resume");
    let relay = relay(ports).await;
    let (link, mut session, _) = open(site).await;
    let remote = format!("{folder}/big");
    let bytes = data(7, 12 << 20);

    relay.budget.store(5 << 20, Ordering::SeqCst);
    let error = upload(&mut session, &remote, &bytes, 0)
        .await
        .err()
        .unwrap();
    assert!(error.lost, "{}", error.message);
    // 斷過的線丟掉，重開一條
    drop(session);
    let mut session = link.open().await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let size = session
        .stat(&path(&remote))
        .await
        .unwrap()
        .unwrap()
        .size
        .unwrap();
    assert!(size > 0 && size < bytes.len() as u64, "{size}");
    // 起點不對要拒絕
    assert!(session.writer(&path(&remote), size + 1).await.is_err());
    upload(&mut session, &remote, &bytes, size).await.unwrap();

    // 下載用四倍大的檔：切斷時伺服器不可能已經整個交給中間的緩衝、回報傳完了。
    inside(
        "fmnet-vsftpd",
        &format!(
            "cd '{folder}' && cat big big big big > four && mv four big && chown {}: big",
            creds().user
        ),
    );
    let bytes = bytes.repeat(4);
    relay.budget.store(5 << 20, Ordering::SeqCst);
    let mut got = Vec::new();
    let result = download(&mut session, &remote, 0, &mut got).await;
    let error = result.expect_err("切斷的下載不能當成功");
    assert!(error.lost, "{}", error.message);
    assert!(!got.is_empty() && got.len() < bytes.len(), "{}", got.len());
    drop(session);
    let mut session = link.open().await.unwrap();
    let offset = got.len() as u64;
    download(&mut session, &remote, offset, &mut got)
        .await
        .unwrap();
    assert_eq!(hash(&got), hash(&bytes));
}

#[tokio::test]
#[ignore = "需要容器"]
async fn cut_and_resume_encrypted() {
    cut_and_resume(server(Protocol::FtpsExplicit, 42106), 42240..=42244).await;
}

#[tokio::test]
#[ignore = "需要容器"]
async fn cut_and_resume_plain() {
    cut_and_resume(server(Protocol::Ftp, 42108), 42245..=42249).await;
}

#[tokio::test]
#[ignore = "需要容器"]
async fn a_slow_line_is_not_mistaken_for_a_dead_one() {
    let folder = workspace("fmnet-vsftpd", "slow");
    let relay = relay(42240..=42244).await;
    let (_link, mut session, _) = open(server(Protocol::FtpsExplicit, 42106)).await;
    relay.rate.store(100 * 1024, Ordering::SeqCst);
    let remote = format!("{folder}/slow");
    let bytes = data(9, 3 << 20);
    let started = Instant::now();
    upload(&mut session, &remote, &bytes, 0).await.unwrap();
    let up = started.elapsed();
    let mut got = Vec::new();
    download(&mut session, &remote, 0, &mut got).await.unwrap();
    assert_eq!(hash(&got), hash(&bytes));
    let down = started.elapsed() - up;
    println!("慢線路 3 MB：上傳 {up:?}、下載 {down:?}");
    assert!(down > Duration::from_secs(20), "{down:?}");
}

/// 持續每秒 5 KB：上傳（跟引擎一樣一次交 256 KiB）與下載都不可以被判成斷線。
async fn five_kb(site: Site, ports: std::ops::RangeInclusive<u16>, name: &str) {
    let folder = workspace("fmnet-vsftpd", name);
    let relay = relay(ports).await;
    let (_link, mut session, _) = open(site).await;
    relay.rate.store(5 * 1024, Ordering::SeqCst);
    let remote = format!("{folder}/slow");
    // 1.25 MB 約 250 秒，超過所有單一逾時（60、120、180 秒）。
    let bytes = data(11, 1_250_000);
    let started = Instant::now();
    let mut writer = session.writer(&path(&remote), 0).await.unwrap();
    for chunk in bytes.chunks(256 * 1024) {
        writer
            .write(chunk)
            .await
            .unwrap_or_else(|e| panic!("上傳 {:?}：{}", started.elapsed(), e.message));
    }
    writer
        .finish()
        .await
        .unwrap_or_else(|e| panic!("收尾 {:?}：{}", started.elapsed(), e.message));
    let up = started.elapsed();
    let mut got = Vec::new();
    download(&mut session, &remote, 0, &mut got)
        .await
        .unwrap_or_else(|e| panic!("下載 {:?}：{}", started.elapsed(), e.message));
    assert_eq!(hash(&got), hash(&bytes));
    println!("{name}：上傳 {up:?}、下載 {:?}", started.elapsed() - up);
}

#[tokio::test]
#[ignore = "需要容器，約 9 分鐘"]
async fn five_kilobytes_per_second_over_ftps() {
    five_kb(
        server(Protocol::FtpsExplicit, 42106),
        42240..=42244,
        "fivetls",
    )
    .await;
}

#[tokio::test]
#[ignore = "需要容器，約 9 分鐘"]
async fn five_kilobytes_per_second_over_ftp() {
    five_kb(server(Protocol::Ftp, 42108), 42245..=42249, "fiveraw").await;
}
