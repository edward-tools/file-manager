//! 加出來的欄位：勾選、換順序，以及在背景讀拍攝日期、圖片尺寸、影片長度。

use std::path::PathBuf;

use fm_core::api::EntryKind;
use fm_core::columns::{Column, Media, media_kind};
use fm_core::pane::ViewMode;
use gpui_kit::*;

use super::Main;

/// 一次最多填幾筆再重畫。
const BATCH: usize = 256;

impl Main {
    pub(crate) fn toggle_column(&mut self, column: Column, cx: &mut Context<Self>) {
        let id = self.active_id();
        let mut set = self.column_set(id);
        set.toggle(column);
        self.ws.pane_mut().columns = Some(set);
        self.columns_changed(cx);
    }

    /// 把 `column` 拖到 `onto` 的位置。
    pub(crate) fn drag_column(&mut self, column: Column, onto: Column, cx: &mut Context<Self>) {
        let id = self.active_id();
        let mut set = self.column_set(id);
        set.drag(column, onto);
        self.ws.pane_mut().columns = Some(set);
        self.columns_changed(cx);
    }

    fn columns_changed(&mut self, cx: &mut Context<Self>) {
        self.ensure_media(self.active_id(), cx);
        self.remember_view();
        self.save_soon(cx);
        cx.notify();
    }

    /// 有欄位或排序要用到、還沒讀的檔。
    fn unread_media(&self, id: u64) -> Vec<PathBuf> {
        let Some(pane) = self.ws.pane_by_id(id) else {
            return Vec::new();
        };
        let listed = matches!(pane.view, ViewMode::Details | ViewMode::Compact);
        let wanted = pane.listing.sort().column.is_media()
            || listed && pane.columns.is_some_and(|c| c.has_media());
        if !wanted || self.showing_results(id) {
            return Vec::new();
        }
        pane.listing
            .all_entries()
            .iter()
            .filter(|e| {
                e.kind == EntryKind::File
                    && e.media.is_none()
                    && !e.flags.cloud_only
                    && e.remote.is_none()
                    && !fm_core::site::is_key(&e.location)
                    && media_kind(&e.location).is_some()
            })
            .map(|e| e.location.clone())
            .collect()
    }

    /// 需要的話開始讀；已經在讀同一個資料夾就讓它讀完。
    pub(crate) fn ensure_media(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(location) = self.ws.pane_by_id(id).map(|p| p.location.clone()) else {
            return;
        };
        let running = self.panes.get(&id).and_then(|ui| ui.media.as_ref());
        if running.is_some_and(|m| m.0 == location) {
            return;
        }
        let files = self.unread_media(id);
        if files.is_empty() {
            self.set_reading(id, false);
            return;
        }
        self.set_reading(id, true);
        let receiver = self.backend.media(files);
        let task = cx.spawn(async move |this, cx| {
            let mut got = false;
            while let Ok(first) = receiver.recv().await {
                got = true;
                let mut batch = vec![first];
                while batch.len() < BATCH
                    && let Ok(more) = receiver.try_recv()
                {
                    batch.push(more);
                }
                if this
                    .update(cx, |main, cx| main.apply_media(id, batch, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |main, cx| {
                if let Some(ui) = main.panes.get_mut(&id) {
                    ui.media = None;
                }
                // 讀的時候又多出來的接著讀；什麼都沒讀到就不要再試。
                if got {
                    main.ensure_media(id, cx);
                } else {
                    main.set_reading(id, false);
                }
                cx.notify();
            });
        });
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.media = Some((location, task));
        }
    }

    fn apply_media(&mut self, id: u64, batch: Vec<(PathBuf, Media)>, cx: &mut Context<Self>) {
        if let Some(pane) = self.ws.pane_by_id_mut(id) {
            pane.listing.set_media(batch);
            cx.notify();
        }
    }

    /// 讀完時照那些欄位排的會重排，看著的那一項留在畫面上。
    fn set_reading(&mut self, id: u64, reading: bool) {
        let resorts = self.ws.pane_by_id(id).is_some_and(|p| {
            p.listing.is_reading() != reading && p.listing.sort().column.is_media()
        });
        let anchor = resorts.then(|| self.anchor(id)).flatten();
        if let Some(pane) = self.ws.pane_by_id_mut(id) {
            pane.listing.set_reading(reading);
        }
        if let Some(anchor) = anchor {
            self.keep_in_view(id, anchor);
        }
    }
}
