//! 快速前往（Ctrl+P）：打幾個字，從開著的分頁、釘選、最近、遠端連線、磁碟裡挑一個。
//! 功能搜尋框（Ctrl+Shift+P，見 `palette`）用同一個視窗：功能、分頁、釘選。

use std::path::PathBuf;

use fm_core::api::{Location, PlaceKind};
use fm_core::settings::SavedLocation;
use fm_core::{path, site};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::MenuCommand;
use super::menu::ArchiveItem;
use super::palette::Command;
use super::{Dialog, Main};

pub struct QuickForm {
    pub input: Entity<InputState>,
    /// 反白的那一項（[`Main::quick_key_of`]）：清單換了照樣是它。
    held: Option<String>,
    /// 打開那一刻的「最近用過」：開著的期間順序不變。
    recent: Vec<String>,
    pub scroll: UniformListScrollHandle,
    /// `Some`：這是功能搜尋框，裡面是打開時能用的功能。
    pub commands: Option<Vec<Command>>,
    _typed: Subscription,
    _mounted: Option<Task<()>>,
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
    /// 功能搜尋框裡的功能。
    Command,
}

#[derive(Clone)]
pub enum QuickTo {
    Tab(usize),
    /// 位置，和到了要選中的檔案。
    Place(Location, Option<PathBuf>),
    Site(String),
    Run(Command),
}

/// 分頁與釘選在「最近用過」裡的編號。
fn place_id(item: &QuickItem) -> String {
    format!("go:{}", item.detail)
}

#[derive(Clone)]
pub struct QuickItem {
    pub kind: QuickKind,
    pub name: String,
    pub detail: String,
    pub to: QuickTo,
    /// 清單上的地方原本是哪個位置。不同的兩列可以去同一個地方（同一個遠端資料夾裡的
    /// 兩個檔），認是哪一列靠它。
    origin: Option<Location>,
}

impl Main {
    pub fn open_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_finder_box(false, window, cx);
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_finder_box(true, window, cx);
    }

    fn open_finder_box(&mut self, palette: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        self.close_menu(window, cx);
        self.popup = None;
        self.reload_sites(cx);
        // 別的視窗可能記了新的。
        self.load_recent(cx);
        // 功能清單照按下去那一刻的焦點與選取來列。
        self.files.palette_mounted = false;
        // 選到 ISO：掛著與沒掛著的兩份清單先列好，問到答案再換。
        let iso = palette.then(|| self.selected_iso()).flatten();
        let when_mounted = iso.as_ref().map(|_| {
            self.files.palette_mounted = true;
            let commands = self.palette_commands(window, cx);
            self.files.palette_mounted = false;
            commands
        });
        let commands = palette.then(|| self.palette_commands(window, cx));
        let mounted = iso
            .and_then(|iso| self.iso_mounted(&iso))
            .zip(when_mounted)
            .map(|(reply, list)| {
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(_))) = reply.recv().await else {
                        return;
                    };
                    let _ = this.update(cx, |main, cx| {
                        main.replace_commands(list, cx);
                    });
                })
            });
        let hint = match palette {
            true => fm_core::t!(app_main::palette::hint),
            false => fm_core::t!(app_main::quick::hint),
        };
        let input = self.dialog_input(hint, "", window, cx);
        let typed = cx.subscribe(&input, |main, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(Dialog::Quick(form)) = &mut main.files.dialog
            {
                form.scroll.scroll_to_item(0, ScrollStrategy::Top);
                main.hold_row(0, cx);
                cx.notify();
            }
        });
        let form = QuickForm {
            input,
            held: None,
            recent: self.settings.recent_commands.clone(),
            scroll: UniformListScrollHandle::new(),
            commands,
            _typed: typed,
            _mounted: mounted,
        };
        self.show_dialog(Dialog::Quick(Box::new(form)), window, cx);
        self.hold_row(0, cx);
    }

    /// 一項的身分：分頁照分頁（兩個分頁可以在同一個位置），其他照它要去哪裡、做什麼。
    fn quick_key_of(&self, item: &QuickItem) -> String {
        match &item.to {
            QuickTo::Run(command) => command.id.clone(),
            QuickTo::Tab(index) => {
                let tab = self.ws.tabs().get(*index);
                format!("tab:{}", tab.map_or(0, |t| t.panes[0].id))
            }
            QuickTo::Site(id) => format!("site:{id}"),
            QuickTo::Place(..) => format!("place:{}:{:?}", item.name, item.origin),
        }
    }

    /// 反白第 `index` 項。
    fn hold_row(&mut self, index: usize, cx: &App) {
        let held = self
            .quick_items(cx)
            .get(index)
            .map(|item| self.quick_key_of(item));
        if let Some(Dialog::Quick(form)) = &mut self.files.dialog {
            form.held = held;
        }
    }

    /// 反白的是現在清單的第幾個；那一項不在了就是第一個。
    pub fn quick_picked(&self, items: &[QuickItem]) -> usize {
        let Some(Dialog::Quick(form)) = &self.files.dialog else {
            return 0;
        };
        form.held
            .as_ref()
            .and_then(|held| items.iter().position(|i| self.quick_key_of(i) == *held))
            .unwrap_or(0)
    }

    /// 清單開著時換掉功能：反白留在原本那一項，按 Enter 才不會執行到別的。
    fn replace_commands(&mut self, list: Vec<Command>, cx: &mut Context<Self>) {
        let Some(Dialog::Quick(form)) = &mut self.files.dialog else {
            return;
        };
        form.commands = Some(list);
        // 「掛載」掛著之後沒有了：換到「開啟光碟」。
        let mount = format!("{:?}", MenuCommand::Archive(ArchiveItem::Mount));
        if form.held.as_ref() == Some(&mount) {
            form.held = Some(format!("{:?}", MenuCommand::Archive(ArchiveItem::OpenDisc)));
        }
        let picked = self.quick_picked(&self.quick_items(cx));
        if let Some(Dialog::Quick(form)) = &self.files.dialog {
            form.scroll.scroll_to_item(picked, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// 打的字（不分大小寫，名稱或路徑中間符合都算）篩出來的清單。
    pub fn quick_items(&self, cx: &App) -> Vec<QuickItem> {
        let Some(Dialog::Quick(form)) = &self.files.dialog else {
            return Vec::new();
        };
        let wanted = form.input.read(cx).value().trim().to_lowercase();
        if let Some(commands) = &form.commands {
            return self.palette_items(commands, &form.recent, &wanted);
        }
        let mut items = self.places_to_go();
        items.retain(|item| {
            item.name.to_lowercase().contains(&wanted)
                || item.detail.to_lowercase().contains(&wanted)
        });
        items
    }

    /// 功能、開著的分頁、釘選；打的每個詞都要有（兩種語言的名稱都算），最近用過的在前。
    fn palette_items(
        &self,
        commands: &[Command],
        recent: &[String],
        wanted: &str,
    ) -> Vec<QuickItem> {
        let words: Vec<&str> = wanted.split_whitespace().collect();
        let matches = |text: String| {
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let mut items: Vec<(String, QuickItem)> = commands
            .iter()
            .filter(|c| matches(format!("{}\n{}", c.name, c.other)))
            .map(|command| {
                let item = QuickItem {
                    kind: QuickKind::Command,
                    name: command.name.clone(),
                    detail: String::new(),
                    to: QuickTo::Run(command.clone()),
                    origin: None,
                };
                (command.id.clone(), item)
            })
            .collect();
        items.extend(
            self.places_to_go()
                .into_iter()
                .filter(|item| matches!(item.kind, QuickKind::Tab | QuickKind::Pinned))
                .filter(|item| matches(format!("{}\n{}", item.name, item.detail)))
                .map(|item| (place_id(&item), item)),
        );
        items.sort_by_key(|(id, _)| recent.iter().position(|r| r == id).unwrap_or(usize::MAX));
        items.into_iter().map(|(_, item)| item).collect()
    }

    /// 「快速前往」列得出的全部地方。
    fn places_to_go(&self) -> Vec<QuickItem> {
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
                origin: None,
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
                origin: Some(place.location.clone()),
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
            let origin = Some(location.clone());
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
                origin,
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
            origin: None,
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
                origin: Some(place.location.clone()),
            });
        }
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
        let items = self.quick_items(cx);
        let picked = self.quick_picked(&items);
        match (keystroke.key.as_str(), keys.control) {
            ("down" | "up", false) => {
                let count = items.len();
                let next = match keystroke.key.as_str() {
                    "down" => (picked + 1).min(count.saturating_sub(1)),
                    _ => picked.saturating_sub(1),
                };
                self.hold_row(next, cx);
                if let Some(Dialog::Quick(form)) = &self.files.dialog {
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
        if matches!(item.kind, QuickKind::Tab | QuickKind::Pinned)
            && matches!(&self.files.dialog, Some(Dialog::Quick(f)) if f.commands.is_some())
        {
            self.remember_command(&place_id(&item), cx);
        }
        let palette = matches!(&self.files.dialog, Some(Dialog::Quick(f)) if f.commands.is_some());
        self.end_dialog(window, cx);
        // 排著的視窗（AI 要確認的）接著出來了：留著它，這次不執行。
        if palette && self.palette_blocked() {
            return;
        }
        match item.to {
            QuickTo::Run(command) => self.run_command(command, window, cx),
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
