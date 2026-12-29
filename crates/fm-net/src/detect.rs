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
            Self::Ssh => "是 SSH".into(),
            Self::Ftp(_) => "是 FTP".into(),
            Self::Silent => "連得上但沒有回應".into(),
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
        return Heard::Other("連不上".into());
    };
    let mut from = BufReader::new(stream);
    match timeout(REPLY, from.fill_buf()).await {
        Err(_) => return Heard::Silent,
        Ok(Ok(bytes)) if !bytes.is_empty() => {}
        Ok(_) => return Heard::Other("連上就斷了".into()),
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
        Ok(Some(Some(other))) => Heard::Other(format!("回了代碼 {other}")),
        _ => Heard::Other("回的內容看不懂".into()),
    }
}

/// 送 `AUTH TLS`。`true`：肯加密；`false`：5xx 明確拒絕；其他狀況回原因。
async fn auth_tls(mut from: Lines) -> std::result::Result<bool, String> {
    let asking = async {
        from.get_mut()
            .write_all(b"AUTH TLS\r\n")
            .await
            .map_err(|_| "斷線了".to_owned())?;
        let mut left = LONGEST;
        let first = line(&mut from, &mut left)
            .await
            .ok_or("斷線了或回的內容看不懂")?;
        match rest_of_reply(&mut from, &first, &mut left).await {
            Some(234) => Ok(true),
            Some(500..=599) => Ok(false),
            Some(other) => Err(format!("回了代碼 {other}")),
            None => Err("回的內容看不懂".to_owned()),
        }
    };
    timeout(REPLY, asking)
        .await
        .unwrap_or_else(|_| Err("太久沒有回應".into()))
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
        format!(
            "金鑰與 SSH 代理程式只能用在 SFTP，但這台的埠 {port} 開的是 FTP。請改用密碼登入，或在主機上打開 SFTP。"
        ),
    )
}

fn unsure(why: &str) -> Fail {
    Fail::new(
        FailKind::Encryption,
        format!(
            "要求加密（AUTH TLS）的時候伺服器{why}，不能確定它有沒有加密，所以停下來。不會改用沒有加密的方式。"
        ),
    )
}

fn nothing(tried: &[(u16, String)]) -> Fail {
    let tried: Vec<String> = tried
        .iter()
        .map(|(port, why)| format!("埠 {port} {why}"))
        .collect();
    Fail::new(
        FailKind::Unreachable,
        format!(
            "自動判斷找不到能用的服務。試過：{}。可以到連線設定自己選類型與埠。",
            tried.join("、")
        ),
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
    tried.push((ports.implicit, "沒有回應加密連線".into()));
    match broken {
        Some(why) => Err(unsure(&why)),
        None if plain => Ok((Protocol::Ftp, ports.explicit)),
        None => Err(nothing(&tried)),
    }
}
