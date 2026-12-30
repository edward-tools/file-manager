//! 側欄的「資源回收筒」：還原、永久刪除、清空。
//!
//! 這一頁只能看、還原、永久刪除：不開檔、不改名、不貼上、不拖出去。
//! 永久刪除與清空一定先問，預設是取消。AI 工具拿不到這一頁的內容，也沒有這些動作。

use fm_core::api::{Entry, ListEvent, Location};
use fm_core::format::error_text;
use fm_core::ops::{Request, Target};
use fm_core::pane::LoadState;
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

/// 開不了時說的話。
pub(crate) fn not_in_bin() -> &'static str {
    fm_core::t!(app_list::recycle::not_in_bin)
}

/// 問「要永久刪除嗎」時記下的事。
pub struct PurgeAsk {
    pub pane: u64,
    pub items: Vec<Target>,
    pub bytes: u64,
    /// 只有一個時寫名稱。
    pub only: Option<String>,
    /// 是「清空」，不是刪掉選的。
    pub all: bool,
    /// 有磁碟的回收筒讀不到：那裡的不在清單裡。
    pub missing: Option<String>,
}

fn ask(pane: u64, entries: &[&Entry], all: bool) -> PurgeAsk {
    PurgeAsk {
        pane,
        items: entries
            .iter()
            .map(|e| Target {
                path: e.location.clone(),
                id: e.id,
            })
            .collect(),
        bytes: entries
            .iter()
            .filter_map(|e| e.size)
            .fold(0, u64::saturating_add),
        only: match entries {
            [one] => Some(one.display.to_string()),
            _ => None,
        },
        all,
        missing: None,
    }
}

impl Main {
    /// 某一欄列的是不是資源回收筒的內容（在那一頁搜尋整台電腦時不算）。
    pub fn in_bin(&self, pane: u64) -> bool {
        !self.finder.results.contains_key(&pane)
            && self
                .ws
                .pane_by_id(pane)
                .is_some_and(|p| p.location == Location::RecycleBin)
    }

    pub(crate) fn active_in_bin(&self) -> bool {
        self.in_bin(self.active_id())
    }

    /// 清單列完了就可以按清空；有沒有東西由按下去之後重讀的結果決定。
    pub fn can_empty_bin(&self, pane: u64) -> bool {
        self.can_change_files()
            && self.in_bin(pane)
            && self.ws.pane_by_id(pane).is_some_and(|p| {
                // 有一部分讀不到時，讀到的照樣可以清。分頁上是空的也可以按：
                // 別的地方可能剛丟東西進來。
                matches!(p.state, LoadState::Done | LoadState::Failed(_))
            })
    }

    /// 把選的放回原位置。
    pub fn restore_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.active_id();
        if !self.in_bin(pane) {
            return;
        }
        let items = fm_core::fileops::targets(&self.ws.pane().listing);
        if items.is_empty() || self.ready(cx).is_none() {
            return;
        }
        let mut op = self.new_op(pane, Request::Restore { items });
        op.reveal = false;
        self.submit(op, window, cx);
    }

    /// 永久刪除選的：先問。
    pub fn ask_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.active_id();
        if !self.in_bin(pane) || self.ready(cx).is_none() {
            return;
        }
        let chosen: Vec<&Entry> = self.ws.pane().listing.selected_entries().collect();
        if chosen.is_empty() {
            return;
        }
        let question = ask(pane, &chosen, false);
        self.show_dialog(Dialog::Purge(Box::new(question)), window, cx);
    }

    /// 清空（回收筒那一頁的按鈕與右鍵）。
    pub fn ask_empty_bin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.active_id();
        if self.can_empty_bin(pane) {
            self.read_bin_then_ask(Some(pane), window, cx);
        }
    }

    /// 側欄右鍵的「清空」：不用開著那一頁。
    pub(crate) fn ask_empty_bin_unopened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read_bin_then_ask(None, window, cx);
    }

    /// 分頁上的清單可能是舊的（別的程式剛丟了東西）：重讀一次，照剛讀到的問，
    /// 按確定只刪這一份（含被過濾或隱藏掉沒顯示的）。`from` 是按下時的那一欄。
    fn read_bin_then_ask(
        &mut self,
        from: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() || self.files.reading_bin {
            return;
        }
        self.files.reading_bin = true;
        let receiver = self.backend.list(&Location::RecycleBin);
        cx.spawn_in(window, async move |this, cx| {
            let mut entries = Vec::new();
            let missing = loop {
                match receiver.recv().await {
                    Ok(ListEvent::Batch(batch)) => entries.extend(batch),
                    Ok(ListEvent::Slow) => {
                        let _ = this.update(cx, |main, cx| {
                            main.say(fm_core::t!(app_list::recycle::reading), cx)
                        });
                    }
                    Ok(ListEvent::Done) => break None,
                    Ok(ListEvent::Failed(error)) => break Some(error_text(&error)),
                    Err(_) => break Some(fm_core::t!(app_list::recycle::unfinished).into()),
                }
            };
            let _ = this.update_in(cx, |main, window, cx| {
                main.files.reading_bin = false;
                // 等的時候離開那一頁了就不問。
                if from.is_some_and(|pane| main.active_id() != pane || !main.in_bin(pane)) {
                    return;
                }
                // 畫面上開著的回收筒一起換新。
                let shown: Vec<u64> = main
                    .ws
                    .tab()
                    .visible()
                    .iter()
                    .map(|p| p.id)
                    .filter(|&id| main.in_bin(id))
                    .collect();
                for id in shown {
                    main.reload(id, cx);
                }
                if entries.is_empty() {
                    let why =
                        missing.unwrap_or_else(|| fm_core::t!(app_list::recycle::empty).into());
                    return main.say(why, cx);
                }
                // 等的時候開了別的視窗就不插隊。
                if main.ready(cx).is_none() {
                    return;
                }
                let every: Vec<&Entry> = entries.iter().collect();
                let mut question = ask(main.active_id(), &every, true);
                question.missing = missing;
                main.show_dialog(Dialog::Purge(Box::new(question)), window, cx);
            });
        })
        .detach();
    }

    /// 使用者按了確定。
    pub fn confirm_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Purge(_))) {
            return;
        }
        let Some(Dialog::Purge(question)) = self.end_dialog(window, cx) else {
            return;
        };
        let PurgeAsk { pane, items, .. } = *question;
        if self.ready(cx).is_none() {
            return;
        }
        let mut op = self.new_op(pane, Request::Purge { items });
        op.reveal = false;
        self.submit(op, window, cx);
    }
}
