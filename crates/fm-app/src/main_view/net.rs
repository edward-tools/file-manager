//! 遠端連線：列目錄、連線狀態、斷線，以及引擎送回來的事件。
//! 傳輸與改動在 `net_work`，視窗在 `net_forms`。
//!
//! 安全：遠端項目只走 `net::Command`。它們的 `location` 只是清單的鍵（`fm_core::site`），
//! 不可以交給 `Backend`、`FileOps` 或 AI 連線。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fm_core::api::{Entry, EntryKind, ErrorKind, FmError, ListEvent, Location};
use fm_core::net::{
    Command, Event, FailKind, Protocol, RemoteKind, RemotePath, Servers, Site as SiteConfig,
};
use fm_core::pane::LoadState;
use fm_core::{path, site};
use gpui_kit::*;

use super::Main;
use super::ai_net::{AiNotice, AiTransfer};
use super::files::Dialog;
use super::net_work::{NetClip, NetReport, Transfer};

/// 遠端分頁沒有提供時用的字。
pub fn not_here() -> &'static str {
    fm_core::t!(shared::not_here)
}
fn no_service() -> &'static str {
    fm_core::t!(app_remote::no_service)
}
/// 超過這麼久沒回應就顯示「等待回應」。
const SLOW_AFTER: Duration = Duration::from_secs(1);

struct Request {
    pane: u64,
    site: String,
    sender: async_channel::Sender<ListEvent>,
    /// 已經收到幾項，替不能操作的項目分出不同的鍵。
    count: usize,
    /// 問的是起始位置（沒指定資料夾）。
    home: bool,
    _slow: Task<()>,
}

pub struct Net {
    pub(crate) backend: Option<Arc<dyn Servers>>,
    /// 已經用 `Command::Site` 交給引擎的。
    pub(crate) defined: HashSet<String>,
    /// 使用者要求連線、而且沒有斷掉的。不在裡面的遠端分頁不會自己連。
    pub(crate) live: HashSet<String>,
    /// 每個連線的起始位置（列過才知道），拖到側欄時上傳到這裡。
    pub(crate) homes: HashMap<String, RemotePath>,
    next: u64,
    requests: HashMap<u64, Request>,
    pub jobs: Vec<Transfer>,
    /// AI 要求的列出與傳輸；跟使用者的分開，事件用 `id` 分。
    pub ai: Vec<AiTransfer>,
    /// AI 連上過、還沒斷的。不算使用者的 `live`：使用者的分頁不因此自己連。
    pub(crate) ai_live: HashSet<String>,
    /// AI 上傳的提醒：門檻的計數與畫面上的那幾列。
    pub(crate) ai_uploads: fm_core::ai_upload::Watch,
    pub ai_notices: Vec<AiNotice>,
    pub reports: Vec<NetReport>,
    /// 程式內剪下或複製的遠端項目；不放進 Windows 剪貼簿。
    pub clip: Option<NetClip>,
    /// 使用者答應關閉（傳輸中），正在等引擎停下來。
    pub(crate) closing: bool,
    pub(crate) saved: bool,
    pub(crate) tasks: Vec<Task<()>>,
}

impl Net {
    pub(crate) fn new(backend: Option<Arc<dyn Servers>>) -> Self {
        Self {
            backend,
            defined: HashSet::new(),
            live: HashSet::new(),
            homes: HashMap::new(),
            next: 0,
            requests: HashMap::new(),
            jobs: Vec::new(),
            ai: Vec::new(),
            ai_live: HashSet::new(),
            ai_uploads: Default::default(),
            ai_notices: Vec::new(),
            reports: Vec::new(),
            clip: None,
            closing: false,
            saved: false,
            tasks: Vec::new(),
        }
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// 使用者自己正在用這個連線列目錄或傳輸。
    pub(crate) fn user_wants(&self, site: &str) -> bool {
        self.requests.values().any(|r| r.site == site) || self.jobs.iter().any(|j| j.site == site)
    }

    /// 還有事情沒做完（使用者的傳輸或 AI 的工作）。
    pub(crate) fn busy(&self, site: &str) -> bool {
        self.jobs.iter().any(|j| j.site == site) || self.ai.iter().any(|j| j.site == site)
    }

    pub(crate) fn send(&self, command: Command) {
        if let Some(backend) = &self.backend {
            backend.send(command);
        }
    }
}

fn error(kind: ErrorKind, message: impl Into<String>) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: None,
    }
}

pub(crate) fn remote_site(location: &Location) -> Option<&str> {
    match location {
        Location::Site { id, .. } => Some(id),
        _ => None,
    }
}

impl Main {
    /// 有沒有「遠端連線」這個功能（沒有附 `fm-net.exe` 時沒有）。
    pub fn can_connect(&self) -> bool {
        self.net.backend.is_some()
    }

    pub fn site(&self, id: &str) -> Option<&SiteConfig> {
        self.settings.sites.iter().find(|s| s.id == id)
    }

    pub(crate) fn site_name(&self, id: &str) -> String {
        self.site(id).map_or_else(
            || fm_core::t!(app_remote::deleted_site).to_owned(),
            |s| s.name.clone(),
        )
    }

    /// 這一欄是遠端資料夾時回傳連線編號。
    pub fn remote_pane(&self, pane: u64) -> Option<String> {
        let location = &self.ws.pane_by_id(pane)?.location;
        remote_site(location).map(str::to_owned)
    }

    pub(crate) fn active_remote(&self) -> Option<String> {
        self.remote_pane(self.active_id())
    }

    /// 這一欄目前的遠端資料夾；起始位置還沒列出來時沒有。給拖放與選單用。
    pub fn remote_folder(&self, pane: u64) -> Option<(String, RemotePath)> {
        match &self.ws.pane_by_id(pane)?.location {
            Location::Site {
                id,
                path: Some(path),
            } => Some((id.clone(), path.clone())),
            _ => None,
        }
    }

    /// 分頁、側欄釘選的短名稱。
    pub(crate) fn title_of(&self, location: &Location) -> String {
        match location {
            Location::Site { id, path } => path
                .as_ref()
                .and_then(RemotePath::name)
                .map_or_else(|| self.site_name(id), str::to_owned),
            other => path::title(other),
        }
    }

    pub(crate) fn crumbs_of(&self, location: &Location) -> Vec<(String, Location)> {
        match location {
            Location::Site { id, path } => {
                site::breadcrumbs(&self.site_name(id), id, path.as_ref())
            }
            other => path::breadcrumbs(other),
        }
    }

    /// 雙欄的欄位標題。
    pub(crate) fn header_of(&self, location: &Location) -> String {
        match location {
            Location::Site { id, path: found } => match found {
                Some(found) => format!("{} › {found}", self.site_name(id)),
                None => self.site_name(id),
            },
            other => path::text_of(other),
        }
    }

    /// 使用者自己要去那裡：之後的列目錄可以連線。
    pub(crate) fn want(&mut self, location: &Location) {
        if let Some(id) = remote_site(location) {
            self.net.live.insert(id.to_owned());
        }
    }

    /// 「按這裡連線」「重新連線」「重試」。
    pub fn connect(&mut self, pane: u64, cx: &mut Context<Self>) {
        let Some(location) = self.ws.pane_by_id(pane).map(|p| p.location.clone()) else {
            return;
        };
        self.want(&location);
        self.reload(pane, cx);
    }

    /// 沒有連線、也沒有在讀：畫面顯示「按這裡連線」。
    pub fn is_offline(&self, pane: u64) -> bool {
        self.remote_pane(pane)
            .is_some_and(|id| !self.net.live.contains(&id))
    }

    /// 這台現在沒有在讀任何資料夾：還沒讀過的欄要給「按這裡連線」，不能一直寫載入中。
    pub(crate) fn is_unasked(&self, pane: u64) -> bool {
        self.remote_pane(pane)
            .is_some_and(|site| !self.net.requests.values().any(|r| r.site == site))
    }

    /// 改連線清單。有設定資料夾時是「鎖住、重讀、只改那一筆、換檔」，別的視窗的改動不會被蓋掉。
    pub fn change_sites(&mut self, change: impl Fn(&mut Vec<SiteConfig>), cx: &mut Context<Self>) {
        self.reload_sites(cx);
        match self.store.as_ref().map(|store| store.update_sites(&change)) {
            Some(Ok(sites)) => self.settings.sites = sites,
            Some(Err(error)) => {
                self.say(fm_core::t!(app_remote::save_list_failed(&error)), cx);
                change(&mut self.settings.sites);
            }
            None => change(&mut self.settings.sites),
        }
        cx.notify();
    }

    /// 重讀連線清單：別的視窗可能改過。讀不了就維持手上這一份。
    pub(crate) fn reload_sites(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(Some(sites))) = self.store.as_ref().map(|store| store.read_sites()) else {
            return;
        };
        if sites == self.settings.sites {
            return;
        }
        let old = std::mem::replace(&mut self.settings.sites, sites);
        for before in old {
            let id = before.id.clone();
            let busy = self.net.busy(&id);
            let Some(now) = self.site(&id).cloned() else {
                // 別的視窗刪掉了。還在傳的讓它傳完。
                if !busy {
                    self.drop_site(&id, cx);
                }
                continue;
            };
            if now == before {
                continue;
            }
            if now.ai != before.ai {
                self.ai_permission_changed(&id);
            }
            let live = self.net.live.contains(&id);
            // 別的視窗只是認出了類型：同一台，手上的工作照做。
            let same = site::same_destination(&before, &now) || site::only_detected(&before, &now);
            let moved = !same || before.encoding != now.encoding;
            if moved && (live || busy) {
                // 引擎手上的要跟設定一樣，不可以畫面寫新主機、實際動舊主機。
                self.ai_site_changed(&id);
                self.net.send(Command::Site {
                    site: Box::new(now),
                });
                self.net.defined.insert(id.clone());
                if live {
                    self.disconnect(&id, cx);
                    self.say(fm_core::t!(app_remote::changed_elsewhere), cx);
                }
            } else if !live && !busy {
                // 下次用到時把新的內容告訴引擎。
                self.net.defined.remove(&id);
            }
        }
        cx.notify();
    }

    /// 類型還是「自動」時先看存著的那一份：別的視窗可能已經認出來了，不要再判斷一次。
    fn adopt_detected(&mut self, id: &str) {
        let auto = |s: &SiteConfig| s.id == id && s.protocol == Protocol::Auto;
        let Some(at) = self.settings.sites.iter().position(auto) else {
            return;
        };
        let Some(Ok(Some(sites))) = self.store.as_ref().map(|store| store.read_sites()) else {
            return;
        };
        if let Some(now) = sites.into_iter().find(|s| s.id == id && !auto(s)) {
            self.settings.sites[at] = now;
            self.net.defined.remove(id);
        }
    }

    /// 引擎用到一筆連線之前一定要先知道它。
    pub(crate) fn define(&mut self, id: &str) -> bool {
        if self.net.backend.is_none() {
            return false;
        }
        self.adopt_detected(id);
        let Some(found) = self.site(id).cloned() else {
            return false;
        };
        if self.net.defined.insert(id.to_owned()) {
            self.net.send(Command::Site {
                site: Box::new(found),
            });
        }
        true
    }

    /// 這一欄之前要的清單不要了。
    pub(crate) fn drop_request(&mut self, pane: u64) {
        let old: Vec<u64> = self
            .net
            .requests
            .iter()
            .filter(|(_, r)| r.pane == pane)
            .map(|(id, _)| *id)
            .collect();
        for id in old {
            self.net.requests.remove(&id);
            self.net.send(Command::Cancel { id });
        }
    }

    /// `start_load` 的遠端那一半。回傳讓清單照平常方式接事件。
    pub(crate) fn request_list(
        &mut self,
        pane: u64,
        cx: &mut Context<Self>,
    ) -> Option<fm_core::api::Receiver<ListEvent>> {
        let location = self.ws.pane_by_id(pane)?.location.clone();
        let Location::Site { id: at, path } = location else {
            return None;
        };
        if !self.net.live.contains(&at) {
            return None;
        }
        let (sender, receiver) = async_channel::unbounded();
        if !self.define(&at) {
            let why = match self.net.backend {
                Some(_) => fm_core::t!(app_remote::site_deleted),
                None => no_service(),
            };
            let failed = ListEvent::Failed(error(ErrorKind::NotFound, why));
            let _ = sender.try_send(failed);
            return Some(receiver);
        }
        let id = self.net.next_id();
        let slow = sender.clone();
        let timer = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SLOW_AFTER).await;
            let _ = slow.try_send(ListEvent::Slow);
        });
        self.net.requests.insert(
            id,
            Request {
                pane,
                site: at.clone(),
                sender,
                count: 0,
                home: path.is_none(),
                _slow: timer,
            },
        );
        self.net.send(Command::List { id, site: at, path });
        Some(receiver)
    }

    pub(crate) fn start_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(servers) = self.net.backend.clone() else {
            return;
        };
        let events = servers.events();
        self.net
            .tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    if this
                        .update_in(cx, |main, window, cx| main.server_event(event, window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
    }

    fn server_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(event) = self.remote_preview_event(event, cx) else {
            return;
        };
        let Some(event) = self.remote_search_event(event, cx) else {
            cx.notify();
            return;
        };
        let Some(event) = self.remote_size_event(event, cx) else {
            return;
        };
        let Some(event) = self.ai_server_event(event, window, cx) else {
            return;
        };
        match event {
            Event::Ask {
                ask,
                site,
                question,
            } => self.asked(ask, site, question, window, cx),
            Event::SiteChanged {
                site: id,
                host,
                protocol,
                port,
                trusted,
                tls,
                plain_accepted,
            } => {
                // 引擎連的是 `host`；存著的那一筆已經改到別台（晚到的結果）就不要套上去。
                // 類型與埠也要跟這個視窗手上那一份一樣。
                let Some(known) = self.site(&id).cloned() else {
                    return;
                };
                self.change_sites(
                    |sites| {
                        if let Some(found) = sites.iter_mut().find(|s| {
                            s.id == id
                                && s.host == host
                                && (s.protocol, s.port) == (known.protocol, known.port)
                        }) {
                            // 類型或埠變了：舊的主機身分不能沿用。
                            if (found.protocol, found.port) != (protocol, port) {
                                (found.protocol, found.port) = (protocol, port);
                                found.plain_accepted = plain_accepted;
                                found.trusted = trusted.clone();
                                // 認出來之後又換一種（SSH 沒開 SFTP 改用 FTPS）還是自動認的。
                                found.detected = (known.protocol == Protocol::Auto
                                    || found.detected)
                                    && protocol != Protocol::Auto;
                            } else {
                                // 使用者在詢問視窗同意用沒加密的 FTP。
                                found.plain_accepted |= plain_accepted;
                                if trusted.is_some() {
                                    found.trusted = trusted.clone();
                                }
                            }
                            found.tls = tls;
                        }
                    },
                    cx,
                );
            }
            // 只改存著的設定：不告訴引擎（它已經知道），用著的連線不受影響。
            Event::NoRename { site: id, host } => {
                let name = self
                    .site(&id)
                    .filter(|s| s.host == host)
                    .map(|s| s.name.clone());
                if let Some(name) = name {
                    self.say_no_rename(&name, cx);
                }
                self.change_sites(
                    |sites| {
                        if let Some(found) = sites.iter_mut().find(|s| s.id == id && s.host == host)
                        {
                            found.direct = true;
                        }
                    },
                    cx,
                );
            }
            Event::Entries { id, path, entries } => {
                self.entries_arrived(id, path, entries, window, cx)
            }
            Event::Listed { id, path } => {
                if let Some(request) = self.net.requests.get(&id)
                    && request.home
                {
                    self.net.homes.insert(request.site.clone(), path.clone());
                }
                self.entries_arrived(id, path.clone(), Vec::new(), window, cx);
                if let Some(request) = self.net.requests.remove(&id) {
                    let _ = request.sender.try_send(ListEvent::Done);
                    // 使用者自己打開並連上了：AI 之後用它不用再問。
                    self.vouch_site(&request.site, cx);
                    self.remote_preview_listed(&request.site, cx);
                    self.read_waiting(&request.site, cx);
                }
            }
            Event::Failed { id, kind, message } => self.failed(id, kind, message, window, cx),
            // `remote_preview_event` 已經收掉。
            Event::PreviewData { .. } | Event::Previewed { .. } => {}
            // `remote_search_event` 已經收掉。
            Event::Hits { .. } | Event::Searching { .. } | Event::Searched { .. } => {}
            // `remote_size_event` 已經收掉。
            Event::Sized { .. } => {}
            Event::Prepared {
                id,
                ready,
                bytes,
                clashes,
                refused,
                warnings,
                ..
            } => self.prepared(id, ready, bytes, clashes, refused, warnings, window, cx),
            Event::AskGone { ask } => self.close_ask(ask, window, cx),
            Event::Progress { id, progress } => {
                if let Some(job) = self.net.jobs.iter_mut().find(|j| j.id == id) {
                    job.progress = progress;
                }
            }
            Event::Finished {
                id,
                items,
                cancelled,
                resumable,
                from_start,
                ..
            } => self.transfer_finished(id, items, cancelled, resumable, from_start, window, cx),
            Event::Disconnected {
                site,
                kind,
                message,
            } => {
                self.close_remote_dialogs(&site, window, cx);
                self.stop_remote_sizes(&site);
                self.stop_remote_searches(&site, cx);
                self.disconnected(&site, kind, message, cx);
            }
            Event::Trouble { message } => self.notice = Some(message.into()),
            Event::Idle { .. } => {}
        }
        cx.notify();
    }

    fn entries_arrived(
        &mut self,
        id: u64,
        at: RemotePath,
        entries: Vec<fm_core::net::RemoteEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.net.requests.get_mut(&id) else {
            return;
        };
        let (pane, from) = (request.pane, request.site.clone());
        let start = request.count;
        request.count += entries.len();
        if !entries.is_empty() {
            let batch: Vec<Entry> = entries
                .iter()
                .enumerate()
                .map(|(index, item)| site::entry(&from, item, start + index))
                .collect();
            let _ = request.sender.try_send(ListEvent::Batch(batch));
        }
        // 起始位置：現在才知道實際在哪。
        let Some(state) = self.ws.pane_by_id_mut(pane) else {
            return;
        };
        if matches!(&state.location, Location::Site { path: None, .. }) {
            state.location = site::location(&from, Some(at));
            self.update_title(window);
            self.save_soon(cx);
        }
    }

    fn failed(
        &mut self,
        id: u64,
        kind: FailKind,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = match self.net.requests.remove(&id) {
            Some(request) => {
                let error_kind = match kind {
                    FailKind::NotFound => ErrorKind::NotFound,
                    FailKind::Denied => ErrorKind::AccessDenied,
                    FailKind::Unreachable => ErrorKind::Unreachable,
                    _ => ErrorKind::Other,
                };
                let shown = match kind {
                    FailKind::Cancelled => fm_core::t!(app_remote::connect_cancelled).to_owned(),
                    _ => message.clone(),
                };
                let _ = request
                    .sender
                    .try_send(ListEvent::Failed(error(error_kind, shown)));
                request.site
            }
            None => match self.transfer_failed(id, kind, &message, cx) {
                Some(at) => at,
                None => return,
            },
        };
        // 連線本身沒問題的錯誤（找不到、沒權限）不用重新連線。
        if !matches!(
            kind,
            FailKind::NotFound | FailKind::Denied | FailKind::Unsupported | FailKind::Other
        ) {
            self.net.live.remove(&at);
            self.close_remote_dialogs(&at, window, cx);
        }
        // 資料夾不在了或沒權限：主機有連上，另一欄照樣可以讀。
        if matches!(kind, FailKind::NotFound | FailKind::Denied) && self.net.live.contains(&at) {
            self.read_waiting(&at, cx);
        }
        if kind == FailKind::IdentityChanged {
            self.identity_changed(at, message, window, cx);
        }
    }

    /// 這台連上了：其他顯示它、還沒讀過的欄一起讀（看不到的分頁回來時再讀）。
    fn read_waiting(&mut self, site: &str, cx: &mut Context<Self>) {
        let waiting: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .filter(|p| remote_site(&p.location) == Some(site))
            .filter(|p| matches!(p.state, LoadState::Idle))
            .map(|p| p.id)
            .filter(|id| !self.finder.results.contains_key(id))
            .filter(|id| !self.net.requests.values().any(|r| r.pane == *id))
            .collect();
        for id in waiting {
            if self.is_visible(id) {
                self.reload(id, cx);
            } else if let Some(ui) = self.panes.get_mut(&id) {
                ui.stale = true;
            }
        }
    }

    /// 中斷連線（使用者按的或引擎說的）：清單留著，寫出原因，不自動重連。
    fn disconnected(
        &mut self,
        at: &str,
        kind: FailKind,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.net.live.remove(at);
        let message = message.unwrap_or_else(|| fm_core::t!(app_remote::disconnected).to_owned());
        self.remote_preview_lost(at, &message, cx);
        self.ai_site_lost(at, kind);
        let panes: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .filter(|p| remote_site(&p.location) == Some(at))
            .filter(|p| !matches!(p.state, LoadState::Idle))
            .map(|p| p.id)
            .collect();
        for id in panes {
            self.drop_request(id);
            if let Some(ui) = self.panes.get_mut(&id) {
                ui.load = None;
            }
            if let Some(pane) = self.ws.pane_by_id_mut(id) {
                pane.abandon_load();
                pane.state = LoadState::Failed(error(ErrorKind::Unreachable, message.clone()));
            }
        }
        cx.notify();
    }

    pub fn disconnect(&mut self, id: &str, cx: &mut Context<Self>) {
        self.net.send(Command::Disconnect {
            site: id.to_owned(),
        });
        self.disconnected(id, FailKind::Other, None, cx);
    }

    /// 側欄點一下：開在目前分頁。
    pub fn open_site(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_sites(cx);
        let Some(location) = self.start_of(id) else {
            return;
        };
        self.go(location, window, cx);
        self.focus_pane(window, cx);
    }

    /// 中鍵：開在新分頁。
    pub fn open_site_in_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        self.reload_sites(cx);
        if let Some(location) = self.start_of(id) {
            self.open_in_new_tab(location, cx);
        }
    }

    fn start_of(&self, id: &str) -> Option<Location> {
        let found = self.site(id)?;
        Some(site::location(id, RemotePath::parse(&found.start)))
    }

    /// 這個項目點開後要去的位置；不是資料夾就沒有。
    pub(crate) fn folder_location(&self, pane: u64, entry: &Entry) -> Option<Location> {
        if entry.kind == EntryKind::File {
            return None;
        }
        if let Some(location) = self.recent_remote(&entry.location) {
            return Some(location);
        }
        match &entry.remote {
            Some(target) => Some(site::location(
                &self.remote_pane(pane)?,
                Some(target.path.clone()),
            )),
            None if site::is_key(&entry.location) => None,
            None => Some(Location::Folder(entry.location.clone())),
        }
    }

    /// 遠端項目上按 Enter 或雙擊：資料夾走進去，檔案問要不要下載。
    pub(crate) fn open_remote(
        &mut self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_id();
        let Some(target) = entry.remote.as_deref().cloned() else {
            return self.say(fm_core::t!(app_remote::unreadable_name), cx);
        };
        match target.kind {
            RemoteKind::Folder => {
                if let Some(location) = self.folder_location(pane, entry) {
                    self.go(location, window, cx);
                }
            }
            RemoteKind::File => self.ask_fetch(vec![target], window, cx),
            RemoteKind::Link => self.say(fm_core::t!(app_remote::link_not_followed), cx),
            RemoteKind::Other => self.say(fm_core::t!(app_remote::special_file), cx),
        }
    }

    /// 複製路徑：`sftp://主機/路徑`，不含帳號與密碼。
    pub(crate) fn copy_remote_paths(&mut self, items: &[RemotePath], cx: &mut Context<Self>) {
        let Some((id, folder)) = self.remote_folder(self.active_id()) else {
            return;
        };
        let Some(found) = self.site(&id) else {
            return;
        };
        let list: Vec<&RemotePath> = if items.is_empty() {
            vec![&folder]
        } else {
            items.iter().collect()
        };
        let text: Vec<String> = list.iter().map(|p| site::url(found, p)).collect();
        self.files.cut = None;
        self.net.clip = None;
        self.say(fm_core::t!(app_remote::copied_paths(text.len())), cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\r\n")));
    }

    /// 網址列打的字是遠端路徑或 `sftp://` 時在這裡處理，回傳是否處理了。
    pub(crate) fn submit_remote(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = text.trim();
        let location = if let Some(at) = self.active_remote()
            && text.starts_with('/')
            && !text.starts_with("//")
        {
            RemotePath::parse(text).map(|p| site::location(&at, Some(p)))
        } else if ["sftp://", "ftps://", "ftp://"]
            .iter()
            .any(|scheme| text.starts_with(scheme))
        {
            self.location_of_url(text)
        } else {
            return false;
        };
        let Some(location) = location else {
            self.say(fm_core::t!(app_remote::no_match), cx);
            return true;
        };
        self.address_editing = false;
        self.notice = None;
        self.focus_pane(window, cx);
        if location == self.ws.pane().location {
            self.connect(self.active_id(), cx);
        } else {
            self.go(location, window, cx);
        }
        true
    }

    fn location_of_url(&self, text: &str) -> Option<Location> {
        let root = RemotePath::root();
        self.settings.sites.iter().find_map(|found| {
            let base = site::url(found, &root);
            let rest = text
                .strip_prefix(base.trim_end_matches('/'))
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
            let path = RemotePath::parse(if rest.is_empty() { "/" } else { rest })?;
            Some(site::location(&found.id, Some(path)))
        })
    }

    /// 「下載」資料夾（下載用）。
    pub(crate) fn downloads_folder(&self) -> Option<PathBuf> {
        self.places
            .iter()
            .filter(|p| p.kind == fm_core::api::PlaceKind::Known)
            .find_map(|p| match &p.location {
                Location::Folder(folder)
                    if folder.file_name().is_some_and(|n| n == "Downloads") =>
                {
                    Some(folder.clone())
                }
                _ => None,
            })
    }

    /// 引擎說這個詢問沒有人在等了。
    fn close_ask(&mut self, ask: u64, window: &mut Window, cx: &mut Context<Self>) {
        let gone = |dialog: &Dialog| matches!(dialog, Dialog::Ask(form) if form.ask == ask);
        self.files.waiting.retain(|d| !gone(d));
        if self.files.dialog.as_ref().is_some_and(gone) {
            self.end_dialog(window, cx);
        }
    }

    pub(crate) fn close_remote_dialogs(
        &mut self,
        at: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of_site = |dialog: &Dialog| matches!(dialog, Dialog::Ask(form) if form.site == at);
        self.files.waiting.retain(|d| !of_site(d));
        if self.files.dialog.as_ref().is_some_and(of_site) {
            self.end_dialog(window, cx);
        }
    }
}

impl Main {
    /// 換語言時重取遠端這一區快取住的字。
    pub(crate) fn relabel_remote(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        // 下載清單每一列的說明是下載那一端組好的字：重新要一次。
        if !self.loads.items.is_empty()
            && let Some(downloads) = &self.loads.backend
        {
            downloads.send(fm_core::download::Command::List);
        }
    }
}
