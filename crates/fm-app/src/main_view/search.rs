//! 搜尋：整台電腦（索引）與「這個資料夾和子資料夾」（現場一層層找）。
//! 結果借用作用欄原本的清單元件顯示：原本的清單先收起來，離開搜尋再放回去。

use super::groups::week_start;
use fm_core::net::{Command, Event, RemotePath};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike as _, Days, Local, NaiveDate, TimeZone as _};
use fm_core::api::{Entry, ErrorKind, Location};
use fm_core::format::{error_text, group_digits};
use fm_core::listing::Listing;
use fm_core::pane::{LoadState, ThumbSize, ViewMode};
use fm_core::path;
use fm_core::search::{
    ContentHit, ContentSkips, Found, IndexStatus, KindFilter, Place, Query, REMOTE_LIMIT, Scope,
    Search, SizeFilter, UNDER_LIMIT, UnderEvent, UnderQuery,
};
use gpui_kit::*;

use super::Main;

/// 停手這麼久才查，不會每打一個字查一次。
const TYPING_PAUSE: Duration = Duration::from_millis(150);
/// 子資料夾搜尋兩批之間隔這麼久才整理畫面，免得一直重排。
const UNDER_PAUSE: Duration = Duration::from_millis(40);
const LIMIT: usize = 1000;
pub fn no_changes_here() -> &'static str {
    fm_core::t!(app_list::search::no_changes_here)
}
pub fn no_changes_in_recent() -> &'static str {
    fm_core::t!(app_list::search::no_changes_in_recent)
}
pub fn under_remote() -> &'static str {
    fm_core::t!(app_list::search::under_remote)
}
pub fn under_nowhere() -> &'static str {
    fm_core::t!(app_list::search::under_nowhere)
}

/// 搜尋框找哪裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    /// 只過濾目前這個資料夾。
    Folder,
    /// 目前資料夾和子資料夾。
    Under,
    /// 目前資料夾和子資料夾的檔案內容。
    Content,
    Computer,
}

/// 修改日期的篩選。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateChoice {
    #[default]
    Any,
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
    ThisYear,
    LastYear,
}

impl DateChoice {
    pub const ALL: [Self; 9] = [
        Self::Any,
        Self::Today,
        Self::Yesterday,
        Self::ThisWeek,
        Self::LastWeek,
        Self::ThisMonth,
        Self::LastMonth,
        Self::ThisYear,
        Self::LastYear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => fm_core::t!(app_list::search::any_date),
            Self::Today => fm_core::t!(app_list::search::today),
            Self::Yesterday => fm_core::t!(app_list::search::yesterday),
            Self::ThisWeek => fm_core::t!(app_list::search::this_week),
            Self::LastWeek => fm_core::t!(app_list::search::last_week),
            Self::ThisMonth => fm_core::t!(app_list::search::this_month),
            Self::LastMonth => fm_core::t!(app_list::search::last_month),
            Self::ThisYear => fm_core::t!(app_list::search::this_year),
            Self::LastYear => fm_core::t!(app_list::search::last_year),
        }
    }

    /// `[開始, 結束)` 的日期（本地）。`first` 是一週的第一天（見 [`week_start`]）。
    fn days(self, today: NaiveDate, first: u32) -> Option<(NaiveDate, Option<NaiveDate>)> {
        let back = |date: NaiveDate, days| date.checked_sub_days(Days::new(days));
        let week = week_start(today, first);
        let month = today.with_day(1)?;
        let year = month.with_month(1)?;
        Some(match self {
            Self::Any => return None,
            Self::Today => (today, None),
            Self::Yesterday => (back(today, 1)?, Some(today)),
            Self::ThisWeek => (week, None),
            Self::LastWeek => (back(week, 7)?, Some(week)),
            Self::ThisMonth => (month, None),
            Self::LastMonth => (back(month, 1)?.with_day(1)?, Some(month)),
            Self::ThisYear => (year, None),
            Self::LastYear => (year.with_year(year.year() - 1)?, Some(year)),
        })
    }

    pub(crate) fn range(
        self,
        today: NaiveDate,
    ) -> (Option<std::time::SystemTime>, Option<std::time::SystemTime>) {
        let start = |date: NaiveDate| {
            let midnight = date.and_hms_opt(0, 0, 0)?;
            Local
                .from_local_datetime(&midnight)
                .earliest()
                .map(std::time::SystemTime::from)
        };
        match self.days(today, fm_win::first_day_of_week()) {
            Some((from, to)) => (start(from), to.and_then(start)),
            None => (None, None),
        }
    }
}

/// 子資料夾搜尋的篩選。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub kind: KindFilter,
    pub date: DateChoice,
    pub size: SizeFilter,
}

/// 一次子資料夾搜尋的進度。
pub struct Under {
    pub folder: PathBuf,
    /// 看過幾個資料夾。
    pub folders: u64,
    pub skipped: u64,
    pub truncated: bool,
    pub running: bool,
    /// 使用者按了停止。
    pub stopped: bool,
    /// 這一輪的結果已經換掉舊的清單了。
    fresh: bool,
    /// `Some`：找的是檔案內容。
    pub content: Option<Contents>,
    /// `Some`：找的是遠端資料夾。
    pub remote: Option<RemoteRun>,
}

/// 遠端含子資料夾搜尋。
pub struct RemoteRun {
    pub site: String,
    pub folder: RemotePath,
    /// 正在跑的那一次；`None` 是停了或找完了。
    pub job: Option<u64>,
    /// 停下來是因為要重新登入：「重新整理」要回資料夾重新連線。
    needs_login: bool,
}

/// 找內容多記的事。
#[derive(Default)]
pub struct Contents {
    /// 每個符合的檔案，符合的那一行。
    pub hits: HashMap<PathBuf, ContentHit>,
    pub skips: ContentSkips,
}

/// 清單與預覽用的「第幾行：那一行」。
pub(crate) fn hit_text(hit: &ContentHit) -> String {
    let text = hit.text.as_str();
    match &hit.place {
        Place::Line(line) => fm_core::t!(app_list::search::hit_line(*line, text)),
        Place::Paragraph(number) => fm_core::t!(app_list::search::hit_paragraph(*number, text)),
        Place::Row { name, row, .. } => fm_core::t!(app_list::search::hit_row(name, *row, text)),
        Place::Slide(number) => fm_core::t!(app_list::search::hit_slide(*number, text)),
        Place::Page(number) => fm_core::t!(app_list::search::hit_page(*number, text)),
    }
}

/// 一欄正在顯示搜尋結果時，要記住的事。
pub struct Results {
    saved: Listing,
    saved_scroll: UniformListScrollHandle,
    /// 原本資料夾的檢視與縮圖大小：在結果裡換的不帶回去。
    saved_view: (ViewMode, ThumbSize),
    pub text: String,
    pub total: usize,
    /// 索引還沒建完時查到的。
    pub partial: bool,
    /// 已經打了新的字，結果還沒回來。
    pub pending: bool,
    /// 清單是舊的字查到的：可以看，不可以對它動作。
    stale: bool,
    pub error: Option<SharedString>,
    /// `Some`：找的是某個資料夾和子資料夾。
    pub under: Option<Under>,
    /// 換掉它就丟掉舊查詢的 `Receiver`，晚到的結果蓋不到新的。
    task: Option<Task<()>>,
}

/// 照目前排序方式的空清單。
fn empty_results(current: &Listing, show_hidden: bool) -> Listing {
    let mut listing = if current.is_ranked() {
        Listing::ranked(current.sort(), show_hidden)
    } else {
        Listing::new(current.sort(), show_hidden)
    };
    listing.group_like(current);
    listing
}

/// 「位置」欄放在 `type_name`（排序也照它）。同一個資料夾的共用一份字串。
fn show_places(entries: &mut [Entry]) {
    let mut last: Option<(PathBuf, Arc<str>)> = None;
    for entry in entries {
        // 遠端項目的鍵看不出資料夾。
        let remote = entry
            .remote
            .as_ref()
            .and_then(|r| r.path.parent())
            .map(|p| PathBuf::from(p.as_str()));
        let folder = match &remote {
            Some(folder) => folder.as_path(),
            None => entry.location.parent().unwrap_or(&entry.location),
        };
        let text = match &last {
            Some((seen, text)) if seen == folder => text.clone(),
            _ => {
                let text: Arc<str> = Arc::from(folder.to_string_lossy().as_ref());
                last = Some((folder.to_path_buf(), text.clone()));
                text
            }
        };
        entry.type_name = text;
    }
}

pub struct Finder {
    pub(crate) backend: Option<Arc<dyn Search>>,
    /// 範圍切到整台電腦的欄。
    computer: HashSet<u64>,
    /// 範圍切到「這個資料夾和子資料夾」的欄。
    under: HashSet<u64>,
    /// `under` 裡面找的是檔案內容的那些欄。
    content: HashSet<u64>,
    filters: HashMap<u64, Filters>,
    pub results: HashMap<u64, Results>,
    pub status: IndexStatus,
    watching: Option<Task<()>>,
}

impl Finder {
    pub(crate) fn new(backend: Option<Arc<dyn Search>>) -> Self {
        Self {
            backend,
            computer: HashSet::new(),
            under: HashSet::new(),
            content: HashSet::new(),
            filters: HashMap::new(),
            results: HashMap::new(),
            status: IndexStatus::Off,
            watching: None,
        }
    }

    /// 換了語言：收起來的原本清單，分組標題也要重取。
    pub(crate) fn relabel(&mut self) {
        for results in self.results.values_mut() {
            results.saved.relabel_groups();
        }
    }

    /// 存設定時要用原本清單的排序，不是搜尋結果的。
    pub(crate) fn saved_listing(&self, pane: u64) -> Option<&Listing> {
        self.results.get(&pane).map(|r| &r.saved)
    }

    /// 同上：原本資料夾的檢視與縮圖大小。
    pub(crate) fn saved_view(&self, pane: u64) -> Option<(ViewMode, ThumbSize)> {
        self.results.get(&pane).map(|r| r.saved_view)
    }

    pub fn filters(&self, pane: u64) -> Filters {
        self.filters.get(&pane).copied().unwrap_or_default()
    }
}

impl Main {
    pub fn can_search(&self) -> bool {
        self.finder.backend.is_some()
    }

    /// 這一欄的搜尋框是不是在找整台電腦。
    pub fn searches_computer(&self, pane: u64) -> bool {
        // 遠端分頁的搜尋框只過濾目前資料夾。
        self.finder.computer.contains(&pane) && self.remote_pane(pane).is_none()
    }

    pub fn search_scope(&self, pane: u64) -> SearchScope {
        if self.searches_computer(pane) {
            SearchScope::Computer
        } else if self.finder.under.contains(&pane) && self.under_folder(pane).is_some() {
            if self.finder.content.contains(&pane) {
                SearchScope::Content
            } else {
                SearchScope::Under
            }
        } else {
            SearchScope::Folder
        }
    }

    /// 可以「含子資料夾」搜尋的起點：本機、`\\伺服器\共用` 與遠端資料夾（清單的鍵）。
    fn under_folder(&self, pane: u64) -> Option<PathBuf> {
        if self.remote_pane(pane).is_some() {
            let (at, path) = self.remote_folder(pane)?;
            return Some(fm_core::site::key(&at, &path));
        }
        let location = &self.ws.pane_by_id(pane)?.location;
        match location {
            Location::Folder(folder) if !fm_core::site::is_key(folder) => Some(folder.clone()),
            _ => None,
        }
    }

    /// 這一欄現在顯示的是搜尋結果（「最近」也算：同樣只能看與開啟）。
    /// 要問的是「清單是借來的搜尋結果嗎」就直接看 `finder.results`。
    pub fn showing_results(&self, pane: u64) -> bool {
        self.finder.results.contains_key(&pane) || self.in_recent(pane) || self.in_bin(pane)
    }

    /// 打的字已經變了而新結果還沒回來：Enter 之類的不可以開到舊的項目。
    pub(crate) fn results_stale(&self, pane: u64) -> bool {
        self.finder.results.get(&pane).is_some_and(|r| r.stale)
    }

    /// 只能看的清單上按了改檔案的動作時要說什麼。
    pub(crate) fn no_changes_here(&self) -> &'static str {
        let id = self.active_id();
        if self.finder.results.contains_key(&id) {
            no_changes_here()
        } else if self.in_recent(id) {
            no_changes_in_recent()
        } else if self.in_bin(id) {
            super::recycle::not_in_bin()
        } else {
            no_changes_here()
        }
    }

    pub(crate) fn active_showing_results(&self) -> bool {
        self.showing_results(self.active_id())
    }

    /// 工具列的範圍鈕：只分「整台電腦」與否（Ctrl+F、Ctrl+Shift+F 用）。
    pub fn set_search_scope(
        &mut self,
        computer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if computer {
            self.set_scope(SearchScope::Computer, window, cx);
        } else {
            self.set_scope(SearchScope::Folder, window, cx);
        }
    }

    pub fn set_scope(&mut self, scope: SearchScope, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        let id = self.active_id();
        match scope {
            SearchScope::Computer if !self.can_search() => return,
            SearchScope::Computer if self.remote_pane(id).is_some() => {
                return self.say(super::net::not_here(), cx);
            }
            SearchScope::Content if self.remote_pane(id).is_some() => {
                return self.say(under_remote(), cx);
            }
            SearchScope::Under
                if self
                    .remote_pane(id)
                    .is_some_and(|at| !self.ready_remote(&at, cx)) =>
            {
                return;
            }
            SearchScope::Under | SearchScope::Content if self.under_folder(id).is_none() => {
                return self.say(under_nowhere(), cx);
            }
            _ => {}
        }
        let text = self.filter.read(cx).value().to_string();
        if self.search_scope(id) != scope {
            self.leave_search(id, cx);
            match scope {
                SearchScope::Folder => self.apply_filter(&text, cx),
                SearchScope::Under | SearchScope::Content => {
                    self.apply_filter("", cx);
                    self.finder.under.insert(id);
                    if scope == SearchScope::Content {
                        self.finder.content.insert(id);
                    }
                    self.search_input(&text, cx);
                }
                SearchScope::Computer => {
                    self.apply_filter("", cx);
                    self.finder.computer.insert(id);
                    self.search_input(&text, cx);
                }
            }
        }
        self.sync_filter_input(window, cx);
        cx.notify();
    }

    /// Ctrl+Shift+F。
    pub fn focus_computer_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_search() || self.files.dialog.is_some() {
            return;
        }
        self.set_search_scope(true, window, cx);
        self.focus_filter_box(window, cx);
    }

    /// 回原本的資料夾，範圍也切回「這個資料夾」。
    pub(crate) fn search_needs_login(&self, id: u64) -> bool {
        self.finder
            .results
            .get(&id)
            .and_then(|r| r.under.as_ref()?.remote.as_ref())
            .is_some_and(|run| run.needs_login)
    }

    pub(crate) fn leave_search(&mut self, id: u64, cx: &mut Context<Self>) {
        self.restore_listing(id, cx);
        self.finder.computer.remove(&id);
        self.finder.under.remove(&id);
        self.finder.content.remove(&id);
        self.finder.filters.remove(&id);
    }

    /// 關掉的分頁不留搜尋狀態。
    pub(crate) fn forget_search(&mut self, id: u64) {
        self.cancel_remote_search(id);
        self.finder.results.remove(&id);
        self.finder.computer.remove(&id);
        self.finder.under.remove(&id);
        self.finder.content.remove(&id);
        self.finder.filters.remove(&id);
    }

    /// 框裡的字變了（組字中不會走到這裡）。
    pub(crate) fn search_input(&mut self, text: &str, cx: &mut Context<Self>) {
        let id = self.active_id();
        if text.trim().is_empty() {
            self.restore_listing(id, cx);
            return;
        }
        self.enter_results(id, cx);
        if let Some(results) = self.finder.results.get_mut(&id) {
            if results.text == text {
                return;
            }
            results.text = text.to_owned();
            results.stale = true;
        }
        self.run_query(id, cx);
    }

    fn enter_results(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.finder.results.contains_key(&id) {
            return;
        }
        let under = self
            .finder
            .under
            .contains(&id)
            .then(|| self.under_folder(id))
            .flatten();
        let content = self.finder.content.contains(&id);
        let remote = self.remote_folder(id).map(|(site, folder)| RemoteRun {
            site,
            folder,
            job: None,
            needs_login: false,
        });
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(ui)) = (self.ws.pane_by_id_mut(id), self.panes.get_mut(&id)) else {
            return;
        };
        pane.abandon_load();
        ui.load = None;
        ui.watch = None;
        ui.probe = None;
        ui.watch_lost = true;
        let ranked = Listing::ranked(pane.listing.sort(), show_hidden);
        let saved_view = (pane.view, pane.thumb);
        // 符合的那一行寫在名稱旁邊，縮圖與清單檢視放不下。
        if content && !matches!(pane.view, ViewMode::Details | ViewMode::Compact) {
            pane.view = ViewMode::Details;
            ui.per_row = 1;
        }
        let results = Results {
            saved_view,
            saved: std::mem::replace(&mut pane.listing, ranked),
            saved_scroll: std::mem::replace(&mut ui.scroll, UniformListScrollHandle::new()),
            text: String::new(),
            total: 0,
            partial: false,
            pending: true,
            stale: true,
            error: None,
            under: under.map(|folder| Under {
                folder,
                folders: 0,
                skipped: 0,
                truncated: false,
                running: false,
                stopped: false,
                fresh: false,
                content: content.then(Contents::default),
                remote,
            }),
            task: None,
        };
        self.finder.results.insert(id, results);
        // 看搜尋結果時不看資料夾，返回後重新起算。
        self.forget_names(id);
        self.sync_preview(cx);
    }

    /// 放回原本的清單（選取、游標、捲動位置都還在），並補上離開期間的變化。
    fn restore_listing(&mut self, id: u64, cx: &mut Context<Self>) {
        self.cancel_remote_search(id);
        let Some(results) = self.finder.results.remove(&id) else {
            return;
        };
        let show_hidden = self.ws.show_hidden();
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        pane.listing = results.saved;
        pane.listing.set_show_hidden(show_hidden);
        let changed = pane.view != results.saved_view.0;
        (pane.view, pane.thumb) = results.saved_view;
        let loaded = !matches!(pane.state, LoadState::Idle);
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = results.saved_scroll;
            ui.stale = false;
            if changed {
                ui.per_row = 1;
            }
        }
        self.start_watch(id, cx);
        self.start_load(id, loaded, cx);
        self.sync_preview(cx);
    }

    fn wake_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.finder.backend.clone() else {
            return;
        };
        search.wake();
        if self.finder.watching.is_some() {
            return;
        }
        let receiver = search.status();
        self.finder.watching = Some(cx.spawn(async move |this, cx| {
            while let Ok(status) = receiver.recv().await {
                if this
                    .update(cx, |main, cx| main.index_changed(status, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn index_changed(&mut self, status: IndexStatus, cx: &mut Context<Self>) {
        let finished = matches!(status, IndexStatus::Ready { .. })
            && matches!(self.finder.status, IndexStatus::Scanning { .. });
        self.finder.status = status;
        // 清單建完了：之前查到一半的結果重查一次。
        if finished {
            let stale: Vec<u64> = self
                .finder
                .results
                .iter()
                .filter(|(_, r)| r.partial)
                .map(|(&id, _)| id)
                .collect();
            stale.into_iter().for_each(|id| self.run_query(id, cx));
        }
        cx.notify();
    }

    pub(crate) fn run_query(&mut self, id: u64, cx: &mut Context<Self>) {
        if self
            .finder
            .results
            .get(&id)
            .is_some_and(|r| r.under.is_some())
        {
            return self.run_under(id, cx);
        }
        let Some(search) = self.finder.backend.clone() else {
            return;
        };
        self.wake_search(cx);
        let Some(results) = self.finder.results.get_mut(&id) else {
            return;
        };
        results.pending = true;
        results.error = None;
        let query = Query {
            text: results.text.clone(),
            scope: Scope::Everything,
            limit: LIMIT,
        };
        results.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let answer = search.find(query).recv().await;
            let _ = this.update(cx, |main, cx| match answer {
                Ok(Ok(found)) => main.show_found(id, found, cx),
                Ok(Err(error)) => main.search_failed(id, error_text(&error), cx),
                Err(_) => {
                    main.search_failed(id, fm_core::t!(app_list::search::no_answer).to_owned(), cx)
                }
            });
        }));
        cx.notify();
    }

    /// 停掉這一欄正在跑的遠端搜尋。
    fn cancel_remote_search(&mut self, id: u64) {
        let running = self
            .finder
            .results
            .get_mut(&id)
            .and_then(|r| r.under.as_mut()?.remote.as_mut()?.job.take());
        if let Some(job) = running {
            self.net.send(Command::Cancel { id: job });
        }
    }

    /// 這一欄顯示的是遠端搜尋結果：可以下載、改名、刪除、開啟所在資料夾。
    pub(crate) fn remote_results(&self, pane: u64) -> bool {
        self.finder
            .results
            .get(&pane)
            .and_then(|r| r.under.as_ref())
            .is_some_and(|u| u.remote.is_some())
    }

    /// 這台斷線了：正在找的停掉，找到的留著。
    pub(crate) fn stop_remote_searches(&mut self, site: &str, cx: &mut Context<Self>) {
        let running: Vec<u64> = self
            .finder
            .results
            .iter()
            .filter(|(_, r)| {
                r.under
                    .as_ref()
                    .and_then(|u| u.remote.as_ref())
                    .is_some_and(|run| run.job.is_some() && run.site == site)
            })
            .map(|(&pane, _)| pane)
            .collect();
        for pane in running {
            self.stop_search(pane, cx);
        }
    }

    /// 遠端搜尋結果目前是照哪個字找的。
    pub(crate) fn remote_query(&self, pane: u64) -> Option<&str> {
        let results = self.finder.results.get(&pane)?;
        results.under.as_ref()?.remote.as_ref()?;
        Some(&results.text)
    }

    fn run_remote_under(&mut self, id: u64, cx: &mut Context<Self>) {
        self.cancel_remote_search(id);
        let filters = self.finder.filters(id);
        let show_hidden = self.ws.show_hidden();
        let today = Local::now().date_naive();
        let job = self.net.next_id();
        let Some(results) = self.finder.results.get_mut(&id) else {
            return;
        };
        let Some(under) = results.under.as_mut() else {
            return;
        };
        let Some(run) = under.remote.as_mut() else {
            return;
        };
        run.job = Some(job);
        run.needs_login = false;
        let (site, folder) = (run.site.clone(), run.folder.clone());
        (under.folders, under.skipped, under.truncated) = (0, 0, false);
        under.running = true;
        under.stopped = false;
        under.fresh = false;
        results.pending = true;
        results.stale = true;
        results.error = None;
        results.task = None;
        let (after, before) = filters.date.range(today);
        let command = Command::Search {
            id: job,
            site: site.clone(),
            folder,
            text: results.text.clone(),
            kind: filters.kind,
            size: filters.size,
            after,
            before,
            show_hidden,
        };
        if self.define(&site) {
            self.net.send(command);
        }
        cx.notify();
    }

    /// 引擎送來的遠端搜尋事件。不是搜尋的回 `Some`。
    pub(crate) fn remote_search_event(
        &mut self,
        event: Event,
        cx: &mut Context<Self>,
    ) -> Option<Event> {
        let (id, done) = match &event {
            Event::Hits { id, .. } | Event::Searching { id, .. } => (*id, false),
            Event::Searched { id, .. } | Event::Failed { id, .. } => (*id, true),
            _ => return Some(event),
        };
        let found = self.finder.results.iter_mut().find_map(|(&pane, r)| {
            let run = r.under.as_mut()?.remote.as_mut()?;
            if run.job != Some(id) {
                return None;
            }
            if done {
                run.job = None;
            }
            if let Event::Failed { kind, .. } = &event {
                run.needs_login = *kind == fm_core::net::FailKind::Login;
            }
            Some((pane, run.site.clone(), r.total))
        });
        let Some((pane, site, total)) = found else {
            // 停掉之後晚到的丟掉；別的 `Failed` 照舊處理。
            return matches!(event, Event::Failed { .. }).then_some(event);
        };
        let event = match event {
            Event::Hits { entries, .. } => UnderEvent::Found(
                entries
                    .iter()
                    .enumerate()
                    .map(|(at, e)| fm_core::site::entry(&site, e, at))
                    .collect(),
            ),
            Event::Searching { folders, .. } => UnderEvent::Progress(folders),
            Event::Searched {
                folders,
                skipped,
                truncated,
                ..
            } => UnderEvent::Done {
                folders,
                skipped,
                truncated,
            },
            Event::Failed { message, .. } => {
                // 找到一半斷線：找到的留著。
                if total > 0 {
                    self.stop_search(pane, cx);
                    self.say(message, cx);
                } else {
                    self.search_failed(pane, message, cx);
                }
                return None;
            }
            _ => return None,
        };
        self.under_events(pane, vec![event], cx);
        None
    }

    /// 改名、刪除之後，遠端搜尋結果裡的那幾列跟著改。
    pub(crate) fn update_remote_results(
        &mut self,
        site: &str,
        done: &[(Option<RemotePath>, Option<RemotePath>)],
        cx: &mut Context<Self>,
    ) {
        let show_hidden = self.ws.show_hidden();
        let ids: Vec<u64> = self
            .finder
            .results
            .iter()
            .filter(|(_, r)| {
                r.under
                    .as_ref()
                    .and_then(|u| u.remote.as_ref())
                    .is_some_and(|run| run.site == site)
            })
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            let (Some(pane), Some(results)) =
                (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
            else {
                continue;
            };
            let mut selected = pane.listing.selected_paths();
            let mut entries = Vec::new();
            for entry in pane.listing.all_entries() {
                let mut entry = entry.clone();
                let Some(target) = entry.remote.as_deref() else {
                    entries.push(entry);
                    continue;
                };
                let moved = done.iter().find_map(|(from, to)| {
                    let from = from.as_ref()?;
                    target
                        .path
                        .is_under(from)
                        .then(|| (from.clone(), to.clone()))
                });
                let Some((from, to)) = moved else {
                    entries.push(entry);
                    continue;
                };
                let rest = &target.path.as_str()[from.as_str().len()..];
                let Some(path) = to.and_then(|to| RemotePath::parse(&format!("{to}{rest}"))) else {
                    continue;
                };
                let key = fm_core::site::key(site, &path);
                selected.iter_mut().for_each(|s| {
                    if *s == entry.location {
                        s.clone_from(&key);
                    }
                });
                if let Some(name) = path.name() {
                    entry.name = name.into();
                    entry.display = name.into();
                    entry.sort_key = fm_core::site::sort_key(name).into();
                }
                entry.location = key;
                if let Some(target) = entry.remote.as_mut() {
                    target.path = path;
                }
                entries.push(entry);
            }
            show_places(&mut entries);
            results.total = entries.len();
            let mut listing = empty_results(&pane.listing, show_hidden);
            listing.append(entries);
            listing.refresh();
            if !selected.is_empty() {
                listing.select_paths(&selected);
            }
            pane.listing = listing;
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// 「開啟所在資料夾」：遠端結果走到那個資料夾並選取。
    fn open_containing_remote(&mut self, item: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.active_id();
        let Some(run) = self
            .finder
            .results
            .get(&id)
            .and_then(|r| r.under.as_ref()?.remote.as_ref())
        else {
            return;
        };
        let site = run.site.clone();
        let parent = self
            .ws
            .pane()
            .listing
            .all_entries()
            .iter()
            .find(|e| e.location == item)
            .and_then(|e| e.remote.as_ref()?.path.parent());
        if let Some(parent) = parent {
            let location = fm_core::site::location(&site, Some(parent));
            self.go_reveal(location, Some(item.to_path_buf()), window, cx);
        }
    }

    /// 在資料夾和子資料夾裡重新找一次。
    fn run_under(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.remote_results(id) {
            return self.run_remote_under(id, cx);
        }
        let filters = self.finder.filters(id);
        let show_hidden = self.ws.show_hidden();
        let today = Local::now().date_naive();
        let Some(results) = self.finder.results.get_mut(&id) else {
            return;
        };
        let Some(under) = results.under.as_mut() else {
            return;
        };
        (under.folders, under.skipped, under.truncated) = (0, 0, false);
        under.running = true;
        under.stopped = false;
        under.fresh = false;
        if let Some(content) = under.content.as_mut() {
            *content = Contents::default();
        }
        results.pending = true;
        results.stale = true;
        results.error = None;
        let (after, before) = filters.date.range(today);
        let query = UnderQuery {
            folder: under.folder.clone(),
            text: results.text.clone(),
            kind: filters.kind,
            size: filters.size,
            after,
            before,
            show_hidden,
            content: under.content.is_some(),
        };
        let backend = self.backend.clone();
        results.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let receiver = backend.search_under(query);
            loop {
                let Ok(first) = receiver.recv().await else {
                    let _ = this.update(cx, |main, cx| {
                        main.search_failed(
                            id,
                            fm_core::t!(app_list::search::no_answer).to_owned(),
                            cx,
                        );
                    });
                    break;
                };
                let mut events = vec![first];
                while let Ok(event) = receiver.try_recv() {
                    events.push(event);
                }
                let over = this
                    .update(cx, |main, cx| main.under_events(id, events, cx))
                    .unwrap_or(true);
                if over {
                    break;
                }
                cx.background_executor().timer(UNDER_PAUSE).await;
            }
        }));
        cx.notify();
    }

    /// 回傳是否已經找完。
    fn under_events(&mut self, id: u64, events: Vec<UnderEvent>, cx: &mut Context<Self>) -> bool {
        let mut found: Vec<Entry> = Vec::new();
        let (mut done, mut failed) = (false, None);
        let show_hidden = self.ws.show_hidden();
        let Some(results) = self.finder.results.get_mut(&id) else {
            return true;
        };
        let Some(under) = results.under.as_mut() else {
            return true;
        };
        for event in events {
            match event {
                UnderEvent::Found(batch) => found.extend(batch),
                UnderEvent::Hits(batch) => {
                    for (entry, hit) in batch {
                        if let Some(content) = under.content.as_mut() {
                            content.hits.insert(entry.location.clone(), hit);
                        }
                        found.push(entry);
                    }
                }
                UnderEvent::Skipped(skips) => {
                    if let Some(content) = under.content.as_mut() {
                        content.skips = skips;
                    }
                }
                UnderEvent::Progress(folders) => under.folders = folders,
                UnderEvent::Done {
                    folders,
                    skipped,
                    truncated,
                } => {
                    (under.folders, under.skipped, under.truncated) = (folders, skipped, truncated);
                    under.running = false;
                    done = true;
                }
                UnderEvent::Failed(error) => {
                    under.running = false;
                    failed = Some(error_text(&error));
                }
            }
        }
        if let Some(why) = failed {
            self.search_failed(id, why, cx);
            return true;
        }
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return true;
        };
        if !found.is_empty() || done {
            show_places(&mut found);
            if !under.fresh {
                under.fresh = true;
                let selected = pane.listing.selected_paths();
                let mut listing = empty_results(&pane.listing, show_hidden);
                listing.append(std::mem::take(&mut found));
                listing.refresh();
                if !selected.is_empty() {
                    listing.select_paths(&selected);
                }
                pane.listing = listing;
                results.stale = false;
            } else {
                pane.listing.append(found);
                pane.listing.refresh();
            }
            results.total = pane.listing.all_entries().len();
            results.pending = under.running && results.total == 0;
        }
        self.fill_sizes(id);
        self.sync_preview(cx);
        cx.notify();
        done
    }

    /// 停止子資料夾搜尋；找到的留著。
    pub fn stop_search(&mut self, id: u64, cx: &mut Context<Self>) {
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(results)) =
            (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
        else {
            return;
        };
        let Some(under) = results.under.as_mut().filter(|u| u.running) else {
            return;
        };
        if let Some(job) = under.remote.as_mut().and_then(|r| r.job.take()) {
            self.net.send(Command::Cancel { id: job });
        }
        under.running = false;
        under.stopped = true;
        // 這一輪還沒找到任何東西：畫面上是舊的字找到的，清掉。
        if !under.fresh {
            pane.listing = empty_results(&pane.listing, show_hidden);
            results.total = 0;
        }
        results.pending = false;
        results.stale = false;
        results.task = None;
        self.sync_preview(cx);
        cx.notify();
    }

    /// 找內容的結果裡，這個檔案符合的那一行。
    pub fn content_hit(&self, pane: u64, file: &Path) -> Option<&ContentHit> {
        let under = self.finder.results.get(&pane)?.under.as_ref()?;
        under.content.as_ref()?.hits.get(file)
    }

    /// 換篩選就重新找。
    pub fn set_filter(&mut self, change: impl FnOnce(&mut Filters), cx: &mut Context<Self>) {
        let id = self.active_id();
        let mut filters = self.finder.filters(id);
        change(&mut filters);
        if filters == self.finder.filters(id) {
            return;
        }
        self.finder.filters.insert(id, filters);
        self.run_query(id, cx);
    }

    /// 顯示隱藏檔的開關變了：子資料夾搜尋要重找（要不要進隱藏資料夾不一樣）。
    pub(crate) fn rerun_under(&mut self, cx: &mut Context<Self>) {
        let running: Vec<u64> = self
            .finder
            .results
            .iter()
            .filter(|(_, r)| r.under.is_some())
            .map(|(&id, _)| id)
            .collect();
        running.into_iter().for_each(|id| self.run_query(id, cx));
    }

    /// 舊的字查到的列已經過期，清掉；畫面改顯示錯誤與重試。
    fn search_failed(&mut self, id: u64, why: String, cx: &mut Context<Self>) {
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(results)) =
            (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
        else {
            return;
        };
        results.pending = false;
        results.stale = false;
        results.total = 0;
        results.partial = false;
        results.error = Some(why.into());
        if let Some(under) = results.under.as_mut() {
            under.running = false;
        }
        pane.listing = empty_results(&pane.listing, show_hidden);
        self.sync_preview(cx);
        cx.notify();
    }

    fn show_found(&mut self, id: u64, found: Found, cx: &mut Context<Self>) {
        let show_hidden = self.ws.show_hidden();
        let (Some(pane), Some(results)) =
            (self.ws.pane_by_id_mut(id), self.finder.results.get_mut(&id))
        else {
            return;
        };
        results.pending = false;
        results.stale = false;
        results.error = None;
        results.total = found.total;
        results.partial = found.partial;
        let mut listing = empty_results(&pane.listing, show_hidden);
        let mut entries = found.entries;
        show_places(&mut entries);
        let selected = pane.listing.selected_paths();
        listing.append(entries);
        listing.refresh();
        listing.select_paths(&selected);
        pane.listing = listing;
        self.fill_sizes(id);
        self.sync_preview(cx);
        cx.notify();
    }

    /// 「開啟所在資料夾」：走過去並選取它。
    pub fn open_containing(&mut self, item: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if fm_core::site::is_key(&item) {
            return self.open_containing_remote(&item, window, cx);
        }
        let Some(parent) = item.parent().map(Path::to_path_buf) else {
            return;
        };
        let id = self.active_id();
        self.leave_search(id, cx);
        self.go_reveal(Location::Folder(parent), Some(item.clone()), window, cx);
        self.jump = Some((id, item, false));
    }

    /// 從結果走過去之後：目標已經不在就說明，並請索引拿掉。
    pub(crate) fn check_jump(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((pane, target, itself)) = self.jump.clone().filter(|j| j.0 == id) else {
            return;
        };
        let Some(state) = self.ws.pane_by_id(pane) else {
            return;
        };
        let gone = match &state.state {
            LoadState::Failed(error) => error.kind == ErrorKind::NotFound,
            LoadState::Done if !itself => {
                path::folder(&state.location) == target.parent()
                    && target
                        .file_name()
                        .is_some_and(|name| !state.listing.all_names().any(|n| n == name))
            }
            _ => false,
        };
        self.jump = None;
        if gone {
            self.gone(&target, cx);
        }
    }

    pub(crate) fn gone(&mut self, item: &Path, cx: &mut Context<Self>) {
        if self.forget_recent(item, cx) {
            self.notice = Some(
                fm_core::t!(app_list::search::gone_from_list(
                    &fm_core::fileops::file_name(item)
                ))
                .into(),
            );
            if let Some(search) = &self.finder.backend {
                search.forget(item);
            }
            return;
        }
        if let Some(search) = &self.finder.backend {
            search.forget(item);
        }
        self.notice = Some(
            fm_core::t!(app_list::search::gone_from_results(
                &fm_core::fileops::file_name(item)
            ))
            .into(),
        );
    }

    /// 開檔時才發現不在了：也從畫面上的結果拿掉。
    pub(crate) fn drop_result(&mut self, item: &Path, cx: &mut Context<Self>) {
        self.gone(item, cx);
        let again: Vec<u64> = self.finder.results.keys().copied().collect();
        again.into_iter().for_each(|id| self.run_query(id, cx));
    }

    /// 狀態列左邊那句。
    pub fn results_text(&self, id: u64, shown: usize) -> Option<String> {
        let results = self.finder.results.get(&id)?;
        if results.error.is_some() && !results.pending {
            return Some(fm_core::t!(app_list::search::failed).into());
        }
        if let Some(under) = &results.under {
            return Some(under_text(under, results.total, shown));
        }
        if results.pending && results.total == 0 {
            return Some(fm_core::t!(app_list::search::searching).into());
        }
        let total = group_digits(results.total as u64);
        let mut text = fm_core::t!(app_list::search::found(&total));
        if results.total > shown {
            text.push_str(&fm_core::t!(app_list::search::first_listed(&group_digits(
                shown as u64
            ))));
        }
        if results.pending {
            text.push_str(fm_core::t!(app_list::search::still_searching));
        }
        Some(text)
    }

    /// 清單上方那一行：索引的狀況。
    pub(crate) fn index_note(&self) -> Option<String> {
        match &self.finder.status {
            IndexStatus::Scanning { items, usable } => {
                let can = if *usable {
                    fm_core::t!(app_list::search::usable_now)
                } else {
                    fm_core::t!(app_list::search::usable_soon)
                };
                Some(fm_core::t!(app_list::search::scanning(
                    &group_digits(*items),
                    can
                )))
            }
            IndexStatus::Failed(why) => Some(fm_core::t!(app_list::search::index_failed(
                &why.to_string()
            ))),
            IndexStatus::Off | IndexStatus::Ready { .. } => None,
        }
    }
}

fn under_text(under: &Under, total: usize, shown: usize) -> String {
    let count = group_digits(total as u64);
    let folders = group_digits(under.folders);
    let mut text = match under.running && total == 0 {
        true => fm_core::t!(app_list::search::searching).to_owned(),
        false => fm_core::t!(app_list::search::found(&count)),
    };
    if total > shown {
        text.push_str(&fm_core::t!(app_list::search::shown(&group_digits(
            shown as u64
        ))));
    }
    if under.running {
        if total > 0 {
            text.push_str(fm_core::t!(app_list::search::still_searching));
        }
        text.push_str(&fm_core::t!(app_list::search::folders_seen(&folders)));
    }
    if under.stopped {
        text.push_str(fm_core::t!(app_list::search::stopped_incomplete));
    }
    if under.truncated {
        let limit = match under.remote {
            Some(_) => REMOTE_LIMIT,
            None => UNDER_LIMIT,
        };
        text.push_str(&fm_core::t!(app_list::search::over_limit(&group_digits(
            limit as u64
        ))));
    }
    if under.skipped > 0 {
        let shown = group_digits(under.skipped);
        text.push_str(&fm_core::t!(app_list::search::unreadable_folders(
            under.skipped,
            &shown
        )));
    }
    if let Some(Contents { skips, .. }) = &under.content {
        if skips.too_large > 0 {
            text.push_str(&fm_core::t!(app_list::search::skipped_large(
                skips.too_large
            )));
        }
        if skips.cloud > 0 {
            text.push_str(&fm_core::t!(app_list::search::skipped_cloud(skips.cloud)));
        }
        if skips.unreadable > 0 {
            text.push_str(&fm_core::t!(app_list::search::skipped_unreadable(
                skips.unreadable
            )));
        }
        if skips.no_text > 0 {
            text.push_str(&fm_core::t!(app_list::search::skipped_no_text(
                skips.no_text
            )));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::DateChoice;
    use chrono::NaiveDate;
    use std::time::Duration;

    #[test]
    fn date_choices_cover_whole_local_days() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // 2026-03-04 是星期三。
        let today = day(2026, 3, 4);
        // 6：一週從星期日開始。
        let days = |choice: DateChoice| choice.days(today, 6);
        // 從星期一開始的地區。
        assert_eq!(
            DateChoice::ThisWeek.days(today, 0),
            Some((day(2026, 3, 2), None))
        );
        assert_eq!(days(DateChoice::Any), None);
        assert_eq!(days(DateChoice::Today), Some((today, None)));
        assert_eq!(
            days(DateChoice::Yesterday),
            Some((day(2026, 3, 3), Some(today)))
        );
        assert_eq!(days(DateChoice::ThisWeek), Some((day(2026, 3, 1), None)));
        assert_eq!(
            days(DateChoice::LastWeek),
            Some((day(2026, 2, 22), Some(day(2026, 3, 1))))
        );
        assert_eq!(
            days(DateChoice::LastMonth),
            Some((day(2026, 2, 1), Some(day(2026, 3, 1))))
        );
        assert_eq!(days(DateChoice::ThisYear), Some((day(2026, 1, 1), None)));
        assert_eq!(
            days(DateChoice::LastYear),
            Some((day(2025, 1, 1), Some(day(2026, 1, 1))))
        );
        let (after, before) = DateChoice::Yesterday.range(today);
        assert_eq!(
            before.unwrap().duration_since(after.unwrap()).unwrap(),
            Duration::from_secs(86_400)
        );
    }
}
