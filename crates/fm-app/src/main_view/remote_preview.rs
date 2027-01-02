//! 遠端檔案的圖片、文字預覽：停 0.3 秒才抓、換檔就取消、抓下來的只放記憶體。
//! 讀取走 `net::Command::Preview`（引擎自己的一條線），解碼走 `Backend::preview_bytes`。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use fm_core::api::{Entry, EntryKind};
use fm_core::net::{Command, Event, RemoteKind, RemotePath};
use fm_core::{format, preview};
use gpui_kit::*;

use super::Main;
use super::preview::{IMAGE_PIXELS, PreviewBody};

/// 游標停這麼久才開始抓。
const WAIT: Duration = Duration::from_millis(300);
/// 記得最近幾個檔的內容，以及它們一共最多占多少記憶體。
const KEPT: usize = 4;
const KEPT_BYTES: usize = 64 * 1024 * 1024;

/// 目前這個預覽要抓的遠端檔。
pub struct RemoteFetch {
    site: String,
    path: RemotePath,
    /// 原本的檔名：解碼看副檔名。
    name: PathBuf,
    kind: preview::Remote,
    size: Option<u64>,
    limit: u64,
    /// 已經交給引擎、還沒做完的編號。
    id: Option<u64>,
    data: Vec<u8>,
    /// 大圖：等使用者按「抓來看」。
    pub ask: bool,
    /// 按了之後正在抓：可以取消。
    pub large: bool,
    failed: bool,
    /// FM 自己改過（或使用者按了重新整理）：下次列出來時重抓，就算大小、時間沒變。
    stale: bool,
}

/// 剛看過的檔：大小與時間沒變就不重抓。
pub(crate) struct Seen {
    site: String,
    path: RemotePath,
    size: Option<u64>,
    modified: Option<SystemTime>,
    data: Vec<u8>,
    more: bool,
}

fn large_text(size: Option<u64>) -> SharedString {
    let size = size.map(format::size_text).unwrap_or_default();
    fm_core::t!(app_list::preview::remote_large(&size)).into()
}

impl Main {
    /// 目前的預覽是遠端項目：決定要不要抓。
    pub(crate) fn start_remote_preview(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let site = self.remote_pane(self.active_id());
        let live = site.as_ref().is_some_and(|s| self.net.live.contains(s));
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let refuse = |why: &str| PreviewBody::Info(why.to_owned().into());
        let (Some(target), Some(site)) = (entry.remote.as_deref(), site) else {
            state.body = refuse(fm_core::t!(app_list::preview::no_remote));
            return;
        };
        if entry.kind != EntryKind::File {
            state.body = refuse(fm_core::t!(app_list::preview::no_folder));
            return;
        }
        let name = PathBuf::from(&entry.name);
        let kind = preview::remote(&name).filter(|_| target.kind == RemoteKind::File);
        let Some(kind) = kind else {
            state.body = refuse(fm_core::t!(app_list::preview::no_kind));
            return;
        };
        let limit = match kind {
            preview::Remote::Text => preview::REMOTE_TEXT,
            preview::Remote::Image => preview::REMOTE_IMAGE,
        };
        let mut fetch = RemoteFetch {
            site,
            path: target.path.clone(),
            name,
            kind,
            size: target.size,
            limit,
            id: None,
            data: Vec::new(),
            ask: false,
            large: false,
            failed: false,
            stale: false,
        };
        // 按過「抓來看」的那個檔，更新後直接重抓。
        let wanted = (fetch.site.clone(), fetch.path.clone());
        if self.remote_wanted.as_ref() != Some(&wanted) {
            self.remote_wanted = None;
        }
        let seen = self.remote_seen.iter().find(|s| {
            (&s.site, &s.path) == (&fetch.site, &fetch.path)
                && (s.size, s.modified) == (state.size, state.modified)
        });
        if let Some(seen) = seen {
            let (data, more) = (seen.data.clone(), seen.more);
            state.remote = Some(fetch);
            self.decode_remote(data, more, cx);
        } else if !live {
            fetch.failed = true;
            state.body = refuse(fm_core::t!(app_list::preview::offline));
            state.remote = Some(fetch);
        } else if kind == preview::Remote::Image
            && fetch.size.is_some_and(|s| s > preview::REMOTE_MOST)
        {
            state.body = PreviewBody::Info(fm_core::t!(app_list::preview::too_large).into());
            state.remote = Some(fetch);
        } else if kind == preview::Remote::Image && fetch.size.is_some_and(|s| s > limit) {
            fetch.ask = true;
            state.body = PreviewBody::Info(large_text(fetch.size));
            state.remote = Some(fetch);
            if self.remote_wanted.is_some() {
                self.preview_fetch(cx);
            }
        } else {
            state.remote = Some(fetch);
            self.fetch_remote(Some(WAIT), cx);
        }
    }

    /// 開始抓。換掉 `_task` 就取消還在等的那一次。
    fn fetch_remote(&mut self, wait: Option<Duration>, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        state.body = PreviewBody::Loading;
        let file = state.path.clone();
        state._task = Some(cx.spawn(async move |this, cx| {
            if let Some(wait) = wait {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |main, _| main.send_remote(&file));
        }));
        cx.notify();
    }

    fn send_remote(&mut self, file: &Path) {
        let id = self.net.next_id();
        let state = self.preview.as_mut().filter(|p| p.path == file);
        let Some(fetch) = state.and_then(|p| p.remote.as_mut()) else {
            return;
        };
        fetch.id = Some(id);
        fetch.data = Vec::new();
        let command = Command::Preview {
            id,
            site: fetch.site.clone(),
            path: fetch.path.clone(),
            limit: fetch.limit,
        };
        self.net.send(command);
    }

    /// 大圖的「抓來看」。
    pub(crate) fn preview_fetch(&mut self, cx: &mut Context<Self>) {
        let Some(fetch) = self.preview.as_mut().and_then(|p| p.remote.as_mut()) else {
            return;
        };
        if !std::mem::take(&mut fetch.ask) {
            return;
        }
        fetch.large = true;
        self.remote_wanted = Some((fetch.site.clone(), fetch.path.clone()));
        // 清單上的大小不一定對，不拿它當上限。
        fetch.limit = preview::REMOTE_MOST;
        self.fetch_remote(None, cx);
    }

    /// 抓大圖途中按「取消」。
    pub(crate) fn preview_stop(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(fetch) = state.remote.as_mut().filter(|f| f.large) else {
            return;
        };
        (fetch.large, fetch.ask) = (false, true);
        self.remote_wanted = None;
        fetch.data = Vec::new();
        state._task = None;
        state.body = PreviewBody::Info(large_text(fetch.size));
        if let Some(id) = fetch.id.take() {
            self.net.send(Command::Cancel { id });
        }
        cx.notify();
    }

    /// 引擎送回來的預覽事件在這裡收掉；別的原樣交回去。編號對不上的是換檔前的，丟掉。
    pub(crate) fn remote_preview_event(
        &mut self,
        event: Event,
        cx: &mut Context<Self>,
    ) -> Option<Event> {
        let mine = |id: u64, state: &mut Option<super::preview::PreviewState>| {
            state
                .as_mut()
                .and_then(|p| p.remote.as_mut())
                .is_some_and(|f| f.id == Some(id))
        };
        match event {
            Event::PreviewData { id, data } => {
                if mine(id, &mut self.preview)
                    && let Some(fetch) = self.preview.as_mut().and_then(|p| p.remote.as_mut())
                    && let Ok(data) = BASE64.decode(data)
                    && (fetch.data.len() + data.len()) as u64 <= fetch.limit
                {
                    fetch.data.extend(data);
                }
                None
            }
            Event::Previewed { id, more } => {
                if mine(id, &mut self.preview) {
                    self.remote_arrived(more, cx);
                }
                None
            }
            Event::Failed { id, message, .. } if mine(id, &mut self.preview) => {
                self.remote_failed(message, cx);
                None
            }
            other => Some(other),
        }
    }

    fn remote_failed(&mut self, message: String, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(fetch) = state.remote.as_mut() else {
            return;
        };
        (fetch.id, fetch.large, fetch.failed) = (None, false, true);
        fetch.data = Vec::new();
        state._task = None;
        state.body = PreviewBody::Info(message.into());
        cx.notify();
    }

    fn remote_arrived(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(fetch) = state.remote.as_mut() else {
            return;
        };
        fetch.id = None;
        let data = std::mem::take(&mut fetch.data);
        // 圖片只有一部分是畫不出來的。
        if more && fetch.kind == preview::Remote::Image {
            if std::mem::take(&mut fetch.large) {
                state.body = PreviewBody::Info(fm_core::t!(app_list::preview::too_large).into());
            } else {
                fetch.ask = true;
                state.body = PreviewBody::Info(large_text(fetch.size));
            }
            cx.notify();
            return;
        }
        // 放不進快取的不要為它多複製一份。
        if data.len() <= KEPT_BYTES {
            let (site, path) = (fetch.site.clone(), fetch.path.clone());
            self.remote_seen
                .retain(|s| (&s.site, &s.path) != (&site, &path));
            self.remote_seen.push_front(Seen {
                site,
                path,
                size: state.size,
                modified: state.modified,
                data: data.clone(),
                more,
            });
            self.remote_seen.truncate(KEPT);
            let mut total = 0;
            self.remote_seen.retain(|s| {
                total += s.data.len();
                total <= KEPT_BYTES
            });
        }
        self.decode_remote(data, more, cx);
    }

    fn decode_remote(&mut self, data: Vec<u8>, more: bool, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(fetch) = state.remote.as_mut() else {
            return;
        };
        fetch.large = false;
        let receiver = self
            .backend
            .preview_bytes(&fetch.name, data, more, IMAGE_PIXELS);
        state.body = PreviewBody::Loading;
        let file = state.path.clone();
        state._task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| main.finish_preview(&file, result, cx));
        }));
        cx.notify();
    }

    /// 斷線：記著的內容丟掉；正在抓的直接寫原因。
    pub(crate) fn remote_preview_lost(&mut self, site: &str, why: &str, cx: &mut Context<Self>) {
        self.remote_seen.clear();
        let fetching = self
            .preview
            .as_ref()
            .and_then(|p| p.remote.as_ref())
            .is_some_and(|f| f.site == site && f.id.is_some());
        if fetching {
            self.remote_failed(why.to_owned(), cx);
        }
    }

    /// 這些遠端檔案的內容不能再信（FM 自己寫過、使用者按了重新整理）：下次列出來時重抓。
    pub(crate) fn remote_preview_forget(
        &mut self,
        site: &str,
        touched: impl Fn(&RemotePath) -> bool,
    ) {
        self.remote_seen
            .retain(|s| s.site != site || !touched(&s.path));
        let shown = self.preview.as_mut().and_then(|p| p.remote.as_mut());
        if let Some(fetch) = shown.filter(|f| f.site == site && touched(&f.path)) {
            fetch.stale = true;
        }
    }

    /// 清單重新列出來了：大小、時間沒變的留著不動（`sync_preview` 看得出有沒有變）；
    /// 作廢的重抓，之前沒抓成的再試一次。
    pub(crate) fn remote_preview_listed(&mut self, site: &str, cx: &mut Context<Self>) {
        let shown = self.preview.as_ref().and_then(|p| p.remote.as_ref());
        if shown.is_some_and(|f| f.site == site && (f.failed || f.stale)) {
            self.drop_preview(cx);
            self.sync_preview(cx);
        }
    }

    /// 丟掉預覽前：引擎那邊不用再讀了。
    pub(crate) fn cancel_remote_fetch(&self, fetch: Option<RemoteFetch>) {
        if let Some(id) = fetch.and_then(|f| f.id) {
            self.net.send(Command::Cancel { id });
        }
    }
}
