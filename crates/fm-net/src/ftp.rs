//! FTP 與 FTPS（明確、隱含），照 `session.rs` 的介面。
//!
//! - 每個 `Session` 是一條控制連線，有自己的 `ClientConfig`（資料連線沿用它的工作階段）。
//! - TLS 1.3 下資料連線拿不到新票券的伺服器（ProFTPD）改用 1.2：連上後先列一次目錄判斷，
//!   之後遇到 425／522 再退一次當保險。
//! - 資料連線出錯的控制連線不再用（回覆順序對不上），回 `lost` 讓上層重開。
//! - 被動模式 `EPSV` 優先；`PASV` 回的 IP 一律不用，連控制連線的同一台主機。
//! - 不做主動模式。

mod list;
mod tls;

use std::collections::HashSet;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use fm_core::net::{
    Answer, FailKind, Login as Method, Protocol, Question, RemoteEntry, RemoteKind, RemotePath,
    TlsVersion,
};
use suppaftp::tokio::{AsyncRustlsStream, ImplAsyncFtpStream, TransferStream};
use suppaftp::types::FileType;
use suppaftp::{Encoding, FtpError, Mode, Status};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use crate::login::Login;
use crate::session::{Codec, Fail, Link, Reader, Result, Session, Sink, Stat, Writer};
use list::Line;
use tls::{Connector, Rejected, Trust, Verifier};

type Ftp = ImplAsyncFtpStream<AsyncRustlsStream>;
type FtpResult<T> = std::result::Result<T, FtpError>;

/// TCP 連線。
const CONNECT: Duration = Duration::from_secs(20);
/// 控制連線上的一問一答。
const REPLY: Duration = Duration::from_secs(30);
/// 資料連線多久沒有任何進展算斷了。
const IDLE: Duration = Duration::from_secs(60);
/// 傳完等伺服器的結果（慢線路上系統緩衝還要送一陣子）。
const DONE: Duration = Duration::from_secs(180);
/// 列目錄一行最多多長。
/// 一次寫出的量。
const PIECE: usize = 16 * 1024;
const MAX_LINE: u64 = 64 * 1024;
const BATCH: usize = 200;

fn too_many_text() -> &'static str {
    fm_core::t!(net::too_many)
}

/// 讓 suppaftp 原封不動傳位元組：每個位元組對成一個字元。實際的檔名編碼由 `Codec` 做。
#[derive(Debug)]
struct Wire;

impl Encoding for Wire {
    fn decode(&self, bytes: &[u8]) -> String {
        to_wire(bytes)
    }

    fn encode(&self, text: &str) -> io::Result<Vec<u8>> {
        from_wire(text)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, fm_core::t!(net::not_bytes)))
    }
}

fn to_wire(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn from_wire(text: &str) -> Option<Vec<u8>> {
    text.chars().map(|c| u8::try_from(c).ok()).collect()
}

/// 登入一條控制連線需要的東西。
struct Target {
    protocol: Protocol,
    host: String,
    port: u16,
    codec: Codec,
    /// 使用者確認過的憑證指紋。
    pin: Option<String>,
    user: String,
    password: Zeroizing<String>,
}

impl Target {
    /// 伺服器的文字可能把我們送的東西照抄回來。
    fn redact(&self, text: String) -> String {
        if self.password.len() >= 3 {
            text.replace(self.password.as_str(), "***")
        } else {
            text
        }
    }
}

type Report = Box<dyn Fn(TlsVersion) + Send + Sync>;

/// 同一台主機的各條線共用。
struct Shared {
    only12: AtomicBool,
    epsv: AtomicBool,
    /// `LIST -a` 可用（看得到點開頭的檔）。
    list_all: AtomicBool,
    closed: AtomicBool,
    /// 改用 TLS 1.2 時告訴畫面。
    report: std::sync::Mutex<Option<Report>>,
}

#[derive(Clone, Copy, Default)]
struct Caps {
    /// `MLSD`、`MLST`。
    mlst: bool,
    mdtm: bool,
    mfmt: bool,
}

/// 這條控制連線開過幾次資料連線：分得出 425 是要埠的時候回的，還是之後。
type Opened = Arc<AtomicUsize>;

/// `EPSV`／`PASV` 本身回 425 時重新要埠的次數與間隔。ProFTPD 的被動埠範圍小、剛用過時
/// 會回 `425 EPSV: Address already in use`。
const PORT_RETRIES: u32 = 3;
const PORT_WAIT: Duration = Duration::from_millis(500);

/// 開資料連線的指令（`$call`，每次重試整段重做）。還沒開資料連線就回 425 才重試；
/// 整個 future 被丟掉（取消）時，等待也跟著停。
macro_rules! asking_port {
    ($opened:expr, $call:expr) => {{
        let mut tries = 0;
        loop {
            let before = $opened.load(Ordering::SeqCst);
            let result = $call;
            if tries < PORT_RETRIES
                && matches!(&result, Err(FtpError::UnexpectedResponse(r)) if r.status.code() == 425)
                && $opened.load(Ordering::SeqCst) == before
            {
                tries += 1;
                tokio::time::sleep(PORT_WAIT).await;
                continue;
            }
            break result;
        }
    }};
}

struct Conn {
    ftp: Ftp,
    opened: Opened,
    tls: Option<Connector>,
    caps: Caps,
}

/// 錯誤分類與「這條線還能不能用」。`Session`、`Reader`、`Writer` 共用。
#[derive(Clone)]
struct Ctx {
    target: Arc<Target>,
    shared: Arc<Shared>,
    dead: Arc<AtomicBool>,
    tls13: bool,
    tls: Option<Connector>,
}

impl Ctx {
    fn alive(&self) -> Result<()> {
        if self.dead.load(Ordering::SeqCst) || self.shared.closed.load(Ordering::SeqCst) {
            return Err(Fail::lost(fm_core::t!(net::connection_dropped)));
        }
        Ok(())
    }

    fn kill(&self) {
        self.dead.store(true, Ordering::SeqCst);
    }

    fn fail(&self, error: FtpError) -> Fail {
        if self.tls13
            && data_refused(&error)
            && !self.shared.only12.swap(true, Ordering::SeqCst)
            && let Ok(report) = self.shared.report.lock()
            && let Some(report) = report.as_ref()
        {
            report(TlsVersion::Only12);
        }
        let fail = certificate(classify(&error, &self.target), &error, self.tls.as_ref());
        if fail.lost {
            self.kill();
        }
        fail
    }
}

/// 資料連線被拒：TLS 1.3 下多半是工作階段沒沿用。
fn data_refused(error: &FtpError) -> bool {
    match error {
        FtpError::SecureError(_) => true,
        FtpError::UnexpectedResponse(r) => matches!(r.status.code(), 425 | 522),
        _ => false,
    }
}

/// 資料連線的握手是被憑證擋下來的：歸到憑證那一類。控制連線用同一個檢查器而且通過了，
/// 所以有擋下紀錄就是資料連線的。
fn certificate(fail: Fail, error: &FtpError, tls: Option<&Connector>) -> Fail {
    match error {
        FtpError::SecureError(_) if tls.is_some_and(Connector::rejected) => Fail {
            kind: FailKind::Certificate,
            ..fail
        },
        _ => fail,
    }
}

fn reply_text(body: &[u8], target: &Target) -> String {
    let text: String = target
        .codec
        .lossy(body)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // 先遮再截斷：截在密碼中間就遮不掉了。
    let text: String = target.redact(text).chars().take(300).collect();
    text.trim().to_owned()
}

fn too_many(code: u32, text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    matches!(code, 421 | 530)
        && [
            "too many",
            "maximum number",
            "max clients",
            "connection limit",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

fn classify(error: &FtpError, target: &Target) -> Fail {
    match error {
        FtpError::ConnectionError(e) if e.kind() == io::ErrorKind::TimedOut => {
            Fail::lost(fm_core::t!(net::server_silent))
        }
        FtpError::ConnectionError(e) => {
            Fail::lost(fm_core::t!(net::connection_dropped_kind(e.kind())))
        }
        FtpError::SecureError(e) => Fail {
            kind: FailKind::Encryption,
            message: fm_core::t!(net::data_tls_failed(target.redact(e.clone()))),
            lost: true,
        },
        FtpError::UnexpectedResponse(r) => {
            let code = r.status.code();
            let text = reply_text(&r.body, target);
            let lower = text.to_ascii_lowercase();
            if too_many(code, &text) {
                // `Other` 且沒斷線：上層據此少開一條傳輸線
                // 登入階段也會走到這裡，所以不帶伺服器原文
                return Fail::other(too_many_text());
            }
            // vsftpd 的工作行程出事時回 `500 OOPS:`，那條連線就沒了
            if code == 500 && lower.contains("oops") {
                return Fail::lost(fm_core::t!(net::server_closed(&text)));
            }
            match code {
                421 => Fail::lost(fm_core::t!(net::server_closed(&text))),
                425 | 426 => Fail::lost(fm_core::t!(net::data_failed(&text))),
                522 => Fail::lost(fm_core::t!(net::data_refused(&text))),
                530 => Fail::new(FailKind::Login, fm_core::t!(net::login_refused_530)),
                452 | 552 => Fail::other(fm_core::t!(net::server_full(&text))),
                500 | 502 | 504 => Fail::new(
                    FailKind::Unsupported,
                    fm_core::t!(net::not_supported_text(&text)),
                ),
                450 | 550 | 553 => {
                    let kind = if lower.contains("denied") || lower.contains("permission") {
                        FailKind::Denied
                    } else if lower.contains("no such") || lower.contains("not found") {
                        FailKind::NotFound
                    } else if code == 553 {
                        FailKind::Denied
                    } else {
                        FailKind::Other
                    };
                    Fail::new(kind, fm_core::t!(net::server_refused(&text)))
                }
                _ => Fail::other(fm_core::t!(net::server_error(&text))),
            }
        }
        FtpError::BadResponse => Fail::lost(fm_core::t!(net::ftp_garbled)),
        other => Fail::other(target.redact(fm_core::t!(net::ftp_error(&other)))),
    }
}

async fn timed<T>(limit: Duration, work: impl Future<Output = FtpResult<T>>) -> FtpResult<T> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(FtpError::ConnectionError(io::ErrorKind::TimedOut.into())))
}

enum Dial {
    /// 憑證沒通過，還沒送出任何帳密。
    Certificate(Rejected),
    Fail(Fail),
}

impl From<Fail> for Dial {
    fn from(fail: Fail) -> Self {
        Self::Fail(fail)
    }
}

/// 連上、（FTPS）加密好。**還沒登入。**
async fn dial(
    target: &Target,
    shared: &Shared,
) -> std::result::Result<(Ftp, Option<Connector>, Opened), Dial> {
    let host = target.host.trim_start_matches('[').trim_end_matches(']');
    let unreachable = |why: String| {
        Fail::new(
            FailKind::Unreachable,
            fm_core::t!(net::cant_connect(&host, &target.port, &why)),
        )
    };
    let stream = tokio::time::timeout(CONNECT, TcpStream::connect((host, target.port)))
        .await
        .map_err(|_| unreachable(fm_core::t!(net::timed_out).into()))?
        .map_err(|e| unreachable(e.kind().to_string()))?;
    let _ = stream.set_nodelay(true);

    let (ftp, connector) = if target.protocol == Protocol::Ftp {
        let ftp = timed(REPLY, Ftp::connect_with_stream(stream))
            .await
            .map_err(|e| classify(&e, target))?;
        (ftp, None)
    } else {
        let trust = match &target.pin {
            Some(pin) => Trust::Pinned(pin.clone()),
            None => tls::system_trust().map_err(|e| Fail::new(FailKind::Encryption, e))?,
        };
        let verifier = Verifier::new(trust);
        let connector = Connector::new(verifier.clone(), shared.only12.load(Ordering::SeqCst))
            .map_err(|e| Fail::new(FailKind::Encryption, e))?;
        // 加密這一段的任何失敗都停下來，不退回明文。
        let refused = |e: FtpError| match (verifier.rejected(), &e) {
            (Some(certificate), _) => Dial::Certificate(certificate),
            (None, FtpError::ConnectionError(_)) => Dial::Fail(classify(&e, target)),
            (None, _) if matches!(&e, FtpError::UnexpectedResponse(r) if r.status.code() == 421) => {
                Dial::Fail(classify(&e, target))
            }
            (None, _) => {
                let why = match &e {
                    FtpError::UnexpectedResponse(r) => reply_text(&r.body, target),
                    other => other.to_string(),
                };
                Dial::Fail(Fail::new(
                    FailKind::Encryption,
                    fm_core::t!(net::tls_failed(&why)),
                ))
            }
        };
        let ftp = if target.protocol == Protocol::FtpsExplicit {
            let plain = timed(REPLY, Ftp::connect_with_stream(stream))
                .await
                .map_err(|e| classify(&e, target))?;
            // AUTH TLS、握手、PBSZ 0、PROT P
            timed(REPLY, plain.into_secure(connector.clone(), host))
                .await
                .map_err(refused)?
        } else {
            let secured = Ftp::connect_secure_implicit_with_stream(stream, connector.clone(), host);
            let mut ftp = timed(REPLY, secured).await.map_err(refused)?;
            // suppaftp 在隱含模式不送這兩個
            for command in ["PBSZ 0", "PROT P"] {
                timed(REPLY, ftp.custom_command(command, &[Status::CommandOk]))
                    .await
                    .map_err(refused)?;
            }
            ftp
        };
        (ftp, Some(connector))
    };

    let opened = Opened::default();
    let count = opened.clone();
    let mut ftp = ftp.passive_stream_builder(move |address| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            timed(CONNECT, async {
                TcpStream::connect(address)
                    .await
                    .map_err(FtpError::ConnectionError)
            })
            .await
        })
    });
    ftp.set_encoding(Wire).await;
    // PASV 回的 IP（可能是內網或別台）一律換成控制連線的主機
    ftp.set_passive_nat_workaround(true);
    ftp.set_mode(if shared.epsv.load(Ordering::SeqCst) {
        Mode::ExtendedPassive
    } else {
        Mode::Passive
    });
    Ok((ftp, connector, opened))
}

/// 「自動」用：對方是不是用 TLS 回話（憑證信不信任都算）。只做握手，之後就斷。
pub(crate) async fn answers_tls(stream: TcpStream, host: &str) -> bool {
    // 釘一個不可能符合的指紋：收到憑證就停，不會往下走。
    let verifier = Verifier::new(Trust::Pinned(String::new()));
    let Ok(connector) = Connector::new(verifier.clone(), false) else {
        return false;
    };
    match connector.handshake(host, stream).await {
        Ok(()) => true,
        Err(error) => {
            // 版本或演算法談不攏也是 TLS；看不懂的內容與斷線才不是。
            verifier.rejected().is_some()
                || matches!(
                    error.get_ref().and_then(|e| e.downcast_ref()),
                    Some(
                        rustls::Error::AlertReceived(_)
                            | rustls::Error::PeerIncompatible(_)
                            | rustls::Error::PeerMisbehaved(_)
                    )
                )
        }
    }
}

/// 登入階段的失敗：伺服器的文字可能把密碼照抄回來，只留代碼。
fn login_failure(error: &FtpError, target: &Target) -> Fail {
    let fail = classify(error, target);
    match error {
        FtpError::UnexpectedResponse(r) if !fail.message.starts_with(too_many_text()) => Fail {
            message: fm_core::t!(net::login_refused(r.status.code())),
            ..fail
        },
        _ => fail,
    }
}

async fn sign_in(ftp: &mut Ftp, user: &str, password: &str) -> FtpResult<()> {
    let user = to_wire(user.as_bytes());
    let password = Zeroizing::new(to_wire(password.as_bytes()));
    timed(REPLY, ftp.login(user.as_str(), password.as_str())).await
}

/// 登入後：問功能、開 UTF-8、二進位。
async fn setup(
    mut ftp: Ftp,
    tls: Option<Connector>,
    opened: Opened,
    target: &Target,
) -> Result<Conn> {
    let mut caps = Caps::default();
    let mut utf8 = false;
    match timed(REPLY, ftp.feat()).await {
        Ok(features) => {
            for name in features.keys() {
                match name.to_ascii_uppercase().as_str() {
                    "MLST" | "MLSD" => caps.mlst = true,
                    "MDTM" => caps.mdtm = true,
                    "MFMT" => caps.mfmt = true,
                    "UTF8" => utf8 = true,
                    _ => {}
                }
            }
        }
        Err(FtpError::UnexpectedResponse(_)) => {}
        Err(e) => return Err(classify(&e, target)),
    }
    if utf8 && target.codec.0 == fm_core::net::NameEncoding::Utf8 {
        match timed(REPLY, ftp.opts("UTF8", Some("ON"))).await {
            Ok(()) | Err(FtpError::UnexpectedResponse(_)) => {}
            Err(e) => return Err(classify(&e, target)),
        }
    }
    timed(REPLY, ftp.transfer_type(FileType::Binary))
        .await
        .map_err(|e| classify(&e, target))?;
    Ok(Conn {
        ftp,
        opened,
        tls,
        caps,
    })
}

/// 用存好的帳密開一條新的控制連線。
async fn fresh(target: &Target, shared: &Shared) -> Result<Conn> {
    let (mut ftp, tls, opened) = dial(target, shared).await.map_err(|e| match e {
        Dial::Certificate(_) => {
            Fail::new(FailKind::IdentityChanged, fm_core::t!(net::cert_changed))
        }
        Dial::Fail(fail) => fail,
    })?;
    sign_in(&mut ftp, &target.user, &target.password)
        .await
        .map_err(|e| login_failure(&e, target))?;
    setup(ftp, tls, opened, target).await
}

/// 讀一個列目錄指令的資料連線，一行一行交出去（去掉行尾）。
async fn read_lines(
    ftp: &mut Ftp,
    opened: &Opened,
    command: &str,
    line: &mut (dyn FnMut(&[u8]) + Send),
) -> FtpResult<usize> {
    let opening = [Status::AboutToSend, Status::AlreadyOpen];
    let (_, stream) = asking_port!(
        opened,
        timed(REPLY, ftp.custom_data_command(command, &opening)).await
    )?;
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    let mut count = 0;
    loop {
        buffer.clear();
        let mut limited = (&mut reader).take(MAX_LINE);
        match tokio::time::timeout(IDLE, limited.read_until(b'\n', &mut buffer)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(_)) => {}
            // 有些伺服器不送 close_notify；完不完整看控制連線的回覆
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Ok(Err(e)) => return Err(FtpError::ConnectionError(e)),
            Err(_) => return Err(FtpError::ConnectionError(io::ErrorKind::TimedOut.into())),
        }
        if buffer.len() as u64 >= MAX_LINE && !buffer.ends_with(b"\n") {
            return Err(FtpError::BadResponse);
        }
        let text = buffer.strip_suffix(b"\n").unwrap_or(&buffer);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        if !text.is_empty() {
            count += 1;
            line(text);
        }
    }
    timed(DONE, reader.into_inner().finish()).await?;
    Ok(count)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 目前資料夾（已經 `CWD` 過去）的每一行，解析好交出去。
async fn read_folder(
    conn: &mut Conn,
    shared: &Shared,
    item: &mut (dyn FnMut(Line) + Send),
) -> FtpResult<()> {
    if conn.caps.mlst {
        read_lines(&mut conn.ftp, &conn.opened, "MLSD", &mut |l| {
            item(list::mlsd(l))
        })
        .await?;
        return Ok(());
    }
    let now = now();
    let mut parse = |l: &[u8]| item(list::list(l, now));
    let all = shared.list_all.load(Ordering::SeqCst);
    if all {
        match read_lines(&mut conn.ftp, &conn.opened, "LIST -a", &mut parse).await {
            Ok(0) => {}
            Ok(_) => return Ok(()),
            Err(FtpError::UnexpectedResponse(r)) if matches!(r.status.code(), 500..=599) => {}
            Err(e) => return Err(e),
        }
    }
    // 不認得 `-a` 的伺服器（當成檔名、回空的或錯誤）
    let count = read_lines(&mut conn.ftp, &conn.opened, "LIST", &mut parse).await?;
    if all && count > 0 {
        shared.list_all.store(false, Ordering::SeqCst);
    }
    Ok(())
}

/// Unix 的捷徑權限一定是 0777；有回權限而且不是 0777 就不必再確認。
fn cannot_be_link(facts: &[u8]) -> bool {
    let text = facts.to_ascii_lowercase();
    text.split(|&b| b == b';')
        .find_map(|f| f.strip_prefix(b"unix.mode="))
        .is_some_and(|mode| !mode.ends_with(b"777"))
}

fn entry(codec: Codec, folder: &RemotePath, line: Line) -> Option<RemoteEntry> {
    match line {
        Line::Item(i) => codec.entry(folder, &i.name, i.kind, i.size, i.modified, i.approximate),
        // 看不懂的行：只顯示、不能操作（沒有 `path`，上層也就刪不掉整個資料夾）
        Line::Unknown(raw) => Some(RemoteEntry {
            name: codec.lossy(&raw),
            path: None,
            kind: RemoteKind::Other,
            size: None,
            modified: None,
            approximate_time: true,
        }),
        Line::Skip => None,
    }
}

/// 上層清單裡名稱一模一樣的、只差大小寫的。
type Listed = (Option<list::Item>, Option<list::Item>);

struct FtpSession {
    conn: Conn,
    ctx: Ctx,
    /// 對照問出「分大小寫」的資料夾：之後清單裡沒有一模一樣的就是沒有。
    case_matters: HashSet<RemotePath>,
}

/// 同一個資料夾裡，新舊名稱只差大小寫。
fn only_case(from: &RemotePath, to: &RemotePath) -> bool {
    from != to
        && from.parent() == to.parent()
        && from.name().map(str::to_lowercase) == to.name().map(str::to_lowercase)
}

impl FtpSession {
    fn new(conn: Conn, target: Arc<Target>, shared: Arc<Shared>) -> Self {
        let tls13 = conn.tls.as_ref().is_some_and(Connector::is_tls13);
        let tls = conn.tls.clone();
        Self {
            conn,
            ctx: Ctx {
                target,
                shared,
                dead: Arc::default(),
                tls13,
                tls,
            },
            case_matters: HashSet::new(),
        }
    }

    /// 路徑轉成要送出去的樣子。
    fn wire(&self, path: &RemotePath) -> Result<String> {
        let bytes = self.ctx.target.codec.encode(path.as_str()).ok_or_else(|| {
            Fail::new(FailKind::Unsupported, fm_core::t!(net::name_not_encodable))
        })?;
        if bytes.iter().any(|&b| matches!(b, b'\r' | b'\n' | 0)) {
            return Err(Fail::new(
                FailKind::Unsupported,
                fm_core::t!(net::name_unsendable),
            ));
        }
        Ok(to_wire(&bytes))
    }

    fn check<T>(&self, result: FtpResult<T>) -> Result<T> {
        result.map_err(|e| self.ctx.fail(e))
    }

    /// 一行指令、一行回覆。
    async fn command(&mut self, command: String, expect: Status) -> Result<Vec<u8>> {
        self.ctx.alive()?;
        let reply = timed(REPLY, self.conn.ftp.custom_command(command, &[expect])).await;
        Ok(self.check(reply)?.body)
    }

    async fn enter(&mut self, folder: &RemotePath) -> Result<()> {
        self.ctx.alive()?;
        let path = self.wire(folder)?;
        let reply = timed(REPLY, self.conn.ftp.cwd(path)).await;
        self.check(reply)
    }

    async fn precise_time(&mut self, path: &str) -> Result<Option<i64>> {
        match self.command(format!("MDTM {path}"), Status::File).await {
            Ok(body) => Ok(body
                .split(|&b| b == b' ' || b == b'\r' || b == b'\n')
                .find_map(list::parse_time_val)),
            Err(e) if e.lost => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// 沒有 `MLST` 的伺服器：列上一層找。
    async fn find_in_parent(&mut self, path: &RemotePath) -> Result<Listed> {
        match self.look_in_parent(path).await {
            Ok(found) => Ok(found),
            Err((false, _)) => Ok((None, None)),
            Err((true, e)) => Err(e),
        }
    }

    /// 同上，但進不了上層資料夾也回錯。錯誤帶的布林是「進得去、但結果不能用」。
    async fn look_in_parent(
        &mut self,
        path: &RemotePath,
    ) -> std::result::Result<Listed, (bool, Fail)> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Ok((None, None));
        };
        let codec = self.ctx.target.codec;
        let folded = name.to_lowercase();
        let name = codec.encode(name);
        if let Err(e) = self.enter(&parent).await {
            return Err((e.lost, e));
        }
        let (mut found, mut alike, mut unknown) = (None, None, false);
        let result = read_folder(&mut self.conn, &self.ctx.shared, &mut |line| match line {
            Line::Item(i) if Some(&i.name) == name.as_ref() => found = Some(i),
            Line::Item(i) if codec.lossy(&i.name).to_lowercase() == folded => alike = Some(i),
            Line::Unknown(_) => unknown = true,
            _ => {}
        })
        .await;
        self.check(result).map_err(|e| (true, e))?;
        if found.is_none() && unknown {
            // 不能斷定「不存在」，否則可能蓋掉東西
            return Err((true, Fail::other(fm_core::t!(net::listing_unreadable))));
        }
        Ok((found, alike))
    }

    /// 沒有 `MLST` 的伺服器，清單裡沒有一模一樣、但有只差大小寫的（`alike`）時，直接問
    /// 伺服器在不在：檔名不分大小寫的（例如 IIS）就是同一個。它明確說沒有就是不存在。
    /// 回答含糊、不支援、不准問時，用同樣的指令問清單上確定存在的 `alike`：問得到表示
    /// 伺服器分得出兩個名稱（不存在）；也問不到就分不出來，當作就是 `alike`。
    /// 沒有 `alike` 的只問點開頭的檔（有的清單不列），回一筆沒有名稱的。
    async fn unlisted(
        &mut self,
        path: &RemotePath,
        wire: &str,
        alike: Option<list::Item>,
    ) -> Result<Option<list::Item>> {
        let Some(mut item) = alike else {
            if !path.name().is_some_and(|n| n.starts_with('.')) {
                return Ok(None);
            }
            let reply = timed(REPLY, self.conn.ftp.size(wire)).await;
            return match self.check(reply) {
                Ok(size) => Ok(Some(list::Item {
                    name: Vec::new(),
                    kind: RemoteKind::File,
                    size: Some(size as u64),
                    modified: None,
                    approximate: false,
                })),
                Err(e) if e.lost => Err(e),
                Err(_) => Ok(None),
            };
        };
        let Some(parent) = path.parent() else {
            return Ok(Some(item));
        };
        if self.case_matters.contains(&parent) {
            return Ok(None);
        }
        let folder = item.kind == RemoteKind::Folder;
        let found = match self.ask(path, wire, folder).await {
            Ok(size) => {
                item.size = size.or(item.size);
                Some(item)
            }
            Err(e) if e.lost => return Err(e),
            // IIS 的說法是「cannot find」
            Err(e) if e.kind == FailKind::NotFound || e.message.contains("cannot find") => None,
            Err(_) => {
                let codec = self.ctx.target.codec;
                let known = codec.decode(&item.name).and_then(|n| parent.join(&n));
                let told = match known.and_then(|k| Some((self.wire(&k).ok()?, k))) {
                    Some((wire, known)) => match self.ask(&known, &wire, folder).await {
                        Err(e) if e.lost => return Err(e),
                        answer => answer.is_ok(),
                    },
                    None => false,
                };
                if told {
                    self.case_matters.insert(parent.clone());
                }
                (!told).then_some(item)
            }
        };
        // `CWD` 進得去的話已經換了資料夾：回到原本的。
        if folder
            && let Err(e) = self.enter(&parent).await
            && e.lost
        {
            return Err(e);
        }
        Ok(found)
    }

    /// 直接問一個名稱在不在：資料夾用 `CWD`，檔案用 `SIZE`（不認得就 `MDTM`）。
    async fn ask(&mut self, path: &RemotePath, wire: &str, folder: bool) -> Result<Option<u64>> {
        if folder {
            return self.enter(path).await.map(|()| None);
        }
        let reply = timed(REPLY, self.conn.ftp.size(wire)).await;
        match self.check(reply) {
            Err(e) if !e.lost && e.kind == FailKind::Unsupported => {
                let reply = self.command(format!("MDTM {wire}"), Status::File).await;
                reply.map(|_| None)
            }
            size => size.map(|size| Some(size as u64)),
        }
    }
}

#[async_trait]
impl Session for FtpSession {
    async fn home(&mut self) -> Result<RemotePath> {
        self.ctx.alive()?;
        let reply = timed(REPLY, self.conn.ftp.pwd()).await;
        let text = self.check(reply)?.replace("\"\"", "\"");
        Ok(from_wire(&text)
            .and_then(|b| self.ctx.target.codec.decode(&b))
            .and_then(|t| RemotePath::parse(&t))
            .unwrap_or_else(RemotePath::root))
    }

    async fn list(&mut self, folder: &RemotePath, sink: &mut Sink<'_>) -> Result<()> {
        self.enter(folder).await?;
        let codec = self.ctx.target.codec;
        let mut batch = Vec::new();
        let mut wanted = true;
        let result = read_folder(&mut self.conn, &self.ctx.shared, &mut |line| {
            // 不要了也照樣收完，控制連線才不會亂掉
            if wanted && let Some(e) = entry(codec, folder, line) {
                batch.push(e);
                if batch.len() >= BATCH {
                    wanted = sink(std::mem::take(&mut batch));
                }
            }
        })
        .await;
        self.check(result)?;
        if wanted && !batch.is_empty() {
            sink(batch);
        }
        Ok(())
    }

    async fn stat(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        self.ctx.alive()?;
        if *path == RemotePath::root() {
            return Ok(Some(Stat {
                kind: RemoteKind::Folder,
                size: None,
                modified: None,
            }));
        }
        let wire = self.wire(path)?;
        let item = if self.conn.caps.mlst {
            let command = format!("MLST {wire}");
            match self.command(command, Status::RequestedFileActionOk).await {
                Ok(body) => {
                    // 事實那一行以一個空格開頭
                    let line = body
                        .split(|&b| b == b'\n')
                        .find_map(|l| l.strip_prefix(b" "))
                        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
                    let Some(Line::Item(item)) = line.map(list::mlst) else {
                        return Err(Fail::other(fm_core::t!(net::info_unreadable)));
                    };
                    if line.is_some_and(cannot_be_link) {
                        Some(item)
                    } else {
                        // ProFTPD 的 `MLST` 會把捷徑回報成目標的類型；`MLSD` 列上一層才看得出來
                        match self.find_in_parent(path).await {
                            Ok((found, _)) => found.or(Some(item)),
                            Err(e) if e.lost => return Err(e),
                            Err(_) => Some(item),
                        }
                    }
                }
                Err(e) if !e.lost && matches!(e.kind, FailKind::NotFound | FailKind::Other) => None,
                Err(e) => return Err(e),
            }
        } else {
            match self.find_in_parent(path).await? {
                (Some(item), _) => Some(item),
                (None, alike) => self.unlisted(path, &wire, alike).await?,
            }
        };
        let Some(item) = item else { return Ok(None) };
        // `LIST` 的時間只是大概，不能拿來比對
        let mut modified = item.modified.filter(|_| !item.approximate);
        if modified.is_none() && item.kind == RemoteKind::File && self.conn.caps.mdtm {
            modified = self.precise_time(&wire).await?;
        }
        Ok(Some(Stat {
            kind: item.kind,
            size: item.size,
            modified,
        }))
    }

    /// 沒有 `MLST` 的伺服器，`stat` 要列整個上層資料夾：核對時先問 `SIZE`（時間問 `MDTM`）。
    async fn confirm(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        self.ctx.alive()?;
        if self.conn.caps.mlst {
            return Ok(None);
        }
        let wire = self.wire(path)?;
        let reply = timed(REPLY, self.conn.ftp.size(&wire)).await;
        let size = match self.check(reply) {
            Ok(size) => size as u64,
            Err(e) if e.lost => return Err(e),
            Err(_) => return Ok(None),
        };
        let modified = if self.conn.caps.mdtm {
            self.precise_time(&wire).await?
        } else {
            None
        };
        Ok(Some(Stat {
            kind: RemoteKind::File,
            size: Some(size),
            modified,
        }))
    }

    /// 沒有 `MLST` 的伺服器上只改大小寫：清單裡沒有一模一樣的名稱就可以改。問 `SIZE`
    /// 的話，不分大小寫的伺服器會把自己當成同名。
    async fn taken_for_case_rename(
        &mut self,
        from: &RemotePath,
        to: &RemotePath,
    ) -> Result<Option<bool>> {
        self.ctx.alive()?;
        if self.conn.caps.mlst || !only_case(from, to) {
            return Ok(None);
        }
        let (found, _) = self.look_in_parent(to).await.map_err(|(_, e)| e)?;
        Ok(Some(found.is_some()))
    }

    /// 只信上層資料夾的清單：`MLST` 在有些伺服器（ProFTPD）把捷徑回報成目標的類型。
    async fn stat_sure(&mut self, path: &RemotePath) -> Result<Option<Stat>> {
        self.ctx.alive()?;
        if *path == RemotePath::root() {
            return self.stat(path).await;
        }
        let wire = self.wire(path)?;
        let (found, alike) = self.look_in_parent(path).await.map_err(|(_, e)| e)?;
        let found = match found {
            None if !self.conn.caps.mlst => match self.unlisted(path, &wire, alike).await? {
                // 清單裡完全沒有它，分不出是不是捷徑。
                Some(item) if item.name.is_empty() => {
                    return Err(Fail::other(fm_core::t!(net::unlisted_unsure)));
                }
                other => other,
            },
            other => other,
        };
        let Some(item) = found else {
            if self.conn.caps.mlst {
                let command = format!("MLST {wire}");
                match self.command(command, Status::RequestedFileActionOk).await {
                    Ok(_) => {
                        return Err(Fail::other(fm_core::t!(net::parent_unlisted_unsure)));
                    }
                    Err(e) if e.lost => return Err(e),
                    Err(_) => {}
                }
            }
            return Ok(None);
        };
        let mut modified = item.modified.filter(|_| !item.approximate);
        if modified.is_none() && item.kind == RemoteKind::File && self.conn.caps.mdtm {
            modified = self.precise_time(&wire).await?;
        }
        Ok(Some(Stat {
            kind: item.kind,
            size: item.size,
            modified,
        }))
    }

    async fn modified(&mut self, path: &RemotePath) -> Result<Option<i64>> {
        self.ctx.alive()?;
        if !self.conn.caps.mdtm {
            return Ok(None);
        }
        let wire = self.wire(path)?;
        self.precise_time(&wire).await
    }

    async fn make_folder(&mut self, path: &RemotePath) -> Result<()> {
        self.ctx.alive()?;
        let wire = self.wire(path)?;
        let reply = timed(REPLY, self.conn.ftp.mkdir(wire)).await;
        self.check(reply)
    }

    async fn rename(&mut self, from: &RemotePath, to: &RemotePath) -> Result<()> {
        self.ctx.alive()?;
        let (from, to) = (self.wire(from)?, self.wire(to)?);
        let reply = timed(REPLY, self.conn.ftp.rename(from, to)).await;
        // 改名回 530 可能是登入失效，也可能只是不准：要登入才能用的指令還能用就是不准。
        if matches!(&reply, Err(FtpError::UnexpectedResponse(r)) if r.status.code() == 530)
            && timed(REPLY, self.conn.ftp.pwd()).await.is_ok()
        {
            return Err(Fail::new(FailKind::Denied, fm_core::t!(net::denied_530)));
        }
        // 改名回 5xx 不看文字都算「不准改名」：有的伺服器只回 `550 Rename failed`。
        let refused = matches!(&reply, Err(FtpError::UnexpectedResponse(r))
            if (500..600).contains(&r.status.code()));
        self.check(reply).map_err(|mut fail| {
            if refused && !fail.lost && fail.kind != FailKind::Login {
                fail.kind = FailKind::Denied;
            }
            fail
        })
    }

    fn can_replace(&self) -> bool {
        // FTP 的改名蓋不蓋得掉看伺服器，不依賴它
        false
    }

    async fn replace(&mut self, _from: &RemotePath, _to: &RemotePath) -> Result<()> {
        Err(Fail::new(
            FailKind::Unsupported,
            fm_core::t!(net::no_atomic_replace),
        ))
    }

    async fn remove_file(&mut self, path: &RemotePath) -> Result<()> {
        self.ctx.alive()?;
        let wire = self.wire(path)?;
        let reply = timed(REPLY, self.conn.ftp.rm(wire)).await;
        self.check(reply)
    }

    async fn remove_folder(&mut self, path: &RemotePath) -> Result<()> {
        self.ctx.alive()?;
        let wire = self.wire(path)?;
        let reply = timed(REPLY, self.conn.ftp.rmdir(wire)).await;
        self.check(reply)
    }

    async fn reader(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Reader>> {
        self.ctx.alive()?;
        let wire = self.wire(path)?;
        let offset = usize::try_from(offset)
            .map_err(|_| Fail::other(fm_core::t!(net::resume_out_of_range)))?;
        let stream = asking_port!(self.conn.opened, {
            if offset > 0 {
                // `REST`：下一個 `RETR` 從這裡開始
                let reply = timed(REPLY, self.conn.ftp.resume_transfer(offset)).await;
                self.check(reply)?;
            }
            timed(REPLY, self.conn.ftp.retr_as_stream(wire.as_str())).await
        });
        Ok(Box::new(FtpReader {
            stream: self.check(stream)?,
            ctx: self.ctx.clone(),
        }))
    }

    async fn writer(&mut self, path: &RemotePath, offset: u64) -> Result<Box<dyn Writer>> {
        self.ctx.alive()?;
        let wire = self.wire(path)?;
        // 續傳用 APPE：只會接在後面，不會像 REST＋STOR 那樣看伺服器設定、可能整個重寫。
        // 代價是起點由伺服器決定，所以先確認半檔剛好是這麼大。
        let stream = if offset == 0 {
            asking_port!(
                self.conn.opened,
                timed(REPLY, self.conn.ftp.put_with_stream(wire.as_str())).await
            )
        } else {
            let size = timed(REPLY, self.conn.ftp.size(wire.as_str())).await;
            if self.check(size)? as u64 != offset {
                return Err(Fail::other(fm_core::t!(net::half_size_mismatch)));
            }
            asking_port!(
                self.conn.opened,
                timed(REPLY, self.conn.ftp.append_with_stream(wire.as_str())).await
            )
        };
        Ok(Box::new(FtpWriter {
            stream: Some(self.check(stream)?),
            ctx: self.ctx.clone(),
        }))
    }

    async fn set_modified(&mut self, path: &RemotePath, seconds: i64) -> Result<()> {
        // 沒有 `MFMT` 的（vsftpd）多半收 `MDTM 時間 路徑`；不認得的只會回錯，不理它。
        let verb = if self.conn.caps.mfmt {
            "MFMT"
        } else if self.conn.caps.mdtm {
            "MDTM"
        } else {
            return Ok(());
        };
        let Some(time) = list::time_val(seconds) else {
            return Ok(());
        };
        let wire = self.wire(path)?;
        match self
            .command(format!("{verb} {time} {wire}"), Status::File)
            .await
        {
            Err(e) if e.lost => Err(e),
            _ => Ok(()),
        }
    }
}

struct FtpReader {
    stream: TransferStream<AsyncRustlsStream>,
    ctx: Ctx,
}

#[async_trait]
impl Reader for FtpReader {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        match tokio::time::timeout(IDLE, self.stream.read(buffer)).await {
            Ok(Ok(n)) => Ok(n),
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
            Ok(Err(e)) => Err(self.ctx.fail(FtpError::ConnectionError(e))),
            Err(_) => Err(self
                .ctx
                .fail(FtpError::ConnectionError(io::ErrorKind::TimedOut.into()))),
        }
    }

    async fn finish(self: Box<Self>) -> Result<()> {
        let Self { stream, ctx } = *self;
        timed(DONE, stream.finish()).await.map_err(|e| ctx.fail(e))
    }
}

struct FtpWriter {
    /// 寫失敗之後就沒有了。
    stream: Option<TransferStream<AsyncRustlsStream>>,
    ctx: Ctx,
}

#[async_trait]
impl Writer for FtpWriter {
    async fn write(&mut self, data: &[u8]) -> Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Err(Fail::lost(fm_core::t!(net::upload_dropped)));
        };
        // 一次只送一些、各自計時：慢線路上只要一直有進度就不算斷線。
        let mut rest = data;
        let error = loop {
            if rest.is_empty() {
                return Ok(());
            }
            let piece = &rest[..rest.len().min(PIECE)];
            match tokio::time::timeout(IDLE, stream.write(piece)).await {
                Ok(Ok(0)) => break io::ErrorKind::WriteZero.into(),
                Ok(Ok(sent)) => rest = &rest[sent..],
                Ok(Err(e)) => break e,
                Err(_) => break io::ErrorKind::TimedOut.into(),
            }
        };
        self.ctx.kill();
        // 伺服器中途收掉（硬碟滿等）的話，原因在控制連線上
        if let Some(stream) = self.stream.take()
            && let Ok(Err(e @ FtpError::UnexpectedResponse(_))) =
                tokio::time::timeout(REPLY, stream.finish()).await
        {
            return Err(Fail {
                lost: true,
                ..classify(&e, &self.ctx.target)
            });
        }
        Err(Fail::lost(fm_core::t!(net::upload_dropped_kind(
            error.kind()
        ))))
    }

    async fn finish(self: Box<Self>) -> Result<()> {
        let Self { stream, ctx } = *self;
        let Some(stream) = stream else {
            return Err(Fail::lost(fm_core::t!(net::upload_dropped)));
        };
        timed(DONE, stream.finish()).await.map_err(|e| ctx.fail(e))
    }
}

struct FtpLink {
    target: Arc<Target>,
    shared: Arc<Shared>,
    /// 登入時開好的那一條。
    spare: Mutex<Option<Conn>>,
}

#[async_trait]
impl Link for FtpLink {
    async fn open(&self) -> Result<Box<dyn Session>> {
        if self.is_closed() {
            return Err(Fail::lost(fm_core::t!(net::connection_closed)));
        }
        let spare = self.spare.lock().await.take();
        // 放著的那一條可能已經被伺服器收掉
        let spare = match spare {
            Some(mut conn) => timed(REPLY, conn.ftp.noop()).await.ok().map(|()| conn),
            None => None,
        };
        let conn = match spare {
            Some(conn) => conn,
            None => fresh(&self.target, &self.shared).await?,
        };
        Ok(Box::new(FtpSession::new(
            conn,
            self.target.clone(),
            self.shared.clone(),
        )))
    }

    fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    async fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        if let Some(mut conn) = self.spare.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(3), conn.ftp.quit()).await;
        }
    }
}

/// 第一次加密連線：憑證不受信任就問使用者；確認過的不同就停。
async fn first_dial(
    login: &mut Login,
    target: &mut Target,
    shared: &Shared,
) -> Result<(Ftp, Option<Connector>, Opened)> {
    loop {
        let certificate = match dial(target, shared).await {
            Ok(connected) => return Ok(connected),
            Err(Dial::Fail(fail)) => return Err(fail),
            Err(Dial::Certificate(certificate)) => certificate,
        };
        if certificate.revoked {
            return Err(Fail::new(
                FailKind::Certificate,
                fm_core::t!(net::cert_revoked(&certificate.fingerprint)),
            ));
        }
        if target.pin.is_some() {
            return Err(Fail::new(
                FailKind::IdentityChanged,
                fm_core::t!(net::cert_mismatch(&certificate.fingerprint)),
            ));
        }
        let question = Question::Certificate {
            fingerprint: certificate.fingerprint.clone(),
            subject: certificate.subject,
            issuer: certificate.issuer,
            not_before: certificate.not_before,
            not_after: certificate.not_after,
            reason: certificate.reason,
        };
        if login.ask(question).await? != Answer::Trust {
            return Err(Fail::cancelled());
        }
        target.pin = Some(certificate.fingerprint.clone());
        login.trust(certificate.fingerprint);
    }
}

/// 問密碼、登入。`ready` 是 `first_dial` 已經接好的那一條。
async fn authenticate(
    login: &mut Login,
    target: &mut Target,
    shared: &Shared,
    ready: (Ftp, Option<Connector>, Opened),
) -> Result<(Ftp, Option<Connector>, Opened)> {
    let anonymous = target.user.is_empty() || target.user == "anonymous";
    if anonymous {
        target.user = "anonymous".into();
    }
    let mut ready = Some(ready);
    let mut reason = None;
    let mut wrong = 0;
    loop {
        target.password = if anonymous {
            Zeroizing::new("anonymous@".into())
        } else {
            login
                .secret(fm_core::t!(net::password_word), reason.take())
                .await?
        };
        // 使用者打密碼的時候，伺服器可能已經收掉剛才那條
        let mut again = false;
        let error = loop {
            let (mut ftp, tls, opened) = match ready.take() {
                Some(connected) => connected,
                None => first_dial(login, target, shared).await?,
            };
            match sign_in(&mut ftp, &target.user, &target.password).await {
                Ok(()) => return Ok((ftp, tls, opened)),
                Err(e) if !again && classify(&e, target).lost => again = true,
                Err(e) => break e,
            }
        };
        let fail = login_failure(&error, target);
        wrong += 1;
        if fail.kind != FailKind::Login || anonymous || wrong >= 3 {
            return Err(fail);
        }
        reason = Some(fm_core::t!(net::bad_login_reason).to_owned());
    }
}

pub async fn connect(login: &mut Login) -> Result<Arc<dyn Link>> {
    let site = &login.site;
    if site.protocol == Protocol::Ftp && !site.plain_accepted {
        return Err(Fail::new(
            FailKind::Encryption,
            fm_core::t!(net::plain_not_accepted),
        ));
    }
    if site.login != Method::Password {
        return Err(crate::connect::unsupported(fm_core::t!(
            net::ftp_password_only
        )));
    }
    if site.user.contains(['\r', '\n']) {
        return Err(Fail::new(
            FailKind::Login,
            fm_core::t!(net::user_unsendable),
        ));
    }
    let mut target = Target {
        protocol: site.protocol,
        host: site.host.clone(),
        port: site.port,
        codec: Codec(site.encoding),
        pin: (site.protocol != Protocol::Ftp)
            .then(|| site.trusted.clone())
            .flatten(),
        user: site.user.clone(),
        password: Zeroizing::default(),
    };
    let shared = Shared {
        only12: AtomicBool::new(site.tls == TlsVersion::Only12),
        epsv: AtomicBool::new(true),
        list_all: AtomicBool::new(true),
        closed: AtomicBool::new(false),
        report: std::sync::Mutex::new(None),
    };

    let ready = first_dial(login, &mut target, &shared).await?;
    let (ftp, tls, opened) = authenticate(login, &mut target, &shared, ready).await?;
    let mut conn = setup(ftp, tls, opened, &target).await?;

    // 列一次目錄：決定被動模式的指令，也看 TLS 1.3 的資料連線有沒有給新票券。
    loop {
        let tickets = |c: &Conn| c.tls.as_ref().map_or(0, Connector::tickets);
        let tls13 = conn.tls.as_ref().is_some_and(Connector::is_tls13);
        let before = tickets(&conn);
        let result = read_folder(&mut conn, &shared, &mut |_| {}).await;
        let starved = match &result {
            Ok(()) => tickets(&conn) == before,
            Err(e) => data_refused(e),
        };
        if tls13 && starved && !shared.only12.swap(true, Ordering::SeqCst) {
            login.set_tls(TlsVersion::Only12);
        } else {
            match result {
                Ok(()) => break,
                // 起始資料夾沒有權限之類：連線本身沒事
                Err(e) => {
                    let data_problem = match &e {
                        FtpError::ConnectionError(_) => true,
                        FtpError::UnexpectedResponse(r) => {
                            matches!(r.status.code(), 425 | 500..=504 | 522)
                        }
                        _ => false,
                    };
                    if data_problem && shared.epsv.swap(false, Ordering::SeqCst) {
                        // 改用 PASV
                    } else {
                        let fail = certificate(classify(&e, &target), &e, conn.tls.as_ref());
                        if fail.lost || data_problem {
                            return Err(fail);
                        }
                        break;
                    }
                }
            }
        }
        conn = fresh(&target, &shared).await?;
    }

    login.succeeded()?;
    if let Ok(mut report) = shared.report.lock() {
        *report = Some(Box::new(login.tls_reporter()));
    }
    Ok(Arc::new(FtpLink {
        target: Arc::new(target),
        shared: Arc::new(shared),
        spare: Mutex::new(Some(conn)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target {
            protocol: Protocol::Ftp,
            host: "h".into(),
            port: 21,
            codec: Codec(fm_core::net::NameEncoding::Utf8),
            pin: None,
            user: "u".into(),
            password: Zeroizing::new("s3cret-pw".into()),
        }
    }

    fn reply(code: u32, text: &str) -> FtpError {
        FtpError::UnexpectedResponse(suppaftp::types::Response::new(
            Status::from(code),
            format!("{code} {text}\r\n").into_bytes(),
        ))
    }

    /// 伺服器把密碼抄回來：登入的訊息完全不帶原文；其他訊息先遮再截斷。
    #[test]
    fn server_text_never_shows_the_password() {
        let t = target();
        let busy = login_failure(&reply(421, "too many users: s3cret-pw"), &t).message;
        assert_eq!(busy, too_many_text());
        for code in [530, 421, 500, 550] {
            let message = login_failure(&reply(code, "bad PASS s3cret-pw"), &t).message;
            assert!(!message.contains("s3cret"), "{message}");
            assert!(message.contains(&code.to_string()), "{message}");
        }
        let long = format!("{} s3cret-pw", "x".repeat(294));
        let message = classify(&reply(550, &long), &t).message;
        assert!(!message.contains("s3c"), "{message}");
    }

    #[test]
    fn replies_are_sorted_into_kinds() {
        let t = target();
        let c = |code, text| classify(&reply(code, text), &t);
        assert_eq!(c(530, "Login incorrect.").kind, FailKind::Login);
        assert_eq!(c(550, "Permission denied.").kind, FailKind::Denied);
        assert_eq!(
            c(550, "x: No such file or directory").kind,
            FailKind::NotFound
        );
        assert_eq!(c(550, "Failed to open file.").kind, FailKind::Other);
        for (code, text) in [
            (
                421,
                "There are too many connections from your internet address.",
            ),
            (
                530,
                "Sorry, the maximum number of clients (3) are already connected.",
            ),
        ] {
            let fail = c(code, text);
            assert_eq!((fail.kind, fail.lost), (FailKind::Other, false), "{text}");
            assert_eq!(fail.message, too_many_text());
        }
        assert!(c(425, "Unable to build data connection").lost);
        assert!(c(552, "quota").message.starts_with("伺服器空間不足"));
    }

    #[test]
    fn a_password_echoed_by_the_server_is_hidden() {
        let fail = classify(&reply(500, "bad command PASS s3cret-pw"), &target());
        assert!(!fail.message.contains("s3cret"), "{}", fail.message);
    }

    #[test]
    fn the_wire_encoding_passes_every_byte_through() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(from_wire(&to_wire(&all)), Some(all));
        assert_eq!(from_wire("中"), None);
    }
}
