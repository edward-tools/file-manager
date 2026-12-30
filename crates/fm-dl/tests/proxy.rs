//! 公司代理要 Windows 驗證（407）：只對代理回應，不對網站送。
//! 假代理只綁 127.0.0.1，網站名稱是假的，代理直接代答；不動系統的代理設定。
#![cfg(windows)]

mod common;

use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use common::*;
use fm_core::download::{Command, Connections, Item, ItemState};
use fm_dl::disk::RealDisk;
use fm_dl::winhttp::{Shared, WinHttp};

const BODY: &[u8] = b"through the proxy";
/// 最小的 NTLM 第二則訊息（伺服器的挑戰），base64。
const CHALLENGE: &str = "TlRMTVNTUAACAAAAAgACADgAAAAFgoqiAQIDBAUGBwgAAAAAAAAAABAAEAA6AAAA\
                         CgBhSgAAAA9YAAIAAgBYAAEAAgBYAAAAAAA=";

#[derive(Clone, Copy, PartialEq)]
enum Proxy {
    /// 要 NTLM：走完兩回合才放行。
    Ntlm,
    /// 要 Negotiate：收到任何權杖就放行。
    Negotiate,
    /// 只收帳號密碼。
    Basic,
    /// 不管送什麼都拒絕。
    Refuse,
    /// NTLM 代理放行後，「網站」又要求 Windows 驗證。
    SiteAsks,
    /// 同上，代理是 Negotiate（這條用目前登入的身分也走得過）。
    SiteAsksNegotiate,
}

struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

fn start(mode: Proxy) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::<Mutex<Vec<String>>>::default();
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            thread::spawn(move || {
                let _ = serve(stream, mode, &log);
            });
        }
    });
    Fake { port, seen }
}

fn credential(request: &str) -> Option<&str> {
    request.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case("proxy-authorization")
            .then(|| value.trim())
    })
}

/// 同一條連線上一個要求接一個（NTLM 認的是連線）。
fn serve(stream: TcpStream, mode: Proxy, log: &Mutex<Vec<String>>) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut authorized = false;
    loop {
        let mut request = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            if line == "\r\n" {
                break;
            }
            request.push_str(&line);
        }
        log.lock().unwrap().push(request.clone());
        let auth = credential(&request).unwrap_or("");
        let challenge = match mode {
            Proxy::Ntlm | Proxy::SiteAsks if auth.starts_with("NTLM TlRMTVNTUAAD") => None,
            Proxy::Ntlm | Proxy::SiteAsks if authorized && auth.is_empty() => None,
            Proxy::Ntlm | Proxy::SiteAsks if auth.starts_with("NTLM TlRMTVNTUAAB") => {
                Some(format!("Proxy-Authenticate: NTLM {CHALLENGE}"))
            }
            Proxy::Ntlm | Proxy::SiteAsks => Some("Proxy-Authenticate: NTLM".into()),
            Proxy::Negotiate | Proxy::SiteAsksNegotiate if auth.starts_with("Negotiate ") => None,
            Proxy::SiteAsksNegotiate if authorized && auth.is_empty() => None,
            Proxy::Negotiate | Proxy::SiteAsksNegotiate => {
                Some("Proxy-Authenticate: Negotiate".into())
            }
            Proxy::Basic => Some("Proxy-Authenticate: Basic realm=\"corp\"".into()),
            Proxy::Refuse => Some("Proxy-Authenticate: NTLM".into()),
        };
        let reply = match challenge {
            Some(header) => format!(
                "HTTP/1.1 407 Proxy Authentication Required\r\n{header}\r\n\
                 Content-Length: 0\r\nProxy-Connection: Keep-Alive\r\n\r\n"
            ),
            None if request.starts_with("CONNECT ") => {
                stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                return Ok(());
            }
            None if matches!(mode, Proxy::SiteAsks | Proxy::SiteAsksNegotiate) => {
                authorized = true;
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Negotiate\r\n\
                 WWW-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n"
                    .to_string()
            }
            None => {
                authorized = true;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    BODY.len(),
                    String::from_utf8_lossy(BODY)
                )
            }
        };
        stream.write_all(reply.as_bytes())?;
    }
}

/// 假代理上的假帳號；不是任何真的帳號。
const ACCOUNT: Option<(&str, &str)> = Some(("fm-test", "not-a-real-password"));

fn download(fake: &Fake, url: &str, account: Option<(&str, &str)>) -> (Item, Folder) {
    let folder = Folder::new();
    let proxy = format!("127.0.0.1:{}", fake.port);
    let http = Arc::new(Shared(Arc::new(
        WinHttp::with_proxy(&proxy, account).unwrap(),
    )));
    let mut engine = Harness::over(folder.state(), http, Arc::new(RealDisk), tuning());
    let new = new_download("a", url.into(), &folder, Connections::Fixed(1));
    engine.send(Command::Start(new));
    (engine.settled(), folder)
}

const URL: &str = "http://files.test.invalid/file.bin";

fn message(item: &Item) -> &str {
    match &item.state {
        ItemState::Failed { message } => message,
        other => panic!("應該失敗，卻是 {other:?}"),
    }
}

/// 網站（不是代理）一次都不可以收到身分。
fn assert_nothing_for_the_site(fake: &Fake) {
    for request in fake.seen.lock().unwrap().iter() {
        let lower = request.to_ascii_lowercase();
        assert!(
            !lower.lines().any(|l| l.starts_with("authorization:")),
            "把身分送給網站了"
        );
    }
}

#[test]
fn an_ntlm_proxy_gets_the_windows_sign_in() {
    let fake = start(Proxy::Ntlm);
    let (item, _folder) = download(&fake, URL, ACCOUNT);
    assert_eq!(item.state, ItemState::Done, "{:?}", item.note);
    assert_eq!(std::fs::read(item.file.unwrap()).unwrap(), BODY);
    assert_nothing_for_the_site(&fake);
}

#[test]
fn a_negotiate_proxy_gets_a_token() {
    let fake = start(Proxy::Negotiate);
    // 用目前登入的身分（不給帳號）。
    let (item, _folder) = download(&fake, URL, None);
    assert_eq!(item.state, ItemState::Done, "{:?}", item.note);
    assert_nothing_for_the_site(&fake);
}

#[test]
fn a_proxy_that_wants_a_password_is_explained() {
    let fake = start(Proxy::Basic);
    let (item, _folder) = download(&fake, URL, ACCOUNT);
    assert!(message(&item).contains("帳號密碼"), "{:?}", item.state);
    assert!(fake.seen.lock().unwrap().len() <= 2, "不重試");
}

#[test]
fn a_proxy_that_refuses_the_sign_in_is_explained() {
    let fake = start(Proxy::Refuse);
    let (item, _folder) = download(&fake, URL, ACCOUNT);
    assert!(message(&item).contains("代理"), "{:?}", item.state);
    assert!(fake.seen.lock().unwrap().len() <= 10, "不可以一直試");
}

#[test]
fn the_site_behind_the_proxy_never_gets_the_sign_in() {
    let fake = start(Proxy::SiteAsks);
    let (item, _folder) = download(&fake, URL, ACCOUNT);
    assert!(message(&item).contains("401"), "{:?}", item.state);
    assert_nothing_for_the_site(&fake);
}

#[test]
fn the_current_windows_identity_is_not_given_to_the_site_either() {
    let fake = start(Proxy::SiteAsksNegotiate);
    let (item, _folder) = download(&fake, URL, None);
    assert!(message(&item).contains("401"), "{:?}", item.state);
    assert_nothing_for_the_site(&fake);
}

/// 不給帳號時要先把目前身分的第一則訊息送給代理。這台電腦的登入沒有 NTLM 密碼雜湊時
/// 走不到第三則，所以只看送出去的對象。
#[test]
fn the_current_identity_starts_an_ntlm_exchange_with_the_proxy_only() {
    let fake = start(Proxy::Ntlm);
    let _ = download(&fake, URL, None);
    let seen = fake.seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|r| credential(r).is_some_and(|c| c.starts_with("NTLM TlRMTVNTUAAB")))
    );
    drop(seen);
    assert_nothing_for_the_site(&fake);
}

#[test]
fn an_encrypted_download_signs_in_to_the_proxy_first() {
    let fake = start(Proxy::Ntlm);
    let (item, _folder) = download(&fake, "https://files.test.invalid/file.bin", ACCOUNT);
    // 假代理不做 TLS，下載一定失敗；只看通道有沒有先通過代理驗證。
    assert!(matches!(item.state, ItemState::Failed { .. }));
    let seen = fake.seen.lock().unwrap();
    assert!(
        seen.iter().any(|r| r.starts_with("CONNECT ")
            && credential(r).is_some_and(|c| c.starts_with("NTLM TlRMTVNTUAAD"))),
        "{} 個要求",
        seen.len()
    );
}

#[test]
fn a_site_asking_for_windows_sign_in_gets_nothing() {
    let mut site = Site::new(payload(10));
    site.extra = vec![];
    let server = Server::start(site);
    server.fault([Fault::Status(401, None)]);
    let folder = Folder::new();
    let mut engine = Harness::start(folder.state());
    let new = new_download("a", server.url("file.bin"), &folder, Connections::Auto);
    engine.send(Command::Start(new));
    assert!(message(&engine.settled()).contains("401"));
    let requests = server.requests.lock().unwrap().join("\n").to_lowercase();
    assert!(!requests.contains("authorization:"));
}

/// 沒有代理時，網站自己回 407：不可以把它當代理回答。
#[test]
fn a_site_pretending_to_be_a_proxy_gets_nothing() {
    for scheme in ["NTLM", "Negotiate"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::<Mutex<Vec<String>>>::default();
        let log = seen.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let log = log.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut request = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line != "\r\n" {
                            request.push_str(&line);
                            continue;
                        }
                        log.lock().unwrap().push(std::mem::take(&mut request));
                        let reply = format!(
                            "HTTP/1.1 407 X\r\nProxy-Authenticate: {scheme}\r\nContent-Length: 0\r\n\r\n"
                        );
                        if stream.write_all(reply.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        let folder = Folder::new();
        let mut engine = Harness::start(folder.state());
        let url = format!("http://127.0.0.1:{port}/file.bin");
        let new = new_download("a", url, &folder, Connections::Auto);
        engine.send(Command::Start(new));
        assert!(message(&engine.settled()).contains("407"));
        for request in seen.lock().unwrap().iter() {
            assert!(
                !request.to_ascii_lowercase().contains("authorization:"),
                "{scheme}：把身分送給網站了"
            );
        }
    }
}

/// 經過代理的轉址：第二個要求也走代理，檔名照轉過去的網址。
#[test]
fn a_redirect_through_the_proxy_is_followed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::<Mutex<Vec<String>>>::default();
    let log = seen.clone();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let log = log.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line != "\r\n" {
                        request.push_str(&line);
                        continue;
                    }
                    let first = request.starts_with("GET http://files.test.invalid/start ");
                    log.lock().unwrap().push(std::mem::take(&mut request));
                    let reply = if first {
                        "HTTP/1.1 302 Found\r\nLocation: http://other.test.invalid/中.bin\r\n\
                         Content-Length: 0\r\n\r\n"
                            .to_string()
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                            BODY.len(),
                            String::from_utf8_lossy(BODY)
                        )
                    };
                    if stream.write_all(reply.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    let fake = Fake { port, seen };
    let (item, _folder) = download(&fake, "http://files.test.invalid/start", ACCOUNT);
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    assert_eq!(item.name, "中.bin");
    assert_eq!(std::fs::read(item.file.unwrap()).unwrap(), BODY);
    let seen = fake.seen.lock().unwrap();
    assert!(seen[1].starts_with("GET http://other.test.invalid/%E4%B8%AD.bin "));
    drop(seen);
    assert_nothing_for_the_site(&fake);
}
