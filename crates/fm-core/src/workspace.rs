//! 分頁與雙欄。

use crate::api::Location;
use crate::group::DateCuts;
use crate::listing::Sort;
use crate::pane::{LoadState, Pane, ViewMode};
use crate::settings::{SavedPane, SavedTab, Settings};

pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;

/// 剛關掉的分頁記這麼多個（只在這次開著的期間）。
pub const CLOSED_LIMIT: usize = 20;

pub struct Tab {
    pub panes: [Pane; 2],
    pub dual: bool,
    pub active: usize,
    /// 雙欄同步瀏覽；不存檔，開程式一律是關的。
    pub sync: bool,
}

impl Tab {
    pub fn pane(&self) -> &Pane {
        &self.panes[self.active]
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.active]
    }

    /// 畫面上看得到的欄。
    pub fn visible(&self) -> &[Pane] {
        if self.dual {
            &self.panes
        } else {
            std::slice::from_ref(&self.panes[self.active])
        }
    }

    /// 開雙欄時，還沒用過的那一欄從目前的位置開始。
    pub fn toggle_dual(&mut self) {
        self.dual = !self.dual;
        let location = self.pane().location.clone();
        let other = &mut self.panes[1 - self.active];
        if self.dual && other.location == Location::ThisPc && matches!(other.state, LoadState::Idle)
        {
            other.location = location;
            other.unsettle();
        }
    }
}

pub struct Workspace {
    tabs: Vec<Tab>,
    /// 剛關掉的分頁：（原本排第幾, 內容）；最後關的在最後面。
    closed: Vec<(usize, SavedTab)>,
    active: usize,
    next_id: u64,
    show_hidden: bool,
}

impl Workspace {
    /// 依上次存的分頁開啟；沒有就開一個「本機」。
    pub fn new(saved: &[SavedTab], active: usize, show_hidden: bool) -> Self {
        let mut workspace = Self {
            tabs: Vec::new(),
            closed: Vec::new(),
            active: 0,
            next_id: 1,
            show_hidden,
        };
        for tab in saved {
            let tab = workspace.restore_tab(tab);
            workspace.tabs.push(tab);
        }
        if workspace.tabs.is_empty() {
            let tab = workspace.fresh_tab(Location::ThisPc);
            workspace.tabs.push(tab);
        }
        workspace.active = active.min(workspace.tabs.len() - 1);
        workspace
    }

    fn restore_tab(&mut self, saved: &SavedTab) -> Tab {
        Tab {
            panes: [
                self.restore_pane(&saved.panes[LEFT]),
                self.restore_pane(&saved.panes[RIGHT]),
            ],
            dual: saved.dual,
            sync: false,
            active: saved.active.min(RIGHT),
        }
    }

    fn restore_pane(&mut self, saved: &SavedPane) -> Pane {
        let mut pane = self.make_pane((&saved.location).into(), saved.sort);
        let prefs = saved.prefs();
        pane.view = prefs.view;
        pane.thumb = prefs.thumb;
        pane.columns = prefs.columns;
        pane.listing.set_group(prefs.group);
        pane.restored();
        pane
    }

    fn make_pane(&mut self, location: Location, sort: Sort) -> Pane {
        let id = self.next_id;
        self.next_id += 1;
        Pane::new(id, location, sort, self.show_hidden)
    }

    fn fresh_tab(&mut self, location: Location) -> Tab {
        Tab {
            panes: [
                self.make_pane(location.clone(), Sort::default()),
                self.make_pane(location, Sort::default()),
            ],
            dual: false,
            sync: false,
            active: LEFT,
        }
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn pane(&self) -> &Pane {
        self.tab().pane()
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        self.tab_mut().pane_mut()
    }

    pub fn pane_by_id(&self, id: u64) -> Option<&Pane> {
        self.tabs.iter().flat_map(|t| &t.panes).find(|p| p.id == id)
    }

    pub fn pane_by_id_mut(&mut self, id: u64) -> Option<&mut Pane> {
        self.tabs
            .iter_mut()
            .flat_map(|t| &mut t.panes)
            .find(|p| p.id == id)
    }

    /// 剛建立的欄（新分頁、另開的雙欄、上次的分頁）套用顯示方式。
    pub fn settle(&mut self, settings: &Settings, cuts: DateCuts) {
        for pane in self.tabs.iter_mut().flat_map(|t| &mut t.panes) {
            pane.settle(settings, cuts);
        }
    }

    /// 在最後面開新分頁；顯示方式由 [`Workspace::settle`] 照資料夾決定。
    pub fn open_tab(&mut self, location: Location, switch: bool) {
        let tab = self.fresh_tab(location);
        self.tabs.push(tab);
        if switch {
            self.active = self.tabs.len() - 1;
        }
    }

    /// 關掉分頁，回傳它兩欄的編號。最後一個分頁關掉後換成「本機」。
    pub fn close_tab(&mut self, index: usize) -> Vec<u64> {
        if index >= self.tabs.len() {
            return Vec::new();
        }
        let closed = self.tabs.remove(index);
        self.closed.push((index, saved_tab(&closed)));
        if self.closed.len() > CLOSED_LIMIT {
            self.closed.remove(0);
        }
        if self.tabs.is_empty() {
            let tab = self.fresh_tab(Location::ThisPc);
            self.tabs.push(tab);
        }
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        closed.panes.iter().map(|p| p.id).collect()
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// 把最後關掉的分頁放回原本的位置並切過去；回傳它兩欄的位置。
    pub fn reopen_tab(&mut self) -> Option<[Location; 2]> {
        let (index, saved) = self.closed.pop()?;
        let tab = self.restore_tab(&saved);
        let at = index.min(self.tabs.len());
        let places = [LEFT, RIGHT].map(|side| tab.panes[side].location.clone());
        self.tabs.insert(at, tab);
        self.active = at;
        Some(places)
    }

    /// 拖分頁改順序。作用中的分頁跟著它走。
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active = self.tabs[self.active].panes[LEFT].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let found = self.tabs.iter().position(|t| t.panes[LEFT].id == active);
        self.active = found.unwrap_or(0);
    }

    /// 在右邊開一個一樣的分頁（位置、檢視、排序、雙欄）並切過去。
    pub fn duplicate_tab(&mut self, index: usize) {
        let Some(source) = self.tabs.get(index) else {
            return;
        };
        let (dual, active) = (source.dual, source.active);
        let kept = [LEFT, RIGHT].map(|side| {
            let pane = &source.panes[side];
            (pane.location.clone(), pane.prefs())
        });
        let panes = kept.map(|(location, prefs)| {
            let mut pane = self.make_pane(location, prefs.sort);
            pane.set_prefs(prefs);
            pane.copied();
            pane
        });
        self.tabs.insert(
            index + 1,
            Tab {
                panes,
                dual,
                sync: false,
                active,
            },
        );
        self.active = index + 1;
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    /// Ctrl+Tab（+1）與 Ctrl+Shift+Tab（-1）。
    pub fn cycle(&mut self, step: isize) {
        let count = self.tabs.len() as isize;
        self.active = (self.active as isize + step).rem_euclid(count) as usize;
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
        for pane in self.tabs.iter_mut().flat_map(|t| &mut t.panes) {
            pane.listing.set_show_hidden(show);
        }
    }

    pub fn saved_tabs(&self) -> Vec<SavedTab> {
        self.tabs.iter().map(saved_tab).collect()
    }
}

fn saved_tab(tab: &Tab) -> SavedTab {
    let save = |pane: &Pane| SavedPane {
        location: (&pane.location).into(),
        sort: pane.listing.sort(),
        view: match pane.view {
            ViewMode::List => ViewMode::Details,
            view => view,
        },
        thumb: pane.thumb,
        list: pane.view == ViewMode::List,
        group: pane.listing.group_by(),
        columns: pane.columns,
    };
    SavedTab {
        panes: [save(&tab.panes[LEFT]), save(&tab.panes[RIGHT])],
        dual: tab.dual,
        active: tab.active,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_last_tab_opens_this_pc() {
        let mut ws = Workspace::new(&[], 0, false);
        ws.pane_mut()
            .navigate(Location::Folder(r"D:\a".into()), None);
        let closed = ws.close_tab(0);
        assert_eq!(closed.len(), 2);
        assert_eq!(ws.tabs().len(), 1);
        assert_eq!(ws.pane().location, Location::ThisPc);
    }

    #[test]
    fn tabs_keep_their_own_panes_and_cycle() {
        let mut ws = Workspace::new(&[], 0, false);
        ws.tab_mut().toggle_dual();
        ws.open_tab(Location::Folder(r"D:\b".into()), true);
        assert!(!ws.tab().dual);
        ws.cycle(1);
        assert!(ws.tab().dual);
        ws.cycle(-1);
        assert_eq!(ws.active_index(), 1);
        ws.close_tab(0);
        assert_eq!(ws.active_index(), 0);
        assert_eq!(ws.pane().location, Location::Folder(r"D:\b".into()));
    }

    #[test]
    fn closed_tabs_come_back_in_place_up_to_the_limit() {
        let mut ws = Workspace::new(&[], 0, false);
        for name in ["a", "b", "c"] {
            ws.open_tab(Location::Folder(name.into()), true);
        }
        ws.close_tab(2);
        ws.close_tab(1);
        assert!(ws.can_reopen());
        ws.reopen_tab();
        ws.reopen_tab();
        let names: Vec<Location> = ws
            .tabs()
            .iter()
            .map(|t| t.pane().location.clone())
            .collect();
        assert_eq!(names[1], Location::Folder("a".into()));
        assert_eq!(names[2], Location::Folder("b".into()));
        assert_eq!(ws.active_index(), 2);
        assert!(ws.reopen_tab().is_none());

        for _ in 0..CLOSED_LIMIT + 5 {
            ws.open_tab(Location::ThisPc, true);
            ws.close_tab(ws.active_index());
        }
        let mut back = 0;
        while ws.reopen_tab().is_some() {
            back += 1;
        }
        assert_eq!(back, CLOSED_LIMIT);
    }

    #[test]
    fn saved_tabs_round_trip() {
        let mut ws = Workspace::new(&[], 0, false);
        ws.tab_mut().toggle_dual();
        ws.tab_mut().active = RIGHT;
        ws.pane_mut().navigate(Location::Server("nas".into()), None);
        let again = Workspace::new(&ws.saved_tabs(), 0, false);
        assert!(again.tab().dual);
        assert_eq!(again.tab().active, RIGHT);
        assert_eq!(again.pane().location, Location::Server("nas".into()));
    }
}
