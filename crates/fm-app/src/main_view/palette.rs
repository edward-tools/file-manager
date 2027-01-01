//! 功能搜尋框（Ctrl+Shift+P）：打字找功能、釘選的資料夾、開著的分頁。
//!
//! 功能清單不另外寫一份：右鍵選單（選取的項目、空白處、分頁、「說明」）現在列得出、
//! 按得下去的就是清單；執行時照樣打開那個選單再按那一項（[`Main::run_menu`]），
//! 該問的照問。只有工具列與鍵盤才有的幾個另外列。

use std::path::PathBuf;

use fm_core::api::{EntryKind, Location};
use fm_core::i18n::{self, Lang};
use fm_core::pane::{ThumbSize, ViewMode};
use fm_core::path;
use gpui_kit::*;

use super::menu::ArchiveItem;
use super::menu::{MenuRow, SubMenu};
use super::search::SearchScope;
use super::{Main, Menu, MenuCommand, Side};
use crate::keys;

/// 「最近用過」記幾個。
const RECENT: usize = 10;

/// 那個功能在哪一個選單上。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Selection,
    Blank,
    Tab,
    Help,
    /// 詳細檢視標題列的右鍵（勾欄位）。
    Columns,
}

#[derive(Clone)]
pub enum Run {
    Menu(Where, MenuCommand),
    /// 跟按快速鍵一樣。
    Key(fn() -> Box<dyn Action>),
    Pin,
    Downloads,
    Ai,
    Undo,
    Sync,
    View(ViewMode),
    Thumb(ThumbSize),
    /// 搜尋範圍（子資料夾、檔案內容）。
    Scope(SearchScope),
}

#[derive(Clone)]
pub struct Command {
    /// 記「最近用過」用：換語言、重開程式都一樣。
    pub id: String,
    pub name: String,
    /// 另一種語言的名稱（打它也找得到）。
    pub other: String,
    pub keys: &'static str,
    pub run: Run,
}

impl Main {
    /// 現在能用的功能。打開搜尋框時列一次。
    pub(crate) fn palette_commands(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Command> {
        let mut commands = self.commands_now(window, cx);
        // 另一種語言的同一份清單，照編號對上。
        let other = match i18n::lang() {
            Lang::Zh => Lang::En,
            Lang::En => Lang::Zh,
        };
        let pinned = i18n::pin(other);
        let translated = self.commands_now(window, cx);
        let language_there = fm_core::t!(app_settings::language);
        drop(pinned);
        for command in &mut commands {
            if let Some(found) = translated.iter().find(|c| c.id == command.id) {
                command.other.clone_from(&found.name);
            }
            // 名稱是「設定」，換語言也在裡面：打「語言」要找得到。
            if command.id == "Settings" {
                let here = fm_core::t!(app_settings::language);
                command.other = format!("{}\n{here}\n{language_there}", command.other);
            }
        }
        commands
    }

    fn commands_now(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Command> {
        let mut commands = Vec::new();
        for place in [
            Where::Selection,
            Where::Blank,
            Where::Tab,
            Where::Help,
            Where::Columns,
        ] {
            if !self.palette_menu(place, window, cx) {
                continue;
            }
            if let Some(menu) = self.files.menu.take() {
                self.menu_commands(place, &menu, &mut commands);
            }
        }
        self.bar_commands(&mut commands);
        commands
    }

    /// 打開那個選單（跟按右鍵同一條路）。`false`：現在沒有這個選單。
    fn palette_menu(&mut self, place: Where, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.files.menu = None;
        let at = Point::default();
        match place {
            Where::Selection => {
                let listing = &self.ws.pane().listing;
                let chosen = listing
                    .cursor_entry()
                    .filter(|e| listing.selected_entries().any(|s| s.location == e.location))
                    .or_else(|| listing.selected_entries().next())
                    .map(|e| (e.location.clone(), e.kind));
                if chosen.is_none() {
                    return false;
                }
                self.open_menu(at, chosen, window, cx);
                // 掛載狀態是另外問的（見 `palette_iso`）。
                let mounted = self.files.palette_mounted;
                if let Some(menu) = &mut self.files.menu {
                    menu.mounted = mounted;
                }
            }
            Where::Blank => self.open_blank_menu(at, window, cx),
            Where::Tab => self.open_side_menu(at, Side::Tab(self.ws.active_index()), window, cx),
            Where::Help => self.open_side_menu(at, Side::Help, window, cx),
            // 只有詳細檢視有標題列；搜尋結果的不能改。
            Where::Columns => {
                let pane = self.ws.pane();
                if pane.view != ViewMode::Details || self.finder.results.contains_key(&pane.id) {
                    return false;
                }
                self.open_side_menu(at, Side::Columns, window, cx);
            }
        }
        self.files.menu.is_some()
    }

    /// 選到的是一個 ISO：回它的路徑（跟右鍵選單問掛載狀態的條件一樣）。不動焦點。
    pub(crate) fn selected_iso(&self) -> Option<PathBuf> {
        let pane = self.ws.pane();
        if !self.archive_menu || self.showing_results(pane.id) {
            return None;
        }
        let mut chosen = pane.listing.selected_entries();
        match (chosen.next(), chosen.next()) {
            (Some(one), None)
                if one.kind == EntryKind::File
                    && one.remote.is_none()
                    && super::menu::is_iso(&one.location) =>
            {
                Some(one.location.clone())
            }
            _ => None,
        }
    }

    fn menu_commands(&self, place: Where, menu: &Menu, commands: &mut Vec<Command>) {
        let add = |prefix: &str, row: &MenuRow, commands: &mut Vec<Command>| {
            let Some(command) = row.command.filter(|_| row.enabled) else {
                return;
            };
            // 選取的項目與空白處都有的（貼上、新增資料夾……）列一次就好。
            let id = format!("{command:?}");
            if commands.iter().any(|c| c.id == id) {
                return;
            }
            let prefix = match place {
                Where::Columns => fm_core::t!(app_view::columns::menu),
                _ => prefix,
            };
            let name = match prefix {
                "" => row.label.to_string(),
                _ => fm_core::t!(app_main::palette::under(prefix, &row.label)),
            };
            commands.push(Command {
                id,
                name,
                other: String::new(),
                keys: row.keys,
                run: Run::Menu(place, command),
            });
        };
        for row in self.menu_groups(menu).iter().flatten() {
            match row.sub {
                // 「傳送到」與其他程式的項目要另外向 Windows 要，不列。
                Some(SubMenu::SendTo | SubMenu::Others | SubMenu::Nested(_)) => {}
                Some(sub) => {
                    // 「工具」只是收納，不加在名稱前面。
                    let prefix = match sub {
                        SubMenu::Tools => "",
                        _ => &row.label,
                    };
                    for inner in self.submenu_groups(menu, sub).iter().flatten() {
                        add(prefix, inner, commands);
                    }
                }
                None => add("", row, commands),
            }
        }
    }

    /// 工具列、整個視窗的快速鍵才有的功能；能不能用照那顆按鈕。
    fn bar_commands(&self, commands: &mut Vec<Command>) {
        let pane = self.ws.pane();
        let real = !matches!(
            pane.location,
            Location::ThisPc | Location::Recent | Location::RecycleBin
        );
        let pin = match self.settings.is_pinned(&pane.location) {
            true => fm_core::t!(app_list::chrome::unpin_current),
            false => fm_core::t!(app_list::chrome::pin_current),
        };
        let mut add = |usable: bool, id: &str, name: &str, keys: &'static str, run: Run| {
            if usable {
                commands.push(Command {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    other: String::new(),
                    keys,
                    run,
                });
            }
        };
        add(
            pane.history.can_go_back(),
            "back",
            fm_core::t!(app_main::palette::back),
            "Alt+←",
            Run::Key(|| Box::new(keys::GoBack)),
        );
        add(
            pane.history.can_go_forward(),
            "forward",
            fm_core::t!(app_main::palette::forward),
            "Alt+→",
            Run::Key(|| Box::new(keys::GoForward)),
        );
        add(
            real,
            "up",
            fm_core::t!(app_main::palette::up),
            "Alt+↑",
            Run::Key(|| Box::new(keys::GoUp)),
        );
        add(
            true,
            "refresh",
            fm_core::t!(app_main::palette::refresh),
            "F5",
            Run::Key(|| Box::new(keys::Refresh)),
        );
        add(
            true,
            "new-tab",
            fm_core::t!(app_main::palette::new_tab),
            "Ctrl+T",
            Run::Key(|| Box::new(keys::NewTab)),
        );
        add(
            true,
            "dual",
            fm_core::t!(app_main::palette::dual),
            "F9",
            Run::Key(|| Box::new(keys::ToggleDual)),
        );
        add(
            true,
            "preview",
            fm_core::t!(app_main::palette::preview),
            "Space",
            Run::Key(|| Box::new(keys::TogglePreview)),
        );
        add(
            true,
            "hidden",
            fm_core::t!(app_main::palette::hidden),
            "Ctrl+H",
            Run::Key(|| Box::new(keys::ToggleHidden)),
        );
        add(
            true,
            "address",
            fm_core::t!(app_main::palette::address),
            "Ctrl+L",
            Run::Key(|| Box::new(keys::EditAddress)),
        );
        add(
            true,
            "filter",
            fm_core::t!(app_main::palette::filter),
            "Ctrl+F",
            Run::Key(|| Box::new(keys::FocusFilter)),
        );
        add(
            self.can_search(),
            "search",
            fm_core::t!(app_main::palette::search),
            "Ctrl+Shift+F",
            Run::Key(|| Box::new(keys::FocusSearch)),
        );
        add(
            !pane.listing.all_entries().is_empty(),
            "select-all",
            fm_core::t!(app_main::palette::select_all),
            "Ctrl+A",
            Run::Key(|| Box::new(keys::SelectAll)),
        );
        add(
            self.can_change_files() && self.next_undo().is_some(),
            "undo",
            fm_core::t!(app_main::palette::undo),
            "Ctrl+Z",
            Run::Undo,
        );
        add(real, "pin", pin, "", Run::Pin);
        add(
            self.ws.tab().dual,
            "sync",
            fm_core::t!(app_view::sync::button),
            "",
            Run::Sync,
        );
        for (usable, id, prefix, name, keys, run) in self.more_commands() {
            add(
                usable,
                id,
                &fm_core::t!(app_main::palette::under(prefix, name)),
                keys,
                run,
            );
        }
        let window_here = matches!(&pane.location, Location::ThisPc | Location::Folder(_))
            && !matches!(&pane.location, Location::Folder(at) if fm_core::site::is_key(at));
        add(
            window_here,
            "new-window",
            fm_core::t!(app_main::palette::new_window),
            "Ctrl+N",
            Run::Key(|| Box::new(keys::OpenNewWindow)),
        );
        add(
            true,
            "quick-go",
            fm_core::t!(app_main::palette::quick_go),
            "Ctrl+P",
            Run::Key(|| Box::new(keys::QuickGo)),
        );
        let tabs = self.ws.tabs().len() > 1;
        add(
            tabs,
            "next-tab",
            fm_core::t!(app_main::palette::next_tab),
            "Ctrl+Tab",
            Run::Key(|| Box::new(keys::NextTab)),
        );
        add(
            tabs,
            "previous-tab",
            fm_core::t!(app_main::palette::previous_tab),
            "Ctrl+Shift+Tab",
            Run::Key(|| Box::new(keys::PreviousTab)),
        );
        add(
            self.can_download(),
            "downloads",
            fm_core::t!(app_list::chrome::downloads),
            "",
            Run::Downloads,
        );
        add(
            self.can_connect_ai(),
            "ai",
            fm_core::t!(app_list::chrome::ai),
            "",
            Run::Ai,
        );
    }

    /// 狀態列與工具列的切換：（能用、編號、前面那個詞、名稱、快速鍵、動作）。
    fn more_commands(
        &self,
    ) -> Vec<(
        bool,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Run,
    )> {
        let pane = self.ws.pane();
        let view = fm_core::t!(app_main::palette::view);
        let size = fm_core::t!(app_main::palette::thumb_size);
        let search = fm_core::t!(app_main::palette::search_in);
        let thumbs = pane.view == ViewMode::Thumbnails;
        // 「本機」、遠端沒有子資料夾可以搜（跟工具列那兩顆一樣）。
        let folder = self.active_remote().is_none() && path::folder(&pane.location).is_some();
        let views = [
            (
                "view-details",
                fm_core::t!(app_list::chrome::view_details),
                ViewMode::Details,
            ),
            (
                "view-compact",
                fm_core::t!(app_list::chrome::view_compact),
                ViewMode::Compact,
            ),
            (
                "view-list",
                fm_core::t!(app_list::chrome::view_list),
                ViewMode::List,
            ),
            (
                "view-thumbs",
                fm_core::t!(app_list::chrome::view_thumbs),
                ViewMode::Thumbnails,
            ),
        ]
        .map(|(id, name, to)| (true, id, view, name, "", Run::View(to)));
        let sizes = [
            (
                "thumb-small",
                fm_core::t!(app_list::chrome::thumb_small),
                ThumbSize::Small,
            ),
            (
                "thumb-medium",
                fm_core::t!(app_list::chrome::thumb_medium),
                ThumbSize::Medium,
            ),
            (
                "thumb-large",
                fm_core::t!(app_list::chrome::thumb_large),
                ThumbSize::Large,
            ),
        ]
        .map(|(id, name, to)| (thumbs, id, size, name, "", Run::Thumb(to)));
        let scopes = [
            (
                "scope-under",
                fm_core::t!(app_list::chrome::scope_under_short),
                SearchScope::Under,
            ),
            (
                "scope-content",
                fm_core::t!(app_list::chrome::scope_content_short),
                SearchScope::Content,
            ),
        ]
        .map(|(id, name, to)| (folder, id, search, name, "", Run::Scope(to)));
        views.into_iter().chain(sizes).chain(scopes).collect()
    }

    /// 執行清單上的一個功能。
    pub(crate) fn run_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_command(&command.id, cx);
        self.focus_pane(window, cx);
        match command.run {
            Run::Menu(place, command) => self.run_from_menu(place, command, window, cx),
            Run::Key(action) => window.dispatch_action(action(), cx),
            Run::Pin => self.toggle_pin(cx),
            Run::Downloads => self.download_button(cx),
            Run::Ai => self.show_ai_settings(window, cx),
            Run::Undo => self.undo_last(window, cx),
            Run::Sync => self.toggle_sync(cx),
            Run::View(view) => self.set_view(view, cx),
            Run::Thumb(size) => self.set_thumb_size(size, cx),
            Run::Scope(scope) => {
                self.set_scope(scope, window, cx);
                self.focus_filter_box(window, cx);
            }
        }
    }

    /// 有對話框開著、或 AI 的視窗馬上要跳出來：功能搜尋框這一次不執行。
    pub(crate) fn palette_blocked(&self) -> bool {
        self.files.dialog.is_some() || self.ai_window_held()
    }

    fn run_from_menu(
        &mut self,
        place: Where,
        command: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 只有這三個要先知道掛載狀態；其他的馬上做。
        let disc = matches!(
            command,
            MenuCommand::Archive(ArchiveItem::Mount | ArchiveItem::OpenDisc | ArchiveItem::Eject)
        );
        let iso = match place {
            Where::Selection if disc => self.selected_iso(),
            _ => None,
        };
        let Some((iso, reply)) =
            iso.and_then(|iso| self.iso_mounted(&iso).map(|reply| (iso, reply)))
        else {
            return self.run_rebuilt(place, command, window, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            // 問不到就當沒掛著。
            let mounted = matches!(reply.recv().await, Ok(Ok(Some(_))));
            let _ = this.update_in(cx, |main, window, cx| {
                // 是對按下去那時的那個檔做的：選取換了就不做。
                if main.palette_blocked() || main.selected_iso().as_ref() != Some(&iso) {
                    return;
                }
                // 清單列出之後狀態變了：照新的做。
                let command = match command {
                    MenuCommand::Archive(ArchiveItem::Mount) if mounted => {
                        MenuCommand::Archive(ArchiveItem::OpenDisc)
                    }
                    MenuCommand::Archive(ArchiveItem::OpenDisc) if !mounted => {
                        MenuCommand::Archive(ArchiveItem::Mount)
                    }
                    MenuCommand::Archive(ArchiveItem::Eject) if !mounted => {
                        let name = iso.file_name().unwrap_or_default().to_string_lossy();
                        return main.say(fm_core::t!(app_main::palette::not_mounted(&name)), cx);
                    }
                    other => other,
                };
                main.files.palette_mounted = mounted;
                main.run_rebuilt(place, command, window, cx);
                main.files.palette_mounted = false;
            });
        })
        .detach();
    }

    fn run_rebuilt(
        &mut self,
        place: Where,
        command: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette_menu(place, window, cx) {
            self.run_menu(command, window, cx);
            // 期間變得不能按了：不要留下一個沒叫出來的選單。
            self.close_menu(window, cx);
        }
    }

    pub(crate) fn remember_command(&mut self, id: &str, cx: &mut Context<Self>) {
        let recent = &mut self.settings.recent_commands;
        recent.retain(|r| r != id);
        recent.insert(0, id.to_owned());
        recent.truncate(RECENT);
        self.save_soon(cx);
    }
}
