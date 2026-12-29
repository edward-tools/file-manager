//! 登入時要問使用者、拿記住的密碼、回報主機身分。SFTP 與 FTP 共用。
//!
//! 密碼只放在 `Zeroizing` 裡；連線以外的地方不保存。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fm_core::net::{Answer, Prompt, Protocol, Question, Site, TlsVersion};
use zeroize::Zeroizing;

use crate::cred::{self, Vault};
use crate::detect::Ports;
use crate::session::{Fail, Result};

/// 引擎那一側：把問題送到畫面、把身分與 TLS 版本的變化告訴畫面。
#[async_trait]
pub trait Ui: Send + Sync {
    /// 等使用者回答。取消回 `Answer::Cancel`。
    async fn ask(&self, site: &str, question: Question) -> Answer;
    fn site_changed(&self, site: &Site);
}

pub struct Login {
    pub site: Site,
    /// 「自動」又沒填埠時試哪些埠；測試才改。
    pub ports: Ports,
    /// 引擎手上的那一份，改了就跟著換。
    pub(crate) mirror: Option<Arc<Mutex<Site>>>,
    /// 下一次問密碼時一起說明的事。
    pub(crate) note: Option<String>,
    ui: Arc<dyn Ui>,
    vault: Arc<dyn Vault>,
    /// 使用者勾了記住，登入成功才寫。
    keep: Option<Zeroizing<String>>,
    /// 記住的那一份試過了。
    used_stored: bool,
    /// 用的是記住的那一份。
    from_store: bool,
}

impl Login {
    pub fn new(site: Site, ui: Arc<dyn Ui>, vault: Arc<dyn Vault>) -> Self {
        Self {
            site,
            ports: Ports::default(),
            mirror: None,
            note: None,
            ui,
            vault,
            keep: None,
            used_stored: false,
            from_store: false,
        }
    }

    /// 上一次 `secret` 給的是不是記住的那一份。
    pub fn was_stored(&self) -> bool {
        self.from_store
    }

    /// 問使用者；取消就是整個連線失敗。
    pub async fn ask(&self, question: Question) -> Result<Answer> {
        match self.ui.ask(&self.site.id, question).await {
            Answer::Cancel => Err(Fail::cancelled()),
            answer => Ok(answer),
        }
    }

    /// 密碼或金鑰通行碼。第一次先用記住的；失敗後帶 `reason`（例如「密碼不對」）再呼叫。
    pub async fn secret(
        &mut self,
        prompt: &str,
        reason: Option<String>,
    ) -> Result<Zeroizing<String>> {
        self.from_store = false;
        if self.site.remember && !self.used_stored {
            self.used_stored = true;
            if let Some(stored) = self
                .vault
                .read(&self.site.id)
                .and_then(|found| cred::unseal(&self.site, &found))
            {
                self.from_store = true;
                return Ok(stored);
            }
        }
        let question = Question::Secrets {
            prompts: vec![Prompt {
                text: prompt.to_owned(),
                echo: false,
            }],
            reason: reason.or_else(|| self.note.take()),
            can_remember: true,
        };
        let Answer::Secrets { values, remember } = self.ask(question).await? else {
            return Err(Fail::cancelled());
        };
        let mut values = values.into_iter().map(|s| Zeroizing::new(s.0));
        let value = values.next().ok_or_else(Fail::cancelled)?;
        self.keep = remember.then(|| value.clone());
        Ok(value)
    }

    /// 伺服器一題一題問的（驗證碼等），不能記住。
    pub async fn prompts(
        &self,
        prompts: Vec<Prompt>,
        reason: Option<String>,
    ) -> Result<Vec<Zeroizing<String>>> {
        let count = prompts.len();
        let question = Question::Secrets {
            prompts,
            reason,
            can_remember: false,
        };
        let Answer::Secrets { values, .. } = self.ask(question).await? else {
            return Err(Fail::cancelled());
        };
        let mut values: Vec<_> = values.into_iter().map(|s| Zeroizing::new(s.0)).collect();
        values.resize_with(count, Default::default);
        Ok(values)
    }

    /// 登入成功：使用者勾了記住才寫進認證管理員。
    pub fn succeeded(&mut self) -> Result<()> {
        if let Some(secret) = self.keep.take() {
            let sealed = cred::seal(&self.site, &secret);
            self.vault.write(&self.site.id, &self.site.user, &sealed)?;
            self.site.remember = true;
        }
        Ok(())
    }

    /// 使用者接受了這個主機身分。
    pub fn trust(&mut self, fingerprint: String) {
        self.site.trusted = Some(fingerprint);
        self.changed();
    }

    /// 使用者答應這筆連線用沒有加密的 FTP。
    pub(crate) fn accept_plain(&mut self) {
        self.site.plain_accepted = true;
        self.changed();
    }

    /// 換成認出來的類型與埠。之前為舊目的地確認、輸入的東西全部不沿用。
    pub(crate) fn resolve(&mut self, protocol: Protocol, port: u16) {
        self.site.protocol = protocol;
        self.site.port = port;
        self.site.plain_accepted = protocol == Protocol::Ftp;
        self.site.trusted = None;
        self.site.tls = TlsVersion::Auto;
        self.keep = None;
        self.used_stored = false;
        self.from_store = false;
        self.changed();
    }

    fn changed(&self) {
        if let Some(mirror) = &self.mirror {
            *crate::pool::lock(mirror) = self.site.clone();
        }
        self.ui.site_changed(&self.site);
    }

    /// 連線建好之後、工作中的線才發現要改 TLS 版本時用（FTPS）。
    pub fn tls_reporter(&self) -> impl Fn(TlsVersion) + Send + Sync + use<> {
        let (ui, site) = (self.ui.clone(), self.site.clone());
        move |tls| {
            let mut site = site.clone();
            site.tls = tls;
            ui.site_changed(&site);
        }
    }

    /// 自動把 TLS 版本改掉（FTPS）。
    pub fn set_tls(&mut self, tls: TlsVersion) {
        self.site.tls = tls;
        self.changed();
    }
}
