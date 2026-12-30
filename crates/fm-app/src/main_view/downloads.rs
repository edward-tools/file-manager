//! 下載：新增視窗、進度面板、關程式前的詢問。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::api::Location;
use fm_core::download::{
    Command, Connections, Downloads, Event, Item, ItemState, MAX_CONNECTIONS, NewDownload,
};
use fm_core::path;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Main;
use super::download_url::{check_sha256, check_url, looks_like_url, url_hint};
use super::files::Dialog;

/// 四個輸入框在 `Form::inputs` 裡的位置。
pub const URL: usize = 0;
pub const FOLDER: usize = 1;
pub const COUNT: usize = 2;
pub const SHA: usize = 3;

/// 已經下載這麼多，按取消先問一次。
pub const ASK_BEFORE_CANCEL: u64 = 100 << 20;

pub struct Form {
    pub inputs: Vec<Entity<InputState>>,
    /// 自己指定連線數。
    pub fixed: bool,
    pub error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

pub struct Loads {
    pub(crate) backend: Option<Arc<dyn Downloads>>,
    pub items: Vec<Item>,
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
}

impl Loads {
    pub(crate) fn new(backend: Option<Arc<dyn Downloads>>) -> Self {
        Self {
            backend,
            items: Vec::new(),
            open: false,
            asking: None,
            asked: None,
            trouble: None,
            closing: false,
            saved: false,
            serial: 0,
            tasks: Vec::new(),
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
        // 上次沒完成的列出來；不會自動繼續。
        downloads.send(Command::List);
    }

    fn download_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Item(item) => {
                let found = self.loads.items.iter_mut().find(|i| i.id == item.id);
                match found {
                    Some(old) => *old = item,
                    None => {
                        if unfinished(&item) {
                            self.loads.open = true;
                        }
                        self.loads.items.push(item);
                    }
                }
            }
            Event::Removed { id } => self.loads.items.retain(|i| i.id != id),
            Event::Trouble { message } => {
                self.loads.trouble = Some(message.into());
                self.loads.open = true;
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
            Command::Start(_) | Command::Resume { .. } | Command::Restart { .. }
        );
        if begins && self.closing_started() {
            return self.say(super::files::closing(), cx);
        }
        self.loads.asking = None;
        if let Some(downloads) = &self.loads.backend {
            downloads.send(command);
        }
        cx.notify();
    }

    /// 清單上的鈕：會丟掉已下載部分的，先在那一列問一次。
    pub fn press_download(&mut self, command: Command, cx: &mut Context<Self>) {
        let find = |id: &str| self.loads.items.iter().find(|i| i.id == id);
        let ask = match &command {
            // 不能續傳的一暫停就要從頭來。
            Command::Pause { id } => find(id).is_some_and(|i| i.single && i.done > 0),
            Command::Cancel { id } => find(id).is_some_and(|i| i.done >= ASK_BEFORE_CANCEL),
            // 重開之後按「繼續」，不能續傳的會整份重來，再說一次。
            Command::Resume { id } => find(id).is_some_and(|i| i.single && i.done > 0),
            // 失敗、網站換過檔的移除或重新下載會刪掉已下載的部分；完成的檔案不會動。
            Command::Remove { id } | Command::Restart { id } => find(id).is_some_and(|i| {
                matches!(i.state, ItemState::Failed { .. } | ItemState::Changed)
                    && i.done >= ASK_BEFORE_CANCEL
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
        if !self.can_download() || self.files.dialog.is_some() {
            return;
        }
        if self.closing_started() {
            return self.say(super::files::closing(), cx);
        }
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        let url = clip
            .map(|t| t.trim().to_owned())
            .filter(|t| looks_like_url(t))
            .unwrap_or_default();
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
        ];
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        Ok(NewDownload {
            id: format!("{now}-{}-{}", std::process::id(), self.loads.serial),
            url,
            folder,
            connections,
            sha256: check_sha256(&text(SHA))?,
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
            Ok(new) => {
                self.loads.serial += 1;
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
        self.files.dialog = None;
        // 下載收好後可能還有檔案動作：正在問的要留著。
        self.files.waiting.retain(|d| {
            matches!(
                d,
                Dialog::Confirm { .. } | Dialog::Conflicts { .. } | Dialog::Extension
            )
        });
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
