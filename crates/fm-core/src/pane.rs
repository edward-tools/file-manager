//! 一欄：位置、歷史、清單、檢視與載入狀態。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::{FmError, ListEvent, Location};
use crate::history::{History, Visit};
use crate::listing::{Listing, Sort};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Details,
    Thumbnails,
    /// 欄位同詳細檢視，列比較密。
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThumbSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl ThumbSize {
    /// 縮圖邊長（邏輯像素）。
    pub fn pixels(self) -> u32 {
        match self {
            ThumbSize::Small => 64,
            ThumbSize::Medium => 112,
            ThumbSize::Large => 192,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum LoadState {
    /// 還沒列過。
    #[default]
    Idle,
    Loading,
    /// 超過 1 秒沒有回應。
    Slow,
    Done,
    Failed(FmError),
}

pub struct Pane {
    /// 整個程式裡唯一，畫面用它對應自己的狀態。
    pub id: u64,
    pub location: Location,
    navigation: u64,
    pub history: History,
    pub listing: Listing,
    pub view: ViewMode,
    pub thumb: ThumbSize,
    pub state: LoadState,
    /// 重新列出時先收在這裡，列完才換上，畫面不閃。
    pending: Option<Vec<crate::api::Entry>>,
    /// 列完後要選中的項目。
    reveal: Vec<PathBuf>,
}

/// 一次套用事件的結果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// 清單列有變，畫面要重畫。
    pub finished: bool,
    /// 剛剛選中了 `reveal` 指定的項目，畫面要捲過去。
    pub revealed: Option<usize>,
}

impl Pane {
    pub fn new(id: u64, location: Location, sort: Sort, show_hidden: bool) -> Self {
        Self {
            id,
            location,
            navigation: 0,
            history: History::default(),
            listing: Listing::new(sort, show_hidden),
            view: ViewMode::default(),
            thumb: ThumbSize::default(),
            state: LoadState::Idle,
            pending: None,
            reveal: Vec::new(),
        }
    }

    fn visit(&self) -> Visit {
        Visit {
            location: self.location.clone(),
            cursor: self.listing.cursor_entry().map(|e| e.location.clone()),
        }
    }

    /// 走到新位置；`reveal` 是列出來後要選中的項目。
    pub fn navigate(&mut self, location: Location, reveal: Option<PathBuf>) {
        if location != self.location {
            self.history.push(self.visit());
        }
        self.enter(location, reveal);
    }

    pub fn go_back(&mut self) -> bool {
        let current = self.visit();
        let Some(visit) = self.history.go_back(current) else {
            return false;
        };
        self.enter(visit.location, visit.cursor);
        true
    }

    pub fn go_forward(&mut self) -> bool {
        let current = self.visit();
        let Some(visit) = self.history.go_forward(current) else {
            return false;
        };
        self.enter(visit.location, visit.cursor);
        true
    }

    /// 換資料夾：清單與過濾一起清掉。
    fn enter(&mut self, location: Location, reveal: Option<PathBuf>) {
        self.navigation += 1;
        self.location = location;
        self.listing.reset();
        self.reveal = reveal.into_iter().collect();
        self.pending = None;
        self.state = LoadState::Idle;
    }

    /// 目前看的資料夾被改名、搬走或丟掉了：換過去，不算一次導覽。
    pub fn relocate(&mut self, location: Location) {
        self.enter(location, None);
    }

    pub fn navigation(&self) -> u64 {
        self.navigation
    }

    /// 下一次列完時選中這些項目；在那之前使用者動過選取就作罷。
    pub fn reveal_later(&mut self, paths: Vec<PathBuf>) {
        self.listing.take_touched();
        self.reveal = paths;
    }

    /// 放棄進行中的列目錄（它的工作已經被畫面丟掉了）。
    pub fn abandon_load(&mut self) {
        if self.is_loading() {
            self.pending = None;
            self.state = LoadState::Idle;
        }
    }

    /// 開始列出。`reload` 時保留目前的清單、選取直到新結果到齊。
    pub fn begin_load(&mut self, reload: bool) {
        self.yield_to_user();
        if reload && !matches!(self.state, LoadState::Idle) {
            self.pending = Some(Vec::new());
        } else {
            self.listing.reset();
            self.pending = None;
        }
        self.state = LoadState::Loading;
    }

    /// 一次套用手上所有事件，最後只排序一次。
    pub fn apply(&mut self, events: impl IntoIterator<Item = ListEvent>) -> Applied {
        let mut applied = Applied::default();
        self.yield_to_user();
        for event in events {
            match event {
                ListEvent::Batch(batch) => match &mut self.pending {
                    Some(pending) => pending.extend(batch),
                    None => self.listing.append(batch),
                },
                ListEvent::Slow => {
                    if matches!(self.state, LoadState::Loading) {
                        self.state = LoadState::Slow;
                    }
                }
                ListEvent::Done => {
                    self.commit_pending();
                    self.state = LoadState::Done;
                    applied.finished = true;
                }
                ListEvent::Failed(error) => {
                    self.commit_pending();
                    self.state = LoadState::Failed(error);
                    applied.finished = true;
                }
            }
            if applied.finished {
                break;
            }
        }
        self.listing.refresh();
        if applied.finished {
            self.listing.shrink();
        }
        // 第一次列目錄：要的都到了就先選；重新列出要等換上新清單。
        let complete = self.pending.is_none()
            && self
                .reveal
                .iter()
                .all(|path| self.listing.row_of_path(path).is_some());
        if !self.reveal.is_empty() && (applied.finished || complete) {
            applied.revealed = self.listing.select_paths(&self.reveal);
            self.reveal.clear();
        }
        applied
    }

    /// 使用者動過選取，晚到的批次就不可以再自動選中任何項目。
    fn yield_to_user(&mut self) {
        if self.listing.take_touched() {
            self.reveal.clear();
        }
    }

    fn commit_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let selection = self.listing.selection();
        let filter = self.listing.filter().to_owned();
        self.listing.reset();
        self.listing.set_filter(&filter);
        self.listing.append(pending);
        self.listing.refresh();
        self.listing.restore(&selection);
    }

    /// 清單不完整：失敗之前已經收到一部分。
    pub fn is_partial(&self) -> bool {
        matches!(self.state, LoadState::Failed(_)) && self.listing.total() > 0
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, LoadState::Loading | LoadState::Slow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{EntryKind, ErrorKind};
    use crate::listing::tests::entry;

    fn pane() -> Pane {
        Pane::new(1, Location::Folder(r"C:\t".into()), Sort::default(), false)
    }

    fn batch(names: &[&str]) -> ListEvent {
        ListEvent::Batch(names.iter().map(|n| entry(n, EntryKind::File, 1)).collect())
    }

    fn failed() -> ListEvent {
        ListEvent::Failed(FmError {
            kind: ErrorKind::Unreachable,
            message: "連不上".into(),
            code: Some(53),
        })
    }

    #[test]
    fn slow_then_failed_keeps_partial_list() {
        let mut pane = pane();
        pane.begin_load(false);
        pane.apply([ListEvent::Slow]);
        assert!(matches!(pane.state, LoadState::Slow));
        assert!(pane.apply([batch(&["a"]), failed()]).finished);
        assert!(pane.is_partial());
    }

    #[test]
    fn reload_swaps_at_the_end_and_keeps_selection_and_filter() {
        let mut pane = pane();
        pane.begin_load(false);
        pane.apply([batch(&["a1", "a2", "b"]), ListEvent::Done]);
        pane.listing.set_filter("a");
        pane.listing.click(1);
        pane.begin_load(true);
        pane.apply([batch(&["a2", "a3"])]);
        assert_eq!(pane.listing.len(), 2);
        assert_eq!(pane.listing.entry(0).unwrap().name, "a1");
        pane.apply([ListEvent::Done]);
        assert_eq!(pane.listing.entry(0).unwrap().name, "a2");
        assert!(pane.listing.is_selected(0));
        assert_eq!(pane.listing.filter(), "a");
    }

    #[test]
    fn a_late_batch_never_overrides_what_the_user_did() {
        let child = PathBuf::from(r"C:\t").join("child");
        let actions: [fn(&mut Listing); 5] = [
            |l| l.click(0),
            |l| l.toggle(0),
            |l| {
                l.move_cursor(1, false);
            },
            Listing::select_all,
            Listing::clear_selection,
        ];
        for act in actions {
            let mut pane = pane();
            pane.navigate(Location::Folder(r"C:\t".into()), Some(child.clone()));
            pane.begin_load(false);
            pane.apply([batch(&["a", "b"])]);
            act(&mut pane.listing);
            let selected = pane.listing.selected_paths();
            let applied = pane.apply([batch(&["child"]), ListEvent::Done]);
            assert_eq!(applied.revealed, None);
            assert_eq!(pane.listing.selected_paths(), selected);
        }
    }

    #[test]
    fn clicks_in_the_child_do_not_cancel_selecting_it_on_the_way_up() {
        let child = PathBuf::from(r"C:\t").join("child");
        let mut pane = pane();
        pane.navigate(Location::Folder(child.clone()), None);
        pane.begin_load(false);
        pane.apply([batch(&["x"]), ListEvent::Done]);
        pane.listing.click(0);
        pane.navigate(Location::Folder(r"C:\t".into()), Some(child.clone()));
        pane.begin_load(false);
        let applied = pane.apply([batch(&["a", "child"]), ListEvent::Done]);
        assert!(applied.revealed.is_some());
        assert_eq!(pane.listing.selected_paths(), [child]);
    }

    #[test]
    fn home_and_end_work_without_a_cursor() {
        let mut pane = pane();
        pane.begin_load(false);
        pane.apply([batch(&["a", "b", "c"]), ListEvent::Done]);
        pane.listing.clear_selection();
        assert_eq!(pane.listing.move_cursor(isize::MIN, false), Some(0));
        pane.listing.clear_selection();
        assert_eq!(pane.listing.move_cursor(isize::MAX, false), Some(2));
    }

    #[test]
    fn navigating_clears_filter_and_back_reselects() {
        let mut pane = pane();
        pane.begin_load(false);
        pane.apply([batch(&["a", "b"]), ListEvent::Done]);
        pane.listing.set_filter("b");
        pane.listing.click(0);
        pane.navigate(Location::Folder(r"C:\t\x".into()), None);
        assert_eq!(pane.listing.filter(), "");
        assert!(pane.go_back());
        pane.begin_load(false);
        let applied = pane.apply([batch(&["a", "b"]), ListEvent::Done]);
        assert_eq!(applied.revealed, Some(1));
        assert!(pane.listing.is_selected(1));
    }
}
