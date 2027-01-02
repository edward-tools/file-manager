//! 在清單上原地改名。對象是開始改名時那一個項目，清單怎麼變都不換人。

use std::path::PathBuf;

use fm_core::api::{EntryKind, FileId, Location};
use fm_core::fileops::{self, Summary};
use fm_core::ops::{Request, Target};
use fm_core::path;
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;

use super::Main;
use super::files::Dialog;
use super::jobs::Op;

pub struct Rename {
    pub pane: u64,
    pub target: Target,
    /// 開始時框裡的文字。
    original: String,
    folder: bool,
    /// 開始改名時的選取次數；之後使用者改選別的，做完就不選回來。
    epoch: u64,
    /// 已經送出去，等結果。
    pub busy: bool,
    /// 送出去的那一件工作；別的改名回來的結果不動這個框。
    sent: Option<u64>,
    pub error: Option<SharedString>,
    /// 上一次送出的文字；失敗後沒改字就點別處，不再送一次。
    tried: Option<String>,
}

/// 剛建好、還沒出現在清單上的資料夾。
pub(crate) struct NewFolder {
    /// 建立它的動作；之後又做了別的就不搶。
    pub(crate) key: u64,
    pub(crate) pane: u64,
    pub(crate) location: Location,
    pub(crate) epoch: u64,
    pub(crate) path: PathBuf,
}

impl Rename {
    /// 框裡現在的字一送出就會先問「改副檔名？」。
    pub(crate) fn will_ask(&self, text: &str) -> bool {
        !self.busy
            && self.error.is_none()
            && fileops::changes_extension(&self.original, text, self.folder)
    }
}

impl Main {
    /// 清單出現後進入改名。使用者中途做了別的事就算了。
    pub(crate) fn rename_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loading = self
            .files
            .new_folder
            .as_ref()
            .is_some_and(|new| self.ws.pane_by_id(new.pane).is_some_and(|p| p.is_loading()));
        if loading {
            return;
        }
        let Some(new) = self.files.new_folder.take() else {
            return;
        };
        let free = self.files.dialog.is_none()
            && self.files.menu.is_none()
            && self.files.rename.is_none()
            && self.files.preparing.is_empty()
            && self.files.pasting == 0
            && self.files.next_key == new.key
            && !self.preview_open
            && self.active_id() == new.pane
            && self.list_focused(window);
        let pane = self.ws.pane();
        if !free || pane.location != new.location || pane.listing.epoch() != new.epoch {
            return;
        }
        let row = pane.listing.row_of_path(&new.path);
        let entry = row.and_then(|row| pane.listing.entry(row));
        let Some(entry) = entry.filter(|_| pane.listing.selected_count() == 1) else {
            return;
        };
        let target = Target {
            path: new.path,
            id: entry.id,
        };
        self.begin_rename(new.pane, target, window, cx);
    }

    /// F2：剛好選一個時改游標那一個。
    pub fn rename_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_showing_results() && !self.remote_results(self.active_id()) {
            return self.say(self.no_changes_here(), cx);
        }
        if self.active_remote().is_some() {
            return self.rename_remote(window, cx);
        }
        let targets = fileops::targets(&self.ws.pane().listing);
        match &targets[..] {
            [] => {}
            [target] => self.begin_rename(self.active_id(), target.clone(), window, cx),
            _ => self.open_batch(self.active_id(), targets, window, cx),
        }
    }

    pub(crate) fn begin_rename(
        &mut self,
        pane: u64,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() || self.files.rename.as_ref().is_some_and(|r| r.busy) {
            return;
        }
        let Some(listing) = self.ws.pane_by_id(pane).map(|p| &p.listing) else {
            return;
        };
        let Some(row) = listing.row_of_path(&target.path) else {
            return;
        };
        // i18n-ok: 程式內部的斷言訊息
        let entry = listing.entry(row).expect("剛找到的列");
        if entry.id != target.id {
            return;
        }
        let folder = entry.kind == EntryKind::Folder;
        let epoch = listing.epoch();
        let original = entry.name.to_string_lossy().into_owned();
        let selected = 0..fileops::stem_len(&original, folder);
        if let (Some(ui), Some(state)) = (self.panes.get(&pane), self.ws.pane_by_id(pane)) {
            super::actions::reveal(state, ui, row, ScrollStrategy::Nearest);
        }
        self.files.rename = Some(Rename {
            pane,
            target,
            original: original.clone(),
            folder,
            epoch,
            busy: false,
            sent: None,
            error: None,
            tried: None,
        });
        self.rename_input.update(cx, |input, cx| {
            input.set_value(original, window, cx);
            input.set_selected_range(selected, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn rename_event(
        &mut self,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => self.commit_rename(false, window, cx),
            // 切到別的程式時框還握著焦點，那不算「點別處」。
            InputEvent::Blur
                if !self
                    .rename_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window) =>
            {
                self.commit_rename(true, window, cx);
            }
            InputEvent::Change => {
                if let Some(rename) = &mut self.files.rename {
                    rename.error = None;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// Enter 或點別處。
    fn commit_rename(&mut self, by_blur: bool, window: &mut Window, cx: &mut Context<Self>) {
        // 對話框搶走焦點不算點別處。
        if self.files.dialog.is_some() {
            return;
        }
        let Some(rename) = &self.files.rename else {
            return;
        };
        let text = self.rename_input.read(cx).value().to_string();
        let tried = rename.tried.as_deref() == Some(text.as_str());
        if rename.busy || (by_blur && rename.error.is_some() && tried) {
            return;
        }
        if text == rename.original {
            self.files.rename = None;
            if !by_blur {
                self.focus_pane(window, cx);
            }
            cx.notify();
        } else if self.closing_started() {
            self.say(super::files::closing(), cx);
        } else if fileops::changes_extension(&rename.original, &text, rename.folder) {
            self.show_dialog(Dialog::Extension, window, cx);
        } else {
            self.send_rename(window, cx);
        }
    }

    fn send_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.rename_input.read(cx).value().to_string();
        let Some(rename) = &mut self.files.rename else {
            return;
        };
        rename.busy = true;
        rename.error = None;
        rename.tried = Some(text.clone());
        let (pane, item, epoch) = (rename.pane, rename.target.clone(), rename.epoch);
        let name = fileops::as_name(&text);
        let mut op = self.new_op(pane, Request::Rename { item, name });
        op.epoch = epoch;
        if let Some(rename) = &mut self.files.rename {
            rename.sent = Some(op.key);
        }
        self.submit(op, window, cx);
    }

    /// 改名框現在等的是不是 `key` 這件工作。
    pub(crate) fn renaming_is(&self, key: u64) -> bool {
        self.files
            .rename
            .as_ref()
            .is_some_and(|r| r.busy && r.sent == Some(key))
    }

    /// 改名框那一格看不到了（換分頁、關雙欄）：照「點別處」送出；
    /// 送不出去、還閒著的框收掉，免得把別頁的拖放鎖住。
    pub(crate) fn leave_hidden_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.ws.tab().visible();
        let hidden = |pane: u64| !visible.iter().any(|p| p.id == pane);
        if !self
            .files
            .rename
            .as_ref()
            .is_some_and(|r| !r.busy && hidden(r.pane))
        {
            return;
        }
        self.files.rename_next = None;
        self.commit_rename(true, window, cx);
        // 正在問「改副檔名？」的留著，回答完自己會收。
        if !matches!(self.files.dialog, Some(Dialog::Extension))
            && self.files.rename.as_ref().is_some_and(|r| !r.busy)
        {
            self.files.rename = None;
        }
    }

    /// 「改了副檔名」的回答。否：回到框裡，打的字還在。
    pub fn answer_extension(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Extension)) {
            return;
        }
        let shown = self.rename_on_screen();
        // 這個問題是改名框的事，不用回到別的打字框。
        self.files.typing_in = None;
        // 要改名的東西已經不在畫面上：沒有框可以回去，放棄這次改名。
        if !shown && !yes {
            self.files.rename = None;
        }
        self.end_dialog(window, cx);
        // 兩種回答都回到框裡：改不成時原因寫在旁邊，可以直接改。
        if shown && self.files.dialog.is_none() {
            self.focus_rename_box(window, cx);
        }
        if yes {
            self.send_rename(window, cx);
        }
        self.close_if_done(window, cx);
    }

    /// 回到改名框；那一列被捲走了就先捲回來，焦點才不會落在看不見的框上。
    pub(crate) fn focus_rename_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.files.rename
            && let Some(pane) = self.ws.pane_by_id(rename.pane)
            && let Some(row) = pane.listing.row_of_path(&rename.target.path)
            && let Some(ui) = self.panes.get(&rename.pane)
        {
            super::actions::reveal(pane, ui, row, ScrollStrategy::Nearest);
        }
        self.rename_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// 改名框那一項在不在目前顯示的清單裡。
    pub(crate) fn rename_on_screen(&self) -> bool {
        let Some(rename) = &self.files.rename else {
            return false;
        };
        !self.showing_results(rename.pane)
            && self.ws.tab().visible().iter().any(|pane| {
                pane.id == rename.pane
                    && path::folder(&pane.location) == rename.target.path.parent()
                    && pane.listing.row_of_path(&rename.target.path).is_some()
            })
    }

    pub fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.rename.as_ref().is_some_and(|r| !r.busy) {
            self.files.rename = None;
            self.files.rename_next = None;
            self.focus_pane(window, cx);
        }
    }

    /// 改名時按 Tab（`step` 是 1）或 Shift+Tab（-1）：改好這一個，接著改下一個。
    pub fn rename_step(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.files.rename.as_ref().filter(|r| !r.busy) else {
            return;
        };
        let pane = rename.pane;
        let next = self.ws.pane_by_id(pane).and_then(|p| {
            let row = p.listing.row_of_path(&rename.target.path)?;
            let entry = p.listing.entry(row.checked_add_signed(step)?)?;
            Some(Target {
                path: entry.location.clone(),
                id: entry.id,
            })
        });
        self.files.rename_next = next.map(|target| (pane, target));
        self.commit_rename(false, window, cx);
        // 名稱沒改：直接換下一個。
        if self.files.rename.is_none() {
            self.start_next_rename(window, cx);
        }
    }

    fn start_next_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, target)) = self.files.rename_next.take() else {
            return;
        };
        if self.active_id() != pane {
            return;
        }
        let listing = &mut self.ws.pane_mut().listing;
        if let Some(row) = listing.row_of_path(&target.path) {
            listing.click(row);
            self.sync_preview(cx);
            self.begin_rename(pane, target, window, cx);
        }
    }

    /// 改不成。框還看得到就把原因寫在旁邊並回傳 `true`。
    pub(crate) fn rename_failed(&mut self, why: &str, cx: &mut Context<Self>) -> bool {
        let Some(rename) = &mut self.files.rename else {
            return false;
        };
        let pane = rename.pane;
        let still_there = self
            .ws
            .pane_by_id(pane)
            .is_some_and(|p| p.listing.row_of_path(&rename.target.path).is_some())
            && self.ws.tab().visible().iter().any(|p| p.id == pane);
        if !still_there {
            self.files.rename = None;
            return false;
        }
        rename.busy = false;
        rename.error = Some(why.to_owned().into());
        cx.notify();
        true
    }

    /// 動手的結果回來了。
    pub(crate) fn finish_rename(
        &mut self,
        op: &Op,
        summary: &Summary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !op.is_rename() || !self.renaming_is(op.key) {
            return;
        }
        let focused = self
            .rename_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        // 原因同時留在結果面板；框還看得到就讓他直接改。
        if let Summary::Problems(report) = summary
            && let [line] = &report.lines[..]
            && !line.uncertain
            && self.rename_failed(&line.text, cx)
        {
            self.files.rename_next = None;
            return;
        }
        self.files.rename = None;
        if focused {
            self.focus_pane(window, cx);
        }
        if matches!(summary, Summary::Problems(_)) {
            self.files.rename_next = None;
        } else {
            self.start_next_rename(window, cx);
        }
    }

    /// 清單換新之後：改名的對象不見了（或被換成別的檔）就取消。
    /// 換了資料夾不算，那是「點別處」。
    pub(crate) fn check_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.files.rename.as_ref().filter(|r| !r.busy) else {
            return;
        };
        let Some(pane) = self.ws.pane_by_id(rename.pane) else {
            return;
        };
        // 焦點本來就在框裡，收掉框時才交給清單。
        let focused = self
            .rename_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let here = path::folder(&pane.location) == rename.target.path.parent();
        // 已經離開那個資料夾、框裡只剩改不成的原因：收掉。
        if !here && rename.error.is_some() {
            self.files.rename = None;
            if focused {
                self.focus_pane(window, cx);
                return;
            }
        }
        let Some(rename) = self.files.rename.as_ref().filter(|_| here) else {
            return;
        };
        if pane.is_loading() {
            return;
        }
        let listing = &pane.listing;
        let same: Option<Option<FileId>> = listing
            .row_of_path(&rename.target.path)
            .and_then(|row| listing.entry(row))
            .map(|e| e.id);
        if same != Some(rename.target.id) {
            self.files.rename = None;
            self.say(fm_core::t!(app_list::rename::target_gone), cx);
            if focused {
                self.focus_pane(window, cx);
            }
        }
    }
}
