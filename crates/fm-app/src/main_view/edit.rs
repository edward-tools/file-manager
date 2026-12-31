//! 遠端檔案直接編輯：下載到 FM 自己的資料夾 → 打開 → 存檔後問要不要上傳回去。
//!
//! 下載與上傳走一般的遠端傳輸；遠端那份的大小與時間用「上傳的事前檢查」問
//! （問完就取消），下載後與上傳前用同一個方法，才比得準。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fm_core::edit::{Edit, Edits, OpenWith, Stamp, open_with};
use fm_core::format::error_text;
use fm_core::net::{Clash, Command, Decision, Refused, RemoteTarget, Work};
use fm_core::rename_many::name_problem;
use gpui_kit::*;

use super::Main;
use super::files::{Dialog, closing};
use super::net_work::NetDialog;

/// 多久看一次副本有沒有存過檔。
const LOOK: Duration = Duration::from_secs(1);

/// 這件遠端工作是「編輯」的哪一步。
#[derive(Clone)]
pub(crate) enum Purpose {
    /// 下載副本。
    Fetch(Box<Edit>),
    /// 問遠端那份現在的大小與時間；`open`＝問完打開副本。
    Probe { edit: Box<Edit>, open: bool },
    /// 上傳回去；`sent` 是送出時副本的樣子。
    Upload {
        local: PathBuf,
        sent: Stamp,
        /// 另存新名：遠端原本那份沒動。
        renamed: bool,
    },
}

/// 一份正在編輯（或還沒上傳）的副本。
pub struct Editing {
    pub edit: Edit,
    /// 最後一次看到的樣子。
    pub seen: Stamp,
    /// 這個樣子使用者說過「先不要」。
    dismissed: Option<Stamp>,
    /// 上次關程式前沒上傳的。
    pub carried: bool,
    pub busy: bool,
}

impl Editing {
    /// 要在下方問使用者。
    pub fn asks(&self) -> bool {
        !self.busy && self.seen != self.edit.synced && self.dismissed != Some(self.seen)
    }
}

#[derive(Default)]
pub struct Edited {
    pub(crate) store: Option<Arc<dyn Edits>>,
    pub items: Vec<Editing>,
    watch: Option<Task<()>>,
}

impl Edited {
    pub(crate) fn new(store: Option<Arc<dyn Edits>>) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }

    /// 關程式時：沒改過的副本刪掉（紀錄留著，之後編輯器又存檔的話下次認得）。
    pub(crate) fn drop_unchanged(&self) {
        let Some(store) = &self.store else {
            return;
        };
        for item in &self.items {
            if store.stamp(&item.edit.local) == Some(item.edit.synced) {
                store.drop_copy(&item.edit.local);
            }
        }
    }

    fn at(&self, local: &Path) -> Option<usize> {
        self.items.iter().position(|i| i.edit.local == local)
    }
}

impl Main {
    /// 開程式時：上次沒上傳的拿出來提醒，沒改過的清掉。
    pub(crate) fn recall_edits(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.edits.store.clone() else {
            return;
        };
        for edit in store.load() {
            match store.stamp(&edit.local) {
                Some(seen) if seen != edit.synced => self.edits.items.push(Editing {
                    edit,
                    seen,
                    dismissed: None,
                    carried: true,
                    busy: false,
                }),
                _ => store.forget(&edit.local),
            }
        }
        self.watch_edits(cx);
    }

    fn watch_edits(&mut self, cx: &mut Context<Self>) {
        if self.edits.watch.is_some() || self.edits.items.is_empty() {
            return;
        }
        self.edits.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update(cx, |main, cx| main.look_at_edits(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn look_at_edits(&mut self, cx: &mut Context<Self>) {
        let Some(store) = &self.edits.store else {
            return;
        };
        let mut changed = false;
        for item in &mut self.edits.items {
            // 編輯器換檔存檔的那一瞬間檔案不在：照上一次看到的。
            if let Some(now) = store.stamp(&item.edit.local)
                && now != item.seen
            {
                item.seen = now;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// 右鍵「編輯」。
    pub(crate) fn edit_remote(&mut self, items: Vec<RemoteTarget>, cx: &mut Context<Self>) {
        let (Some(at), Some(store)) = (self.active_remote(), self.edits.store.clone()) else {
            return;
        };
        let [item] = &items[..] else {
            return;
        };
        let Some(name) = item.path.name().map(str::to_owned) else {
            return;
        };
        if open_with(&name).is_none() || self.files.dialog.is_some() || !self.ready_remote(&at, cx)
        {
            return;
        }
        // 這個檔正在下載（或下載完正在問遠端的樣子）：不開第二份。
        let coming = self.net.jobs.iter().any(|job| {
            matches!(&job.edit, Some(Purpose::Fetch(edit) | Purpose::Probe { edit, .. })
                if edit.site == at && edit.remote == item.path)
        });
        if coming {
            return;
        }
        let same = self
            .edits
            .items
            .iter()
            .rposition(|i| i.edit.site == at && i.edit.remote == item.path);
        if let Some(index) = same {
            let known = &self.edits.items[index];
            // 改過還沒上傳，或遠端沒換內容：開原本那份。
            // 遠端換了就下載新的；舊的可能還開在編輯器裡，留著不刪。
            let open = known.busy
                || store.stamp(&known.edit.local).is_some_and(|now| {
                    now != known.edit.synced
                        || (item.size, item.modified)
                            == (known.edit.remote_size, known.edit.remote_modified)
                });
            if open {
                let local = known.edit.local.clone();
                return self.open_copy(local, cx);
            }
        }
        if let Some(name) = item.path.name()
            && name_problem(OsStr::new(name)).is_some()
        {
            // 下載下來也只能換個名字，傳回去會變成另一個檔。
            return self.say(fm_core::t!(app_remote::edit_name), cx);
        }
        let folder = match store.folder() {
            Ok(folder) => folder,
            Err(error) => {
                return self.say(
                    fm_core::t!(app_remote::edit_no_folder(&error.to_string())),
                    cx,
                );
            }
        };
        let edit = Edit {
            site_name: self.site_name(&at),
            site: at.clone(),
            remote: item.path.clone(),
            local: folder.join(&name),
            remote_size: None,
            remote_modified: None,
            synced: Stamp {
                size: 0,
                modified: 0,
            },
        };
        let work = Work::Download {
            items: vec![item.clone()],
            into: folder,
        };
        self.submit_edit(at, work, Purpose::Fetch(Box::new(edit)), cx);
    }

    fn submit_edit(
        &mut self,
        at: String,
        work: Work,
        purpose: Purpose,
        cx: &mut Context<Self>,
    ) -> bool {
        let jobs = self.net.jobs.len();
        self.submit_work(at, work, cx);
        let sent = self.net.jobs.len() > jobs;
        if sent && let Some(job) = self.net.jobs.last_mut() {
            // 下載到哪裡是 FM 自己的事，清單上不寫那串路徑。
            if let Purpose::Fetch(edit) = &purpose {
                let name = edit.remote.name().unwrap_or_default();
                job.title = fm_core::t!(app_remote::edit_fetching(name)).into();
            }
            job.edit = Some(purpose);
        }
        sent
    }

    fn probe(&mut self, edit: Edit, open: bool, cx: &mut Context<Self>) {
        let Some(into) = edit.remote.parent() else {
            return;
        };
        let work = Work::Upload {
            items: vec![edit.local.clone()],
            into,
        };
        let at = edit.site.clone();
        let purpose = Purpose::Probe {
            edit: Box::new(edit.clone()),
            open,
        };
        if !self.submit_edit(at, work, purpose, cx) {
            self.probed(edit, None, open, cx);
        }
    }

    /// 遠端那份的大小與時間問到了（或問不到）：記下來。
    pub(crate) fn probed(
        &mut self,
        mut edit: Edit,
        there: Option<&Clash>,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.edits.store.clone() else {
            return;
        };
        let found = there.map(|c| (c.existing.size, c.existing.modified));
        (edit.remote_size, edit.remote_modified) = if open {
            // 基準是下載到的那一份：下載完到問到之間別人改過的話，上傳時會再問。
            match store.downloaded(&edit.local) {
                Some((size, time)) => {
                    let timeless = matches!(found, Some((_, None)));
                    (Some(size), (!timeless).then_some(time))
                }
                None => (None, None),
            }
        } else {
            // 傳回後查到的大小跟送出的不同：別人改過了，不拿來當基準。
            match found {
                Some((size, time)) if size == Some(edit.synced.size) => (size, time),
                _ => (Some(edit.synced.size), None),
            }
        };
        if let Err(error) = store.save(&edit) {
            self.say(
                fm_core::t!(app_remote::edit_no_folder(&error.to_string())),
                cx,
            );
        }
        let local = edit.local.clone();
        let seen = store.stamp(&local).unwrap_or(edit.synced);
        match self.edits.at(&local) {
            Some(index) => {
                let item = &mut self.edits.items[index];
                (item.edit, item.seen, item.busy) = (edit, seen, false);
            }
            None => self.edits.items.push(Editing {
                edit,
                seen,
                dismissed: None,
                carried: false,
                busy: false,
            }),
        }
        self.watch_edits(cx);
        if open {
            self.open_copy(local, cx);
        }
        cx.notify();
    }

    /// 副本下載完了。
    pub(crate) fn fetched(&mut self, mut edit: Edit, cx: &mut Context<Self>) {
        let Some(stamp) = self.edits.store.as_ref().and_then(|s| s.stamp(&edit.local)) else {
            // 伺服器上的檔名這台電腦存不了原樣，傳回去會變成另一個檔。
            return self.say(fm_core::t!(app_remote::edit_name), cx);
        };
        edit.synced = stamp;
        self.probe(edit, true, cx);
    }

    fn open_copy(&mut self, local: PathBuf, cx: &mut Context<Self>) {
        let name = local.file_name().unwrap_or_default().to_string_lossy();
        let receiver = match open_with(&name) {
            Some(OpenWith::Default) => self.backend.open(&local),
            Some(OpenWith::Notepad) => self.backend.open_text(&local),
            None => return,
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = receiver.recv().await {
                let _ = this.update(cx, |main, cx| {
                    main.say(
                        fm_core::t!(app_list::actions::open_failed(&error_text(&error))),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    /// 「上傳」。
    pub fn upload_edit(&mut self, local: &Path, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        if self.closing_started() {
            return self.say(closing(), cx);
        }
        let Some(index) = self.edits.at(local) else {
            return;
        };
        self.look_at_edits(cx);
        let item = &self.edits.items[index];
        let (at, sent) = (item.edit.site.clone(), item.seen);
        let Some(into) = item.edit.remote.parent() else {
            return;
        };
        let work = Work::Upload {
            items: vec![local.to_path_buf()],
            into,
        };
        let purpose = Purpose::Upload {
            local: local.to_path_buf(),
            sent,
            renamed: false,
        };
        if self.submit_edit(at, work, purpose, cx) {
            self.edits.items[index].busy = true;
        }
        cx.notify();
    }

    /// 上傳的事前檢查回來了：遠端沒變就直接傳，變了先問。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload_checked(
        &mut self,
        id: u64,
        local: &Path,
        clashes: &[Clash],
        refused: &[Refused],
        warnings: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.edits.at(local) else {
            return self.abandon_job(id, cx);
        };
        let edit = &self.edits.items[index].edit;
        let blocked = refused
            .first()
            .map(|r| r.message.clone())
            .or_else(|| clashes.first().and_then(|c| c.cannot_replace.clone()));
        if let Some(why) = blocked {
            self.abandon_job(id, cx);
            return self.say(why, cx);
        }
        let there = clashes.first().map(|c| &c.existing);
        let same =
            there.is_some_and(|f| (f.size, f.modified) == (edit.remote_size, edit.remote_modified));
        let clash = there.is_some();
        if same && warnings.is_empty() {
            return self.send_upload(id, clash, cx);
        }
        let name = edit.remote.name().unwrap_or_default().to_owned();
        let dialog = NetDialog::Edited {
            job: id,
            name,
            changed: !same,
            clash,
            warnings,
        };
        self.show_dialog(Dialog::Net(Box::new(dialog)), window, cx);
    }

    pub(crate) fn send_upload(&mut self, id: u64, clash: bool, cx: &mut Context<Self>) {
        let decisions = if clash {
            vec![Decision::Replace]
        } else {
            Vec::new()
        };
        self.start_job(id, decisions, cx);
    }

    /// 「另存新名」：遠端那份留著，自己的另外取名傳上去。
    pub fn upload_as_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Net(dialog)) = &self.files.dialog else {
            return;
        };
        let NetDialog::Edited { job, .. } = **dialog else {
            return;
        };
        self.end_dialog(window, cx);
        if let Some(found) = self.net.jobs.iter_mut().find(|j| j.id == job)
            && let Some(Purpose::Upload { renamed, .. }) = &mut found.edit
        {
            *renamed = true;
        }
        self.start_job(job, vec![Decision::KeepBoth], cx);
    }

    /// 上傳做完（`ok`）或沒做成、沒動手。
    pub(crate) fn uploaded(&mut self, purpose: Purpose, ok: bool, cx: &mut Context<Self>) {
        let Purpose::Upload {
            local,
            sent,
            renamed,
        } = purpose
        else {
            return self.edit_abandoned(purpose);
        };
        let Some(index) = self.edits.at(&local) else {
            return;
        };
        let item = &mut self.edits.items[index];
        item.busy = false;
        if !ok {
            return cx.notify();
        }
        item.edit.synced = sent;
        item.carried = false;
        item.dismissed = None;
        let edit = item.edit.clone();
        let name = edit.remote.name().unwrap_or_default().to_owned();
        // 先記下「傳過了」，這時關掉程式也不會再提醒。
        if let Some(store) = &self.edits.store {
            let _ = store.save(&edit);
        }
        // 另存新名：原本那份還是別人改過的樣子，紀錄照舊，下次上傳再問。
        if !renamed {
            // 換成新的遠端大小與時間；問完之前不再問使用者。
            self.edits.items[index].busy = true;
            self.probe(edit, false, cx);
        }
        self.show_toast(fm_core::t!(app_remote::edit_uploaded(&name)), None, cx);
    }

    /// 「先不要」：同一個樣子不再問；下次開程式還會提醒。
    pub fn dismiss_edit(&mut self, local: &Path, cx: &mut Context<Self>) {
        if let Some(index) = self.edits.at(local) {
            let item = &mut self.edits.items[index];
            item.dismissed = Some(item.seen);
            cx.notify();
        }
    }

    /// 「另存」：存一份到「下載」，這一筆就不用再管了。
    pub fn keep_edit(&mut self, local: &Path, cx: &mut Context<Self>) {
        let (Some(index), Some(store)) = (self.edits.at(local), self.edits.store.clone()) else {
            return;
        };
        let Some(into) = self.downloads_folder() else {
            return self.say(fm_core::t!(app_remote::no_downloads_folder), cx);
        };
        match store.keep(local, &into) {
            Ok(saved) => {
                store.forget(local);
                self.edits.items.remove(index);
                let shown = saved.display().to_string();
                self.show_toast(fm_core::t!(app_remote::edit_saved(&shown)), None, cx);
                self.reload_all(cx);
            }
            Err(error) => self.say(
                fm_core::t!(app_remote::edit_not_saved(&error.to_string())),
                cx,
            ),
        }
        cx.notify();
    }

    /// 「丟掉」：副本進資源回收筒。
    pub fn discard_edit(&mut self, local: &Path, cx: &mut Context<Self>) {
        let (Some(index), Some(store)) = (self.edits.at(local), self.edits.store.clone()) else {
            return;
        };
        self.edits.items[index].busy = true;
        let local = local.to_path_buf();
        let work = cx.background_executor().spawn({
            let local = local.clone();
            async move { store.discard(&local) }
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |main, cx| {
                let Some(index) = main.edits.at(&local) else {
                    return;
                };
                match done {
                    Ok(()) => {
                        main.edits.items.remove(index);
                        main.show_toast(fm_core::t!(app_remote::edit_discarded).into(), None, cx);
                    }
                    Err(error) => {
                        main.edits.items[index].busy = false;
                        main.say(
                            fm_core::t!(app_remote::edit_not_saved(&error.to_string())),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 使用者在視窗裡取消，或這件工作被放棄。
    pub(crate) fn edit_abandoned(&mut self, purpose: Purpose) {
        match purpose {
            // 修改還沒傳上去，提示條留著；只有按「先不要」才收。
            Purpose::Upload { local, .. } => {
                if let Some(index) = self.edits.at(&local) {
                    self.edits.items[index].busy = false;
                }
            }
            // 沒下載成：半個副本與它的資料夾不留。
            Purpose::Fetch(edit) => {
                if let Some(store) = &self.edits.store {
                    store.forget(&edit.local);
                }
            }
            Purpose::Probe { .. } => {}
        }
    }

    /// 查遠端狀態的工作不是使用者看得到的傳輸。
    pub(crate) fn cancel_probe(&mut self, id: u64) {
        self.net.send(Command::Cancel { id });
    }
}
