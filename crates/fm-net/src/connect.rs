//! 依通訊協定分派；類型是「自動」的先認出來。

use std::sync::Arc;

use async_trait::async_trait;
use fm_core::net::{Answer, FailKind, Login as Method, Protocol, Question};

use crate::detect::{Found, detect};
use crate::login::Login;
use crate::session::{Connect, Fail, Link, Result};

pub struct Network;

#[async_trait]
impl Connect for Network {
    async fn connect(&self, login: &mut Login) -> Result<Arc<dyn Link>> {
        match login.site.protocol {
            Protocol::Auto => auto(login).await,
            Protocol::Sftp => crate::sftp::connect(login).await,
            Protocol::Ftp if !login.site.plain_accepted => {
                // 存著的 FTP 連線還沒同意過沒加密（例如 AI 新增的）：第一次連線時問使用者。
                let port = login.site.port;
                if login.ask(Question::PlainOnly { port }).await? != Answer::Trust {
                    return Err(Fail::cancelled());
                }
                login.accept_plain();
                crate::ftp::connect(login).await
            }
            Protocol::Ftp | Protocol::FtpsExplicit | Protocol::FtpsImplicit => {
                crate::ftp::connect(login).await
            }
        }
    }
}

/// 把認出來的類型記下來。只有沒加密的 FTP 要先問；不答應就維持「自動」。
async fn adopt(login: &mut Login, (protocol, port): Found) -> Result<()> {
    if protocol == Protocol::Ftp && login.ask(Question::PlainOnly { port }).await? != Answer::Trust
    {
        return Err(Fail::cancelled());
    }
    login.resolve(protocol, port);
    Ok(())
}

async fn auto(login: &mut Login) -> Result<Arc<dyn Link>> {
    let host = login.site.host.clone();
    let (port, ports) = (login.site.port, login.ports);
    let only_sftp = login.site.login != Method::Password;
    let found = detect(&host, port, ports, only_sftp, false).await?;
    adopt(login, found).await?;
    let connected = match login.site.protocol {
        Protocol::Sftp => crate::sftp::connect(login).await,
        _ => crate::ftp::connect(login).await,
    };
    match connected {
        // SSH 有開、SFTP 沒開：沒填埠的話接著找 FTPS。
        Err(fail) if fail.message == crate::sftp::no_sftp() && port == 0 && !only_sftp => {
            let Ok(next) = detect(&host, 0, ports, false, true).await else {
                return Err(fail);
            };
            login.note = Some(match next.0 {
                Protocol::Ftp => fm_core::t!(net::no_sftp_used_ftp).into(),
                _ => fm_core::t!(net::no_sftp_used_ftps).into(),
            });
            // 要問的話先退回「自動」：沒答應（或中途取消）就不留下任何類型。
            if next.0 == Protocol::Ftp {
                login.resolve(Protocol::Auto, 0);
            }
            adopt(login, next).await?;
            crate::ftp::connect(login).await
        }
        other => other,
    }
}

/// 給還沒做的通訊協定用。
pub fn unsupported(message: &str) -> Fail {
    Fail::new(FailKind::Unsupported, message)
}
