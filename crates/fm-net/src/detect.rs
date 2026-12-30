//! 類型「自動」的判斷：只聽對方怎麼打招呼、肯不肯加密。
//! **這裡不送帳號、密碼、金鑰**，唯一送出去的是 `AUTH TLS` 與 TLS 握手。
//!
//! 只有伺服器用 5xx 明確拒絕 `AUTH TLS` 才算「沒有加密」；斷線、逾時、看不懂都不算。

use std::time::Duration;

use fm_core::net::{FailKind, Protocol};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::session::{Fail, Result};

/// TCP 連線。
const CONNECT: Duration = Duration::from_secs(5);
/// 等對方回一次話。
const REPLY: Duration = Duration::from_secs(10);
/// 一次回覆最多讀這麼多。
const LONGEST: u64 = 16 * 1024;

/// 沒填埠時依序試的埠。
#[derive(Clone, Copy, Debug)]
pub struct Ports {
    pub ssh: u16,
    pub explicit: u16,
    pub implicit: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Self {
            ssh: Protocol::Sftp.default_port(),
            explicit: Protocol::FtpsExplicit.default_port(),
            implicit: Protocol::FtpsImplicit.default_port(),
        }
    }
}

/// 認出來的類型與埠。`Ftp` 代表只有沒加密的，要問過使用者才能用。
pub(crate) type Found = (Protocol, u16);

type Lines = BufReader<TcpStream>;

enum Heard {
    Ssh,
    /// 打了 FTP 的招呼（220）。
    Ftp(Lines),
    /// 一個字都沒說。
    Silent,
    Other(String),
}

impl Heard {
    fn describe(&self) -> String {
        match self {
            Self::Ssh => fm_core::t!(net::heard_ssh).into(),
            Self::Ftp(_) => fm_core::t!(net::heard_ftp).into(),
            Self::Silent => fm_core::t!(net::heard_silent).into(),
            Self::Other(why) => why.clone(),
        }
    }
}

async fn open(host: &str, port: u16) -> Option<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    timeout(CONNECT, TcpStream::connect((host, port)))
        .await
        .ok()?
        .ok()
}

/// 一行，含行尾。斷線或太長回 `None`。
async fn line(from: &mut Lines, left: &mut u64) -> Option<Vec<u8>> {
    let mut found = Vec::new();
    (&mut *from)
        .take(*left)
        .read_until(b'\n', &mut found)
        .await
        .ok()?;
    *left -= found.len() as u64;
    found.ends_with(b"\n").then_some(found)
}

/// FTP 的一次回覆（可能很多行）開頭的代碼。
fn code(first: &[u8]) -> Option<u16> {
    let digits = first.get(..3)?;
    if !digits.iter().all(u8::is_ascii_digit) || !matches!(first.get(3), Some(b' ' | b'-' | b'\r'))
    {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// `first` 是已經讀到的第一行；多行回覆讀到結尾那一行。
async fn rest_of_reply(from: &mut Lines, first: &[u8], left: &mut u64) -> Option<u16> {
    let found = code(first)?;
    if first.get(3) == Some(&b'-') {
        let end = format!("{found} ");
        while !line(from, left).await?.starts_with(end.as_bytes()) {}
    }
    Some(found)
}

/// 連上一個埠，聽對方第一句。
async fn hear(host: &str, port: u16) -> Heard {
    let Some(stream) = open(host, port).await else {
        return Heard::Other(fm_core::t!(net::heard_unreachable).into());
    };
    let mut from = BufReader::new(stream);
    match timeout(REPLY, from.fill_buf()).await {
        Err(_) => return Heard::Silent,
        Ok(Ok(bytes)) if !bytes.is_empty() => {}
        Ok(_) => return Heard::Other(fm_core::t!(net::heard_dropped).into()),
    }
    let mut left = LONGEST;
    let reading = async {
        let first = line(&mut from, &mut left).await?;
        if first.starts_with(b"SSH-") {
            return Some(None);
        }
        rest_of_reply(&mut from, &first, &mut left).await.map(Some)
    };
    match timeout(REPLY, reading).await {
        Ok(Some(None)) => Heard::Ssh,
        Ok(Some(Some(220))) => Heard::Ftp(from),
        Ok(Some(Some(other))) => Heard::Other(fm_core::t!(net::heard_code(&other))),
        _ => Heard::Other(fm_core::t!(net::heard_garbled).into()),
    }
}

/// 送 `AUTH TLS`。`true`：肯加密；`false`：5xx 明確拒絕；其他狀況回原因。
async fn auth_tls(mut from: Lines) -> std::result::Result<bool, String> {
    let asking = async {
        from.get_mut()
            .write_all(b"AUTH TLS\r\n")
            .await
            .map_err(|_| fm_core::t!(net::line_dropped).to_owned())?;
        let mut left = LONGEST;
        let first = line(&mut from, &mut left)
            .await
            .ok_or(fm_core::t!(net::dropped_or_garbled))?;
        match rest_of_reply(&mut from, &first, &mut left).await {
            Some(234) => Ok(true),
            Some(500..=599) => Ok(false),
            Some(other) => Err(fm_core::t!(net::heard_code(&other))),
            None => Err(fm_core::t!(net::heard_garbled).to_owned()),
        }
    };
    timeout(REPLY, asking)
        .await
        .unwrap_or_else(|_| Err(fm_core::t!(net::no_answer).into()))
}

async fn speaks_tls(host: &str, port: u16) -> bool {
    let Some(stream) = open(host, port).await else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    timeout(REPLY, crate::ftp::answers_tls(stream, host))
        .await
        .unwrap_or(false)
}

fn not_sftp(port: u16) -> Fail {
    Fail::new(
        FailKind::Unsupported,
        fm_core::t!(net::ssh_only_login(&port)),
    )
}

fn unsure(why: &str) -> Fail {
    Fail::new(
        FailKind::Encryption,
        fm_core::t!(net::auth_tls_failed(&why)),
    )
}

fn nothing(tried: &[(u16, String)]) -> Fail {
    let tried: Vec<String> = tried
        .iter()
        .map(|(port, why)| fm_core::t!(net::port_heard(&port, &why)))
        .collect();
    Fail::new(
        FailKind::Unreachable,
        fm_core::t!(net::detect_failed(tried.join(fm_core::t!(net::tried_gap)))),
    )
}

/// 使用者有填埠：只試那一個。
async fn one(host: &str, port: u16, implicit: u16, only_sftp: bool) -> Result<Found> {
    let secured = || {
        if only_sftp {
            Err(not_sftp(port))
        } else {
            Ok((Protocol::FtpsImplicit, port))
        }
    };
    if port == implicit && speaks_tls(host, port).await {
        return secured();
    }
    match hear(host, port).await {
        Heard::Ssh => Ok((Protocol::Sftp, port)),
        Heard::Ftp(_) if only_sftp => Err(not_sftp(port)),
        Heard::Ftp(from) => match auth_tls(from).await {
            Ok(true) => Ok((Protocol::FtpsExplicit, port)),
            Ok(false) => Ok((Protocol::Ftp, port)),
            Err(why) => Err(unsure(&why)),
        },
        Heard::Silent if port != implicit && speaks_tls(host, port).await => secured(),
        heard => Err(nothing(&[(port, heard.describe())])),
    }
}

/// `port` 是 0 表示沒填。`after_ssh`：SSH 那一埠已經知道沒有 SFTP，從 FTP 開始。
/// `only_sftp`：金鑰或 SSH 代理程式登入。
pub(crate) async fn detect(
    host: &str,
    port: u16,
    ports: Ports,
    only_sftp: bool,
    after_ssh: bool,
) -> Result<Found> {
    if port != 0 {
        return one(host, port, ports.implicit, only_sftp).await;
    }
    let mut tried = Vec::new();
    if !after_ssh {
        match hear(host, ports.ssh).await {
            Heard::Ssh => return Ok((Protocol::Sftp, ports.ssh)),
            heard => tried.push((ports.ssh, heard.describe())),
        }
    }
    let mut plain = false;
    let mut broken = None;
    match hear(host, ports.explicit).await {
        Heard::Ftp(_) if only_sftp => return Err(not_sftp(ports.explicit)),
        Heard::Ftp(from) => match auth_tls(from).await {
            Ok(true) => return Ok((Protocol::FtpsExplicit, ports.explicit)),
            Ok(false) => plain = true,
            Err(why) => broken = Some(why),
        },
        heard => tried.push((ports.explicit, heard.describe())),
    }
    // 有加密的先找完，才輪到沒加密的。
    if speaks_tls(host, ports.implicit).await {
        if only_sftp {
            return Err(not_sftp(ports.implicit));
        }
        return Ok((Protocol::FtpsImplicit, ports.implicit));
    }
    tried.push((ports.implicit, fm_core::t!(net::no_encrypted_answer).into()));
    match broken {
        Some(why) => Err(unsure(&why)),
        None if plain => Ok((Protocol::Ftp, ports.explicit)),
        None => Err(nothing(&tried)),
    }
}
