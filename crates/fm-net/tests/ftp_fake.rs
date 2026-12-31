//! 對行程內的假 FTP 伺服器：拒絕加密、憑證、明文、`PASV` 回別的位址等真伺服器不好重現的情況。

mod fake_ssh;
mod ftp_common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fm_core::net::{
    Answer, Command, Decision, Event, FailKind, ItemState, Protocol, Question, RemoteKind,
    RemotePath, RemoteTarget, Secret, Site, Work, ai_text,
};
use fm_net::connect::Network;
use fm_net::detect::Ports;
use fm_net::engine::{Engine, Parts};
use fm_net::local::WindowsBin;
use ftp_common::*;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;

const PASSWORD: &str = "fake-password";

#[derive(Clone, Default)]
struct Script {
    greeting: Option<&'static str>,
    /// 這個指令開頭的一律回 534。
    refuse: Option<&'static str>,
    implicit: bool,
    listing: &'static str,
    /// 清單不列、但 `SIZE` 問得到的檔名。
    hidden: Option<&'static str>,
    /// `AUTH` 的怪回應：空字串是直接斷線，`-` 是一直不回。
    auth: Option<&'static str>,
    /// 資料連線換一張憑證。
    other_data_certificate: bool,
    /// 可以上傳（清單換成上傳過的檔）但不准改名與刪除。
    store: Option<Store>,
    /// 接下來這麼多次 `PASV` 回 425（被動埠暫時用不了）。
    busy: Arc<AtomicUsize>,
    /// 一模一樣的這一行指令回什麼。
    answers: Vec<(&'static str, &'static str)>,
}

/// 上傳到假伺服器的檔。
#[derive(Clone, Default)]
struct Store {
    files: Arc<Mutex<std::collections::BTreeMap<String, usize>>>,
    /// 下一個檔收到這麼多就把資料與控制連線都切掉。
    cut: Arc<Mutex<Option<usize>>>,
    /// `RNFR` 回什麼。
    rename: &'static str,
    /// 檔名不分大小寫（像 IIS）。
    folds: bool,
    /// `SIZE` 找不到只回籠統的 550（像 vsftpd）。
    vague: bool,
    /// 收完一個檔之後，查詢（`LIST`、`MLST`、`SIZE`）一律 550。
    no_looking: bool,
    looked_away: Arc<std::sync::atomic::AtomicBool>,
    /// 存下來的大小少一個位元組。
    short: bool,
    /// 支援 `MLST`（清單是空的）。
    mlst: bool,
    /// 收下就拿走（投遞資料夾）：回覆寫入完成，之後清單與 `SIZE` 都看不到。
    takes: bool,
    /// `SIZE`、`CWD` 一律籠統的 550：問不出名稱在不在。
    silent: bool,
    folders: Arc<Mutex<std::collections::BTreeSet<String>>>,
    /// `RNFR` 指到的名稱。
    from: Arc<Mutex<Option<String>>>,
    /// `RNFR` 之後就算沒登入了。
    logs_out: bool,
    /// `DELE` 一直不回。
    mute_delete: bool,
    /// 指向不存在處的捷徑：清單看得到、`SIZE` 問不到、`DELE` 刪得掉。
    links: Arc<Mutex<std::collections::BTreeSet<String>>>,
}

impl Store {
    /// 伺服器認定 `name` 是哪一個檔。
    fn key(&self, name: &str) -> Option<String> {
        let files = self.files.lock().unwrap();
        files
            .keys()
            .find(|k| *k == name || (self.folds && k.eq_ignore_ascii_case(name)))
            .cloned()
    }

    fn folder(&self, name: &str) -> bool {
        let folders = self.folders.lock().unwrap();
        folders
            .iter()
            .any(|k| k == name || (self.folds && k.eq_ignore_ascii_case(name)))
    }
}

struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
    fingerprint: String,
}

impl Fake {
    fn saw(&self, command: &str) -> bool {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with(command))
    }

    fn connections(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l == "(connect)")
            .count()
    }
}

trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}

async fn start(script: Script) -> Fake {
    let key = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let der = key.cert.der().clone();
    let fingerprint = {
        use sha2::Digest;
        let hex: Vec<String> = sha2::Sha256::digest(&der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        format!("SHA256:{}", hex.join(":"))
    };
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![der],
        rustls::pki_types::PrivateKeyDer::Pkcs8(key.signing_key.serialize_der().into()),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let data_acceptor = if script.other_data_certificate {
        other_acceptor()
    } else {
        acceptor.clone()
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            log.lock().unwrap().push("(connect)".into());
            let tls = (acceptor.clone(), data_acceptor.clone());
            tokio::spawn(serve(stream, script.clone(), tls, log.clone()));
        }
    });
    Fake {
        port,
        seen,
        fingerprint,
    }
}

fn other_acceptor() -> TlsAcceptor {
    let key = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![key.cert.der().clone()],
        rustls::pki_types::PrivateKeyDer::Pkcs8(key.signing_key.serialize_der().into()),
    )
    .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

async fn serve(
    stream: TcpStream,
    script: Script,
    (acceptor, data_acceptor): (TlsAcceptor, TlsAcceptor),
    seen: Arc<Mutex<Vec<String>>>,
) {
    let mut control: Box<dyn Duplex> = Box::new(stream);
    if script.implicit {
        let Ok(tls) = acceptor.accept(control).await else {
            return;
        };
        control = Box::new(tls);
    }
    let mut control = BufReader::new(control);
    let greeting = script.greeting.unwrap_or("220 hi");
    let _ = control
        .write_all(format!("{greeting}\r\n").as_bytes())
        .await;
    let mut protected = script.implicit;
    let mut data: Option<TcpListener> = None;
    let mut logged_out = false;
    loop {
        let mut line = String::new();
        if !matches!(control.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let line = line.trim_end().to_owned();
        seen.lock().unwrap().push(line.clone());
        let word = line.split(' ').next().unwrap_or_default();
        if word == "AUTH"
            && let Some(odd) = script.auth
        {
            match odd {
                "" => return,
                "-" => std::future::pending().await,
                _ => {
                    let _ = control.write_all(format!("{odd}\r\n").as_bytes()).await;
                    continue;
                }
            }
        }
        let answer = script.answers.iter().find(|(asked, _)| line == *asked);
        let reply =
            if script.refuse.is_some_and(|r| line.starts_with(r)) {
                "534 no".to_owned()
            } else if let Some((_, reply)) = answer {
                (*reply).to_owned()
            } else {
                match word {
                    "AUTH" => {
                        let _ = control.write_all(b"234 go\r\n").await;
                        let Ok(tls) = acceptor.accept(control.into_inner()).await else {
                            return;
                        };
                        control = BufReader::new(Box::new(tls));
                        continue;
                    }
                    "PBSZ" => "200 ok".to_owned(),
                    "PROT" => {
                        protected = true;
                        "200 ok".to_owned()
                    }
                    "USER" => "331 password".to_owned(),
                    "PASS" if line == format!("PASS {PASSWORD}") => "230 in".to_owned(),
                    "PASS" => "530 Login incorrect.".to_owned(),
                    "TYPE" | "NOOP" => "200 ok".to_owned(),
                    "PWD" if logged_out => "530 Please login with USER and PASS.".to_owned(),
                    "PWD" => "257 \"/home\"".to_owned(),
                    "STOR" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default().to_owned();
                        let name = store.key(&name).unwrap_or(name);
                        let Some(listener) = data.take() else { return };
                        let _ = control.write_all(b"150 go\r\n").await;
                        let Ok((stream, _)) = listener.accept().await else {
                            return;
                        };
                        let mut stream: Box<dyn Duplex> = Box::new(stream);
                        if protected {
                            let Ok(tls) = acceptor.accept(stream).await else {
                                return;
                            };
                            stream = Box::new(tls);
                        }
                        let cut = store.cut.lock().unwrap().take();
                        let mut buffer = vec![0; 8192];
                        let mut size = 0;
                        while let Ok(n) = stream.read(&mut buffer).await {
                            if n == 0 {
                                break;
                            }
                            size += n;
                            if cut.is_some_and(|cut| size >= cut) {
                                store.files.lock().unwrap().insert(name, size);
                                return;
                            }
                        }
                        if !store.takes {
                            let size = size - usize::from(store.short);
                            store.files.lock().unwrap().insert(name, size);
                        }
                        store.looked_away.store(store.no_looking, Ordering::SeqCst);
                        "226 done".to_owned()
                    }
                    "LIST" | "MLST" | "SIZE"
                        if script
                            .store
                            .as_ref()
                            .is_some_and(|s| s.looked_away.load(Ordering::SeqCst)) =>
                    {
                        "550 Permission denied.".to_owned()
                    }
                    "FEAT" if script.store.as_ref().is_some_and(|s| s.mlst) => {
                        "211-Features:\r\n MLST type*;size*;\r\n211 End".to_owned()
                    }
                    "MLST" if script.store.is_some() => {
                        if line == "MLST /in" {
                            "250-ok\r\n type=dir; /in\r\n250 End".to_owned()
                        } else {
                            "550 No such file".to_owned()
                        }
                    }
                    "RNFR" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        logged_out = store.logs_out;
                        let name = line.rsplit('/').next().unwrap_or_default();
                        *store.from.lock().unwrap() = store.key(name);
                        store.rename.to_owned()
                    }
                    "RNTO" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default().to_owned();
                        let from = store.from.lock().unwrap().take();
                        let mut files = store.files.lock().unwrap();
                        match from.and_then(|from| files.remove(&from)) {
                            Some(size) => {
                                files.insert(name, size);
                                "250 renamed".to_owned()
                            }
                            None => "550 Rename failed.".to_owned(),
                        }
                    }
                    "MKD" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default();
                        if store.folder(name) {
                            "550 Create directory operation failed.".to_owned()
                        } else {
                            store.folders.lock().unwrap().insert(name.to_owned());
                            "257 created".to_owned()
                        }
                    }
                    "CWD" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit(['/', ' ']).next().unwrap_or_default();
                        if ["", "in"].contains(&name) || (!store.silent && store.folder(name)) {
                            "250 ok".to_owned()
                        } else {
                            "550 Failed to change directory.".to_owned()
                        }
                    }
                    "SIZE" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default();
                        match store.key(name) {
                            Some(key) if !store.silent => {
                                format!("213 {}", store.files.lock().unwrap()[&key])
                            }
                            None if !store.vague => {
                                "550 The system cannot find the file specified.".to_owned()
                            }
                            _ => "550 Could not get file size.".to_owned(),
                        }
                    }
                    "DELE" if script.store.as_ref().is_some_and(|s| s.mute_delete) => {
                        std::future::pending().await
                    }
                    "DELE" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default();
                        if store.links.lock().unwrap().remove(name) {
                            "250 deleted".to_owned()
                        } else {
                            "550 Permission denied.".to_owned()
                        }
                    }
                    "RETR" if script.store.is_some() => {
                        let store = script.store.clone().unwrap_or_default();
                        let name = line.rsplit('/').next().unwrap_or_default();
                        let size = store.key(name).map(|k| store.files.lock().unwrap()[&k]);
                        let (Some(size), Some(listener)) = (size, data.take()) else {
                            return;
                        };
                        let _ = control.write_all(b"150 here\r\n").await;
                        let Ok((stream, _)) = listener.accept().await else {
                            return;
                        };
                        let mut stream: Box<dyn Duplex> = Box::new(stream);
                        if protected {
                            let Ok(tls) = data_acceptor.accept(stream).await else {
                                return;
                            };
                            stream = Box::new(tls);
                        }
                        let _ = stream.write_all(&vec![7u8; size]).await;
                        let _ = stream.shutdown().await;
                        "226 done".to_owned()
                    }
                    "CWD" => "250 ok".to_owned(),
                    "SIZE" if script.hidden.is_some() => {
                        let hidden = script.hidden.unwrap_or_default();
                        if line.ends_with(&format!("/{hidden}")) {
                            "213 7".to_owned()
                        } else {
                            "550 no".to_owned()
                        }
                    }
                    "EPSV" | "FEAT" => "500 unknown".to_owned(),
                    "PASV"
                        if script
                            .busy
                            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                            .is_ok() =>
                    {
                        "425 PASV: Address already in use".to_owned()
                    }
                    "PASV" => {
                        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                        let port = listener.local_addr().unwrap().port();
                        data = Some(listener);
                        // 給一個不存在的位址：客戶端不可以照著連
                        format!("227 Entering (10,9,8,7,{},{})", port >> 8, port & 255)
                    }
                    "LIST" | "MLSD" => {
                        let Some(listener) = data.take() else { return };
                        let _ = control.write_all(b"150 here\r\n").await;
                        let Ok((stream, _)) = listener.accept().await else {
                            return;
                        };
                        let mut stream: Box<dyn Duplex> = Box::new(stream);
                        if protected {
                            let Ok(tls) = data_acceptor.accept(stream).await else {
                                return;
                            };
                            stream = Box::new(tls);
                        }
                        let listing =
                            match &script.store {
                                Some(_) if word == "MLSD" => String::new(),
                                // `in` 是上傳的目的資料夾；不管列哪一層都回同一份。
                                Some(store) => store.links.lock().unwrap().iter().fold(
                                    String::new(),
                                    |all, name| {
                                        all + &format!(
                                            "lrwxrwxrwx 1 1 1 8 Jan 05  2024 {name} -> /nowhere\r\n"
                                        )
                                    },
                                ) + &store.files.lock().unwrap().iter().fold(
                                    store.folders.lock().unwrap().iter().fold(
                                        "drwxr-xr-x 2 1 1 4096 Jan 05  2024 in\r\n".to_owned(),
                                        |all, name| {
                                            all + &format!(
                                                "drwxr-xr-x 2 1 1 4096 Jan 05  2024 {name}\r\n"
                                            )
                                        },
                                    ),
                                    |all, (name, size)| {
                                        all + &format!(
                                            "-rw-r--r-- 1 1 1 {size} Jan 05  2024 {name}\r\n"
                                        )
                                    },
                                ),
                                None => script.listing.to_owned(),
                            };
                        let _ = stream.write_all(listing.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        "226 done".to_owned()
                    }
                    "QUIT" => "221 bye".to_owned(),
                    _ => "502 no".to_owned(),
                }
            };
        if control
            .write_all(format!("{reply}\r\n").as_bytes())
            .await
            .is_err()
        {
            return;
        }
    }
}

const LISTING: &str = "drwxr-xr-x    2 1000 1000  4096 Jan 05  2024  folder \r\n\
-rw-r--r--    1 1000 1000    12 Jan 05  2024 a.txt\r\n\
this line means nothing\r\n";

#[tokio::test]
async fn plain_ftp_needs_acceptance_first() {
    let fake = start(Script::default()).await;
    let mut site = site(Protocol::Ftp, fake.port, "u");
    site.plain_accepted = false;
    let error = connect(site, &screen(PASSWORD)).await.err().unwrap();
    // 沒同意過就先問（畫面）；沒答應就不連。
    assert_eq!(error.kind, FailKind::Cancelled);
    assert_eq!(fake.connections(), 0);
}

#[tokio::test]
async fn the_address_in_pasv_is_ignored_and_unknown_lines_cannot_be_used() {
    let fake = start(Script {
        listing: LISTING,
        ..Script::default()
    })
    .await;
    let screen = screen(PASSWORD);
    let link = connect(site(Protocol::Ftp, fake.port, "u"), &screen)
        .await
        .unwrap();
    assert!(fake.saw("EPSV") && fake.saw("PASV"));
    let mut session = link.open().await.unwrap();
    assert_eq!(session.home().await.unwrap(), path("/home"));
    let all = entries(&mut session, &path("/x")).await;
    let names: Vec<_> = all.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, [" folder ", "a.txt", "this line means nothing"]);
    assert_eq!(all[0].kind, RemoteKind::Folder);
    assert_eq!(all[2].kind, RemoteKind::Other);
    assert!(all[2].path.is_none() && all[0].path.is_some());

    // 沒有 MLST：查單一項目靠列上一層；有看不懂的行時不能斷定「不存在」
    let found = session.stat(&path("/x/a.txt")).await.unwrap().unwrap();
    assert_eq!((found.size, found.modified), (Some(12), None));
    assert!(session.stat(&path("/x/missing")).await.is_err());
    link.close().await;
    assert!(link.is_closed() && link.open().await.is_err());
}

#[tokio::test]
async fn refused_encryption_stops_before_any_credentials() {
    for (implicit, refuse) in [
        (false, "AUTH"),
        (false, "PBSZ"),
        (false, "PROT"),
        (true, "PBSZ"),
        (true, "PROT"),
    ] {
        let fake = start(Script {
            implicit,
            refuse: Some(refuse),
            ..Script::default()
        })
        .await;
        let protocol = if implicit {
            Protocol::FtpsImplicit
        } else {
            Protocol::FtpsExplicit
        };
        let mut site = site(protocol, fake.port, "secretuser");
        site.trusted = Some(fake.fingerprint.clone());
        let screen = screen(PASSWORD);
        let error = connect(site, &screen).await.err().unwrap();
        assert_eq!(error.kind, FailKind::Encryption, "{refuse} {implicit}");
        assert!(fake.saw(refuse));
        assert!(
            !fake.saw("USER") && !fake.saw("PASS"),
            "{refuse} {implicit}"
        );
        assert!(screen.asked.lock().unwrap().is_empty());
        assert_eq!(fake.connections(), 1);
    }
}

#[tokio::test]
async fn an_unknown_certificate_is_asked_about_before_logging_in() {
    for protocol in [Protocol::FtpsExplicit, Protocol::FtpsImplicit] {
        let fake = start(Script {
            implicit: protocol == Protocol::FtpsImplicit,
            listing: "-rw-r--r-- 1 u g 1 Jan 05 2024 a\r\n",
            ..Script::default()
        })
        .await;

        // 不接受：沒有送帳密
        let refusing = Arc::new(Screen {
            password: PASSWORD.into(),
            ..Screen::default()
        });
        let error = connect(site(protocol, fake.port, "u"), &refusing)
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, FailKind::Cancelled);
        assert!(!fake.saw("USER"));
        let asked = refusing.asked.lock().unwrap().clone();
        let [
            Question::Certificate {
                fingerprint,
                reason,
                not_after,
                ..
            },
        ] = asked.as_slice()
        else {
            panic!("{asked:?}");
        };
        assert_eq!(*fingerprint, fake.fingerprint);
        assert!(!reason.is_empty() && *not_after > 0);

        // 接受：釘住並告訴畫面
        let accepting = screen(PASSWORD);
        connect(site(protocol, fake.port, "u"), &accepting)
            .await
            .unwrap();
        let changed = accepting.changed.lock().unwrap().clone();
        assert_eq!(
            changed.last().unwrap().trusted.as_deref(),
            Some(fake.fingerprint.as_str())
        );
    }
}

#[tokio::test]
async fn a_changed_certificate_stops_before_any_credentials() {
    let fake = start(Script::default()).await;
    let mut site = site(Protocol::FtpsExplicit, fake.port, "u");
    site.trusted = Some("SHA256:00".into());
    let screen = screen(PASSWORD);
    let error = connect(site, &screen).await.err().unwrap();
    assert_eq!(error.kind, FailKind::IdentityChanged);
    assert!(!fake.saw("USER") && !fake.saw("PASS"));
    assert!(screen.asked.lock().unwrap().is_empty());
    // 視窗的訊息帶指紋；給 AI 的不帶。
    assert!(error.message.contains("SHA256:"), "{}", error.message);
    let said = ai_text(error.kind, &error.message);
    assert!(!said.contains("SHA256:") && said.contains("身分"), "{said}");
}

#[tokio::test]
async fn a_bad_certificate_on_the_data_connection_is_a_certificate_error() {
    for implicit in [false, true] {
        let fake = start(Script {
            implicit,
            other_data_certificate: true,
            listing: "-rw-r--r-- 1 u g 1 Jan 05 2024 a\r\n",
            ..Script::default()
        })
        .await;
        let protocol = if implicit {
            Protocol::FtpsImplicit
        } else {
            Protocol::FtpsExplicit
        };
        let error = connect(site(protocol, fake.port, "u"), &screen(PASSWORD))
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, FailKind::Certificate, "{}", error.message);
        let said = ai_text(error.kind, &error.message);
        assert!(said.contains("憑證"), "{said}");
    }
}

#[tokio::test]
async fn too_many_connections_is_said_plainly() {
    let fake = start(Script {
        greeting: Some("421 There are too many connections from your internet address."),
        ..Script::default()
    })
    .await;
    let error = connect(site(Protocol::Ftp, fake.port, "u"), &screen(PASSWORD))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, FailKind::Other);
    assert!(error.message.contains("同時連線太多"), "{}", error.message);
}

#[tokio::test]
async fn a_wrong_password_is_asked_again_then_given_up() {
    let fake = start(Script::default()).await;
    let screen = screen("wrong");
    let error = connect(site(Protocol::Ftp, fake.port, "u"), &screen)
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, FailKind::Login);
    let asked = screen.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 3);
    assert!(matches!(
        &asked[1],
        Question::Secrets {
            reason: Some(_),
            ..
        }
    ));
}

#[tokio::test]
async fn line_breaks_never_reach_the_server() {
    let fake = start(Script {
        listing: LISTING,
        ..Script::default()
    })
    .await;
    let link = connect(site(Protocol::Ftp, fake.port, "u"), &screen(PASSWORD))
        .await
        .unwrap();
    let mut session = link.open().await.unwrap();
    if let Some(evil) = fm_core::net::RemotePath::parse("/a\r\nDELE b") {
        assert!(session.remove_file(&evil).await.is_err());
        assert!(session.make_folder(&evil).await.is_err());
    }
    assert!(!fake.saw("DELE") && !fake.saw("MKD"));
    let error = connect(site(Protocol::Ftp, fake.port, "u\r\nDELE b"), &screen("x"))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, FailKind::Login);
}

/// 沒有 `MLST`、清單不列點開頭的檔：不能當成不存在。
#[tokio::test]
async fn a_hidden_file_is_not_taken_for_missing() {
    let listing = "-rw-r--r-- 1 u g 1 Jan 05 2024 a\r\n";
    for hidden in [Some(".htaccess"), None] {
        let fake = start(Script {
            listing,
            hidden,
            ..Script::default()
        })
        .await;
        let link = connect(site(Protocol::Ftp, fake.port, "u"), &screen(PASSWORD))
            .await
            .unwrap();
        let mut session = link.open().await.unwrap();
        let target = path("/x/.htaccess");
        let found = session.stat(&target).await.unwrap();
        if hidden.is_some() {
            assert_eq!(found.and_then(|s| s.size), Some(7));
            let error = session.stat_sure(&target).await.unwrap_err();
            assert!(
                !error.lost && error.message.contains("捷徑"),
                "{}",
                error.message
            );
        } else {
            // 不支援 `SIZE`：跟以前一樣
            assert!(found.is_none());
            assert!(session.stat_sure(&target).await.unwrap().is_none());
        }
        assert!(session.stat(&path("/x/.other")).await.unwrap().is_none());
        // 清單裡沒有、也沒有只差大小寫的一般名稱：不多問。
        assert!(session.stat(&path("/x/b")).await.unwrap().is_none());
        assert!(!fake.saw("SIZE /x/b"));
        link.close().await;
    }
}

// ---- 類型「自動」 ----

/// 假的 SSH 之類：只打招呼，記下每條連線收到了什麼。
struct Raw {
    port: u16,
    received: Arc<Mutex<Vec<Vec<u8>>>>,
}

/// `greeting` 是空的就一句話都不說。
async fn raw(greeting: &'static str) -> Raw {
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = received.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let index = {
                let mut all = log.lock().unwrap();
                all.push(Vec::new());
                all.len() - 1
            };
            let log = log.clone();
            tokio::spawn(async move {
                let _ = stream.write_all(greeting.as_bytes()).await;
                let mut buffer = [0; 1024];
                // 客戶端一開口就記下、掛掉，握手不用等到逾時。
                if let Ok(n) = stream.read(&mut buffer).await {
                    log.lock().unwrap()[index].extend_from_slice(&buffer[..n]);
                }
            });
        }
    });
    Raw { port, received }
}

/// 沒有人聽的埠。
async fn closed() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

async fn ports(ssh: Option<u16>, explicit: Option<u16>, implicit: Option<u16>) -> Ports {
    Ports {
        ssh: match ssh {
            Some(port) => port,
            None => closed().await,
        },
        explicit: match explicit {
            Some(port) => port,
            None => closed().await,
        },
        implicit: match implicit {
            Some(port) => port,
            None => closed().await,
        },
    }
}

fn automatic(port: u16) -> Site {
    site(Protocol::Auto, port, "secretuser")
}

fn resolved(screen: &Screen) -> Vec<(Protocol, u16, bool)> {
    screen
        .changed
        .lock()
        .unwrap()
        .iter()
        .map(|s| (s.protocol, s.port, s.plain_accepted))
        .collect()
}

impl Fake {
    fn log(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn no_credentials(&self) {
        assert!(!self.saw("USER") && !self.saw("PASS"), "{:?}", self.log());
    }
}

const ONE_FILE: &str = "-rw-r--r-- 1 u g 1 Jan 05 2024 a\r\n";

async fn ftp_server(implicit: bool, refuse: Option<&'static str>) -> Fake {
    start(Script {
        implicit,
        refuse,
        listing: ONE_FILE,
        ..Script::default()
    })
    .await
}

#[tokio::test]
async fn auto_finds_ssh_and_only_listens() {
    for filled in [false, true] {
        let ssh = raw("SSH-2.0-fake\r\n").await;
        let screen = screen(PASSWORD);
        let ports = ports(Some(ssh.port), None, None).await;
        let port = if filled { ssh.port } else { 0 };
        // 假的 SSH 只有招呼，後面的握手一定失敗。
        assert!(connect_auto(automatic(port), &screen, ports).await.is_err());
        assert_eq!(resolved(&screen), [(Protocol::Sftp, ssh.port, false)]);
        assert!(screen.asked.lock().unwrap().is_empty());
        // 判斷那一條什麼都沒送。
        let received = ssh.received.lock().unwrap().clone();
        assert!(received[0].is_empty());
        for sent in received {
            let text = String::from_utf8_lossy(&sent);
            assert!(!text.contains("secretuser") && !text.contains(PASSWORD));
        }
    }
}

#[tokio::test]
async fn auto_finds_ftps_on_both_ports_and_with_a_filled_port() {
    // (隱含式, 有填埠, 填的埠就是「990」那一埠)
    for (implicit, filled, on_990) in [
        (false, false, false),
        (false, true, false),
        (true, false, true),
        (true, true, true),
        // 別的埠上的隱含式：等它 10 秒不說話才試 TLS。
        (true, true, false),
    ] {
        let case = format!("{implicit} {filled} {on_990}");
        let fake = ftp_server(implicit, None).await;
        let ports = ports(
            None,
            (!implicit).then_some(fake.port),
            on_990.then_some(fake.port),
        )
        .await;
        let protocol = if implicit {
            Protocol::FtpsImplicit
        } else {
            Protocol::FtpsExplicit
        };
        let screen = screen(PASSWORD);
        let port = if filled { fake.port } else { 0 };
        connect_auto(automatic(port), &screen, ports).await.unwrap();
        assert_eq!(resolved(&screen)[0], (protocol, fake.port, false), "{case}");
        // 帳密出現之前只有 `AUTH TLS` 與加密設定。
        let log = fake.log();
        let user = log.iter().position(|l| l.starts_with("USER")).unwrap();
        for line in &log[..user] {
            assert!(
                ["(connect)", "AUTH TLS", "PBSZ 0", "PROT P"].contains(&line.as_str()),
                "{case} {log:?}"
            );
        }
        if implicit {
            assert!(!fake.saw("AUTH"), "{case} {log:?}");
        } else {
            assert_eq!(log[..3], ["(connect)", "AUTH TLS", "(connect)"]);
        }
    }
}

#[tokio::test]
async fn plain_ftp_is_asked_about_before_anything_is_sent() {
    for filled in [false, true] {
        let fake = ftp_server(false, Some("AUTH")).await;
        let ports = ports(None, Some(fake.port), None).await;
        let port = if filled { fake.port } else { 0 };

        // 取消：不連、類型不變、沒有帳密。
        let refusing = screen(PASSWORD);
        let error = connect_auto(automatic(port), &refusing, ports)
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, FailKind::Cancelled);
        assert_eq!(
            *refusing.asked.lock().unwrap(),
            [Question::PlainOnly { port: fake.port }]
        );
        assert!(resolved(&refusing).is_empty());
        assert_eq!(fake.log(), ["(connect)", "AUTH TLS"]);

        let agreeing = Arc::new(Screen {
            password: PASSWORD.into(),
            plain: true,
            ..Screen::default()
        });
        connect_auto(automatic(port), &agreeing, ports)
            .await
            .unwrap();
        assert_eq!(resolved(&agreeing), [(Protocol::Ftp, fake.port, true)]);
        assert!(matches!(
            agreeing.asked.lock().unwrap().as_slice(),
            [Question::PlainOnly { .. }, Question::Secrets { .. }]
        ));
        assert!(fake.saw("USER") && fake.saw("PASS"));
    }
}

#[tokio::test]
async fn encryption_on_990_beats_plain_on_21() {
    let plain = ftp_server(false, Some("AUTH")).await;
    let secure = ftp_server(true, None).await;
    let screen = screen(PASSWORD);
    let ports = ports(None, Some(plain.port), Some(secure.port)).await;
    connect_auto(automatic(0), &screen, ports).await.unwrap();
    assert_eq!(
        resolved(&screen)[0],
        (Protocol::FtpsImplicit, secure.port, false)
    );
    let asked = screen.asked.lock().unwrap().clone();
    assert!(
        !asked
            .iter()
            .any(|q| matches!(q, Question::PlainOnly { .. }))
    );
    plain.no_credentials();
}

#[tokio::test]
async fn nothing_found_says_what_was_tried() {
    let junk = raw("HTTP/1.1 400 no\r\n").await;
    let ports = ports(None, Some(junk.port), None).await;
    let screen = screen(PASSWORD);
    let error = connect_auto(automatic(0), &screen, ports)
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, FailKind::Unreachable);
    for port in [ports.ssh, ports.explicit, ports.implicit] {
        assert!(
            error.message.contains(&format!("埠 {port} ")),
            "{}",
            error.message
        );
    }
    assert!(error.message.contains("自己選類型"), "{}", error.message);
    assert!(screen.asked.lock().unwrap().is_empty());
    assert!(resolved(&screen).is_empty());
    assert!(junk.received.lock().unwrap().iter().all(Vec::is_empty));
}

#[tokio::test]
async fn a_silent_server_is_given_up_on() {
    let silent = raw("").await;
    let screen = screen(PASSWORD);
    let ports = ports(None, None, None).await;
    let error = connect_auto(automatic(silent.port), &screen, ports)
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, FailKind::Unreachable);
    assert!(error.message.contains("沒有回應"), "{}", error.message);
    // 一條聽招呼（什麼都沒送），一條試 TLS。
    let received = silent.received.lock().unwrap().clone();
    assert_eq!(received.len(), 2);
    assert!(received[0].is_empty());
    assert_eq!(received[1].first(), Some(&0x16));
}

#[tokio::test]
async fn an_odd_answer_to_auth_tls_is_never_taken_for_no_encryption() {
    for odd in ["", "-", "421 later", "431 later", "what", "200 sure"] {
        for filled in [false, true] {
            // 逾時那一種要等 10 秒，測一次就好。
            if odd == "-" && filled {
                continue;
            }
            let fake = start(Script {
                auth: Some(odd),
                ..Script::default()
            })
            .await;
            let ports = ports(None, Some(fake.port), None).await;
            let screen = Arc::new(Screen {
                password: PASSWORD.into(),
                plain: true,
                ..Screen::default()
            });
            let port = if filled { fake.port } else { 0 };
            let error = connect_auto(automatic(port), &screen, ports)
                .await
                .err()
                .unwrap();
            assert_eq!(error.kind, FailKind::Encryption, "{odd:?} {filled}");
            assert!(screen.asked.lock().unwrap().is_empty(), "{odd:?}");
            assert!(resolved(&screen).is_empty());
            fake.no_credentials();
        }
    }
}

#[tokio::test]
async fn key_and_agent_login_accept_sftp_only() {
    let plain = ftp_server(false, Some("AUTH")).await;
    let secure = ftp_server(false, None).await;
    let implicit = ftp_server(true, None).await;
    for (fake, is_implicit) in [(&plain, false), (&secure, false), (&implicit, true)] {
        for filled in [false, true] {
            let ports = ports(
                None,
                (!is_implicit).then_some(fake.port),
                is_implicit.then_some(fake.port),
            )
            .await;
            let mut site = automatic(if filled { fake.port } else { 0 });
            site.login = fm_core::net::Login::Agent;
            let screen = screen(PASSWORD);
            let error = connect_auto(site, &screen, ports).await.err().unwrap();
            assert!(error.message.contains("只能用在 SFTP"), "{}", error.message);
            assert!(screen.asked.lock().unwrap().is_empty());
            assert!(resolved(&screen).is_empty());
            fake.no_credentials();
            assert!(!fake.saw("AUTH"));
        }
    }
}

/// 引擎：認出一次之後，列目錄、中斷重連都不再判斷；連到一半取消也一樣。
#[tokio::test]
async fn the_engine_remembers_what_it_found() {
    for cancel_at_password in [false, true] {
        let fake = ftp_server(false, None).await;
        let folder =
            std::env::temp_dir().join(format!("fmnet-auto-{}-{}", std::process::id(), fake.port));
        let (output, mut events) = tokio::sync::mpsc::unbounded_channel();
        let engine = Engine::new(Parts {
            connect: Arc::new(Network),
            vault: Arc::new(NoVault),
            bin: Arc::new(WindowsBin::new(&folder)),
            state_dir: Some(folder.clone()),
            output: Box::new(move |event| {
                let _ = output.send(event);
            }),
            idle_after: std::time::Duration::from_secs(600),
        });
        let (commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let running = tokio::spawn(engine.run(incoming));
        let mut auto = automatic(fake.port);
        auto.id = "s1".into();
        commands
            .send(Command::Site {
                site: Box::new(auto),
            })
            .unwrap();
        let list = |id| Command::List {
            id,
            site: "s1".into(),
            path: None,
        };
        let mut cancel = cancel_at_password;
        let mut changed = Vec::new();
        for id in [1, 2, 3] {
            if id == 3 {
                commands
                    .send(Command::Disconnect { site: "s1".into() })
                    .unwrap();
            }
            commands.send(list(id)).unwrap();
            loop {
                match events.recv().await.unwrap() {
                    Event::SiteChanged { protocol, port, .. } => changed.push((protocol, port)),
                    Event::Ask { ask, question, .. } => {
                        if cancel && matches!(question, Question::Secrets { .. }) {
                            cancel = false;
                            commands.send(Command::Cancel { id }).unwrap();
                            continue;
                        }
                        let answer = match question {
                            Question::Certificate { .. } => Answer::Trust,
                            _ => Answer::Secrets {
                                values: vec![Secret(PASSWORD.into())],
                                remember: false,
                            },
                        };
                        commands.send(Command::Answer { ask, answer }).unwrap();
                    }
                    Event::Listed { id: done, .. } | Event::Failed { id: done, .. }
                        if done == id =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
        }
        // 「送了 AUTH TLS 就走」的只有兩條：判斷那一條、第一次拿憑證那一條。
        // 再判斷一次的話會變多。
        let log = fake.log();
        let left = log
            .windows(2)
            .filter(|w| w[..] == ["AUTH TLS", "(connect)"])
            .count();
        assert_eq!(left, 2, "{log:?}");
        assert_eq!(changed[0], (Protocol::FtpsExplicit, fake.port));
        assert!(changed.iter().all(|c| c.0 == Protocol::FtpsExplicit));
        drop(commands);
        running.await.unwrap();
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// SSH 那邊沒有 SFTP（回成功後馬上關），沒填埠的「自動」接著用 FTPS。
#[tokio::test]
async fn auto_moves_on_to_ftps_when_the_sftp_channel_closes() {
    for how in [fake_ssh::Sftp::SuccessThenClose, fake_ssh::Sftp::CloseFirst] {
        let ssh = fake_ssh::start(PASSWORD, how, how).await;
        let ftps = ftp_server(false, None).await;
        let ports = ports(Some(ssh.port), Some(ftps.port), None).await;
        let screen = screen(PASSWORD);
        connect_auto(automatic(0), &screen, ports).await.unwrap();
        assert_eq!(
            resolved(&screen).last(),
            Some(&(Protocol::FtpsExplicit, ftps.port, false)),
            "{how:?}"
        );
        assert_eq!(ssh.subsystems.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

/// 問密碼的途中把這筆連線改到別台：舊的那次不再問、不送帳密，回報帶著舊主機名稱。
#[tokio::test]
async fn saving_another_host_ends_the_old_attempt() {
    let fake = ftp_server(false, None).await;
    let folder =
        std::env::temp_dir().join(format!("fmnet-moved-{}-{}", std::process::id(), fake.port));
    let (output, mut events) = tokio::sync::mpsc::unbounded_channel();
    let engine = Engine::new(Parts {
        connect: Arc::new(Network),
        vault: Arc::new(NoVault),
        bin: Arc::new(WindowsBin::new(&folder)),
        state_dir: Some(folder.clone()),
        output: Box::new(move |event| {
            let _ = output.send(event);
        }),
        idle_after: std::time::Duration::from_secs(600),
    });
    let (commands, incoming) = tokio::sync::mpsc::unbounded_channel();
    let running = tokio::spawn(engine.run(incoming));
    let mut site = automatic(fake.port);
    site.id = "s1".into();
    commands
        .send(Command::Site {
            site: Box::new(site.clone()),
        })
        .unwrap();
    commands
        .send(Command::List {
            id: 1,
            site: "s1".into(),
            path: None,
        })
        .unwrap();
    let mut asks = 0;
    let old_ask = loop {
        match events.recv().await.unwrap() {
            Event::SiteChanged { host, .. } => assert_eq!(host, "127.0.0.1"),
            Event::Ask { ask, question, .. } => {
                asks += 1;
                if matches!(question, Question::Secrets { .. }) {
                    break ask;
                }
                commands
                    .send(Command::Answer {
                        ask,
                        answer: Answer::Trust,
                    })
                    .unwrap();
            }
            other => panic!("{other:?}"),
        }
    };
    site.host = "localhost".into();
    commands
        .send(Command::Site {
            site: Box::new(site),
        })
        .unwrap();
    // 舊的問題就算後來才回答，也不可以送出去。
    commands
        .send(Command::Answer {
            ask: old_ask,
            answer: Answer::Secrets {
                values: vec![Secret(PASSWORD.into())],
                remember: false,
            },
        })
        .unwrap();
    let mut cancelled = false;
    while let Ok(Some(event)) =
        tokio::time::timeout(std::time::Duration::from_secs(2), events.recv()).await
    {
        match event {
            Event::Failed { id: 1, kind, .. } => cancelled = kind == FailKind::Cancelled,
            other => panic!("舊的那次連線還在動：{other:?}"),
        }
    }
    assert!(cancelled);
    assert_eq!(asks, 2);
    assert!(!fake.saw("PASS"), "{:?}", fake.log());
    drop(commands);
    running.await.unwrap();
    let _ = std::fs::remove_dir_all(folder);
}

/// 跑一個 FTP 上傳引擎，回「檢查」的注意事項、收到幾次「不能改名」與結果。
struct Uploader {
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    events: tokio::sync::mpsc::UnboundedReceiver<Event>,
    running: tokio::task::JoinHandle<()>,
    folder: std::path::PathBuf,
    next: u64,
    /// 同名詢問怎麼回；回幾個問到幾個。
    decision: Decision,
    clashes: usize,
}

impl Uploader {
    fn new(fake: &Fake, direct: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let folder = std::env::temp_dir().join(format!(
            "fmnet-direct-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let (output, events) = tokio::sync::mpsc::unbounded_channel();
        let engine = Engine::new(Parts {
            connect: Arc::new(Network),
            vault: Arc::new(NoVault),
            bin: Arc::new(WindowsBin::new(&folder)),
            state_dir: Some(folder.clone()),
            output: Box::new(move |event| {
                let _ = output.send(event);
            }),
            idle_after: std::time::Duration::from_secs(600),
        });
        let (commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let running = tokio::spawn(engine.run(incoming));
        let mut site = site(Protocol::FtpsImplicit, fake.port, "u");
        site.trusted = Some(fake.fingerprint.clone());
        site.direct = direct;
        commands
            .send(Command::Site {
                site: Box::new(site),
            })
            .unwrap();
        Self {
            commands,
            events,
            running,
            folder,
            next: 0,
            decision: Decision::Replace,
            clashes: 0,
        }
    }

    async fn upload(&mut self, name: &str, size: usize) -> (Vec<String>, usize, String) {
        let source = self.folder.join(name);
        std::fs::write(&source, vec![7u8; size]).unwrap();
        let work = Work::Upload {
            items: vec![source],
            into: RemotePath::parse("/in").unwrap(),
        };
        self.work(work).await
    }

    async fn work(&mut self, work: Work) -> (Vec<String>, usize, String) {
        self.next += 1;
        let id = self.next;
        self.commands
            .send(Command::Prepare {
                id,
                site: "test".into(),
                work,
                by_ai: false,
                grant: Vec::new(),
                exact: Vec::new(),
            })
            .unwrap();
        let (mut noted, mut told) = (Vec::new(), 0);
        loop {
            let reply = match self.events.recv().await.unwrap() {
                Event::Ask { ask, .. } => Command::Answer {
                    ask,
                    answer: Answer::Secrets {
                        values: vec![Secret(PASSWORD.into())],
                        remember: false,
                    },
                },
                Event::Prepared {
                    warnings, clashes, ..
                } => {
                    noted = warnings;
                    self.clashes = clashes.len();
                    Command::Start {
                        id,
                        decisions: vec![self.decision; clashes.len()],
                    }
                }
                Event::NoRename { host, .. } => {
                    assert_eq!(host, "127.0.0.1");
                    told += 1;
                    continue;
                }
                Event::Finished { items, .. } => {
                    let message = match &items[0].state {
                        ItemState::Done { .. } | ItemState::Skipped => String::new(),
                        ItemState::Failed { message, .. } | ItemState::Uncertain { message } => {
                            message.clone()
                        }
                    };
                    return (noted, told, message);
                }
                Event::Failed { message, .. } => panic!("{message}"),
                _ => continue,
            };
            self.commands.send(reply).unwrap();
        }
    }

    async fn stop(self) {
        drop(self.commands);
        self.running.await.unwrap();
        let _ = std::fs::remove_dir_all(self.folder);
    }
}

async fn storing(rename: &'static str) -> (Store, Fake) {
    let store = Store {
        rename,
        ..Store::default()
    };
    let fake = start(Script {
        implicit: true,
        store: Some(store.clone()),
        ..Script::default()
    })
    .await;
    (store, fake)
}

fn renames(fake: &Fake) -> usize {
    fake.log().iter().filter(|l| l.starts_with("RNFR")).count()
}

/// FTP 不先試：暫存檔改名回 5xx 就改用正式名稱，不看文字；之後不再用暫存名稱。
/// 傳到一半斷線、又刪不掉時，要講出伺服器上留下哪一個。
#[tokio::test]
async fn a_server_that_cannot_rename_gets_the_real_name() {
    for reply in [
        "550 Permission denied.",
        "550 Rename failed.",
        "550 Operation not permitted.",
        "502 Command not implemented.",
        // 還登入著：是不准，不是登入失效。
        "530 Permission denied.",
    ] {
        let (store, fake) = storing(reply).await;
        let mut engine = Uploader::new(&fake, false);
        // 第一個：傳好了，但暫存檔刪不掉，要寫出名稱。
        let (_, told, message) = engine.upload("first", 9000).await;
        assert!(
            told == 1 && message.contains("已經傳好了") && message.contains("/in/first."),
            "{reply}: {message}"
        );
        let (_, told, message) = engine.upload("second", 9000).await;
        assert_eq!((told, message.as_str()), (0, ""));
        *store.cut.lock().unwrap() = Some(1 << 20);
        let (_, _, message) = engine.upload("cut", 4 << 20).await;
        assert!(
            message.contains("伺服器上留下不完整的檔案：/in/cut"),
            "{message}"
        );
        let names: Vec<String> = store.files.lock().unwrap().keys().cloned().collect();
        assert_eq!(
            names.iter().filter(|n| n.ends_with(".fmpart")).count(),
            1,
            "{names:?}"
        );
        assert_eq!(store.files.lock().unwrap()["second"], 9000);
        assert_eq!(renames(&fake), 1);
        engine.stop().await;
    }
}

/// 第一次就選取代：原檔不動。設定寫回後重開的引擎事前就警告、不再試改名；
/// 直接取代途中斷線要講出留下不完整的檔案。
#[tokio::test]
async fn a_replace_waits_for_the_warning_and_the_setting_survives_a_restart() {
    let (store, fake) = storing("550 Rename failed.").await;
    store.files.lock().unwrap().insert("doc".into(), 100);
    let mut engine = Uploader::new(&fake, false);
    let (warnings, told, message) = engine.upload("doc", 9000).await;
    assert!(warnings.is_empty() && told == 1, "{warnings:?}");
    assert!(
        message.starts_with("這台伺服器不能改名，要直接蓋掉原檔請再上傳一次。")
            && message.contains("/in/doc."),
        "{message}"
    );
    assert_eq!(store.files.lock().unwrap()["doc"], 100);
    assert!(!fake.log().iter().any(|l| l.ends_with("STOR /in/doc")));
    engine.stop().await;

    let mut again = Uploader::new(&fake, true);
    let (warnings, told, message) = again.upload("doc", 9000).await;
    assert!(
        warnings.iter().any(|w| w.contains("取代時會直接蓋掉原檔")) && told == 0,
        "{warnings:?}"
    );
    assert_eq!(message, "");
    assert_eq!(store.files.lock().unwrap()["doc"], 9000);
    *store.cut.lock().unwrap() = Some(1 << 20);
    let (_, _, message) = again.upload("doc", 4 << 20).await;
    assert!(
        message.contains("伺服器上留下不完整的檔案：/in/doc"),
        "{message}"
    );
    assert_eq!(renames(&fake), 2);
    again.stop().await;
}

/// 改名回 530 而且要登入才能用的指令也不行了：是登入失效，不當成不准改名。
#[tokio::test]
async fn a_530_after_being_logged_out_is_not_a_refused_rename() {
    let store = Store {
        rename: "530 Please login with USER and PASS.",
        logs_out: true,
        ..Store::default()
    };
    let fake = start(Script {
        implicit: true,
        store: Some(store.clone()),
        ..Script::default()
    })
    .await;
    let mut engine = Uploader::new(&fake, false);
    let (_, told, message) = engine.upload("first", 9000).await;
    assert!(told == 0 && message.contains("登入"), "{told} {message}");
    assert!(!store.files.lock().unwrap().contains_key("first"));
    engine.stop().await;
}

/// 沒有 `MLST`、檔名不分大小寫的伺服器：`a.txt` 不可以沒問就蓋掉 `A.txt`。
/// 分大小寫的伺服器照舊兩個都留。
#[tokio::test]
async fn a_name_that_differs_only_in_case_is_the_same_file_where_the_server_says_so() {
    for direct in [true, false] {
        for folds in [true, false] {
            let store = Store {
                rename: "550 Rename failed.",
                folds,
                ..Store::default()
            };
            store.files.lock().unwrap().insert("A.txt".into(), 100);
            let fake = start(Script {
                implicit: true,
                store: Some(store.clone()),
                ..Script::default()
            })
            .await;
            let mut engine = Uploader::new(&fake, direct);
            engine.decision = Decision::Skip;
            engine.upload("a.txt", 9000).await;
            assert_eq!(engine.clashes, usize::from(folds), "{direct} {folds}");
            let files = store.files.lock().unwrap().clone();
            assert_eq!(files["A.txt"], 100, "{files:?}");
            assert_eq!(files.contains_key("a.txt"), !folds, "{files:?}");
            if folds && direct {
                // 按了取代才蓋。
                engine.decision = Decision::Replace;
                let (warnings, _, message) = engine.upload("a.txt", 9000).await;
                assert!(message.is_empty(), "{message}");
                assert!(warnings.iter().any(|w| w.contains("直接蓋掉原檔")));
                assert_eq!(store.files.lock().unwrap()["A.txt"], 9000);
            }
            engine.stop().await;
        }
    }
}

/// 清單裡有只差大小寫的才問；只有伺服器明確說沒有才當成新檔。
#[tokio::test]
async fn only_a_clear_no_makes_a_case_variant_a_new_name() {
    const NO_SIZE: &str = "500 SIZE not understood";
    const TIME: &str = "213 20240105000000";
    let file = "-rw-r--r-- 1 u g 7 Jan 05 2024 A.txt\r\n";
    let folder = "drwxr-xr-x 2 u g 4096 Jan 05 2024 Data\r\n";
    let size = |reply| vec![("SIZE /x/a.txt", reply)];
    let mdtm = |reply| vec![("SIZE /x/a.txt", NO_SIZE), ("MDTM /x/a.txt", reply)];
    let cwd = |reply| vec![("CWD /x/data", reply)];
    for (listing, name, answers, there) in [
        (file, "a.txt", size("213 7"), true),
        (file, "a.txt", size("550 Could not get file size."), true),
        (file, "a.txt", size("550 Permission denied."), true),
        (file, "a.txt", size("501 huh"), true),
        (
            file,
            "a.txt",
            size("550 a.txt: No such file or directory"),
            false,
        ),
        (
            file,
            "a.txt",
            size("550 The system cannot find the file specified."),
            false,
        ),
        (file, "a.txt", mdtm(TIME), true),
        (file, "a.txt", mdtm("550 No such file or directory"), false),
        (file, "a.txt", mdtm("502 no"), true),
        (folder, "data", cwd("250 ok"), true),
        (
            folder,
            "data",
            vec![
                ("CWD /x/data", "550 Failed to change directory."),
                ("CWD /x/Data", "550 Failed to change directory."),
            ],
            true,
        ),
        (
            folder,
            "data",
            cwd("550 Failed to change directory."),
            false,
        ),
        (folder, "data", cwd("550 No such file or directory"), false),
    ] {
        let case = format!("{answers:?}");
        let fake = start(Script {
            listing,
            answers,
            ..Script::default()
        })
        .await;
        let link = connect(site(Protocol::Ftp, fake.port, "u"), &screen(PASSWORD))
            .await
            .unwrap();
        let mut session = link.open().await.unwrap();
        let found = session.stat(&path(&format!("/x/{name}"))).await.unwrap();
        assert_eq!(found.is_some(), there, "{case}");
        if name == "data" && there {
            assert_eq!(found.unwrap().kind, RemoteKind::Folder, "{case}");
            assert!(!fake.saw("SIZE"), "{case}");
        }
        link.close().await;
    }
}

/// 清單裡沒有只差大小寫的名稱：傳很多小檔也不多送 `SIZE`、`MDTM`。
#[tokio::test]
async fn new_files_cost_no_extra_round_trips() {
    let (store, fake) = storing("550 Rename failed.").await;
    store.files.lock().unwrap().insert("A.txt".into(), 100);
    let mut engine = Uploader::new(&fake, true);
    for name in ["one", "two", "three"] {
        let (_, _, message) = engine.upload(name, 10).await;
        assert_eq!(message, "");
    }
    let asked: Vec<String> = fake
        .log()
        .into_iter()
        .filter(|l| l.starts_with("SIZE") || l.starts_with("MDTM"))
        .collect();
    assert!(asked.is_empty(), "{asked:?}");
    engine.stop().await;
}

/// 沒有 `MLST` 的三種伺服器 × 上傳、改名、建資料夾：清單裡只有 `A.txt` 與 `Dir`。
#[tokio::test]
async fn case_variants_on_the_three_kinds_of_server() {
    // 分大小寫而且只回籠統的 550、問不出來、不分大小寫。
    for (vague, silent, folds) in [
        (true, false, false),
        (true, true, false),
        (false, false, true),
    ] {
        let case = format!("vague={vague} silent={silent} folds={folds}");
        let sensitive = !silent && !folds;
        let start_one = || async {
            let store = Store {
                rename: "350 go on",
                folds,
                vague,
                silent,
                ..Store::default()
            };
            store.files.lock().unwrap().insert("A.txt".into(), 100);
            store.folders.lock().unwrap().insert("Dir".into());
            let fake = start(Script {
                implicit: true,
                store: Some(store.clone()),
                ..Script::default()
            })
            .await;
            let mut engine = Uploader::new(&fake, true);
            engine.decision = Decision::Skip;
            (store, fake, engine)
        };

        let (store, fake, mut engine) = start_one().await;
        let (_, _, message) = engine.upload("a.txt", 9000).await;
        assert_eq!(message, "", "{case}");
        assert_eq!(engine.clashes, usize::from(!sensitive), "{case}");
        let files = store.files.lock().unwrap().clone();
        assert_eq!(files["A.txt"], 100, "{case} {files:?}");
        assert_eq!(files.contains_key("a.txt"), sensitive, "{case} {files:?}");
        if sensitive {
            // 問出分大小寫之後，同一條線、同一個資料夾不再多問。
            store.files.lock().unwrap().insert("B.txt".into(), 1);
            let asked = |fake: &Fake| fake.log().iter().filter(|l| l.starts_with("SIZE")).count();
            let before = asked(&fake);
            let (_, _, message) = engine.upload("b.txt", 10).await;
            assert_eq!((message.as_str(), engine.clashes), ("", 0), "{case}");
            assert_eq!(asked(&fake), before, "{:?}", fake.log());
        }
        engine.stop().await;

        let (store, _fake, mut engine) = start_one().await;
        let work = Work::Rename {
            item: RemoteTarget {
                path: path("/in/A.txt"),
                kind: RemoteKind::File,
                size: Some(100),
                modified: None,
            },
            name: "a.txt".into(),
        };
        let (_, _, message) = engine.work(work).await;
        assert_eq!(message, "", "{case}");
        let files = store.files.lock().unwrap().clone();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["a.txt"], "{case}");
        engine.stop().await;

        let (store, _fake, mut engine) = start_one().await;
        let work = Work::CreateFolder {
            parent: path("/in"),
            name: "dir".into(),
        };
        let (_, _, message) = engine.work(work).await;
        assert_eq!(message.is_empty(), sensitive, "{case} {message}");
        if !sensitive {
            assert!(message.contains("已經有同名的項目"), "{case} {message}");
        }
        assert_eq!(store.folders.lock().unwrap().contains("dir"), sensitive);
        engine.stop().await;
    }
}

/// 傳完就被收走：不說大小對不上、不刪、不重傳，也不改用正式名稱。
#[tokio::test]
async fn an_upload_that_vanishes_is_not_deleted() {
    for direct in [true, false] {
        let store = Store {
            takes: true,
            ..Store::default()
        };
        let fake = start(Script {
            implicit: true,
            store: Some(store.clone()),
            ..Script::default()
        })
        .await;
        let mut engine = Uploader::new(&fake, direct);
        let (_, told, message) = engine.upload("a.txt", 9000).await;
        let expected = if direct {
            "檔案已經傳完，但在伺服器上看不到它，可能已經被收走；請到伺服器上檢查：/in/a.txt"
        } else {
            "檔案傳完了，但在伺服器上看不到暫存檔，沒有換成正式名稱：/in/a.txt."
        };
        assert!(message.starts_with(expected), "{direct} {message}");
        assert_eq!(told, 0);
        assert!(!fake.saw("DELE"), "{:?}", fake.log());
        assert!(!fake.saw("RNFR"), "{:?}", fake.log());
        let stores = fake.log().iter().filter(|l| l.starts_with("STOR")).count();
        assert_eq!(stores, 1, "{:?}", fake.log());
        engine.stop().await;
    }
}

/// 寫完之後查詢被拒（只准上傳的伺服器）：不刪、不重傳、不算不能改名。
#[tokio::test]
async fn an_upload_that_cannot_be_checked_is_not_deleted() {
    for (direct, mlst) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("direct={direct} mlst={mlst}");
        let store = Store {
            no_looking: true,
            mlst,
            ..Store::default()
        };
        let fake = start(Script {
            implicit: true,
            store: Some(store.clone()),
            ..Script::default()
        })
        .await;
        let mut engine = Uploader::new(&fake, direct);
        let (_, told, message) = engine.upload("a.txt", 9000).await;
        let expected = if direct {
            "檔案已經傳完，但沒辦法在伺服器上核對（"
        } else {
            "檔案傳完了，但沒辦法在伺服器上核對暫存檔（"
        };
        assert!(message.starts_with(expected), "{case} {message}");
        assert!(message.contains("/in/a.txt"), "{case} {message}");
        assert_eq!(store.files.lock().unwrap().len(), 1, "{case}");
        assert_eq!(told, 0, "{case}");
        assert_eq!(fake.saw("MLST /in/a.txt"), mlst, "{case}");
        assert!(
            !fake.saw("DELE") && !fake.saw("RNFR"),
            "{case} {:?}",
            fake.log()
        );
        let stores = fake.log().iter().filter(|l| l.starts_with("STOR")).count();
        assert_eq!(stores, 1, "{case}");
        engine.stop().await;
    }
}

/// 查得到而且大小不同：照舊清掉。
#[tokio::test]
async fn a_direct_upload_of_the_wrong_size_is_cleared() {
    let store = Store {
        short: true,
        ..Store::default()
    };
    let fake = start(Script {
        implicit: true,
        store: Some(store),
        ..Script::default()
    })
    .await;
    let mut engine = Uploader::new(&fake, true);
    let (_, _, message) = engine.upload("a.txt", 9000).await;
    assert!(
        message.starts_with("伺服器上的大小跟本機對不上"),
        "{message}"
    );
    assert!(fake.saw("DELE"), "{:?}", fake.log());
    engine.stop().await;
}

/// 要被動埠時回 425：稍等再要，最多重試三次；開始傳之後的 425 不重試；取消馬上停。
#[tokio::test]
async fn a_busy_passive_port_is_asked_for_again() {
    let busy: Arc<AtomicUsize> = Arc::default();
    let fake = start(Script {
        implicit: true,
        listing: "-rw-r--r-- 1 u g 7 Jan 05 2024 a.txt\r\n",
        busy: busy.clone(),
        answers: vec![("RETR /a.txt", "425 Unable to build data connection")],
        ..Script::default()
    })
    .await;
    let mut site = site(Protocol::FtpsImplicit, fake.port, "u");
    site.trusted = Some(fake.fingerprint.clone());
    let link = connect(site, &screen(PASSWORD)).await.unwrap();
    let asked = |word: &str| fake.log().iter().filter(|l| l.starts_with(word)).count();

    let mut session = link.open().await.unwrap();
    let before = asked("PASV");
    busy.store(2, Ordering::SeqCst);
    assert_eq!(entries(&mut session, &path("/")).await.len(), 1);
    assert_eq!(asked("PASV") - before, 3);

    let before = asked("PASV");
    assert!(session.reader(&path("/a.txt"), 0).await.is_err());
    assert_eq!((asked("PASV") - before, asked("RETR")), (1, 1));

    let mut session = link.open().await.unwrap();
    let before = asked("PASV");
    busy.store(100, Ordering::SeqCst);
    let failed = session.writer(&path("/b"), 0).await.err().unwrap();
    assert!(failed.message.contains("425"), "{}", failed.message);
    assert_eq!((asked("PASV") - before, asked("STOR")), (4, 0));

    let mut session = link.open().await.unwrap();
    let before = asked("PASV");
    let waited = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        session.writer(&path("/b"), 0),
    )
    .await;
    assert!(waited.is_err());
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(asked("PASV") - before, 1);
    link.close().await;
}

/// 改名被拒後清暫存檔一直沒回應、使用者按取消：結果照樣寫出暫存檔。
#[tokio::test]
async fn a_cleanup_that_hangs_still_names_the_temporary_file() {
    let store = Store {
        rename: "550 Rename failed.",
        mute_delete: true,
        ..Store::default()
    };
    let fake = start(Script {
        implicit: true,
        store: Some(store),
        ..Script::default()
    })
    .await;
    let mut engine = Uploader::new(&fake, false);
    let commands = engine.commands.clone();
    let seen = fake.seen.clone();
    tokio::spawn(async move {
        while !seen.lock().unwrap().iter().any(|l| l.starts_with("DELE")) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let _ = commands.send(Command::Cancel { id: 1 });
    });
    let (_, _, message) = engine.upload("first", 9000).await;
    assert!(
        message.contains("/in/first.") && message.contains(".fmpart"),
        "{message}"
    );
    engine.stop().await;
}

/// 記下來的指令裡，從第 `from` 行起以 `word` 開頭的有幾個。
fn count(fake: &Fake, from: usize, word: &str) -> usize {
    let log = fake.log();
    log[from..]
        .iter()
        .filter(|l| l.split(' ').next() == Some(word))
        .count()
}

/// 沒有 `MLST`：新檔上傳只列兩次資料夾（查半檔、改名前查目的地），傳完的大小用 `SIZE` 問；
/// 下載傳輸本身只列一次（下載前；另一次是下載準備）。`SIZE` 答不出來的照舊列資料夾。
#[tokio::test]
async fn without_mlst_the_folder_is_listed_fewer_times() {
    for silent in [false, true] {
        let store = Store {
            rename: "350 ready",
            silent,
            ..Store::default()
        };
        let fake = start(Script {
            implicit: true,
            store: Some(store.clone()),
            ..Script::default()
        })
        .await;
        let mut engine = Uploader::new(&fake, false);
        // 第一個檔帶著連線時的探問，數第二個。
        assert_eq!(engine.upload("first.txt", 100).await.2, "");
        let from = fake.log().len();
        assert_eq!(engine.upload("second.txt", 9000).await.2, "");
        assert_eq!(store.files.lock().unwrap()["second.txt"], 9000);
        let lists = count(&fake, from, "LIST");
        // 其中兩次是上傳準備（看目的資料夾與裡面有沒有同名），傳輸本身是查半檔與改名前查目的地。
        assert_eq!(
            lists,
            if silent { 5 } else { 4 },
            "{:?}",
            &fake.log()[from..]
        );

        let from = fake.log().len();
        let into = engine.folder.join("down");
        std::fs::create_dir_all(&into).unwrap();
        let item = RemoteTarget {
            path: RemotePath::parse("/in/second.txt").unwrap(),
            kind: RemoteKind::File,
            size: Some(9000),
            modified: None,
        };
        let (_, _, message) = engine
            .work(Work::Download {
                items: vec![item],
                into: into.clone(),
            })
            .await;
        assert_eq!(message, "");
        assert_eq!(std::fs::read(into.join("second.txt")).unwrap().len(), 9000);
        let lists = count(&fake, from, "LIST");
        assert_eq!(
            lists,
            if silent { 3 } else { 2 },
            "{:?}",
            &fake.log()[from..]
        );
        engine.stop().await;
    }
}

/// 半檔名稱是指向不存在處的捷徑（`SIZE` 說找不到）：照舊先刪掉捷徑本身才寫。
#[tokio::test]
async fn a_link_in_the_place_of_the_part_file_is_removed_first() {
    let (store, fake) = storing("350 ready").await;
    let mut engine = Uploader::new(&fake, false);
    let source = engine.folder.join("a.txt");
    std::fs::write(&source, vec![7u8; 9000]).unwrap();
    let work = || Work::Upload {
        items: vec![source.clone()],
        into: RemotePath::parse("/in").unwrap(),
    };
    assert_eq!(engine.work(work()).await.2, "");
    let part = fake
        .log()
        .iter()
        .find_map(|l| l.strip_prefix("STOR /in/").map(str::to_owned))
        .unwrap();
    assert_ne!(part, "a.txt", "要先寫暫存名稱");
    // 同一個來源再傳一次，暫存名稱一樣；那個位置現在是捷徑。
    store.files.lock().unwrap().clear();
    store.links.lock().unwrap().insert(part.clone());
    let from = fake.log().len();
    assert_eq!(engine.work(work()).await.2, "");
    let log = fake.log()[from..].to_vec();
    let at = |start: &str| log.iter().position(|l| *l == format!("{start} /in/{part}"));
    let (deleted, stored) = (at("DELE"), at("STOR"));
    assert!(deleted.is_some() && deleted < stored, "{log:?}");
    assert_eq!(store.files.lock().unwrap()["a.txt"], 9000);
    engine.stop().await;
}
