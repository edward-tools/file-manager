//! 下載的其他功能（1.5）：下載設定、多個網址、換網址、重貼登入資料、全部暫停／繼續、
//! 排隊順序、下載完成後、剪貼簿提示、拖網址進來。

use std::path::PathBuf;
use std::time::Duration;

use fm_core::api::Location;
use fm_core::archive::ExtractMode;
use fm_core::download::{
    Category, Command, DEFAULT_PARALLEL, DownloadPrefs, Item, ItemState, MAX_PARALLEL, NewDownload,
    Secrets, SortFolders,
};
use fm_core::path;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use super::Main;
use super::download_url::{
    MOST_URLS, check_url, expand, looks_like_file, looks_like_url, url_hint,
};
use super::files::Dialog;

/// 一列多個網址。
pub struct UrlList {
    pub text: Entity<TextareaState>,
    pub folder: Entity<InputState>,
    /// 畫面上預填的資料夾；沒改過才依類型分。
    prefill: String,
    /// 連線數、解壓、定時等，每一個都一樣。
    template: NewDownload,
    /// 列出來讓使用者勾的；`None` 是還在填。
    pub urls: Option<Vec<(String, bool)>>,
    pub error: Option<SharedString>,
}

impl UrlList {
    /// 是從單一「網址」欄來的（可以照原網址下載）。
    pub fn typed(&self) -> bool {
        !self.template.url.is_empty()
    }

    pub fn chosen(&self) -> usize {
        let urls = self.urls.iter().flatten();
        urls.filter(|(_, on)| *on).count()
    }
}

pub struct LoadSettings {
    pub speed: Entity<InputState>,
    pub parallel: Entity<InputState>,
    pub sort: bool,
    pub folders: Vec<Entity<InputState>>,
    pub clipboard: bool,
    pub error: Option<SharedString>,
}

pub struct NewUrl {
    pub id: String,
    pub name: String,
    pub url: Entity<InputState>,
    pub error: Option<SharedString>,
    _enter: Subscription,
}

pub struct Login {
    pub id: String,
    pub name: String,
    pub cookie: Entity<InputState>,
    pub headers: Entity<TextareaState>,
    pub error: Option<SharedString>,
}

/// 下載自己的小視窗。
// 同時只有一個對話框（而且裝在 Box 裡）：大小差異不影響。
#[allow(clippy::large_enum_variant)]
pub enum More {
    Settings(LoadSettings),
    Urls(UrlList),
    NewUrl(NewUrl),
    Login(Login),
    /// 全部暫停會讓幾個不能續傳的重來。
    PauseAll(usize),
}

fn busy(state: &ItemState) -> bool {
    matches!(
        state,
        ItemState::Queued | ItemState::Running | ItemState::Waiting { .. }
    )
}

/// 暫停後要整份重來的。
fn starts_over(item: &Item) -> bool {
    item.single && item.done > 0
}

/// 「全部繼續」會繼續的：會重來的、要重貼登入資料的留給那一列自己問。
pub fn resumable(item: &Item) -> bool {
    item.state == ItemState::Paused && !starts_over(item) && !item.extra.missing_login
}

/// 依類型分資料夾沒自己填時放哪。
pub fn default_folder(category: Category) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let sub = match category {
        Category::Documents => "Documents".to_owned(),
        Category::Images => "Pictures".to_owned(),
        Category::Videos => "Videos".to_owned(),
        Category::Archives => format!(
            r"Downloads\{}",
            fm_core::t!(app_downloads_more::compressed_folder)
        ),
        Category::Programs => format!(
            r"Downloads\{}",
            fm_core::t!(app_downloads_more::programs_folder)
        ),
    };
    format!(r"{home}\{sub}")
}

fn local_folder(text: &str) -> Option<PathBuf> {
    match path::parse(text.trim(), |name| std::env::var(name).ok()) {
        Ok(Location::Folder(folder)) if !folder.to_string_lossy().starts_with(r"\\") => {
            Some(folder)
        }
        _ => None,
    }
}

pub(crate) fn sort_folders(prefs: &DownloadPrefs) -> SortFolders {
    let mut out = SortFolders::default();
    for (i, category) in Category::ALL.into_iter().enumerate() {
        let own = prefs.folders[i].trim();
        let text = if own.is_empty() {
            default_folder(category)
        } else {
            own.to_owned()
        };
        out.folders[i] = local_folder(&text).unwrap_or_default();
    }
    out
}

impl Main {
    fn more(&mut self) -> Option<&mut More> {
        match &mut self.files.dialog {
            Some(Dialog::DownloadMore(more)) => Some(more),
            _ => None,
        }
    }

    fn show_more(&mut self, more: More, window: &mut Window, cx: &mut Context<Self>) {
        self.show_dialog(Dialog::DownloadMore(Box::new(more)), window, cx);
    }

    fn textarea(
        &mut self,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        cx.new(|cx| TextareaState::new(window, cx).placeholder(hint))
    }

    /// Cookie 那一格遮起來。
    pub(crate) fn cookie_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = self.dialog_input("", "", window, cx);
        input.update(cx, |input, cx| input.set_masked(true, window, cx));
        input
    }

    pub(crate) fn headers_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        self.textarea(fm_core::t!(app_downloads_more::headers_example), window, cx)
    }

    pub(crate) fn can_start(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_download() || self.files.dialog.is_some() {
            return false;
        }
        if self.closing_started() {
            self.say(super::files::closing(), cx);
            return false;
        }
        true
    }

    // ── 下載設定 ──

    pub fn download_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 從新增下載的視窗進來的：換掉它。
        if matches!(self.files.dialog, Some(Dialog::Download(_))) {
            self.end_dialog(window, cx);
        }
        if !self.can_start(cx) {
            return;
        }
        let prefs = self.settings.downloads.clone();
        let speed = match prefs.speed_kb {
            0 => String::new(),
            n => n.to_string(),
        };
        let parallel = match prefs.parallel {
            0 => DEFAULT_PARALLEL,
            n => n,
        };
        let speed = self.dialog_input(
            fm_core::t!(app_downloads_more::unlimited),
            &speed,
            window,
            cx,
        );
        let parallel = self.dialog_input("", &parallel.to_string(), window, cx);
        let folders = Category::ALL
            .into_iter()
            .enumerate()
            .map(|(i, category)| {
                let hint = default_folder(category);
                self.dialog_input(&hint, &prefs.folders[i], window, cx)
            })
            .collect();
        let form = LoadSettings {
            speed,
            parallel,
            sort: prefs.sort,
            folders,
            clipboard: !prefs.no_clipboard,
            error: None,
        };
        self.show_more(More::Settings(form), window, cx);
    }

    pub fn toggle_download_setting(&mut self, sort: bool, cx: &mut Context<Self>) {
        if let Some(More::Settings(form)) = self.more() {
            match sort {
                true => form.sort = !form.sort,
                false => form.clipboard = !form.clipboard,
            }
            form.error = None;
            cx.notify();
        }
    }

    pub fn save_download_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(More::Settings(form)) = self.more() else {
            return;
        };
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let speed = text(&form.speed);
        let speed = match speed.is_empty() {
            true => Some(0),
            false => speed.parse::<u64>().ok(),
        };
        let parallel = text(&form.parallel).parse::<u8>().ok();
        let parallel = parallel.filter(|n| (1..=MAX_PARALLEL).contains(n));
        let folders: [String; 5] = std::array::from_fn(|i| text(&form.folders[i]));
        let bad_folder = form.sort
            && folders
                .iter()
                .any(|f| !f.is_empty() && local_folder(f).is_none());
        let error = if speed.is_none() || parallel.is_none() {
            Some(fm_core::t!(app_downloads_more::bad_settings))
        } else if bad_folder {
            Some(fm_core::t!(app_downloads_more::bad_folder))
        } else {
            None
        };
        if let Some(error) = error {
            form.error = Some(error.into());
            return cx.notify();
        }
        let prefs = DownloadPrefs {
            speed_kb: speed.unwrap_or(0),
            parallel: match parallel {
                Some(DEFAULT_PARALLEL) | None => 0,
                Some(n) => n,
            },
            sort: form.sort,
            folders,
            no_clipboard: !form.clipboard,
        };
        self.end_dialog(window, cx);
        if prefs.no_clipboard {
            self.loads.hint = None;
        }
        self.apply_download_prefs(prefs, cx);
        self.save_now(None, cx);
    }

    /// 設定變了（自己改的或別的視窗改的）。
    pub(crate) fn apply_download_prefs(&mut self, prefs: DownloadPrefs, cx: &mut Context<Self>) {
        let limits = prefs.limits() != self.settings.downloads.limits();
        self.settings.downloads = prefs;
        if limits {
            let command = self.settings.downloads.limits();
            self.download_command(command, cx);
        }
        cx.notify();
    }

    // ── 多個網址 ──

    /// 「多個網址…」：換掉新增下載的視窗。
    pub fn many_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mut template, folder, prefill)) = self.form_template(cx) else {
            return;
        };
        // 貼的 Cookie 是給網址欄那台主機的，不帶到一串網址上。
        template.options.secrets = Secrets::default();
        self.end_dialog(window, cx);
        let text = self.textarea(url_hint(), window, cx);
        let folder = self.dialog_input(
            fm_core::t!(app_downloads::folder_example),
            &folder,
            window,
            cx,
        );
        let form = UrlList {
            text: text.clone(),
            folder,
            prefill,
            template,
            urls: None,
            error: None,
        };
        self.show_more(More::Urls(form), window, cx);
        text.update(cx, |input, cx| input.focus(window, cx));
    }

    /// 網址裡有序號範圍：直接列出來讓使用者勾。
    pub(crate) fn list_range(
        &mut self,
        new: NewDownload,
        prefill: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(urls) = expand(&new.url) else {
            return;
        };
        self.end_dialog(window, cx);
        let text = self.textarea(url_hint(), window, cx);
        let folder = new.folder.to_string_lossy().into_owned();
        let folder = self.dialog_input("", &folder, window, cx);
        let form = UrlList {
            text,
            folder,
            prefill,
            template: new,
            urls: Some(urls.into_iter().map(|url| (url, true)).collect()),
            error: None,
        };
        self.show_more(More::Urls(form), window, cx);
    }

    /// 「列出」。
    pub fn list_urls(&mut self, cx: &mut Context<Self>) {
        let Some(More::Urls(form)) = self.more() else {
            return;
        };
        let text = form.text.read(cx).value().to_string();
        let result = match expand(&text) {
            None => Err(fm_core::t!(app_downloads_more::too_many).to_owned()),
            Some(urls) if urls.is_empty() => Err(fm_core::t!(app_downloads::paste_url).to_owned()),
            Some(urls) => urls
                .iter()
                .find_map(|url| Some((url, check_url(url).err()?)))
                .map_or(Ok(()), |(url, why)| {
                    Err(fm_core::t!(app_downloads_more::bad_line(url, why)))
                })
                .map(|()| urls),
        };
        match result {
            Ok(urls) => {
                form.urls = Some(urls.into_iter().map(|url| (url, true)).collect());
                form.error = None;
            }
            Err(why) => form.error = Some(why.into()),
        }
        cx.notify();
    }

    /// 勾選一個；`None` 是全部設成 `on`。
    pub fn check_url_row(&mut self, index: Option<usize>, on: bool, cx: &mut Context<Self>) {
        let Some(More::Urls(form)) = self.more() else {
            return;
        };
        for (i, row) in form.urls.iter_mut().flatten().enumerate() {
            if index.is_none_or(|index| index == i) {
                row.1 = on;
            }
        }
        form.error = None;
        cx.notify();
    }

    pub fn start_listed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_from_list(false, window, cx);
    }

    /// 網址本來就有 `[2020-2025]` 這種字：不展開，照填的下載。
    pub fn start_as_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_from_list(true, window, cx);
    }

    fn start_from_list(&mut self, typed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let blocked = self.loads.backend.as_ref().and_then(|d| d.blocked());
        let sort = self.settings.downloads.sort;
        let folders = sort_folders(&self.settings.downloads);
        let Some(More::Urls(form)) = self.more() else {
            return;
        };
        if !typed && form.chosen() == 0 {
            return;
        }
        let text = form.folder.read(cx).value().trim().to_owned();
        let folder = match (blocked, local_folder(&text)) {
            (Some(why), _) => Err(why),
            (None, None) => Err(fm_core::t!(app_downloads::need_folder).to_owned()),
            (None, Some(folder)) => Ok(folder),
        };
        let folder = match folder {
            Ok(folder) => folder,
            Err(why) => {
                form.error = Some(why.into());
                return cx.notify();
            }
        };
        let mut template = form.template.clone();
        template.folder = folder;
        if !typed {
            template.sha256 = None;
        }
        template.options.sort = (sort && text == form.prefill).then_some(folders);
        let urls: Vec<String> = match typed {
            true => vec![template.url.clone()],
            false => form
                .urls
                .iter()
                .flatten()
                .take(MOST_URLS)
                .filter(|(_, on)| *on)
                .map(|(url, _)| url.clone())
                .collect(),
        };
        self.end_dialog(window, cx);
        self.loads.open = true;
        self.loads.trouble = None;
        for url in urls {
            let mut new = template.clone();
            new.id = self.next_download_id();
            new.url = url;
            self.download_command(Command::Start(new), cx);
        }
    }

    // ── 換網址、重貼登入資料 ──

    pub fn ask_new_url(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.item_name(&id) else {
            return;
        };
        if !self.can_start(cx) {
            return;
        }
        let copied = self
            .copied_link(cx)
            .filter(|t| looks_like_url(t))
            .unwrap_or_default();
        let url = self.dialog_input(url_hint(), &copied, window, cx);
        let enter = cx.subscribe_in(&url, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.confirm_new_url(window, cx);
            }
        });
        let form = NewUrl {
            id,
            name,
            url: url.clone(),
            error: None,
            _enter: enter,
        };
        self.show_more(More::NewUrl(form), window, cx);
        url.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn confirm_new_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(More::NewUrl(form)) = self.more() else {
            return;
        };
        let url = form.url.read(cx).value().trim().to_owned();
        if let Err(why) = check_url(&url) {
            form.error = Some(why.into());
            return cx.notify();
        }
        let id = form.id.clone();
        self.end_dialog(window, cx);
        self.download_command(Command::Retarget { id, url }, cx);
    }

    pub fn ask_login(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.item_name(&id) else {
            return;
        };
        if !self.can_start(cx) {
            return;
        }
        let cookie = self.cookie_input(window, cx);
        let headers = self.headers_input(window, cx);
        let form = Login {
            id,
            name,
            cookie: cookie.clone(),
            headers,
            error: None,
        };
        self.show_more(More::Login(form), window, cx);
        cookie.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn confirm_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(More::Login(form)) = self.more() else {
            return;
        };
        let cookie = form.cookie.read(cx).value().to_string();
        let headers = form.headers.read(cx).value().to_string();
        let secrets = match Secrets::parse(&cookie, &headers) {
            Some(secrets) if secrets.is_empty() => {
                form.error = Some(fm_core::t!(app_downloads_more::need_something).into());
                return cx.notify();
            }
            Some(secrets) => secrets,
            None => {
                form.error = Some(fm_core::t!(app_downloads_more::bad_headers).into());
                return cx.notify();
            }
        };
        let id = form.id.clone();
        self.end_dialog(window, cx);
        self.download_command(Command::SignIn { id, secrets }, cx);
    }

    fn item_name(&self, id: &str) -> Option<String> {
        let item = self.loads.items.iter().find(|i| i.id == id)?;
        Some(item.name.clone())
    }

    // ── 全部暫停／繼續／清掉已完成 ──

    fn ids(&self, wanted: impl Fn(&Item) -> bool) -> Vec<String> {
        let items = self.loads.items.iter().filter(|i| wanted(i));
        items.map(|i| i.id.clone()).collect()
    }

    pub fn pause_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lost = self.ids(|i| busy(&i.state) && starts_over(i)).len();
        if lost == 0 {
            self.pause_downloads(true, cx);
        } else if self.can_start(cx) {
            self.show_more(More::PauseAll(lost), window, cx);
        }
    }

    /// `everything` 為假時，不能續傳的繼續下載。
    pub fn pause_downloads(&mut self, everything: bool, cx: &mut Context<Self>) {
        // 排隊的先停，才不會停掉一個、它又遞補上去。
        let mut ids = self.ids(|i| i.state == ItemState::Queued);
        ids.extend(self.ids(|i| {
            busy(&i.state) && i.state != ItemState::Queued && (everything || !starts_over(i))
        }));
        for id in ids {
            self.download_command(Command::Pause { id }, cx);
        }
    }

    pub fn answer_pause_all(
        &mut self,
        everything: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_dialog(window, cx);
        self.pause_downloads(everything, cx);
    }

    pub fn resume_all(&mut self, cx: &mut Context<Self>) {
        for id in self.ids(resumable) {
            self.download_command(Command::Resume { id }, cx);
        }
    }

    pub fn clear_done(&mut self, cx: &mut Context<Self>) {
        for id in self.ids(|i| i.state == ItemState::Done) {
            self.download_command(Command::Remove { id }, cx);
        }
    }

    // ── 排隊順序 ──

    /// 排隊中的往前或往後一個。
    pub fn step_download(&mut self, id: &str, up: bool, cx: &mut Context<Self>) {
        let queued = self.ids(|i| i.state == ItemState::Queued);
        let Some(at) = queued.iter().position(|q| q == id) else {
            return;
        };
        let target = match up {
            true => at.checked_sub(1),
            false => (at + 1 < queued.len()).then_some(at + 1),
        };
        if let Some(target) = target {
            self.drop_download(id, &queued[target], cx);
        }
    }

    /// 把 `id` 拖到 `onto` 那一列：往上拖排到它前面，往下拖排到它後面。
    pub fn drop_download(&mut self, id: &str, onto: &str, cx: &mut Context<Self>) {
        let at = |id: &str| self.loads.items.iter().position(|i| i.id == id);
        let (Some(from), Some(to)) = (at(id), at(onto)) else {
            return;
        };
        if from == to {
            return;
        }
        let item = self.loads.items.remove(from);
        self.loads.items.insert(to, item);
        let before = self.loads.items.get(to + 1).map(|i| i.id.clone());
        let id = id.to_owned();
        self.download_command(Command::Move { id, before }, cx);
    }

    // ── 下載完成後 ──

    pub(crate) fn download_finished(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(downloads) = &self.loads.backend {
            downloads.notify(fm_core::t!(app_downloads_more::finished_title), &item.name);
        }
        let Some(file) = item.file.clone().filter(|_| item.extra.extract) else {
            return;
        };
        if !super::menu::is_archive(&file) {
            return;
        }
        let into = item.folder.clone();
        // 畫面上正在問別的事就等它答完。
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let done = this.update_in(cx, |main, window, cx| {
                    if main.files.dialog.is_some() {
                        return false;
                    }
                    let pane = main.active_id();
                    let sources = vec![file.clone()];
                    let into = Some(into.clone());
                    main.start_extract(pane, sources, into, ExtractMode::NewFolder, window, cx);
                    true
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
        })
        .detach();
    }

    // ── 剪貼簿與拖進來的網址 ──

    /// 剪貼簿裡的字。示範模式由後端給假的，不碰系統剪貼簿。
    pub(crate) fn copied_link(&self, cx: &App) -> Option<String> {
        let downloads = self.loads.backend.as_ref()?;
        let text = match downloads.copied_text() {
            Some(text) => text,
            None => cx.read_from_clipboard().and_then(|c| c.text()),
        };
        text.map(|t| t.trim().to_owned())
    }

    /// 視窗在前面時看一次；同一個網址只提示一次。內容不記下來也不寫出去。
    pub(crate) fn check_copied_link(&mut self, cx: &mut Context<Self>) {
        if self.settings.downloads.no_clipboard {
            return;
        }
        let Some(url) = self.copied_link(cx).filter(|t| looks_like_file(t)) else {
            return;
        };
        if self.loads.hinted.insert(url.clone()) {
            self.loads.hint = Some(url);
            cx.notify();
        }
    }

    pub fn take_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        if let Some(url) = self.loads.hint.take() {
            self.new_download_for(Some(url), window, cx);
        }
    }

    pub fn dismiss_hint(&mut self, cx: &mut Context<Self>) {
        self.loads.hint = None;
        cx.notify();
    }

    /// 現在收不收拖進來的網址。
    pub(crate) fn takes_links(&self) -> bool {
        self.can_download() && self.files.dialog.is_none() && self.files.menu.is_none()
    }

    pub fn link_dropped(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_links() {
            // 自己拖進來的不用再提示。
            self.loads.hinted.insert(url.to_owned());
            self.new_download_for(Some(url.to_owned()), window, cx);
        }
    }
}
