//! HTTPS 經過公司代理：跟網站建好 TLS 之後的 407、401 是網站回的，身分不可以給它。
//! 代理與網站都只綁 127.0.0.1；網站名稱是假的，代理把通道接到本機的 TLS 伺服器。
//! 憑證只有這支測試信任，不裝進系統；也不動系統的代理設定。
#![cfg(windows)]

mod common;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use fm_dl::net::Transport;
use fm_dl::url::Url;
use fm_dl::winhttp::{Shared, WinHttp};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// 最小的 NTLM 第二則訊息（挑戰），base64。
const CHALLENGE: &str = "TlRMTVNTUAACAAAAAgACADgAAAAFgoqiAQIDBAUGBwgAAAAAAAAAABAAEAA6AAAA\
                         CgBhSgAAAA9YAAIAAgBYAAEAAgBYAAAAAAA=";
const HOST: &str = "files.test.invalid";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Wants {
    Nothing,
    Ntlm,
    Negotiate,
}

type Log = Arc<Mutex<Vec<String>>>;

fn head(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut text = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" {
            return Ok(Some(text));
        }
        text.push_str(&line);
    }
}

/// 網站：TLS 之後收到什麼都記下來，回 `reply`。
fn site(reply: String) -> (u16, Log) {
    let key = rcgen::generate_simple_self_signed(vec![HOST.to_owned()]).unwrap();
    let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![key.cert.der().clone()], private)
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Log::default();
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (config, log, reply) = (config.clone(), log.clone(), reply.clone());
            thread::spawn(move || {
                let connection = ServerConnection::new(config).unwrap();
                let mut tls = BufReader::new(StreamOwned::new(connection, stream));
                while let Ok(Some(request)) = head(&mut tls) {
                    log.lock().unwrap().push(request);
                    if tls.get_mut().write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                    let _ = tls.get_mut().flush();
                }
            });
        }
    });
    (port, seen)
}

fn pipe(mut from: impl Read, mut to: TcpStream) {
    let _ = io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

/// 代理：`CONNECT` 要先通過 `wants`，之後把通道原樣接到網站。
fn serve(stream: TcpStream, wants: Wants, site: u16, log: &Mutex<Vec<String>>) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    while let Some(request) = head(&mut reader)? {
        log.lock().unwrap().push(request.clone());
        let auth = request
            .lines()
            .find_map(|l| {
                let (key, value) = l.split_once(':')?;
                key.eq_ignore_ascii_case("proxy-authorization")
                    .then(|| value.trim().to_string())
            })
            .unwrap_or_default();
        let challenge = match wants {
            Wants::Nothing => None,
            Wants::Ntlm if auth.starts_with("NTLM TlRMTVNTUAAD") => None,
            Wants::Ntlm if auth.starts_with("NTLM TlRMTVNTUAAB") => {
                Some(format!("NTLM {CHALLENGE}"))
            }
            Wants::Ntlm => Some("NTLM".into()),
            Wants::Negotiate if auth.starts_with("Negotiate ") => None,
            Wants::Negotiate => Some("Negotiate".into()),
        };
        if let Some(challenge) = challenge {
            write!(
                stream,
                "HTTP/1.1 407 X\r\nProxy-Authenticate: {challenge}\r\n\
                 Content-Length: 0\r\nProxy-Connection: Keep-Alive\r\n\r\n"
            )?;
            continue;
        }
        if !request.starts_with("CONNECT ") {
            return Ok(());
        }
        let server = TcpStream::connect(("127.0.0.1", site))?;
        stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
        let back = server.try_clone()?;
        let down = stream.try_clone()?;
        thread::spawn(move || pipe(back, down));
        pipe(reader, server);
        return Ok(());
    }
    Ok(())
}

fn proxy(wants: Wants, site: u16) -> (u16, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Log::default();
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            thread::spawn(move || {
                let _ = serve(stream, wants, site, &log);
            });
        }
    });
    (port, seen)
}

/// 假代理上的假帳號；不是任何真的帳號。
const ACCOUNT: Option<(&str, &str)> = Some(("fm-test", "not-a-real-password"));

/// 經代理要兩次 `https://files.test.invalid/file.bin`（第二次會沿用已經通過驗證的連線），
/// 回傳兩次的結果與網站收到的要求。
fn ask(
    wants: Wants,
    account: Option<(&str, &str)>,
    reply: &str,
) -> (Vec<Result<u16, String>>, Vec<String>) {
    let (site_port, at_site) = site(reply.to_string());
    let (port, _) = proxy(wants, site_port);
    let mut http = WinHttp::with_proxy(&format!("127.0.0.1:{port}"), account).unwrap();
    http.trust_test_certificate();
    let url = Url::parse(&format!("https://{HOST}/file.bin")).unwrap();
    let http = Shared(Arc::new(http));
    let results = (0..2)
        .map(|_| {
            http.get(&url, &[])
                .map(|r| r.status)
                .map_err(|e| fm_core::download::render(&e.message))
        })
        .collect();
    let seen = at_site.lock().unwrap().clone();
    (results, seen)
}

fn assert_no_identity(seen: &[String], what: &str) {
    for request in seen {
        for line in request.to_ascii_lowercase().lines() {
            assert!(
                !line.starts_with("authorization:") && !line.starts_with("proxy-authorization:"),
                "{what}：網站收到身分了：{line}"
            );
        }
    }
}

const EVERY: [(Wants, Option<(&str, &str)>); 4] = [
    (Wants::Nothing, None),
    (Wants::Ntlm, ACCOUNT),
    (Wants::Negotiate, ACCOUNT),
    (Wants::Negotiate, None),
];

fn run_every(reply: &str, check: impl Fn(&Result<u16, String>)) {
    for (wants, account) in EVERY {
        let (results, seen) = ask(wants, account, reply);
        let what = format!("{wants:?} account={} {results:?}", account.is_some());
        println!("{what}：網站收到 {} 個要求", seen.len());
        assert_no_identity(&seen, &what);
        assert_eq!(seen.len(), 2, "{what}：每次只送一個");
        results.iter().for_each(&check);
    }
}

#[test]
fn a_site_returning_407_inside_the_tunnel_gets_nothing() {
    for scheme in ["NTLM", "Negotiate", "Basic realm=\"x\""] {
        let reply =
            format!("HTTP/1.1 407 X\r\nProxy-Authenticate: {scheme}\r\nContent-Length: 0\r\n\r\n");
        run_every(&reply, |result| {
            assert!(
                result.as_ref().is_err_and(|m| m.starts_with("網站回了")),
                "{result:?}"
            );
        });
    }
}

#[test]
fn a_site_returning_401_inside_the_tunnel_gets_nothing() {
    let reply = "HTTP/1.1 401 X\r\nWWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n\
                 Content-Length: 0\r\n\r\n";
    run_every(reply, |result| assert_eq!(result, &Ok(401)));
}

#[test]
fn an_encrypted_download_goes_through_the_proxy() {
    run_every("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", |result| {
        assert_eq!(result, &Ok(200))
    });
}
