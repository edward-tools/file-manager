//! 下載：新增視窗、進度面板、關程式前的詢問。

use std::mem::discriminant;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::api::Location;
use fm_core::download::{
    Command, Connections, Downloads, Event, Item, ItemState, MAX_CONNECTIONS, NewDownload, Options,
    Secrets, When,
};
use fm_core::path;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use super::Main;
use super::download_url::{
    check_sha256, check_url, expand, has_range, looks_like_url, minute_of_day, url_hint,
};
use super::downloads_more::sort_folders;
use super::files::Dialog;

/// 輸入框在 `Form::inputs` 裡的位置。
pub const URL: usize = 0;
pub const FOLDER: usize = 1;
pub const COUNT: usize = 2;
pub const SHA: usize = 3;
pub const START: usize = 4;
pub const FROM: usize = 5;
pub const TO: usize = 6;

/// 已經下載這麼多，按取消先問一次。
pub const ASK_BEFORE_CANCEL: u64 = 100 << 20;

pub struct Form {
    pub inputs: Vec<Entity<InputState>>,
    /// 自己指定連線數。
    pub fixed: bool,
    pub error: Option<SharedString>,
    /// 「進階」打開了。
    pub advanced: bool,
    pub extract: bool,
    pub cookie: Entity<InputState>,
    pub headers: Entity<TextareaState>,
    /// 「進階」捲到哪裡（畫捲軸用）。
    pub scroll: ScrollHandle,
    /// 預填的存放位置；沒改過才依類型分資料夾。
    prefill: String,
    _subscriptions: Vec<Subscription>,
}

pub struct Loads {
    pub(crate) backend: Option<Arc<dyn Downloads>>,
    pub items: Vec<Item>,
    /// 清單捲到哪裡、每一列多高：只畫看得到的那幾列。
    pub(crate) list: ListState,
    pub open: bool,
    /// 按了暫停或取消、正在那一列問「確定嗎」的指令。
    pub asking: Option<Command>,
    /// 按了工具列的鈕、正在等清單；值是按的當下清單是不是空的。
    asked: Option<bool>,
    /// 引擎本身的問題。
    pub trouble: Option<SharedString>,
    /// 使用者答應關閉（下載中），正在等它存好進度。
    pub(crate) closing: bool,
    /// 關閉前的存檔做完了。
    pub(crate) saved: bool,
    serial: u32,
    tasks: Vec<Task<()>>,
    /// 剪貼簿提示的網址。
    pub hint: Option<String>,
    /// 提示過的；不再提示。
    pub(crate) hinted: std::collections::HashSet<String>,
}

impl Loads {
    pub(crate) fn new(backend: Option<Arc<dyn Downloads>>) -> Self {
        Self {
            backend,
            items: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)).with_uniform_item_height(px(52.)),
            open: false,
            asking: None,
            asked: None,
            trouble: None,
            closing: false,
            saved: false,
            serial: 0,
            tasks: Vec::new(),
            hint: None,
            hinted: Default::default(),
        }
    }

    pub(crate) fn closing(&self) -> bool {
        self.closing
    }

    pub(crate) fn unsaved(&self) -> usize {
        self.backend.as_ref().map_or(0, |d| d.active())
    }
}

/// 還沒到最後結果的。
pub fn unfinished(item: &Item) -> bool {
    !matches!(item.state, ItemState::Done | ItemState::Failed { .. })
}

impl Main {
    pub fn can_download(&self) -> bool {
        self.loads.backend.is_some()
    }

    pub(crate) fn start_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(downloads) = self.loads.backend.clone() else {
            return;
        };
        let events = downloads.events();
        self.loads
            .tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    if this
                        .update_in(cx, |main, window, cx| {
                            main.download_event(event, window, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        if !self.settings.downloads.is_default_limits() {
            downloads.send(self.settings.downloads.limits());
        }
        // 上次沒完成的列出來；不會自動繼續。
        downloads.send(Command::List);
        // 示範模式沒有「切回視窗」也要看得到提示。
        if downloads.copied_text().is_some() {
            self.check_copied_link(cx);
        }
    }

    fn download_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Item(item) => {
                self.ai_fetch_item(&item);
                let found = self.loads.items.iter_mut().find(|i| i.id == item.id);
                // 開始、暫停、失敗：正在寫哪些資料夾跟著變（只有進度變的不算）。
                let turned = found
                    .as_ref()
                    .is_none_or(|old| discriminant(&old.state) != discriminant(&item.state));
                match found {
                    Some(old) => {
                        // 重讀清單才看到完成的（別的視窗下載的）不算：那邊已經做過了。
                        let finished = item.state == ItemState::Done
                            && matches!(
                                old.state,
                                ItemState::Queued
                                    | ItemState::Running
                                    | ItemState::Waiting { .. }
                                    | ItemState::Checking
                            );
                        old.clone_from(&item);
                        if finished {
                            self.own_changed(vec![item.folder.clone()], cx);
                            self.download_finished(&item, window, cx);
                        }
                    }
                    None => {
                        if unfinished(&item) {
                            self.loads.open = true;
                        }
                        self.loads.items.push(item);
                    }
                }
                if turned {
                    self.share_changes();
                }
            }
            Event::Removed { id } => {
                self.ai_fetch_removed(&id);
                self.loads.items.retain(|i| i.id != id);
                self.share_changes();
            }
            Event::Trouble { message } => {
                self.loads.trouble = Some(message.into());
                self.loads.open = true;
                self.share_changes();
            }
            Event::Listed { ids } => self.downloads_listed(ids, window, cx),
            // `WindowsDownloads` 自己處理掉，不會轉到這裡。
            Event::Idle { .. } => {}
        }
        cx.notify();
    }

    pub fn download_command(&mut self, command: Command, cx: &mut Context<Self>) {
        let begins = matches!(
            command,
            Command::Start(_)
                | Command::Resume { .. }
                | Command::Restart { .. }
                | Command::Retarget { .. }
                | Command::Accept { .. }
                | Command::SignIn { .. }
        );
        if begins && self.closing_started() {
            return self.say(super::files::closing(), cx);
        }
        self.loads.asking = None;
        // 動手之前就讓別的視窗知道下載要寫到哪。
        if begins {
            let folder = match &command {
                Command::Start(new) => Some(new.folder.clone()),
                Command::Resume { id }
                | Command::Restart { id }
                | Command::Retarget { id, .. }
                | Command::Accept { id }
                | Command::SignIn { id, .. } => self
                    .loads
                    .items
                    .iter()
                    .find(|i| i.id == *id)
                    .map(|i| i.folder.clone()),
                _ => None,
            };
            self.share_with(folder.into_iter().collect());
        }
        if let Some(downloads) = &self.loads.backend {
            downloads.send(command);
        }
        cx.notify();
    }

    /// 清單上的鈕：會丟掉已下載部分的，先在那一列問一次。
    pub fn press_download(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 這兩個要先填東西。
        match &command {
            Command::Retarget { id, .. } => return self.ask_new_url(id.clone(), window, cx),
            Command::SignIn { id, .. } => return self.ask_login(id.clone(), window, cx),
            _ => {}
        }
        let find = |id: &str| self.loads.items.iter().find(|i| i.id == id);
        let ask = match &command {
            // 不能續傳的一暫停就要從頭來。
            Command::Pause { id } => find(id).is_some_and(|i| i.single && i.done > 0),
            Command::Cancel { id } => find(id).is_some_and(|i| i.done >= ASK_BEFORE_CANCEL),
            // 重開之後按「繼續」，不能續傳的會整份重來，再說一次。
            Command::Resume { id } => find(id).is_some_and(|i| i.single && i.done > 0),
            // 失敗、網站換過檔的移除或重新下載會刪掉已下載的部分；完成的檔案不會動。
            Command::Remove { id } | Command::Restart { id } => find(id).is_some_and(|i| {
                matches!(
                    i.state,
                    ItemState::Failed { .. } | ItemState::Changed | ItemState::Unsure
                ) && i.done >= ASK_BEFORE_CANCEL
            }),
            _ => false,
        };
        if ask {
            self.loads.asking = Some(command);
            cx.notify();
        } else {
            self.download_command(command, cx);
        }
    }

    /// 回答那一列的詢問。
    pub fn answer_download(&mut self, yes: bool, cx: &mut Context<Self>) {
        match self.loads.asking.take() {
            Some(command) if yes => self.download_command(command, cx),
            _ => cx.notify(),
        }
    }

    /// 工具列的下載鈕：開關清單；沒有清單就開新增視窗。
    /// 打開前先重新列一次，別的視窗後來做的事才看得到。
    pub fn download_button(&mut self, cx: &mut Context<Self>) {
        let Some(downloads) = self.loads.backend.clone() else {
            return;
        };
        let empty = self.loads.items.is_empty();
        if !empty {
            self.loads.open = !self.loads.open;
            if self.loads.open {
                self.panel_pick = Some(crate::ui::Panel::Downloads);
            }
            cx.notify();
            if !self.loads.open {
                return;
            }
        }
        self.loads.asked = Some(empty);
        // 清單回來才知道要開哪一個，見 `downloads_listed`。
        downloads.send(Command::List);
    }

    /// 清單列完了：紀錄裡已經沒有的拿掉。
    fn downloads_listed(
        &mut self,
        ids: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ids) = ids {
            self.loads.items.retain(|i| ids.contains(&i.id));
        }
        match self.loads.asked.take() {
            Some(_) if self.loads.items.is_empty() => self.new_download(window, cx),
            Some(true) => self.loads.open = true,
            _ => {}
        }
    }

    pub fn new_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_download_for(None, window, cx);
    }

    /// `url` 是拖進來或提示的網址；沒有就看剪貼簿。
    pub(crate) fn new_download_for(
        &mut self,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_start(cx) {
            return;
        }
        let url = url
            .or_else(|| self.copied_link(cx).filter(|t| looks_like_url(t)))
            .unwrap_or_default();
        if self.loads.hint.as_deref() == Some(url.as_str()) {
            self.loads.hint = None;
        }
        let folder = path::folder(&self.ws.pane().location)
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let inputs = vec![
            self.dialog_input(url_hint(), &url, window, cx),
            self.dialog_input(
                fm_core::t!(app_downloads::folder_example),
                &folder,
                window,
                cx,
            ),
            self.dialog_input(
                fm_core::t!(app_downloads::connections_range),
                "8",
                window,
                cx,
            ),
            self.dialog_input(fm_core::t!(app_downloads::optional), "", window, cx),
            self.dialog_input(
                fm_core::t!(app_downloads_more::time_example),
                "",
                window,
                cx,
            ),
            self.dialog_input("", "", window, cx),
            self.dialog_input("", "", window, cx),
        ];
        let cookie = self.cookie_input(window, cx);
        let headers = self.headers_input(window, cx);
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(Dialog::Download(form)) = &mut this.files.dialog {
                            form.error = None;
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } => this.confirm_download(window, cx),
                    _ => {}
                })
            })
            .collect();
        let first = inputs[URL].clone();
        let form = Form {
            inputs,
            fixed: false,
            error: None,
            advanced: false,
            extract: false,
            cookie,
            headers,
            scroll: ScrollHandle::new(),
            prefill: folder,
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Download(Box::new(form)), window, cx);
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn set_download_fixed(&mut self, fixed: bool, cx: &mut Context<Self>) {
        if let Some(Dialog::Download(form)) = &mut self.files.dialog {
            form.fixed = fixed;
            form.error = None;
            cx.notify();
        }
    }

    /// 打開或收起「進階」。
    pub fn toggle_download_advanced(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Download(form)) = &mut self.files.dialog {
            form.advanced = !form.advanced;
            cx.notify();
        }
    }

    pub fn toggle_download_extract(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Download(form)) = &mut self.files.dialog {
            form.extract = !form.extract;
            cx.notify();
        }
    }

    pub(crate) fn next_download_id(&mut self) -> String {
        self.loads.serial += 1;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        format!("{now}-{}-{}", std::process::id(), self.loads.serial)
    }

    /// 開著的新增下載視窗裡，跟網址無關的選項（給「多個網址」用）：
    /// （樣板, 存放位置的字, 預填的位置）。
    pub(crate) fn form_template(&self, cx: &App) -> Option<(NewDownload, String, String)> {
        let Some(Dialog::Download(form)) = &self.files.dialog else {
            return None;
        };
        let folder = form.inputs[FOLDER].read(cx).value().trim().to_owned();
        let connections = match form.inputs[COUNT].read(cx).value().trim().parse::<u8>() {
            Ok(n) if form.fixed && (1..=MAX_CONNECTIONS).contains(&n) => Connections::Fixed(n),
            _ => Connections::Auto,
        };
        let template = NewDownload {
            ai: None,
            id: String::new(),
            url: String::new(),
            folder: PathBuf::new(),
            connections,
            sha256: None,
            options: self.form_options(form, cx).unwrap_or_default(),
        };
        Some((template, folder, form.prefill.clone()))
    }

    fn form_options(&self, form: &Form, cx: &App) -> Result<Options, String> {
        let text = |index: usize| form.inputs[index].read(cx).value().trim().to_owned();
        let bad_time = || String::from(fm_core::t!(app_downloads_more::bad_time));
        let start = match text(START) {
            t if t.is_empty() => None,
            t => Some(minute_of_day(&t).ok_or_else(bad_time)?),
        };
        let window = match (text(FROM), text(TO)) {
            (from, to) if from.is_empty() && to.is_empty() => None,
            (from, to) => match (minute_of_day(&from), minute_of_day(&to)) {
                (Some(from), Some(to)) if from != to => Some((from, to)),
                _ => return Err(bad_time()),
            },
        };
        let cookie = form.cookie.read(cx).value().to_string();
        let headers = form.headers.read(cx).value().to_string();
        let secrets = Secrets::parse(&cookie, &headers)
            .ok_or_else(|| String::from(fm_core::t!(app_downloads_more::bad_headers)))?;
        let prefs = &self.settings.downloads;
        Ok(Options {
            extract: form.extract,
            when: (start.is_some() || window.is_some()).then_some(When {
                start,
                at: None,
                window,
            }),
            sort: (prefs.sort && text(FOLDER) == form.prefill).then(|| sort_folders(prefs)),
            secrets,
        })
    }

    /// 檢查表單；回傳要送出的內容或要告訴使用者的話。
    fn read_form(&self, form: &Form, cx: &App) -> Result<NewDownload, String> {
        let text = |index: usize| form.inputs[index].read(cx).value().trim().to_owned();
        let url = text(URL);
        check_url(&url)?;
        let folder = match path::parse(&text(FOLDER), |name| std::env::var(name).ok()) {
            Ok(Location::Folder(folder)) => folder,
            _ => return Err(fm_core::t!(app_downloads::need_folder).into()),
        };
        if folder.to_string_lossy().starts_with(r"\\") {
            return Err(fm_core::t!(app_downloads::local_only).into());
        }
        let connections = if form.fixed {
            match text(COUNT).parse::<u8>() {
                Ok(n) if (1..=MAX_CONNECTIONS).contains(&n) => Connections::Fixed(n),
                _ => return Err(fm_core::t!(app_downloads::connections_invalid).into()),
            }
        } else {
            Connections::Auto
        };
        Ok(NewDownload {
            ai: None,
            id: String::new(),
            url,
            folder,
            connections,
            sha256: check_sha256(&text(SHA))?,
            options: self.form_options(form, cx)?,
        })
    }

    pub fn confirm_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Download(form)) = &self.files.dialog else {
            return;
        };
        let blocked = self.loads.backend.as_ref().and_then(|d| d.blocked());
        match self.read_form(form, cx).and_then(|new| match blocked {
            // 表單留著，網址不用重貼。
            Some(why) => Err(why),
            None => Ok(new),
        }) {
            Ok(mut new) => {
                // 展開超過上限的，在這一格就當一般網址。
                if has_range(&new.url) && expand(&new.url).is_some() {
                    let prefill = form.prefill.clone();
                    return self.list_range(new, prefill, window, cx);
                }
                new.id = self.next_download_id();
                self.loads.open = true;
                self.loads.trouble = None;
                self.end_dialog(window, cx);
                self.download_command(Command::Start(new), cx);
            }
            Err(why) => {
                if let Some(Dialog::Download(form)) = &mut self.files.dialog {
                    form.error = Some(why.into());
                    cx.notify();
                }
            }
        }
    }

    /// 「開啟所在資料夾」並選取下載好的檔。
    pub fn show_download(
        &mut self,
        folder: PathBuf,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.active_id();
        self.leave_search(id, cx);
        self.go_reveal(Location::Folder(folder), file, window, cx);
        self.focus_pane(window, cx);
    }

    /// 還沒完成、關掉後接不起來的有幾個。
    pub(crate) fn not_resumable(&self) -> usize {
        let busy = |i: &&Item| {
            matches!(
                i.state,
                ItemState::Queued
                    | ItemState::Running
                    | ItemState::Waiting { .. }
                    | ItemState::Checking
            )
        };
        let items = self.loads.items.iter().filter(busy);
        items.filter(|i| i.single).count()
    }

    /// 有下載中的要先問。回傳現在可不可以直接關。
    pub(crate) fn may_close_downloads(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loads.saved || (!self.loads.closing && self.loads.unsaved() == 0) {
            return true;
        }
        if !self.loads.closing && !matches!(self.files.dialog, Some(Dialog::ClosingDownloads)) {
            if let Some(current) = self.files.dialog.take() {
                self.files.waiting.push_front(current);
            }
            self.show_dialog(Dialog::ClosingDownloads, window, cx);
        }
        false
    }

    /// 請它存好進度再關。最多等 5 秒由後端保證。
    pub fn close_downloading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(downloads) = self.loads.backend.clone() else {
            return;
        };
        self.loads.closing = true;
        self.ai_fetch_closing();
        self.wipe_secrets(window, cx);
        // 下載收好後可能還有檔案動作：正在問的要留著。其他的收掉，跟按取消一樣交代。
        let shown = self.files.dialog.take();
        let waiting = std::mem::take(&mut self.files.waiting);
        for dialog in shown.into_iter().chain(waiting) {
            match dialog {
                Dialog::Confirm { .. }
                | Dialog::Conflicts { .. }
                | Dialog::Extension
                | Dialog::JobAsk(_) => self.files.waiting.push_back(dialog),
                Dialog::Password(form) => self.abandon(form.op),
                Dialog::Large(form) => self.abandon(form.op),
                Dialog::Net(dialog) => self.abandon_job(dialog.job(), cx),
                Dialog::Ask(form) => self.net.send(fm_core::net::Command::Answer {
                    ask: form.ask,
                    answer: fm_core::net::Answer::Cancel,
                }),
                _ => {}
            }
        }
        if !self.files.waiting.is_empty() {
            self.next_dialog(window, cx);
        }
        self.save_now(Some(window), cx);
        let done = downloads.shut_down();
        self.loads
            .tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                let _ = done.recv().await;
                // 還有檔案動作就照「等它結束」的流程，都結束才關。
                let _ = this.update_in(cx, |main, window, cx| {
                    // 中途又選了「不關了」。
                    if !main.loads.closing {
                        return;
                    }
                    main.loads.saved = true;
                    main.files.closing = true;
                    main.files.jobs_open = true;
                    main.close_if_done(window, cx);
                });
            }));
        cx.notify();
    }
}
