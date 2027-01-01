//! 左側欄的右鍵選單，與網路磁碟、共用的「中斷連線」。

use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, Location, PlaceKind};
use fm_core::download::ItemState;
use fm_core::fileops;
use fm_core::format::error_text;
use fm_core::net::Work;
use fm_core::ops::Request;
use gpui_kit::*;

use super::menu::{ArchiveItem, ArchiveRequest, MenuNav};
use super::{Dialog, DisconnectAsk, Main, Menu, MenuCommand, Side};

impl Main {
    /// 側欄「網路位置」旁的「＋」：Windows 自己的「連線網路磁碟機」視窗。
    /// 帳號密碼在那個視窗裡輸入，FM 不經手也不記。
    pub fn connect_drive(&mut self, cx: &mut Context<Self>) {
        if self.connecting_drive || self.files.dialog.is_some() {
            return;
        }
        self.connecting_drive = true;
        let reply = self.backend.connect_drive();
        cx.spawn(async move |this, cx| {
            let answer = reply.recv().await;
            let _ = this.update(cx, |main, cx| {
                main.connecting_drive = false;
                match answer {
                    Ok(Ok(true)) => main.load_places(cx),
                    Ok(Ok(false)) => {}
                    Ok(Err(error)) => main.say(
                        fm_core::t!(app_tools::drive::connect_failed(&error_text(&error))),
                        cx,
                    ),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn place_of(&self, path: &Path) -> Option<PlaceKind> {
        self.places
            .iter()
            .find(|p| matches!(&p.location, Location::Folder(at) if at == path))
            .map(|p| p.kind)
    }

    /// 可以「退出」的：掛載的 ISO、USB 裝置與記憶卡。
    pub(crate) fn ejectable(&self, path: &Path) -> bool {
        matches!(
            self.place_of(path),
            Some(PlaceKind::Disc | PlaceKind::Removable)
        )
    }

    /// 不是 USB 裝置的就是光碟那一邊（也可能是掛著的 ISO 檔本身）。
    pub(crate) fn disc_place(&self, path: &Path) -> bool {
        self.place_of(path) != Some(PlaceKind::Removable)
    }

    /// 網路磁碟，或連著的共用。
    pub(crate) fn network_place(&self, path: &Path) -> bool {
        self.place_of(path) == Some(PlaceKind::Network)
    }

    /// 給訊息用的名稱：側欄上那一個。
    pub(crate) fn place_name(&self, path: &Path) -> String {
        self.places
            .iter()
            .find(|p| matches!(&p.location, Location::Folder(at) if at == path))
            .map_or_else(
                || path.to_string_lossy().into_owned(),
                |p| p.display.to_string(),
            )
    }

    pub(crate) fn side_enabled(&self, side: &Side, command: MenuCommand) -> bool {
        let kind = match side {
            Side::Place(Location::Folder(path)) => self.place_of(path),
            _ => None,
        };
        if let Side::Tab(index) = side {
            let count = self.ws.tabs().len();
            return match command {
                MenuCommand::DuplicateTab | MenuCommand::CloseTab => true,
                MenuCommand::CloseOtherTabs => count > 1,
                MenuCommand::CloseTabsRight => index + 1 < count,
                MenuCommand::ReopenTab => self.ws.can_reopen(),
                _ => false,
            };
        }
        if matches!(side, Side::Sidebar) {
            return command == MenuCommand::ExpandToCurrent;
        }
        if matches!(side, Side::Columns) {
            return matches!(command, MenuCommand::ShowColumn(_));
        }
        match command {
            MenuCommand::Open | MenuCommand::NewTab => true,
            MenuCommand::ExpandToCurrent => self.in_tree(side),
            // 有沒有東西要讀了才知道；空的按下去會說。
            MenuCommand::EmptyBin => {
                matches!(side, Side::Place(Location::RecycleBin)) && self.can_change_files()
            }
            MenuCommand::Manual
            | MenuCommand::WhatsNew
            | MenuCommand::About
            | MenuCommand::Settings => true,
            MenuCommand::Disconnect => kind == Some(PlaceKind::Network),
            MenuCommand::Archive(ArchiveItem::Eject) => {
                kind == Some(PlaceKind::Removable)
                    || self.discs.is_some() && kind == Some(PlaceKind::Disc)
            }
            _ => false,
        }
    }

    /// 左側欄的項目按右鍵。
    pub(crate) fn open_side_menu(
        &mut self,
        at: Point<Pixels>,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() {
            return;
        }
        self.files.menu = Some(Menu {
            at,
            pane: self.active_id(),
            targets: Vec::new(),
            clicked: None,
            folder: None,
            other: None,
            dual: false,
            can_paste: false,
            results: false,
            picked_folders: Vec::new(),
            all_folders: Vec::new(),
            remote: None,
            other_remote: false,
            items: Vec::new(),
            optical: false,
            mounted: false,
            _mount: None,
            side: Some(side),
            extended: false,
            shell: false,
            nav: MenuNav::default(),
        });
        self.files.menu_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn run_side_menu(
        &mut self,
        command: MenuCommand,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (command, side) {
            (MenuCommand::DuplicateTab, Side::Tab(index)) => {
                self.duplicate_tab(index, window, cx);
            }
            (MenuCommand::CloseTab, Side::Tab(index)) => self.close_tab(index, window, cx),
            (MenuCommand::CloseOtherTabs, Side::Tab(index)) => {
                self.close_other_tabs(index, window, cx);
            }
            (MenuCommand::CloseTabsRight, Side::Tab(index)) => {
                self.close_tabs_right(index, window, cx);
            }
            (MenuCommand::ReopenTab, Side::Tab(_)) => self.reopen_tab(window, cx),
            (MenuCommand::ShowColumn(column), Side::Columns) => self.toggle_column(column, cx),
            (MenuCommand::ExpandToCurrent, Side::Place(from)) => {
                self.expand_to_current(Some(from), cx);
            }
            (MenuCommand::ExpandToCurrent, Side::Site(_) | Side::Sidebar) => {
                self.expand_to_current(None, cx);
            }
            (MenuCommand::EmptyBin, Side::Place(Location::RecycleBin)) => {
                self.ask_empty_bin_unopened(window, cx);
            }
            (MenuCommand::Manual, Side::Help) => self.open_manual(cx),
            (MenuCommand::WhatsNew, Side::Help) => self.open_whats_new(cx),
            (MenuCommand::About, Side::Help) => self.show_about(window, cx),
            (MenuCommand::Settings, Side::Help) => self.show_settings(window, cx),
            (MenuCommand::Open, Side::Place(at)) => self.go(at, window, cx),
            (MenuCommand::NewTab, Side::Place(at)) => self.open_in_new_tab(at, cx),
            (MenuCommand::Open, Side::Site(id)) => self.open_site(&id, window, cx),
            (MenuCommand::NewTab, Side::Site(id)) => self.open_site_in_tab(&id, cx),
            (MenuCommand::Disconnect, Side::Place(Location::Folder(root))) => {
                self.ask_disconnect(root, window, cx);
            }
            (MenuCommand::Archive(item), Side::Place(Location::Folder(root))) => {
                let request = ArchiveRequest {
                    item,
                    pane: self.active_id(),
                    sources: vec![root],
                    folder: None,
                    other: None,
                    name: String::new(),
                };
                self.run_archive(request, Vec::new(), window, cx);
            }
            _ => {}
        }
    }

    /// 按了「中斷連線」。沒有代號的共用 Windows 不會回報有檔案開著、會直接斷，
    /// FM 自己有工作在用的中斷後會失敗：這兩種先問。
    pub(crate) fn ask_disconnect(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jobs = self.jobs_using(&root);
        if jobs == 0 && drive_bit(&root) != 0 {
            return self.disconnect_drive(root, false, window, cx);
        }
        let ask = DisconnectAsk {
            root,
            jobs,
            open_files: false,
        };
        self.show_dialog(Dialog::Disconnect(ask), window, cx);
    }

    /// 退出 USB 裝置或記憶卡：先把停在上面的分頁移走；有程式在用就說明、放回去。
    pub(crate) fn eject_drive(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing_started() {
            return;
        }
        // 同一顆磁碟上的其他代號會一起消失。
        let group = self.backend.drive_group(&root);
        cx.spawn_in(window, async move |this, cx| {
            let found = group.recv().await.ok().and_then(Result::ok);
            let group = found
                .filter(|group| !group.is_empty())
                .unwrap_or_else(|| vec![root.clone()]);
            let _ = this.update_in(cx, |main, window, cx| {
                main.eject_group(root, group, window, cx);
            });
        })
        .detach();
    }

    fn eject_group(
        &mut self,
        root: PathBuf,
        group: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing_started() {
            return;
        }
        let name = self.place_name(&root);
        let jobs: usize = group.iter().map(|root| self.jobs_using(root)).sum();
        if jobs > 0 {
            let why = fm_core::t!(app_tools::drive::busy(jobs, &name));
            return self.say(why, cx);
        }
        let mut left = Vec::new();
        for root in &group {
            left.extend(self.leave_drive(root, window, cx));
        }
        let drives = group.iter().fold(0, |bits, root| bits | drive_bit(root));
        self.say(fm_core::t!(app_tools::drive::ejecting), cx);
        let reply = self.backend.eject_drive(&root);
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                match result {
                    Ok(Ok(())) => {
                        main.say(fm_core::t!(app_tools::drive::ejected(&name)), cx);
                        main.drives_changed(drives, cx);
                    }
                    failure => {
                        main.return_panes(left, window, cx);
                        main.reload_all(cx);
                        let why = match failure {
                            Ok(Err(error)) => error_text(&error),
                            _ => fm_core::t!(app_tools::drive::no_answer).to_owned(),
                        };
                        main.say(fm_core::t!(app_tools::drive::eject_failed(&name, &why)), cx);
                    }
                }
                main.save_soon(cx);
            });
        })
        .detach();
    }

    /// FM 自己還沒做完、來源或目的在這裡的工作：檔案動作、傳輸、下載、AI 的遠端傳輸。
    #[doc(hidden)]
    pub fn jobs_using(&self, root: &Path) -> usize {
        self.jobs_using_mapped(root, &|drive| self.backend.mapped_target(drive))
    }

    /// [`Self::jobs_using`]，代號對應到哪個共用由呼叫端給（測試用假的對照）。
    #[doc(hidden)]
    pub fn jobs_using_mapped(
        &self,
        root: &Path,
        target: &dyn Fn(&Path) -> Option<PathBuf>,
    ) -> usize {
        let inside = |path: &PathBuf| in_place(path, root, target);
        let files = self.pending_requests().filter(|request| match request {
            Request::CreateFolder { parent, .. } | Request::CreateFile { parent, .. } => {
                inside(parent)
            }
            Request::Rename { item, .. } => inside(&item.path),
            Request::RenameMany { items, .. }
            | Request::Recycle { items }
            | Request::Restore { items }
            | Request::Purge { items } => items.iter().any(|t| inside(&t.path)),
            Request::Copy { items, into } | Request::Move { items, into } => {
                inside(into) || items.iter().any(|t| inside(&t.path))
            }
            Request::Extract(x) => inside(&x.archive) || inside(&x.into),
            Request::Compress(c) => inside(&c.into) || c.items.iter().any(|t| inside(&t.path)),
            Request::Make(make) => make.sources().iter().any(inside),
            Request::Undo(token) => {
                let paths = self.files.undo_paths.get(&token.id);
                paths.is_some_and(|paths| paths.iter().any(inside))
            }
        });
        let transfers = self.net.jobs.iter().filter(|job| match &job.work {
            Work::Upload { items, .. } => items.iter().any(inside),
            Work::Download { into, .. } => inside(into),
            _ => false,
        });
        // 暫停、失敗的下載現在沒有在寫。
        let downloads = self.loads.items.iter().filter(|item| {
            let active = matches!(
                item.state,
                ItemState::Queued
                    | ItemState::Running
                    | ItemState::Waiting { .. }
                    | ItemState::Checking
            );
            active && inside(&item.folder)
        });
        // AI 的上傳、下載：進行中與等確認的都算。
        let ai = self.net.ai.iter().filter(|job| job.uses_local(inside));
        files.count() + transfers.count() + downloads.count() + ai.count()
    }

    /// 停在那裡的分頁先回「本機」、放掉自己開著的東西，再請後端中斷。做不成就放回去。
    pub(crate) fn disconnect_drive(
        &mut self,
        root: PathBuf,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing_started() {
            return;
        }
        let name = self.place_name(&root);
        let left = self.leave_drive(&root, window, cx);
        self.say(fm_core::t!(app_tools::drive::disconnecting), cx);
        let reply = self.backend.disconnect(&root, force);
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                match result {
                    Ok(Ok(())) => {
                        main.say(fm_core::t!(app_tools::drive::disconnected(&name)), cx);
                        // 有代號的那個磁碟要重讀；清單與側欄跟著更新。
                        main.drives_changed(drive_bit(&root), cx);
                    }
                    failure => {
                        main.return_panes(left, window, cx);
                        main.reload_all(cx);
                        match failure {
                            Ok(Err(error)) if error.kind == ErrorKind::InUse && !force => {
                                main.notice = None;
                                let ask = DisconnectAsk {
                                    jobs: main.jobs_using(&root),
                                    root,
                                    open_files: true,
                                };
                                main.show_dialog(Dialog::Disconnect(ask), window, cx);
                            }
                            Ok(Err(error)) => {
                                let why = error_text(&error);
                                main.say(
                                    fm_core::t!(app_tools::drive::disconnect_failed(&name, &why)),
                                    cx,
                                );
                            }
                            _ => main.say(
                                fm_core::t!(app_tools::drive::disconnect_no_answer(&name)),
                                cx,
                            ),
                        }
                    }
                }
                main.save_soon(cx);
            });
        })
        .detach();
    }

    /// 確認視窗按了中斷：使用者知道後果了，直接強制做。
    /// 框開著的時候又多了工作：用新的數字再問一次。
    pub(crate) fn confirm_disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Disconnect(_))) {
            return;
        }
        if let Some(Dialog::Disconnect(ask)) = self.end_dialog(window, cx) {
            let jobs = self.jobs_using(&ask.root);
            if jobs > ask.jobs {
                return self.show_dialog(
                    Dialog::Disconnect(DisconnectAsk { jobs, ..ask }),
                    window,
                    cx,
                );
            }
            self.disconnect_drive(ask.root, true, window, cx);
        }
    }
}

/// `path` 用到的是不是 `root` 這個位置。對應的網路磁碟與它的 `\\伺服器\共用` 是同一個地方
/// （AI 記的本機路徑一律是後者）；兩個代號指到同一個共用時各算各的。
fn in_place(path: &Path, root: &Path, target: &dyn Fn(&Path) -> Option<PathBuf>) -> bool {
    if fileops::is_under(path, root) {
        return true;
    }
    if drive_bit(root) != 0 {
        return target(root).is_some_and(|share| fileops::is_under(path, &share));
    }
    // `root` 是共用、`path` 走代號：換成共用的寫法再比。
    let Some(drive) = path.ancestors().last().filter(|d| drive_bit(d) != 0) else {
        return false;
    };
    target(drive)
        .and_then(|share| fileops::rebase(path, drive, &share))
        .is_some_and(|real| fileops::is_under(&real, root))
}

/// `Z:\` 是第 25 個位元；沒有代號的共用是 0。
fn drive_bit(root: &Path) -> u32 {
    match root.as_os_str().as_encoded_bytes() {
        [letter @ b'A'..=b'Z', b':', ..] => 1 << (letter - b'A'),
        _ => 0,
    }
}
