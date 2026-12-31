//! FTP 測試共用：假的畫面與認證管理員、連線。

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fm_core::net::{
    Answer, NameEncoding, Protocol, Question, RemoteEntry, RemotePath, Secret, Site, TlsVersion,
};
use fm_net::connect::Network;
use fm_net::cred::Vault;
use fm_net::detect::Ports;
use fm_net::login::{Login, Ui};
use fm_net::session::{Connect, Link, Result, Session};
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Screen {
    pub password: String,
    /// 憑證詢問要不要接受。
    pub trust: bool,
    /// 「沒有加密」要不要答應。
    pub plain: bool,
    pub asked: Mutex<Vec<Question>>,
    pub changed: Mutex<Vec<Site>>,
}

#[async_trait]
impl Ui for Screen {
    async fn ask(&self, _site: &str, question: Question) -> Answer {
        self.asked.lock().unwrap().push(question.clone());
        match question {
            Question::HostKey { .. } | Question::Certificate { .. } if self.trust => Answer::Trust,
            Question::PlainOnly { .. } if self.plain => Answer::Trust,
            Question::Secrets { .. } => Answer::Secrets {
                values: vec![Secret(self.password.clone())],
                remember: false,
            },
            _ => Answer::Cancel,
        }
    }

    fn site_changed(&self, site: &Site) {
        self.changed.lock().unwrap().push(site.clone());
    }
}

pub struct NoVault;

impl Vault for NoVault {
    fn read(&self, _site: &str) -> Option<Zeroizing<String>> {
        None
    }
    fn write(&self, _site: &str, _user: &str, _secret: &str) -> Result<()> {
        Ok(())
    }
    fn delete(&self, _site: &str) -> Result<()> {
        Ok(())
    }
}

pub fn screen(password: &str) -> Arc<Screen> {
    Arc::new(Screen {
        password: password.into(),
        trust: true,
        ..Screen::default()
    })
}

pub fn site(protocol: Protocol, port: u16, user: &str) -> Site {
    Site {
        id: "test".into(),
        name: "test".into(),
        protocol,
        host: "127.0.0.1".into(),
        port,
        user: user.into(),
        login: Default::default(),
        start: String::new(),
        remember: false,
        encoding: NameEncoding::Utf8,
        tls: TlsVersion::Auto,
        trusted: None,
        plain_accepted: protocol == Protocol::Ftp,
        direct: false,
        detected: false,
        ai_added: false,
        ai_uploaded: false,
        ai: Default::default(),
    }
}

pub async fn connect(site: Site, screen: &Arc<Screen>) -> Result<Arc<dyn Link>> {
    let mut login = Login::new(site, screen.clone(), Arc::new(NoVault));
    Network.connect(&mut login).await
}

/// 「自動」連線，沒填埠時試這三個埠。
pub async fn connect_auto(site: Site, screen: &Arc<Screen>, ports: Ports) -> Result<Arc<dyn Link>> {
    let mut login = Login::new(site, screen.clone(), Arc::new(NoVault));
    login.ports = ports;
    Network.connect(&mut login).await
}

pub async fn entries(session: &mut Box<dyn Session>, folder: &RemotePath) -> Vec<RemoteEntry> {
    let mut all = Vec::new();
    session
        .list(folder, &mut |mut batch| {
            all.append(&mut batch);
            true
        })
        .await
        .unwrap();
    all
}

pub fn path(text: &str) -> RemotePath {
    RemotePath::parse(text).unwrap()
}
