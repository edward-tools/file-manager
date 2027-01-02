//! 遠端連線的視窗：連線設定、刪除、詢問（密碼、主機身分）、身分變了、關閉前。
//!
//! 密碼只存在詢問視窗的打字框裡；回答或取消後整個丟掉，不寫進任何狀態或紀錄。

use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::api::Location;
use fm_core::net::{
    Answer, Command, Login, NameEncoding, Protocol, Question, RemotePath, Secret,
    Site as SiteConfig, TlsVersion, Work,
};
use fm_core::site::{self, Draft};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Main;
use super::files::{Dialog, closing};
use super::net::remote_site;

/// 連線設定視窗的打字框。
pub const NAME: usize = 0;
pub const HOST: usize = 1;
pub const PORT: usize = 2;
pub const USER: usize = 3;
pub const KEY: usize = 4;
pub const START: usize = 5;
pub const AI_ROOT: usize = 6;

/// 埠欄的內容；0 是「沒有填」。
fn port_text(port: u16) -> String {
    match port {
        0 => String::new(),
        port => port.to_string(),
    }
}

fn port_hint(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Auto => fm_core::t!(app_remote::port_hint),
        _ => "",
    }
}

pub struct SiteForm {
    /// 是新增（含複製出來的）還是改現有的。
    pub adding: bool,
    pub base: SiteConfig,
    /// 打開視窗時的內容：存檔只套使用者改過的欄位。
    original: SiteConfig,
    pub inputs: Vec<Entity<InputState>>,
    pub advanced: bool,
    pub error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

/// 要使用者回答的事。
pub struct AskForm {
    pub ask: u64,
    pub site: String,
    pub question: Question,
    /// 是為了 AI 的工作問的（使用者自己沒在連）：視窗多一行「AI 要求連線」。
    pub ai: bool,
    /// 每一題一個打字框；密碼與驗證碼是遮住的。
    pub inputs: Vec<Entity<InputState>>,
    pub remember: bool,
    _subscriptions: Vec<Subscription>,
}

pub(crate) fn blank() -> SiteConfig {
    SiteConfig {
        id: String::new(),
        name: String::new(),
        protocol: Protocol::Auto,
        host: String::new(),
        port: Protocol::Auto.default_port(),
        user: String::new(),
        login: Login::Password,
        start: String::new(),
        remember: false,
        encoding: NameEncoding::Utf8,
        tls: TlsVersion::Auto,
        trusted: None,
        plain_accepted: false,
        direct: false,
        detected: false,
        ai_added: false,
        ai_uploaded: false,
        ai: Default::default(),
    }
}

impl Main {
    pub(crate) fn new_site_id(&self) -> String {
        let mut number = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_micros() as u64);
        loop {
            let id = format!("{number:x}");
            if self.site(&id).is_none() {
                return id;
            }
            number += 1;
        }
    }

    pub fn add_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.site_form(true, blank(), window, cx);
    }

    pub fn edit_site(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_sites(cx);
        if let Some(found) = self.site(id).cloned() {
            self.site_form(false, found, window, cx);
        }
    }

    /// 複製一筆：密碼不會跟著複製（存在原本那筆的名下）。
    pub fn copy_site(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_sites(cx);
        if let Some(mut found) = self.site(id).cloned() {
            found.id = String::new();
            found.ai_uploaded = false;
            found.name = fm_core::t!(app_remote::copy_of(&found.name));
            self.site_form(true, found, window, cx);
        }
    }

    fn site_form(
        &mut self,
        adding: bool,
        base: SiteConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() || !self.can_connect() {
            return;
        }
        if self.closing_started() {
            return self.say(closing(), cx);
        }
        let key = match &base.login {
            Login::Key(path) => path.to_string_lossy().into_owned(),
            _ => String::new(),
        };
        let fields = [
            (fm_core::t!(app_remote::example_nas), base.name.clone()),
            (fm_core::t!(app_remote::name_or_ip), base.host.clone()),
            (port_hint(base.protocol), port_text(base.port)),
            (fm_core::t!(app_remote::user_name), base.user.clone()),
            (fm_core::t!(app_remote::key_path), key),
            (fm_core::t!(app_remote::start_hint), base.start.clone()),
            (fm_core::t!(app_remote::example_root), base.ai.root.clone()),
        ];
        let inputs: Vec<Entity<InputState>> = fields
            .iter()
            .map(|(hint, value)| self.dialog_input(hint, value, window, cx))
            .collect();
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(Dialog::Site(form)) = &mut this.files.dialog {
                            form.error = None;
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } => this.save_site(window, cx),
                    _ => {}
                })
            })
            .collect();
        let first = inputs[NAME].clone();
        // 連線時自動改過 TLS 版本：進階直接打開，看得到、也能改回自動。
        let advanced = base.tls != TlsVersion::Auto;
        let form = SiteForm {
            adding,
            original: base.clone(),
            base,
            inputs,
            advanced,
            error: None,
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Site(Box::new(form)), window, cx);
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    fn site_form_mut(&mut self) -> Option<&mut SiteForm> {
        match &mut self.files.dialog {
            Some(Dialog::Site(form)) => Some(form),
            _ => None,
        }
    }

    /// 換類型時，埠還是原本類型的預設值才跟著換。
    pub fn set_protocol(
        &mut self,
        protocol: Protocol,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.site_form_mut() else {
            return;
        };
        let old = form.base.protocol;
        form.base.protocol = protocol;
        form.error = None;
        if !matches!(protocol, Protocol::Sftp | Protocol::Auto) {
            form.base.login = Login::Password;
        }
        let port = form.inputs[PORT].clone();
        let typed = port.read(cx).value().trim().to_owned();
        let follow = typed.is_empty() || typed == port_text(old.default_port());
        port.update(cx, |input, cx| {
            input.set_placeholder(port_hint(protocol), window, cx);
            if follow {
                input.set_value(port_text(protocol.default_port()), window, cx)
            }
        });
        cx.notify();
    }

    pub fn set_login(&mut self, login: Login, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.login = login;
            form.error = None;
            cx.notify();
        }
    }

    pub fn set_encoding(&mut self, encoding: NameEncoding, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.encoding = encoding;
            cx.notify();
        }
    }

    pub fn set_tls(&mut self, tls: TlsVersion, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.tls = tls;
            cx.notify();
        }
    }

    pub fn toggle_advanced(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.advanced = !form.advanced;
            cx.notify();
        }
    }

    pub fn toggle_site_ai(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.ai.allowed = !form.base.ai.allowed;
            form.error = None;
            cx.notify();
        }
    }

    pub fn toggle_direct(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.direct = !form.base.direct;
            cx.notify();
        }
    }

    pub fn toggle_plain(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.plain_accepted = !form.base.plain_accepted;
            form.error = None;
            cx.notify();
        }
    }

    /// 清掉記住的主機身分：下次連線會重新給你看指紋。按「儲存」才生效。
    pub fn forget_identity(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.site_form_mut() {
            form.base.trusted = None;
            cx.notify();
        }
    }

    /// 馬上生效，不等按「儲存」：刪掉存的密碼，之後連線時再問。
    pub fn forget_password(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.site_form_mut() else {
            return;
        };
        form.base.remember = false;
        form.original.remember = false;
        let id = form.base.id.clone();
        if self.define(&id) {
            self.net.send(Command::Forget { site: id.clone() });
        }
        self.change_sites(
            |sites| {
                if let Some(target) = sites.iter_mut().find(|s| s.id == id) {
                    target.remember = false;
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn save_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new_id = self.new_site_id();
        let Some(Dialog::Site(form)) = &mut self.files.dialog else {
            return;
        };
        let text = |index: usize| form.inputs[index].read(cx).value().to_string();
        let draft = Draft {
            name: text(NAME),
            host: text(HOST),
            port: text(PORT),
            user: text(USER),
            key: text(KEY),
            start: text(START),
        };
        let mut found = match site::validate(&form.base, &draft) {
            Ok(found) => found,
            Err(why) => {
                form.error = Some(why.into());
                return cx.notify();
            }
        };
        // 沒勾「AI 可以用」時這一欄藏著：不驗，原本的值留著。
        if found.ai.allowed {
            let root = text(AI_ROOT);
            let root = root.trim();
            found.ai.root = match RemotePath::parse(root) {
                Some(path) if path != RemotePath::root() => path.to_string(),
                Some(_) => String::new(),
                None if root.is_empty() => String::new(),
                None => {
                    form.error = Some(fm_core::t!(app_remote::bad_ai_root).into());
                    return cx.notify();
                }
            };
        }
        let adding = form.adding;
        let original = form.original.clone();
        self.end_dialog(window, cx);
        if adding {
            found.id = new_id;
            // 新的一筆名下沒有存任何密碼。
            found.remember = false;
            self.change_sites(|sites| sites.push(found.clone()), cx);
        } else {
            let id = found.id.clone();
            self.reload_sites(cx);
            let Some(old) = self.site(&id).cloned() else {
                return self.say(fm_core::t!(app_remote::gone_not_saved), cx);
            };
            self.change_sites(
                |sites| {
                    if let Some(target) = sites.iter_mut().find(|s| s.id == id) {
                        site::apply_edit(target, &original, &found);
                    }
                },
                cx,
            );
            let Some(now) = self.site(&id).cloned() else {
                return;
            };
            if now == old {
                return;
            }
            if now.ai != old.ai {
                self.ai_permission_changed(&id);
                // 只改了 AI 的限制：連線本身沒變，不用重連。
                let mut same = old.clone();
                same.ai = now.ai.clone();
                if same == now {
                    self.close_stale_confirms(window, cx);
                    return cx.notify();
                }
            }
            // 換了目的地或登入方式：舊密碼刪掉，免得送到別的地方。
            if !site::same_destination(&old, &now) && self.can_connect() {
                self.net.send(Command::Forget { site: id.clone() });
            }
            // 引擎知道舊的內容：換掉它（舊連線會關掉）。
            if self.net.defined.contains(&id) {
                // 換了主機：AI 還沒動手的（含查好、排著等確認的）作廢，重新要求才會重查。
                if !site::same_destination(&old, &now) || old.encoding != now.encoding {
                    self.ai_site_changed(&id);
                    self.close_stale_confirms(window, cx);
                }
                self.net.send(Command::Site {
                    site: Box::new(now),
                });
                if self.net.live.contains(&id) {
                    self.disconnect(&id, cx);
                    self.say(fm_core::t!(app_remote::settings_changed), cx);
                }
            }
        }
        self.update_title(window);
        cx.notify();
    }

    pub fn ask_remove_site(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_sites(cx);
        if self.files.dialog.is_some() || self.site(id).is_none() {
            return;
        }
        if self.net.busy(id) {
            return self.say(fm_core::t!(app_remote::delete_busy), cx);
        }
        self.show_dialog(Dialog::RemoveSite(id.to_owned()), window, cx);
    }

    /// 刪除連線：存的密碼一起刪，釘選拿掉，停在裡面的分頁回到「本機」。
    pub fn confirm_remove_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::RemoveSite(_))) {
            return;
        }
        let Some(Dialog::RemoveSite(id)) = self.end_dialog(window, cx) else {
            return;
        };
        if !self.can_connect() {
            return;
        }
        self.define(&id);
        self.net.send(Command::Forget { site: id.clone() });
        self.change_sites(|sites| sites.retain(|s| s.id != id), cx);
        self.drop_site(&id, cx);
        self.update_title(window);
        self.save_soon(cx);
        cx.notify();
    }

    /// 這個連線沒了：中斷、清掉釘選與續傳紀錄，停在裡面的分頁回到「本機」。
    pub(crate) fn drop_site(&mut self, id: &str, cx: &mut Context<Self>) {
        self.net.send(Command::Disconnect {
            site: id.to_owned(),
        });
        let id = id.to_owned();
        self.net.live.remove(&id);
        self.net.defined.remove(&id);
        self.net.clip.take_if(|clip| clip.site == id);
        self.net
            .reports
            .retain(|r| r.again.as_ref().is_none_or(|(site, _)| *site != id));
        self.settings
            .pins
            .retain(|pin| remote_site(&Location::from(pin)) != Some(id.as_str()));
        let inside: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .filter(|p| remote_site(&p.location) == Some(id.as_str()))
            .map(|p| p.id)
            .collect();
        for pane in inside {
            self.drop_request(pane);
            if let Some(state) = self.ws.pane_by_id_mut(pane) {
                state.relocate(Location::ThisPc);
            }
            if self.panes.contains_key(&pane) {
                self.reload(pane, cx);
            }
        }
        self.save_soon(cx);
    }

    pub(crate) fn asked(
        &mut self,
        ask: u64,
        at: String,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 沒有這筆連線、或使用者與 AI 都沒有要連：一律當作取消。
        let ai = self.ai_waits_for(&at);
        if self.site(&at).is_none()
            || !(ai || self.net.live.contains(&at))
            || self.closing_started()
        {
            return self.net.send(Command::Answer {
                ask,
                answer: Answer::Cancel,
            });
        }
        let mut inputs = Vec::new();
        if let Question::Secrets { prompts, .. } = &question {
            for prompt in prompts {
                let input = self.dialog_input("", "", window, cx);
                let masked = !prompt.echo;
                input.update(cx, |input, cx| input.set_masked(masked, window, cx));
                inputs.push(input);
            }
        }
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.answer_secrets(window, cx);
                    }
                })
            })
            .collect();
        let remember = self.site(&at).is_some_and(|s| s.remember);
        let first = inputs.first().cloned();
        if ai {
            self.ai_asking(&at);
        }
        let form = AskForm {
            ask,
            ai: ai && !self.net.user_wants(&at),
            site: at,
            question,
            inputs,
            remember,
            _subscriptions: subscriptions,
        };
        let shown = self.files.dialog.is_none() && !form.ai;
        self.show_dialog(Dialog::Ask(Box::new(form)), window, cx);
        if shown && let Some(first) = first {
            first.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn toggle_remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Ask(form)) = &mut self.files.dialog {
            form.remember = !form.remember;
            // 點勾選框會讓打字框失去焦點；接著打字、按 Enter 要照常有用。
            let next = form
                .inputs
                .iter()
                .find(|input| input.read(cx).value().is_empty())
                .or_else(|| form.inputs.last())
                .cloned();
            if let Some(input) = next {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
        }
    }

    /// 詢問視窗的「連線」。
    pub fn answer_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Ask(form)) = &self.files.dialog else {
            return;
        };
        let Question::Secrets { can_remember, .. } = form.question else {
            return;
        };
        let values = form
            .inputs
            .iter()
            .map(|input| Secret(input.read(cx).value().to_string()))
            .collect();
        let (ask, at, remember) = (form.ask, form.site.clone(), form.remember && can_remember);
        self.end_dialog(window, cx);
        if can_remember && self.site(&at).is_some_and(|s| s.remember != remember) {
            self.change_sites(
                |sites| {
                    if let Some(found) = sites.iter_mut().find(|s| s.id == at) {
                        found.remember = remember;
                    }
                },
                cx,
            );
            if !remember {
                // 之前存的那份不要了。
                self.net.send(Command::Forget { site: at });
            }
        }
        self.net.send(Command::Answer {
            ask,
            answer: Answer::Secrets { values, remember },
        });
    }

    /// 「信任並連線」。
    pub fn trust_identity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Ask(form)) = &self.files.dialog else {
            return;
        };
        if matches!(form.question, Question::Secrets { .. }) {
            return;
        }
        let ask = form.ask;
        self.end_dialog(window, cx);
        self.net.send(Command::Answer {
            ask,
            answer: Answer::Trust,
        });
    }

    /// 主機身分跟記下的不同：只能停下來。
    pub(crate) fn identity_changed(
        &mut self,
        at: String,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown =
            |dialog: &Dialog| matches!(dialog, Dialog::Identity { site, .. } if *site == at);
        if self
            .files
            .dialog
            .iter()
            .chain(&self.files.waiting)
            .any(shown)
        {
            return;
        }
        self.show_dialog(Dialog::Identity { site: at, message }, window, cx);
    }

    pub fn open_identity_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Identity { .. })) {
            return;
        }
        if let Some(Dialog::Identity { site, .. }) = self.end_dialog(window, cx) {
            self.edit_site(&site, window, cx);
            self.toggle_advanced(cx);
        }
    }

    /// 關視窗前：有傳輸在做就先問。回傳現在可不可以關。
    pub(crate) fn may_close_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.net.saved || self.transfers_running() == 0 {
            return true;
        }
        if self.net.closing {
            return false;
        }
        if !matches!(self.files.dialog, Some(Dialog::ClosingRemote)) {
            if let Some(current) = self.files.dialog.take() {
                self.files.waiting.push_front(current);
            }
            self.show_dialog(Dialog::ClosingRemote, window, cx);
        }
        false
    }

    pub fn transfers_running(&self) -> usize {
        let Some(backend) = &self.net.backend else {
            return 0;
        };
        let shown = self
            .net
            .jobs
            .iter()
            .filter(|j| j.stage == super::net_work::Stage::Running)
            .count()
            + self.net.ai.iter().filter(|j| j.running()).count();
        shown.max(backend.active())
    }

    /// 「還有傳輸沒做完」框的內文：停下來會怎樣，直接上傳的跟一般的不一樣。
    pub fn closing_remote_text(&self) -> String {
        let mine = self
            .net
            .jobs
            .iter()
            .filter(|j| j.stage == super::net_work::Stage::Running)
            .map(|j| (&j.work, &j.progress));
        let ai = self.net.ai.iter();
        let all = mine.chain(ai.filter_map(|j| Some((j.running_work()?, &j.progress))));
        // 刪除、改名、搬移沒有「接著傳」這回事。
        let changing = all.clone().any(|(work, _)| {
            matches!(
                work,
                Work::Rename { .. } | Work::Move { .. } | Work::Delete { .. }
            )
        });
        // 複製也沒有：沒寫完的暫存檔會刪掉。
        let copying = all
            .clone()
            .any(|(work, _)| matches!(work, Work::Copy { .. }));
        let running = all
            .filter(|(work, _)| matches!(work, Work::Upload { .. } | Work::Download { .. }))
            .map(|(work, p)| (matches!(work, Work::Upload { .. }), p));
        let direct = running.clone().any(|(_, p)| p.direct);
        let overwriting = running.clone().any(|(_, p)| p.overwriting);
        // 上傳還沒有傳出任何東西時，還不知道是不是直接上傳。
        let unsure = |upload: bool, p: &fm_core::net::WorkProgress| upload && p.bytes_done == 0;
        let early = running
            .clone()
            .any(|(upload, p)| !p.direct && unsure(upload, p));
        let others = running
            .clone()
            .any(|(upload, p)| !p.direct && !unsure(upload, p));
        let mut what = String::new();
        if direct {
            what.push_str(fm_core::t!(app_remote::close_direct));
            if overwriting {
                what.push_str(fm_core::t!(app_remote::close_overwriting));
            }
            what.push_str(fm_core::t!(app_remote::sentence_end));
        }
        if early {
            what.push_str(fm_core::t!(app_remote::close_early));
        }
        if others && !what.is_empty() {
            what.push_str(fm_core::t!(app_remote::close_other));
        }
        if others || (what.is_empty() && !changing && !copying) {
            what.push_str(fm_core::t!(app_remote::close_kept(others)));
        }
        if changing {
            what.push_str(fm_core::t!(app_remote::close_changing));
        }
        if copying {
            what.push_str(fm_core::t!(app_remote::close_copying));
        }
        fm_core::t!(app_remote::close_body(self.transfers_running(), &what))
    }

    /// 「停止並關閉」。
    pub fn close_stopping_transfers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = self.net.backend.clone() else {
            return;
        };
        self.net.closing = true;
        self.cancel_ai_confirms(window, cx);
        self.end_dialog(window, cx);
        let done = backend.shut_down();
        self.net
            .tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                let _ = done.recv().await;
                let _ = this.update_in(cx, |main, window, cx| {
                    main.ai_close_unfinished();
                    // 中途又選了「不關了」。
                    if !main.net.closing {
                        return;
                    }
                    main.net.saved = true;
                    if main.request_close(window, cx) {
                        window.remove_window();
                    }
                });
            }));
    }
}
