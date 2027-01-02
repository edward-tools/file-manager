//! SFTP：`russh`＋`russh-sftp`，實作 `session.rs` 的介面。
//!
//! - 主機身分在送出任何帳密之前確認：不認得就先中止這次握手、問使用者，再重新連。
//! - 只開現代演算法；`russh` 預設清單裡的 SHA-1 `ssh-rsa` 拿掉。
//! - 一台主機一條 SSH 連線，每條「線」是上面的一個 SFTP 通道（不用再登入一次）。

use std::borrow::Cow;
use std::io::{self, SeekFrom};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use fm_core::net::{FailKind, Login as Method, Prompt, Question, RemoteKind, RemotePath};
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse as Kbd};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::AgentClient;
use russh::keys::{
    Algorithm, EcdsaCurve, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey,
    PublicKeyOrCertificate, decode_secret_key,
};
use russh::{ChannelMsg, MethodKind, Preferred, kex, mac};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File;
use russh_sftp::client::{Config, RawSftpSession, SftpSession};
use russh_sftp::protocol::{
    FileAttributes, FileType, OpenFlags, Packet, SftpHandle, SftpString, StatusCode,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::OnceCell;
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::login::Login;
use crate::session::{Codec, Fail, Link, Reader, Result, ServerCopy, Session, Sink, Stat, Writer};
use crate::stall::Stall;

const CONNECT_WAIT: Duration = Duration::from_secs(30);
/// 要了 `sftp` 子系統之後最多等回覆這麼久。有的伺服器要收到 `INIT` 才回，
/// 等不到就照樣往下送。
const SUBSYSTEM_WAIT: Duration = Duration::from_secs(10);
/// 登入成功、但伺服器不給 `sftp` 子系統。
pub(crate) fn no_sftp() -> &'static str {
    fm_core::t!(net::no_sftp)
}
/// 單一要求等多久。逾時從送出起算，排在後面的要等前面的資料走完：每秒 5 KB 的線路上
/// 兩條傳輸線加 8 個小檔同時在路上約 4 MB，要 800 秒。死掉的連線靠 keepalive 與 `Stall` 發現。
const REQUEST_SECONDS: u64 = 900;
const KEEPALIVE: Duration = Duration::from_secs(15);
/// 寫入完全沒進度這麼久就當作斷線（之後重連最多再 30 秒，合計在 120 秒內）。
const WRITE_STALL: Duration = Duration::from_secs(60);
const AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
const LARGEST_KEY_FILE: u64 = 100 * 1024;
const TRIES: usize = 3;

fn modern() -> Preferred {
    let defaults = Preferred::default();
    let ecdsa = |curve| Algorithm::Ecdsa { curve };
    Preferred {
        kex: Cow::Borrowed(&[
            kex::MLKEM768X25519_SHA256,
            kex::CURVE25519,
            kex::CURVE25519_PRE_RFC_8731,
            kex::MLKEM768NISTP256_SHA256,
            kex::ECDH_SHA2_NISTP256,
            kex::ECDH_SHA2_NISTP384,
            kex::ECDH_SHA2_NISTP521,
            kex::EXTENSION_SUPPORT_AS_CLIENT,
            kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
        ]),
        key: Cow::Owned(vec![
            Algorithm::Ed25519,
            ecdsa(EcdsaCurve::NistP256),
            ecdsa(EcdsaCurve::NistP384),
            ecdsa(EcdsaCurve::NistP521),
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha512),
            },
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha256),
            },
        ]),
        mac: Cow::Borrowed(&[
            mac::HMAC_SHA256_ETM,
            mac::HMAC_SHA512_ETM,
            mac::HMAC_SHA256,
            mac::HMAC_SHA512,
        ]),
        ..defaults
    }
}

/// 伺服器給的文字只當說明看：拿掉控制字元、限長度。
fn tidy(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn lost() -> Fail {
    Fail::lost(fm_core::t!(net::sftp_lost))
}

fn translate(error: &SftpError) -> Fail {
    match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => {
                Fail::new(FailKind::NotFound, fm_core::t!(net::sftp_not_found))
            }
            StatusCode::PermissionDenied => {
                Fail::new(FailKind::Denied, fm_core::t!(net::sftp_denied))
            }
            StatusCode::NoConnection | StatusCode::ConnectionLost => lost(),
            StatusCode::OpUnsupported => {
                Fail::new(FailKind::Unsupported, fm_core::t!(net::sftp_unsupported))
            }
            _ => Fail::other(fm_core::t!(net::sftp_failure(tidy(&status.error_message)))),
        },
        SftpError::Timeout => Fail::lost(fm_core::t!(net::sftp_timeout)),
        SftpError::Limited(_) => Fail::other(fm_core::t!(net::sftp_limited)),
        SftpError::IO(_) | SftpError::UnexpectedPacket | SftpError::UnexpectedBehavior(_) => lost(),
    }
}

fn from_io(error: &io::Error) -> Fail {
    match error.get_ref().and_then(|e| e.downcast_ref::<SftpError>()) {
        Some(inner) => translate(inner),
        None => Fail::other(fm_core::t!(net::sftp_transfer_failed(tidy(
            &error.to_string()
        )))),
    }
}

fn from_ssh(error: &russh::Error) -> Fail {
    match error {
        russh::Error::NoCommonAlgo { .. } => {
            Fail::new(FailKind::Encryption, fm_core::t!(net::old_crypto_only))
        }
        russh::Error::IO(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            Fail::new(FailKind::Unreachable, fm_core::t!(net::refused_connect))
        }
        russh::Error::ConnectionTimeout | russh::Error::KeepaliveTimeout => {
            Fail::lost(fm_core::t!(net::server_silent))
        }
        _ => Fail::lost(fm_core::t!(net::sftp_lost_or_not)),
    }
}

#[derive(Default)]
struct Seen(Option<(PublicKey, String)>);

struct HostCheck {
    /// 只接受這個指紋；`None` 全部拒絕（只是拿來看）。
    expect: Option<String>,
    seen: Arc<Mutex<Seen>>,
}

impl client::Handler for HostCheck {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, russh::Error> {
        // 沒有要求憑證，不會收到。
        let PublicKeyOrCertificate::PublicKey { key, .. } = server else {
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let accepted = self.expect.as_deref() == Some(fingerprint.as_str());
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).0 = Some((key.clone(), fingerprint));
        Ok(accepted)
    }
}

type Handle = client::Handle<HostCheck>;

async fn dial(
    host: &str,
    port: u16,
    expect: Option<String>,
) -> (std::result::Result<Handle, Fail>, Seen) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let mut config = client::Config::default();
    config.nodelay = true;
    config.keepalive_interval = Some(KEEPALIVE);
    config.keepalive_max = 3;
    config.preferred = modern();
    let handler = HostCheck {
        expect,
        seen: seen.clone(),
    };
    let connecting = async {
        let stream = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(russh::Error::from)?;
        let _ = stream.set_nodelay(true);
        let stream = Stall::new(stream, WRITE_STALL);
        client::connect_stream(Arc::new(config), stream, handler).await
    };
    let handle = match timeout(CONNECT_WAIT, connecting).await {
        Err(_) => Err(Fail::new(
            FailKind::Unreachable,
            fm_core::t!(net::unreachable_30s),
        )),
        Ok(Err(russh::Error::IO(e))) if e.kind() != io::ErrorKind::ConnectionRefused => Err(
            Fail::new(FailKind::Unreachable, fm_core::t!(net::unreachable)),
        ),
        Ok(Err(e)) => Err(from_ssh(&e)),
        Ok(Ok(handle)) => Ok(handle),
    };
    let seen = std::mem::take(&mut *seen.lock().unwrap_or_else(|e| e.into_inner()));
    (handle, seen)
}

/// 使用者自己的 `known_hosts` 只讀，只用來告訴使用者「這把你以前看過」。
fn in_known_hosts(host: &str, port: u16, key: &PublicKey) -> bool {
    let Some(home) = std::env::home_dir() else {
        return false;
    };
    let file = home.join(".ssh").join("known_hosts");
    russh::keys::known_hosts::known_host_keys_path(host, port, file).is_ok_and(|all| {
        all.iter()
            .any(|(_, known)| known.key_data() == key.key_data())
    })
}

/// 連上而且身分確認過的連線；還沒送任何帳密。
async fn verified(login: &mut Login) -> Result<Handle> {
    let (host, port) = (login.site.host.clone(), login.site.port);
    let (handle, seen) = dial(&host, port, login.site.trusted.clone()).await;
    let Some((key, fingerprint)) = seen.0 else {
        return handle;
    };
    match &login.site.trusted {
        Some(trusted) if *trusted == fingerprint => return handle,
        Some(_) => {
            return Err(Fail::new(
                FailKind::IdentityChanged,
                fm_core::t!(net::host_key_changed(&fingerprint)),
            ));
        }
        None => {}
    }
    login
        .ask(Question::HostKey {
            algorithm: key.algorithm().to_string(),
            fingerprint: fingerprint.clone(),
            known: in_known_hosts(&host, port, &key),
        })
        .await?;
    login.trust(fingerprint.clone());
    let (handle, seen) = dial(&host, port, Some(fingerprint.clone())).await;
    if seen.0.is_some_and(|(_, now)| now != fingerprint) {
        return Err(Fail::new(
            FailKind::IdentityChanged,
            fm_core::t!(net::host_key_changed_again),
        ));
    }
    handle
}

/// 使用者回答得慢，伺服器可能已經放棄這條連線（OpenSSH 預設 120 秒）。
async fn alive(handle: &mut Handle, login: &mut Login) -> Result<()> {
    if handle.is_closed() {
        *handle = verified(login).await?;
    }
    Ok(())
}

fn refused(message: impl Into<String>) -> Fail {
    Fail::new(FailKind::Login, message)
}

/// 伺服器一題一題問。`password` 只回答看起來在問密碼的那一題，而且只用一次。
async fn interactive(
    handle: &mut Handle,
    login: &mut Login,
    mut password: Option<Zeroizing<String>>,
) -> Result<bool> {
    let user = login.site.user.clone();
    let mut reason = None;
    for _ in 0..TRIES {
        let mut step = handle
            .authenticate_keyboard_interactive_start(user.clone(), None)
            .await
            .map_err(|e| from_ssh(&e))?;
        // 伺服器可能一直問；正常只有一兩輪。
        for _ in 0..10 {
            let Kbd::InfoRequest {
                instructions,
                prompts,
                ..
            } = step
            else {
                break;
            };
            let asks_password = |text: &str| {
                // i18n-ok: 比對伺服器給的提示
                text.to_ascii_lowercase().contains("password") || text.contains("密碼")
            };
            let answers: Vec<Zeroizing<String>> = match prompts.as_slice() {
                [] => Vec::new(),
                [one] if !one.echo && password.is_some() && asks_password(&one.prompt) => {
                    password.take().into_iter().collect()
                }
                _ => {
                    let intro = tidy(&instructions);
                    let questions = prompts
                        .iter()
                        .map(|p| Prompt {
                            text: format!("{intro} {}", tidy(&p.prompt)).trim().to_owned(),
                            echo: p.echo,
                        })
                        .collect();
                    login.prompts(questions, reason.clone()).await?
                }
            };
            step = handle
                .authenticate_keyboard_interactive_respond(
                    answers.iter().map(|a| a.to_string()).collect(),
                )
                .await
                .map_err(|e| from_ssh(&e))?;
        }
        match step {
            Kbd::Success => return Ok(true),
            _ if handle.is_closed() => break,
            _ => reason = Some(fm_core::t!(net::auth_retry).to_owned()),
        }
    }
    Ok(false)
}

async fn password(handle: &mut Handle, login: &mut Login) -> Result<()> {
    let user = login.site.user.clone();
    let first = handle
        .authenticate_none(user.clone())
        .await
        .map_err(|e| from_ssh(&e))?;
    let AuthResult::Failure {
        remaining_methods, ..
    } = first
    else {
        return Ok(());
    };
    let plain = remaining_methods.contains(&MethodKind::Password);
    let asked = remaining_methods.contains(&MethodKind::KeyboardInteractive);
    if !plain && !asked {
        return Err(refused(fm_core::t!(net::password_refused)));
    }
    let mut reason = None;
    for _ in 0..TRIES {
        let secret = login
            .secret(fm_core::t!(net::password_word), reason.clone())
            .await?;
        alive(handle, login).await?;
        if !plain {
            if interactive(handle, login, Some(secret)).await? {
                return Ok(());
            }
        } else {
            let result = handle
                .authenticate_password(user.clone(), secret.to_string())
                .await
                .map_err(|e| from_ssh(&e))?;
            match result {
                AuthResult::Success => return Ok(()),
                AuthResult::Failure {
                    remaining_methods,
                    partial_success: true,
                } if remaining_methods.contains(&MethodKind::KeyboardInteractive) => {
                    // 密碼對了，還要第二步。
                    if interactive(handle, login, None).await? {
                        return Ok(());
                    }
                    return Err(refused(fm_core::t!(net::second_step_failed)));
                }
                AuthResult::Failure { .. } => {}
            }
        }
        reason = Some(if login.was_stored() {
            fm_core::t!(net::stored_password_wrong).to_owned()
        } else {
            fm_core::t!(net::wrong_password).to_owned()
        });
        alive(handle, login).await?;
    }
    Err(refused(fm_core::t!(net::wrong_login)))
}

/// 金鑰或 agent 之後伺服器還要第二步。
async fn second_step(
    handle: &mut Handle,
    login: &mut Login,
    result: AuthResult,
) -> Result<Option<()>> {
    match result {
        AuthResult::Success => Ok(Some(())),
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => {
            if remaining_methods.contains(&MethodKind::KeyboardInteractive)
                && interactive(handle, login, None).await?
            {
                Ok(Some(()))
            } else {
                Err(refused(fm_core::t!(net::key_then_failed)))
            }
        }
        AuthResult::Failure { .. } => Ok(None),
    }
}

async fn read_key(path: &Path) -> Result<Zeroizing<String>> {
    let shown = path.display();
    let unreadable = || Fail::new(FailKind::KeyFile, fm_core::t!(net::key_unreadable(&shown)));
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| unreadable())?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(8 * 1024));
    file.take(LARGEST_KEY_FILE)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| unreadable())?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| Fail::new(FailKind::KeyFile, fm_core::t!(net::key_not_text(&shown))))?;
    Ok(Zeroizing::new(text.to_owned()))
}

async fn open_key(login: &mut Login, path: &Path) -> Result<PrivateKey> {
    let text = read_key(path).await?;
    let error = match decode_secret_key(&text, None) {
        Ok(key) => return Ok(key),
        Err(error) => error,
    };
    let encrypted = matches!(error, russh::keys::Error::KeyIsEncrypted)
        || text.contains("ENCRYPTED")
        || text.contains("Encryption: aes");
    if !encrypted {
        return Err(refused(fm_core::t!(net::key_format)));
    }
    let mut reason = None;
    for _ in 0..TRIES {
        let phrase = login
            .secret(fm_core::t!(net::key_passphrase), reason)
            .await?;
        // 解密要算一陣子，不要卡住其他連線。
        let (content, pass) = (text.clone(), phrase.clone());
        let decoded =
            tokio::task::spawn_blocking(move || decode_secret_key(&content, Some(&pass))).await;
        if let Ok(Ok(key)) = decoded {
            return Ok(key);
        }
        reason = Some(fm_core::t!(net::wrong_passphrase).to_owned());
    }
    Err(refused(fm_core::t!(net::wrong_key_passphrase)))
}

/// RSA 一定用 SHA-2；`None` 就是 SHA-1。
async fn rsa_hash(handle: &Handle) -> Result<Option<HashAlg>> {
    let best = handle
        .best_supported_rsa_hash()
        .await
        .map_err(|e| from_ssh(&e))?;
    Ok(Some(best.flatten().unwrap_or(HashAlg::Sha256)))
}

async fn with_key(handle: &mut Handle, login: &mut Login, path: &Path) -> Result<()> {
    let key = open_key(login, path).await?;
    alive(handle, login).await?;
    let hash = rsa_hash(handle).await?;
    let result = handle
        .authenticate_publickey(
            login.site.user.clone(),
            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
        )
        .await
        .map_err(|e| from_ssh(&e))?;
    second_step(handle, login, result)
        .await?
        .ok_or_else(|| refused(fm_core::t!(net::key_rejected)))
}

async fn with_agent(handle: &mut Handle, login: &mut Login) -> Result<()> {
    let absent = || refused(fm_core::t!(net::no_agent));
    let connecting = AgentClient::connect_named_pipe(AGENT_PIPE);
    let mut agent = timeout(Duration::from_secs(5), connecting)
        .await
        .map_err(|_| absent())?
        .map_err(|_| absent())?;
    let identities = agent.request_identities().await.map_err(|_| absent())?;
    let user = login.site.user.clone();
    // 伺服器通常只給 6 次機會。
    for identity in identities.into_iter().take(5) {
        let AgentIdentity::PublicKey { key, .. } = identity else {
            continue;
        };
        let hash = if key.algorithm().is_rsa() {
            rsa_hash(handle).await?
        } else {
            None
        };
        let result = handle
            .authenticate_publickey_with(user.clone(), key, hash, &mut agent)
            .await;
        let Ok(result) = result else {
            continue;
        };
        if second_step(handle, login, result).await?.is_some() {
            return Ok(());
        }
    }
    Err(refused(fm_core::t!(net::agent_rejected)))
}

/// SFTP 通道；記下對方有沒有把它關掉（`SftpError` 看不出是通道還是整條連線斷了）。
struct Watched {
    stream: russh::ChannelStream<client::Msg>,
    gone: Arc<AtomicBool>,
}

impl Watched {
    fn note<T>(&self, result: &Poll<io::Result<T>>, ended: bool) {
        if matches!(result, Poll::Ready(Err(_))) || ended {
            self.gone.store(true, Ordering::SeqCst);
        }
    }
}

impl AsyncRead for Watched {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let room = buffer.remaining() > 0;
        let result = Pin::new(&mut self.stream).poll_read(cx, buffer);
        let ended = room && result.is_ready() && buffer.filled().len() == before;
        self.note(&result, ended);
        result
    }
}

impl AsyncWrite for Watched {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, data);
        self.note(&result, false);
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// `gone`：對方關掉這個通道時設成 `true`（之後讀寫才發現的也算）。
async fn open_channel(handle: &Handle, gone: &Arc<AtomicBool>) -> Result<Watched> {
    let opening = async {
        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|_| Fail::other(fm_core::t!(net::no_more_channels)))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|_| lost())?;
        // 上面只是送出要求，肯不肯要看回覆。
        let reply = async {
            loop {
                match channel.wait().await {
                    Some(ChannelMsg::Success) => return Ok(()),
                    // 不可以用 `Other`：那一類 `pool` 會當成連線太多而重連、重問密碼。
                    Some(ChannelMsg::Failure) => {
                        return Err(Fail::new(FailKind::Unsupported, no_sftp()));
                    }
                    Some(ChannelMsg::Close | ChannelMsg::Eof) | None => {
                        gone.store(true, Ordering::SeqCst);
                        return Err(lost());
                    }
                    Some(_) => {}
                }
            }
        };
        if let Ok(answered) = timeout(SUBSYSTEM_WAIT, reply).await {
            answered?;
        }
        Ok(Watched {
            stream: channel.into_stream(),
            gone: gone.clone(),
        })
    };
    if handle.is_closed() {
        return Err(lost());
    }
    timeout(CONNECT_WAIT, opening)
        .await
        .unwrap_or_else(|_| Err(Fail::lost(fm_core::t!(net::server_silent))))
}

/// SSH 連線本身還在不在：再開一個通道看看（伺服器不肯開也代表還在）。
/// 不能只看 `is_closed`：剛斷線的時候可能還沒反映出來。
async fn still_there(handle: &Handle) -> bool {
    if handle.is_closed() {
        return false;
    }
    match timeout(SUBSYSTEM_WAIT, handle.channel_open_session()).await {
        Ok(Ok(channel)) => {
            let _ = channel.close().await;
            true
        }
        Ok(Err(russh::Error::ChannelOpenFailure(_))) => true,
        _ => false,
    }
}

fn settings() -> Config {
    Config {
        request_timeout_secs: REQUEST_SECONDS,
        ..Config::default()
    }
}

/// 伺服器在握手時宣告的擴充。
#[derive(Clone, Copy)]
struct Extensions {
    posix: bool,
    copy: bool,
}

/// 列目錄與 `copy-data` 用的低階工作階段。
async fn open_raw(handle: &Handle, gone: &Arc<AtomicBool>) -> Result<(RawSftpSession, Extensions)> {
    let stream = open_channel(handle, gone).await?;
    let raw = RawSftpSession::new_with_config(stream, settings());
    let version = raw.init().await.map_err(|e| translate(&e))?;
    let has = |name: &str| version.extensions.get(name).is_some_and(|v| v == "1");
    let extensions = Extensions {
        posix: has("posix-rename@openssh.com"),
        copy: has("copy-data"),
    };
    Ok((raw, extensions))
}

pub async fn connect(login: &mut Login) -> Result<Arc<dyn Link>> {
    let mut handle = verified(login).await?;
    match login.site.login.clone() {
        Method::Password => password(&mut handle, login).await?,
        Method::Key(path) => with_key(&mut handle, login, &path).await?,
        Method::Agent => with_agent(&mut handle, login).await?,
    }
    let gone = Arc::default();
    let extensions = match open_raw(&handle, &gone).await {
        Ok((_, extensions)) => extensions,
        // 通道被關掉、連線還在：子程式根本不存在（Dropbear 沒有 sftp-server 會先回成功）。
        // 只有第一次連線這樣判斷；之後開的線被關不算沒開 SFTP。
        Err(_) if gone.load(Ordering::SeqCst) && still_there(&handle).await => {
            return Err(Fail::new(FailKind::Unsupported, no_sftp()));
        }
        Err(fail) => return Err(fail),
    };
    Ok(Arc::new(SftpLink {
        handle: Arc::new(handle),
        codec: Codec(login.site.encoding),
        extensions,
    }))
}

struct SftpLink {
    handle: Arc<Handle>,
    codec: Codec,
    extensions: Extensions,
}

#[async_trait]
impl Link for SftpLink {
    async fn open(&self) -> Result<Box<dyn Session>> {
        let stream = open_channel(&self.handle, &Arc::default()).await?;
        let sftp = SftpSession::new_with_config(stream, settings())
            .await
            .map_err(|e| translate(&e))?;
        Ok(Box::new(SftpLine {
            handle: self.handle.clone(),
            sftp: Arc::new(sftp),
            raw: Arc::default(),
            codec: self.codec,
            extensions: self.extensions,
        }))
    }

    fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    async fn close(&self) {
        let bye = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "");
        let _ = timeout(Duration::from_secs(2), bye).await;
    }
}

struct SftpLine {
    handle: Arc<Handle>,
    sftp: Arc<SftpSession>,
    /// 第一次列目錄或 `copy-data` 才開；`fork` 出來的共用同一個。
    raw: Arc<OnceCell<Arc<RawSftpSession>>>,
    codec: Codec,
    extensions: Extensions,
}

impl SftpLine {
    async fn raw(&self) -> Result<Arc<RawSftpSession>> {
        self.raw
            .get_or_try_init(|| async {
                Ok(Arc::new(open_raw(&self.handle, &Arc::default()).await?.0))
            })
            .await
            .cloned()
    }

    fn wire(&self, path: &RemotePath) -> Result<SftpString> {
        self.codec
            .encode(path.as_str())
            .map(SftpString::from)
            .ok_or_else(|| Fail::other(fm_core::t!(net::unencodable_name)))
    }
}

fn kind(attributes: &FileAttributes) -> RemoteKind {
    match attributes.file_type() {
        FileType::Dir => RemoteKind::Folder,
        FileType::File => RemoteKind::File,
        FileType::Symlink => RemoteKind::Link,
        FileType::Other => RemoteKind::Other,
    }
}

#[async_trait]
impl Session for SftpLine {
    async fn home(&mut self) -> Result<RemotePath> {
        let real = self
            .sftp
            .canonicalize(".")
            .await
            .map_err(|e| translate(&e))?;
        self.codec
            .decode(real.as_bytes())
            .and_then(|text| RemotePath::parse(&text))
            .ok_or_else(|| Fail::other(fm_core::t!(net::start_unreadable)))
    }

    async fn list(&mut self, folder: &RemotePath, sink: &mut Sink<'_>) -> Result<()> {
        let wire = self.wire(folder)?;
        let raw = self.raw().await?;
        let codec = self.codec;
        let handle = raw.opendir(wire).await.map_err(|e| translate(&e))?.handle;
        let result = loop {
            match raw.readdir(handle.clone()).await {
                Ok(names) => {
                    let batch = names
                        .files
                        .into_iter()
                        .filter_map(|file| {
                            codec.entry(
                                folder,
                                file.filename.as_bytes(),
                                kind(&file.attrs),
                                file.attrs.size,
                                file.attrs.mtime.map(i64::from),
                                false,
                            )
                        })
                        .collect();
                    if !sink(batch) {
                        break Ok(());
                    }
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
                Err(e) => break Err(translate(&e)),
            }
        };
        let _ = raw.close(handle).await;
        result
    }

    async fn stat(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        match self.sftp.symlink_metadata(self.wire(path)?).await {
            Ok(found) => Ok(Some(Stat {
                kind: kind(&found),
                size: found.size,
                modified: found.mtime.map(i64::from),
            })),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(None),
            Err(e) => Err(translate(&e)),
        }
    }

    async fn make_folder(&mut self, path: &RemotePath) -> Result<()> {
        let wire = self.wire(path)?;
        self.sftp.create_dir(wire).await.map_err(|e| translate(&e))
    }

    async fn rename(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        let (from, to) = (self.wire(from)?, self.wire(to)?);
        self.sftp.rename(from, to).await.map_err(|e| translate(&e))
    }

    fn can_replace(&self) -> bool {
        self.extensions.posix
    }

    async fn replace(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        let (from, to) = (self.wire(from)?, self.wire(to)?);
        match self.sftp.posix_rename(from, to).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(Fail::new(
                FailKind::Unsupported,
                fm_core::t!(net::no_direct_replace),
            )),
            Err(e) => Err(translate(&e)),
        }
    }

    async fn remove_file(&mut self, path: &RemotePath) -> Result<()> {
        let wire = self.wire(path)?;
        self.sftp.remove_file(wire).await.map_err(|e| translate(&e))
    }

    async fn remove_folder(&mut self, path: &RemotePath) -> Result<()> {
        let wire = self.wire(path)?;
        self.sftp.remove_dir(wire).await.map_err(|e| translate(&e))
    }

    async fn reader(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Reader>> {
        let wire = self.wire(path)?;
        let mut file = self.sftp.open(wire).await.map_err(|e| translate(&e))?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))
                .await
                .map_err(|e| from_io(&e))?;
        }
        Ok(Box::new(SftpFile(file)))
    }

    async fn writer(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Writer>> {
        let wire = self.wire(path)?;
        let flags = if offset == 0 {
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
        } else {
            OpenFlags::WRITE
        };
        let mut file = self
            .sftp
            .open_with_flags(wire, flags)
            .await
            .map_err(|e| translate(&e))?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))
                .await
                .map_err(|e| from_io(&e))?;
        }
        Ok(Box::new(SftpFile(file)))
    }

    async fn overwriter(&mut self, path: &RemotePath) -> Result<Box<dyn Writer>> {
        let wire = self.wire(path)?;
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE;
        let file = self
            .sftp
            .open_with_flags(wire, flags)
            .await
            .map_err(|e| translate(&e))?;
        Ok(Box::new(SftpFile(file)))
    }

    async fn set_modified(&mut self, path: &RemotePath, seconds: i64) -> Result<()> {
        let Ok(seconds) = u32::try_from(seconds) else {
            return Ok(());
        };
        let mut attributes = FileAttributes::empty();
        attributes.atime = Some(seconds);
        attributes.mtime = Some(seconds);
        let wire = self.wire(path)?;
        match self
            .sftp
            .set_metadata(wire, attributes)
            .await
            .map_err(|e| translate(&e))
        {
            Err(fail) if fail.lost => Err(fail),
            _ => Ok(()),
        }
    }

    async fn keep_mode(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        let (from, to) = (self.wire(from)?, self.wire(to)?);
        let found = match self.sftp.symlink_metadata(from).await {
            Ok(found) => found,
            Err(e) => {
                let fail = translate(&e);
                return if fail.lost { Err(fail) } else { Ok(()) };
            }
        };
        // 捷徑自己的權限不算數。
        let Some(mode) = found
            .permissions
            .filter(|_| kind(&found) == RemoteKind::File)
        else {
            return Ok(());
        };
        let mut attributes = FileAttributes::empty();
        attributes.permissions = Some(mode & 0o777);
        match self.sftp.set_metadata(to, attributes).await {
            Err(e) if translate(&e).lost => Err(translate(&e)),
            _ => Ok(()),
        }
    }

    fn fork(&self) -> Option<Box<dyn Session>> {
        Some(Box::new(SftpLine {
            handle: self.handle.clone(),
            sftp: self.sftp.clone(),
            raw: self.raw.clone(),
            codec: self.codec,
            extensions: self.extensions,
        }))
    }

    async fn real_path(&mut self, path: &RemotePath) -> Result<Option<RemotePath>> {
        let real = self
            .sftp
            .canonicalize(self.wire(path)?)
            .await
            .map_err(|e| translate(&e))?;
        Ok(self
            .codec
            .decode(real.as_bytes())
            .and_then(|text| RemotePath::parse(&text)))
    }

    async fn server_copy(
        &mut self,
        from: &RemotePath,
        to: &RemotePath,
    ) -> Result<Option<Box<dyn ServerCopy>>> {
        if !self.extensions.copy {
            return Ok(None);
        }
        let (from, to) = (self.wire(from)?, self.wire(to)?);
        let raw = match self.raw().await {
            Ok(raw) => raw,
            // 伺服器不肯再開一個通道：照舊邊讀邊寫。
            Err(fail) if !fail.lost => return Ok(None),
            Err(fail) => return Err(fail),
        };
        let read = raw
            .open(from, OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(|e| translate(&e))?
            .handle;
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        match raw.open(to, flags, FileAttributes::empty()).await {
            Ok(write) => Ok(Some(Box::new(CopyData {
                raw,
                read,
                write: write.handle,
            }))),
            Err(e) => {
                let _ = raw.close(read).await;
                Err(translate(&e))
            }
        }
    }
}

struct CopyData {
    raw: Arc<RawSftpSession>,
    read: SftpHandle,
    write: SftpHandle,
}

/// `copy-data` 的內容：讀的把手、起點、長度、寫的把手、起點。
fn copy_data_request(read: &[u8], write: &[u8], offset: u64, length: u64) -> Vec<u8> {
    let mut data = Vec::with_capacity(read.len() + write.len() + 32);
    let text = |data: &mut Vec<u8>, bytes: &[u8]| {
        data.extend((bytes.len() as u32).to_be_bytes());
        data.extend(bytes);
    };
    text(&mut data, read);
    data.extend(offset.to_be_bytes());
    data.extend(length.to_be_bytes());
    text(&mut data, write);
    data.extend(offset.to_be_bytes());
    data
}

#[async_trait]
impl ServerCopy for CopyData {
    async fn step(&mut self, offset: u64, length: u64) -> Result<bool> {
        let data = copy_data_request(self.read.as_bytes(), self.write.as_bytes(), offset, length);
        match self.raw.extended("copy-data", data).await {
            Ok(Packet::Status(status)) => match status.status_code {
                StatusCode::Ok => Ok(true),
                StatusCode::OpUnsupported => Ok(false),
                // 起點已經在檔尾之後：來源變短了。
                StatusCode::Eof => Err(Fail::other(fm_core::t!(net::copy_source_changed))),
                _ => Err(translate(&SftpError::Status(status))),
            },
            Ok(_) => Err(lost()),
            Err(e) => Err(translate(&e)),
        }
    }

    async fn finish(self: Box<Self>) -> Result<()> {
        let Self { raw, read, write } = *self;
        let _ = raw.close(read).await;
        raw.close(write)
            .await
            .map(|_| ())
            .map_err(|e| translate(&e))
    }
}

struct SftpFile(File);

#[async_trait]
impl Reader for SftpFile {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.0.read(buffer).await.map_err(|e| from_io(&e))
    }

    async fn finish(mut self: Box<Self>) -> Result<()> {
        self.0.shutdown().await.map_err(|e| from_io(&e))
    }
}

#[async_trait]
impl Writer for SftpFile {
    async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.0.write_all(data).await.map_err(|e| from_io(&e))
    }

    async fn finish(mut self: Box<Self>) -> Result<()> {
        // 等所有寫入與關檔的回覆；不額外要求 fsync。
        self.0.shutdown().await.map_err(|e| from_io(&e))
    }
}
