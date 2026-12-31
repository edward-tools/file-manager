//! 連線的清單、新增與找出是哪一筆。

use super::*;

impl Main {
    pub(super) fn ai_view(&self, found: &Site) -> SiteView {
        SiteView {
            id: found.id.clone(),
            name: found.name.clone(),
            protocol: found.protocol,
            host: found.host.clone(),
            port: found.port,
            user: found.user.clone(),
            login: match found.login {
                Login::Password => "password",
                Login::Key(_) => "key",
                Login::Agent => "agent",
            }
            .to_owned(),
            start: found.start.clone(),
            connected: self.net.live.contains(&found.id) || self.net.ai_live.contains(&found.id),
            first_use_asks: found.ai_added,
        }
    }

    /// 使用者看過這筆連線了（按了允許，或自己打開連上）：AI 之後用它不用再問。
    pub(crate) fn vouch_site(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.site(id).is_some_and(|s| s.ai_added) {
            return;
        }
        self.change_sites(
            |sites| {
                if let Some(site) = sites.iter_mut().find(|s| s.id == id) {
                    site.ai_added = false;
                }
            },
            cx,
        );
    }

    pub(crate) fn ai_sites(&mut self, cx: &mut Context<Self>) -> Answer {
        if !self.can_connect() {
            return failure(t!(app_ai::no_service));
        }
        self.reload_sites(cx);
        let closed = self.settings.sites.iter().filter(|s| !s.ai.allowed);
        let closed = closed.count();
        Answer::Sites(SiteList {
            sites: self
                .settings
                .sites
                .iter()
                .filter(|s| s.ai.allowed)
                .map(|s| self.ai_view(s))
                .collect(),
            note: (closed > 0).then(|| t!(app_ai::sites_closed(closed))),
        })
    }

    /// 檢查規則跟表單用同一份；主機、埠、帳號、類型都一樣的不重複加。
    pub(crate) fn ai_add_site(&mut self, new: NewSite, cx: &mut Context<Self>) -> Answer {
        if !self.can_connect() {
            return failure(t!(app_ai::no_service));
        }
        let login = match (&new.key, new.agent) {
            (Some(_), true) => return bad(t!(app_ai::key_or_agent)),
            (Some(_), false) => Login::Key(PathBuf::new()),
            (None, true) => Login::Agent,
            (None, false) => Login::Password,
        };
        if login != Login::Password && !matches!(new.protocol, Protocol::Auto | Protocol::Sftp) {
            return bad(t!(app_ai::password_only));
        }
        let mut base = crate::main_view::net_forms::blank();
        (base.protocol, base.login) = (new.protocol, login);
        // 沒加密的 FTP 要使用者自己同意；這裡先讓其他欄位照常檢查。
        base.plain_accepted = true;
        let port = match new.port {
            Some(port) => port.to_string(),
            None if new.protocol == Protocol::Auto => String::new(),
            None => new.protocol.default_port().to_string(),
        };
        let draft = site::Draft {
            name: new.name,
            host: new.host,
            port,
            user: new.user,
            key: new.key.unwrap_or_default(),
            start: new.start.unwrap_or_default(),
        };
        let mut found = match site::validate(&base, &draft) {
            Ok(found) => found,
            Err(why) => return bad(why),
        };
        found.plain_accepted = false;
        found.direct = new.direct;
        let same = {
            let found = found.clone();
            move |old: &Site| {
                let kind = if found.protocol == Protocol::Auto {
                    // 只跟「自動」或自動認出來的比；認出來之後類型與埠會改掉。
                    let automatic = old.protocol == Protocol::Auto || old.detected;
                    automatic
                        && if found.port == 0 {
                            old.port == 0 || old.port == old.protocol.default_port()
                        } else {
                            old.port == found.port
                        }
                } else {
                    old.protocol == found.protocol && old.port == found.port
                };
                kind && old.host.eq_ignore_ascii_case(&found.host) && old.user == found.user
            }
        };
        // 排隊的時候使用者可能把開關關掉了：存之前重讀再看一次。
        self.reload_ai(cx);
        if !self.settings.remote.enabled {
            return Answer::error(Refusal::AiOff, t!(app_ai::ai_turned_off));
        }
        if let Some(why) = self.settings.remote.allow.refusal("remote_add") {
            return Answer::error(Refusal::NotAllowed, why);
        }
        if let Some(old) = self.settings.sites.iter().find(|s| same(s)) {
            if !old.ai.allowed {
                return Answer::error(Refusal::NotAllowed, site_closed(old));
            }
            return Answer::Added(SiteAdded {
                site: self.ai_view(old),
                existed: true,
            });
        }
        // 同一台、同一個帳號已經有限制的：新的一筆照樣限制，換個類型或埠再加一次不能繞過。
        let same_account = self
            .settings
            .sites
            .iter()
            .filter(|s| s.host.eq_ignore_ascii_case(&found.host) && s.user == found.user);
        let mut limit = None;
        for old in same_account.filter(|s| !s.ai.is_default()) {
            if limit.is_none() || !old.ai.allowed {
                limit = Some(old.ai.clone());
            }
        }
        found.ai = limit.unwrap_or_default();
        found.id = self.new_site_id();
        found.ai_added = true;
        // 新的一筆名下沒有存任何密碼。
        found.remember = false;
        self.change_sites(
            |sites| {
                if !sites.iter().any(&same) {
                    sites.push(found.clone());
                }
            },
            cx,
        );
        let Some(now) = self.settings.sites.iter().find(|s| same(s)) else {
            return failure(t!(app_ai::not_added));
        };
        Answer::Added(SiteAdded {
            existed: now.id != found.id,
            site: self.ai_view(now),
        })
    }

    /// 計畫裡的連線開表時就定好是哪一筆，之後只認編號（名稱中途可能被改）。
    #[allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則
    pub(crate) fn ai_plan_sites(
        &mut self,
        plan: &mut fm_core::ai_plan::Plan,
        cx: &mut Context<Self>,
    ) -> Result<(), Answer> {
        for (at, step) in plan.steps.iter_mut().enumerate() {
            let Some(connection) = &mut step.connection else {
                continue;
            };
            let found = self.ai_find_site(connection, cx);
            *connection = found
                .map_err(|answer| match answer {
                    Answer::Error { code, message } => {
                        Answer::error(code, t!(win_ai::plan_step_bad(at + 1, &message)))
                    }
                    other => other,
                })?
                .id;
        }
        Ok(())
    }

    /// 計畫的一步用的連線現在叫什麼；只拿來顯示。
    pub fn plan_site(&self, step: &fm_core::ai_plan::PlanStep) -> Option<String> {
        let id = step.connection.as_deref()?;
        Some(self.site(id).map_or(id, |site| &site.name).to_owned())
    }

    /// 名稱或 `id` → 連線。
    #[allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則
    pub(super) fn ai_find_site(
        &mut self,
        connection: &str,
        cx: &mut Context<Self>,
    ) -> Result<SiteRef, Answer> {
        if !self.can_connect() {
            return Err(failure(t!(app_ai::no_service)));
        }
        self.reload_sites(cx);
        let sites = &self.settings.sites;
        let found = match sites.iter().find(|s| s.id == connection) {
            Some(found) => found,
            None => {
                let named: Vec<&Site> = sites.iter().filter(|s| s.name == connection).collect();
                match named[..] {
                    [one] => one,
                    [] => {
                        return Err(bad(t!(app_ai::no_connection(connection))));
                    }
                    _ => {
                        return Err(bad(t!(app_ai::ambiguous_connection(connection))));
                    }
                }
            }
        };
        if !found.ai.allowed {
            return Err(Answer::error(Refusal::NotAllowed, site_closed(found)));
        }
        Ok(SiteRef {
            id: found.id.clone(),
            name: found.name.clone(),
        })
    }
}
