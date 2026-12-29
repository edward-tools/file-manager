//! 對行程內的假 SSH 伺服器：`sftp` 子系統不回覆、馬上關、回覆前就關、整條斷線。

mod fake_ssh;
mod ftp_common;

use std::time::{Duration, Instant};

use fake_ssh::{FakeSsh, Sftp};
use fm_core::net::{FailKind, Protocol, Site};
use fm_net::session::Fail;
use ftp_common::*;

const PASSWORD: &str = "fake-password";
const NO_SFTP: &str = "開了 SSH，但沒有開 SFTP";

fn trusted(fake: &FakeSsh) -> Site {
    let mut site = site(Protocol::Sftp, fake.port, "u");
    site.trusted = Some(fake.fingerprint.clone());
    site
}

async fn refused(how: Sftp) -> (Fail, Duration) {
    let fake = fake_ssh::start(PASSWORD, how, how).await;
    let started = Instant::now();
    let error = connect(trusted(&fake), &screen(PASSWORD))
        .await
        .err()
        .unwrap_or_else(|| panic!("{how:?} 竟然連上了"));
    (error, started.elapsed())
}

/// 不回覆子系統要求、收到 `INIT` 才動的伺服器：等 10 秒後照樣往下送。
#[tokio::test]
async fn a_server_that_waits_for_init_still_connects() {
    let fake = fake_ssh::start(PASSWORD, Sftp::Mute, Sftp::Mute).await;
    let started = Instant::now();
    let link = connect(trusted(&fake), &screen(PASSWORD)).await.unwrap();
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(10) && took < Duration::from_secs(20),
        "{took:?}"
    );
    // 之後開的線一樣。
    link.open().await.unwrap();
    link.close().await;
}

#[tokio::test]
async fn a_channel_closed_on_an_open_connection_means_no_sftp() {
    for how in [
        Sftp::Refused,
        Sftp::EofFirst,
        Sftp::CloseFirst,
        Sftp::SuccessThenClose,
        Sftp::SuccessThenCloseLater,
    ] {
        let (error, took) = refused(how).await;
        assert_eq!(error.kind, FailKind::Unsupported, "{how:?}");
        assert!(error.message.contains(NO_SFTP), "{how:?} {}", error.message);
        assert!(took < Duration::from_secs(5), "{how:?} {took:?}");
    }
}

#[tokio::test]
async fn a_dropped_connection_is_not_reported_as_no_sftp() {
    for how in [Sftp::DropFirst, Sftp::SuccessThenDrop] {
        // 斷線與通道關閉的通知誰先到不一定，多跑幾次。
        for _ in 0..10 {
            let (error, _) = refused(how).await;
            assert!(error.lost, "{how:?} {}", error.message);
            assert!(!error.message.contains(NO_SFTP), "{how:?}");
        }
    }
}

/// 連上之後再開的線被關：是斷線，不是沒開 SFTP。
#[tokio::test]
async fn a_later_line_being_closed_is_not_reported_as_no_sftp() {
    for how in [Sftp::CloseFirst, Sftp::EofFirst, Sftp::SuccessThenClose] {
        let fake = fake_ssh::start(PASSWORD, Sftp::Works, how).await;
        let link = connect(trusted(&fake), &screen(PASSWORD)).await.unwrap();
        let error = link.open().await.err().unwrap();
        assert!(error.lost, "{how:?} {}", error.message);
        assert!(!error.message.contains(NO_SFTP), "{how:?}");
        assert!(!link.is_closed());
        link.close().await;
    }
}
