//! 行程內的假 SSH 伺服器：只有登入與 `sftp` 子系統的各種回法。

#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use russh::keys::{Algorithm, HashAlg, PrivateKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;

/// 收到 `sftp` 子系統要求後怎麼做。
#[derive(Clone, Copy, Debug)]
pub enum Sftp {
    /// 回成功，收到 `INIT` 回版本。
    Works,
    /// 不回覆要求，收到 `INIT` 才回版本。
    Mute,
    /// 回失敗。
    Refused,
    /// 回覆前就 `EOF`。
    EofFirst,
    /// 回覆前就 `CLOSE`。
    CloseFirst,
    /// 回成功，馬上 `EOF`／`CLOSE`。
    SuccessThenClose,
    /// 同上，晚一點才關（子程式找不到、殼層結束要一點時間）。
    SuccessThenCloseLater,
    /// 回覆前整條連線斷掉。
    DropFirst,
    /// 回成功之後整條連線斷掉。
    SuccessThenDrop,
}

pub struct FakeSsh {
    pub port: u16,
    pub fingerprint: String,
    /// 收到幾次 `sftp` 子系統要求。
    pub subsystems: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct Handler {
    password: &'static str,
    /// 第一次要求與之後的。
    first: Sftp,
    rest: Sftp,
    subsystems: Arc<AtomicUsize>,
    /// 有 SFTP 在聽的通道；其他的子程式「不存在」，不回 `INIT`。
    serving: Vec<ChannelId>,
}

impl server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, russh::Error> {
        Ok(if password == self.password {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), russh::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        _name: &str,
        session: &mut Session,
    ) -> Result<(), russh::Error> {
        let how = match self.subsystems.fetch_add(1, Ordering::SeqCst) {
            0 => self.first,
            _ => self.rest,
        };
        if matches!(how, Sftp::Works | Sftp::Mute) {
            self.serving.push(channel);
        }
        match how {
            Sftp::Works => session.channel_success(channel)?,
            Sftp::Mute => {}
            Sftp::Refused => session.channel_failure(channel)?,
            Sftp::EofFirst => session.eof(channel)?,
            Sftp::CloseFirst => session.close(channel)?,
            Sftp::SuccessThenClose => {
                session.channel_success(channel)?;
                session.eof(channel)?;
                session.close(channel)?;
            }
            Sftp::SuccessThenCloseLater => {
                session.channel_success(channel)?;
                let handle = session.handle();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let _ = handle.eof(channel).await;
                    let _ = handle.close(channel).await;
                });
            }
            Sftp::DropFirst => session_gone()?,
            Sftp::SuccessThenDrop => {
                session.channel_success(channel)?;
                session_gone()?;
            }
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), russh::Error> {
        // `SSH_FXP_INIT`（1）→ `SSH_FXP_VERSION`（2）第 3 版。
        if self.serving.contains(&channel) && data.get(4) == Some(&1) {
            session.data(channel, vec![0, 0, 0, 5, 2, 0, 0, 0, 3])?;
        }
        Ok(())
    }
}

/// 讓這條連線的工作直接結束：TCP 就斷了。
fn session_gone() -> Result<(), russh::Error> {
    Err(russh::Error::Disconnect)
}

pub async fn start(password: &'static str, first: Sftp, rest: Sftp) -> FakeSsh {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let mut config = server::Config::default();
    config.keys = vec![key];
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let subsystems = Arc::new(AtomicUsize::new(0));
    let handler = Handler {
        password,
        first,
        rest,
        subsystems: subsystems.clone(),
        serving: Vec::new(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (config, handler) = (config.clone(), handler.clone());
            tokio::spawn(async move {
                if let Ok(running) = server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    FakeSsh {
        port,
        fingerprint,
        subsystems,
    }
}
