//! 快速前往（Ctrl+P）：打幾個字，從開著的分頁、釘選、最近、遠端連線、磁碟裡挑一個。

use std::path::PathBuf;

use fm_core::api::{Location, PlaceKind};
use fm_core::settings::SavedLocation;
use fm_core::{path, site};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::{Dialog, Main};

pub struct QuickForm {
    pub input: Entity<InputState>,
    /// 目前標示的是篩出來的第幾個。
    pub picked: usize,
    pub scroll: UniformListScrollHandle,
    _typed: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickKind {
    Tab,
    Pinned,
    /// 側欄「常用位置」。
    Known,
    Recent,
    Remote,
    /// 網路磁碟與 NAS，跟側欄叫同一個名字。
    Network,
    Drive,
}

#[derive(Clone)]
pub enum QuickTo {
    Tab(usize),
    /// 位置，和到了要選中的檔案。
    Place(Location, Option<PathBuf>),
    Site(String),
}

#[derive(Clone)]
pub struct QuickItem {
    pub kind: QuickKind,
    pub name: String,
    pub detail: String,
    pub to: QuickTo,
}

impl Main {
    pub fn open_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        self.close_menu(window, cx);
        self.popup = None;
        self.reload_sites(cx);
        // 別的視窗可能記了新的。
        self.load_recent(cx);
        let input = self.dialog_input(fm_core::t!(app_main::quick::hint), "", window, cx);
        let typed = cx.subscribe(&input, |main, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(Dialog::Quick(form)) = &mut main.files.dialog
            {
                form.picked = 0;
                form.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        let form = QuickForm {
            input,
            picked: 0,
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        };
        self.show_dialog(Dialog::Quick(Box::new(form)), window, cx);
    }

    /// 打的字（不分大小寫，名稱或路徑中間符合都算）篩出來的清單。
    pub fn quick_items(&self, cx: &App) -> Vec<QuickItem> {
        let Some(Dialog::Quick(form)) = &self.files.dialog else {
            return Vec::new();
        };
        let wanted = form.input.read(cx).value().trim().to_lowercase();
        let mut items = Vec::new();
        let mut seen: Vec<Location> = Vec::new();
        for (index, tab) in self.ws.tabs().iter().enumerate() {
            if index == self.ws.active_index() {
                continue;
            }
            let location = &tab.pane().location;
            seen.push(location.clone());
            items.push(QuickItem {
                kind: QuickKind::Tab,
                name: self.title_of(location),
                detail: self.header_of(location),
                to: QuickTo::Tab(index),
            });
        }
        let pinned = self
            .settings
            .pins
            .iter()
            .map(|at| (QuickKind::Pinned, at, false));
        let recent = self
            .recent
            .list
            .items
            .iter()
            .map(|item| (QuickKind::Recent, &item.at, item.file));
        // 側欄「常用位置」排在釘選後面、最近前面。
        let pinned: Vec<_> = pinned.collect();
        let known: Vec<QuickItem> = self
            .places
            .iter()
            .filter(|place| place.kind == PlaceKind::Known)
            .filter(|place| {
                !seen.contains(&place.location)
                    && !pinned
                        .iter()
                        .any(|(_, at, _)| Location::from(*at) == place.location)
            })
            .map(|place| QuickItem {
                kind: QuickKind::Known,
                name: place.display.to_string(),
                detail: path::folder(&place.location)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                to: QuickTo::Place(place.location.clone(), None),
            })
            .collect();
        let mut known = Some(known);
        for (kind, at, file) in pinned.into_iter().chain(recent) {
            let location = Location::from(at);
            if kind == QuickKind::Recent
                && let Some(known) = known.take()
            {
                seen.extend(known.iter().filter_map(|item| match &item.to {
                    QuickTo::Place(location, _) => Some(location.clone()),
                    _ => None,
                }));
                items.extend(known);
            }
            if location == Location::Recent || seen.contains(&location) {
                continue;
            }
            if let SavedLocation::Remote { site, .. } = at
                && self.site(site).is_none()
            {
                continue;
            }
            seen.push(location.clone());
            let (name, detail) = (self.title_of(&location), self.header_of(&location));
            // 檔案：到它所在的資料夾並選中。
            let to = match (file, &location) {
                (true, Location::Folder(found)) => match found.parent() {
                    Some(parent) => {
                        QuickTo::Place(Location::Folder(parent.into()), Some(found.clone()))
                    }
                    None => QuickTo::Place(location, None),
                },
                (
                    true,
                    Location::Site {
                        id,
                        path: Some(found),
                    },
                ) => QuickTo::Place(site::location(id, found.parent()), None),
                _ => QuickTo::Place(location, None),
            };
            items.push(QuickItem {
                kind,
                name,
                detail,
                to,
            });
        }
        if let Some(known) = known.take() {
            seen.extend(known.iter().filter_map(|item| match &item.to {
                QuickTo::Place(location, _) => Some(location.clone()),
                _ => None,
            }));
            items.extend(known);
        }
        items.extend(self.settings.sites.iter().map(|found| QuickItem {
            kind: QuickKind::Remote,
            name: found.name.clone(),
            detail: found.host.clone(),
            to: QuickTo::Site(found.id.clone()),
        }));
        for place in &self.places {
            if place.kind == PlaceKind::Known || seen.contains(&place.location) {
                continue;
            }
            let kind = match place.kind {
                PlaceKind::Network => QuickKind::Network,
                _ => QuickKind::Drive,
            };
            items.push(QuickItem {
                kind,
                name: place.display.to_string(),
                detail: path::folder(&place.location)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                to: QuickTo::Place(place.location.clone(), None),
            });
        }
        items.retain(|item| {
            item.name.to_lowercase().contains(&wanted)
                || item.detail.to_lowercase().contains(&wanted)
        });
        items
    }

    /// 上下、Enter、Ctrl+Enter；其餘照打字框。回傳這個鍵是不是吃掉了。
    pub(super) fn quick_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Dialog::Quick(form)) = &self.files.dialog else {
            return false;
        };
        let keys = keystroke.modifiers;
        // 組字中的鍵是輸入法的。
        if form.input.read(cx).is_composing() || keys.alt || keys.shift || keys.platform {
            return false;
        }
        let picked = form.picked;
        match (keystroke.key.as_str(), keys.control) {
            ("down" | "up", false) => {
                let count = self.quick_items(cx).len();
                let next = match keystroke.key.as_str() {
                    "down" => (picked + 1).min(count.saturating_sub(1)),
                    _ => picked.saturating_sub(1),
                };
                if let Some(Dialog::Quick(form)) = &mut self.files.dialog {
                    form.picked = next;
                    form.scroll.scroll_to_item(next, ScrollStrategy::Center);
                }
                cx.notify();
                true
            }
            ("enter", new_tab) => {
                self.quick_go(picked, new_tab, window, cx);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn quick_go(
        &mut self,
        index: usize,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.quick_items(cx).into_iter().nth(index) else {
            return;
        };
        self.end_dialog(window, cx);
        match item.to {
            QuickTo::Tab(index) if new_tab => {
                if let Some(tab) = self.ws.tabs().get(index) {
                    let location = tab.pane().location.clone();
                    self.open_in_new_tab(location, cx);
                }
            }
            QuickTo::Tab(index) => self.select_tab(index, window, cx),
            QuickTo::Place(location, _) if new_tab => self.open_in_new_tab(location, cx),
            QuickTo::Place(location, reveal) => {
                self.go_reveal(location, reveal, window, cx);
                self.focus_pane(window, cx);
            }
            QuickTo::Site(id) if new_tab => self.open_site_in_tab(&id, cx),
            QuickTo::Site(id) => self.open_site(&id, window, cx),
        }
    }
}
