//! 側欄與狀態列的磁碟用量。背景讀；沒回應或讀不到就不畫。
//! 插拔、掛載的通知也在這裡接，側欄跟著重列；只問有變的那個磁碟。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fm_core::api::{DiskSpace, Location};
use fm_core::drive::{DriveFacts, DriveInfo};
use gpui_kit::*;

use super::Main;

/// 這麼久沒回應就先把舊數字收掉。
const TIMEOUT: Duration = Duration::from_secs(5);
/// 離上次問不到這麼久就不再問（F5 連按、視窗切來切去）。
const AGAIN_AFTER: Duration = Duration::from_secs(5);
/// 插拔通知常常連續來好幾個，等一下併成一次。
const MERGE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct Disks {
    known: HashMap<PathBuf, DiskSpace>,
    /// 還沒回來的：同一個磁碟不重複問，卡住的網路磁碟才不會越疊越多執行緒。
    /// 值是「問的期間磁碟換過了」：舊答案不收，回來後再問一次。
    asking: HashMap<PathBuf, bool>,
    asked_at: HashMap<PathBuf, Instant>,
    /// 「本機」列到的磁碟：格式與實體硬碟。
    info: HashMap<PathBuf, DriveInfo>,
    /// 同 `asking`。
    asking_info: HashMap<PathBuf, bool>,
}

/// 路徑所在的磁碟代號根目錄（`C:\`）。
fn drive_root(path: &Path) -> Option<PathBuf> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(PathBuf::from(format!(
                "{}:\\",
                letter.to_ascii_uppercase() as char
            ))),
            _ => None,
        },
        _ => None,
    }
}

/// 通知裡代表這個磁碟代號的位元（A 是最低位）。
fn letter_bit(root: &Path) -> u32 {
    let letter = root.as_os_str().as_encoded_bytes().first();
    letter.map_or(0, |&b| 1 << b.saturating_sub(b'A').min(31))
}

impl Main {
    /// 側欄現在列出的磁碟與顯示的名稱。
    pub(crate) fn listed_names(&self) -> Vec<(PathBuf, Arc<str>)> {
        self.places
            .iter()
            .filter_map(|place| match &place.location {
                Location::Folder(path) if path.parent().is_none() => {
                    Some((drive_root(path)?, place.display.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn listed_drives(&self) -> Vec<PathBuf> {
        self.listed_names()
            .into_iter()
            .map(|(root, _)| root)
            .collect()
    }

    /// 側欄列出的磁碟重新問一次剩多少。
    pub(crate) fn refresh_disks(&mut self, cx: &mut Context<Self>) {
        let roots = self.listed_drives();
        self.forget_disks(&roots, cx);
        self.ask_disks(roots, cx);
    }

    /// 拔掉的磁碟：舊數字不可以留在狀態列；插回來要立刻重問。
    fn forget_disks(&mut self, listed: &[PathBuf], cx: &mut Context<Self>) {
        let before = self.disks.known.len();
        self.disks.known.retain(|root, _| listed.contains(root));
        self.disks.asked_at.retain(|root, _| listed.contains(root));
        self.disks.info.retain(|root, _| listed.contains(root));
        let asking = self.disks.asking.iter_mut();
        for (root, stale) in asking.chain(self.disks.asking_info.iter_mut()) {
            *stale |= !listed.contains(root);
        }
        if self.disks.known.len() != before {
            self.drives_updated(cx);
        }
    }

    /// 清單上這個磁碟要寫的事；什麼都還不知道是 `None`。
    fn drive_facts(disks: &Disks, location: &Path) -> Option<DriveFacts> {
        let root = drive_root(location)?;
        let space = disks.known.get(&root).copied();
        let info = disks.info.get(&root).cloned();
        (space.is_some() || info.is_some()).then_some(DriveFacts { space, info })
    }

    /// 查到的填進「本機」清單。
    fn apply_drive_facts(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(pane) = self.ws.pane_by_id(id) else {
            return;
        };
        if pane.location != Location::ThisPc {
            return;
        }
        let anchor = pane.listing.sort().column.is_drive();
        let anchor = anchor.then(|| self.anchor(id)).flatten();
        let disks = &self.disks;
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        let changed = pane
            .listing
            .set_drives(|location| Self::drive_facts(disks, location));
        if changed {
            if let Some(anchor) = anchor {
                self.keep_in_view(id, anchor);
            }
            cx.notify();
        }
    }

    /// 空間或硬體資訊有變：清單與預覽跟著換。
    fn drives_updated(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<u64> = self.panes.keys().copied().collect();
        for id in panes {
            self.apply_drive_facts(id, cx);
        }
        self.refresh_drive_preview(cx);
        cx.notify();
    }

    /// 「本機」列完：填已知的，格式與硬碟在背景重查（舊的先留著）。
    pub(crate) fn this_pc_listed(&mut self, id: u64, finished: bool, cx: &mut Context<Self>) {
        let Some(pane) = self.ws.pane_by_id(id) else {
            return;
        };
        if pane.location != Location::ThisPc {
            return;
        }
        if finished {
            let roots = pane.listing.all_entries().iter();
            let roots: Vec<PathBuf> = roots.filter_map(|e| drive_root(&e.location)).collect();
            self.ask_drive_info(roots, cx);
        }
        self.apply_drive_facts(id, cx);
    }

    /// 每個磁碟各問各的，一個沒回應不影響別的；還沒回來的不重複問。
    fn ask_drive_info(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        for root in roots {
            if self.disks.asking_info.contains_key(&root) {
                continue;
            }
            self.disks.asking_info.insert(root.clone(), false);
            let receiver = self.backend.drive_info(&root);
            cx.spawn(async move |this, cx| {
                let result = receiver.recv().await;
                let _ = this.update(cx, |main, cx| {
                    if main.disks.asking_info.remove(&root) == Some(true) {
                        // 問的期間磁碟換過了：重問。
                        main.ask_drive_info(vec![root], cx);
                        return;
                    }
                    let changed = match result.ok().and_then(Result::ok) {
                        Some(info) => {
                            let info = info.keeping(main.disks.info.get(&root));
                            main.disks.info.insert(root, info.clone()) != Some(info)
                        }
                        None => main.disks.info.remove(&root).is_some(),
                    };
                    if changed {
                        main.drives_updated(cx);
                    }
                });
            })
            .detach();
        }
    }

    fn ask_disks(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        for root in roots {
            let recent = self
                .disks
                .asked_at
                .get(&root)
                .is_some_and(|at| now.saturating_duration_since(*at) < AGAIN_AFTER);
            // 每個磁碟同時只問一次，卡住的才不會越疊越多執行緒。
            if recent || self.disks.asking.contains_key(&root) {
                continue;
            }
            self.disks.asking.insert(root.clone(), false);
            self.disks.asked_at.insert(root.clone(), now);
            let receiver = self.backend.disk_space(&root);
            let asked = root.clone();
            cx.spawn(async move |this, cx| {
                let result = receiver.recv().await;
                let _ = this.update(cx, |main, cx| {
                    if main.disks.asking.remove(&asked) == Some(true) {
                        // 這是換掉之前的答案。
                        if main.listed_drives().contains(&asked) {
                            main.disks.asked_at.remove(&asked);
                            main.ask_disks(vec![asked], cx);
                        }
                        return;
                    }
                    // 問的期間被拔掉的磁碟，晚到的答案不收。
                    let found = result
                        .ok()
                        .and_then(Result::ok)
                        .filter(|s| s.total > 0 && main.listed_drives().contains(&asked));
                    let changed = match found {
                        Some(space) => main.disks.known.insert(asked, space) != Some(space),
                        None => main.disks.known.remove(&asked).is_some(),
                    };
                    if changed {
                        main.drives_updated(cx);
                    }
                });
            })
            .detach();
            // 回得快的不用等逾時。
            if self.disks.known.contains_key(&root) {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TIMEOUT).await;
                    let _ = this.update(cx, |main, cx| {
                        if main.disks.asking.contains_key(&root)
                            && main.disks.known.remove(&root).is_some()
                        {
                            main.drives_updated(cx);
                        }
                    });
                })
                .detach();
            }
        }
    }

    /// 這個路徑所在磁碟的用量；還不知道就是 `None`。
    /// 給 AI 的 `state`：各磁碟剩多少。
    pub(crate) fn ai_drives(&self) -> Vec<fm_core::remote::StateDrive> {
        let mut drives: Vec<_> = self
            .disks
            .known
            .iter()
            .map(|(root, space)| fm_core::remote::StateDrive {
                drive: root.to_string_lossy().into_owned(),
                free: space.free,
                total: space.total,
            })
            .collect();
        drives.sort_by(|a, b| a.drive.cmp(&b.drive));
        drives
    }

    pub(crate) fn disk_of(&self, path: &Path) -> Option<DiskSpace> {
        self.disks.known.get(&drive_root(path)?).copied()
    }

    /// 訂閱插拔、掛載的通知。
    pub(crate) fn watch_drives(&mut self, cx: &mut Context<Self>) {
        let changes = self.backend.drive_changes();
        cx.spawn(async move |this, cx| {
            while let Ok(mut changed) = changes.recv().await {
                cx.background_executor().timer(MERGE).await;
                while let Ok(more) = changes.try_recv() {
                    changed |= more;
                }
                let alive = this.update(cx, |main, cx| main.drives_changed(changed, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 因為磁碟通知重列之後。`before` 是原本列著的磁碟與名稱，
    /// `mask` 是通知指到的磁碟代號。
    pub(crate) fn drives_relisted(
        &mut self,
        before: &[(PathBuf, Arc<str>)],
        mask: u32,
        cx: &mut Context<Self>,
    ) {
        let listed = self.listed_names();
        // 新出現的、換了名稱的、通知指到的；其他沿用已知的值，不去叫醒它們。
        let changed: Vec<PathBuf> = listed
            .iter()
            .filter(|drive| mask & letter_bit(&drive.0) != 0 || !before.contains(drive))
            .map(|(root, _)| root.clone())
            .collect();
        let now: Vec<PathBuf> = listed.into_iter().map(|(root, _)| root).collect();
        let before: Vec<PathBuf> = before.iter().map(|(root, _)| root.clone()).collect();
        self.forget_disks(&now, cx);
        // 硬碟可能換過：健康結果重查，路上的舊答案不收。
        self.health_query.forget();
        if let Some(preview) = self.preview.as_mut() {
            preview.health = Default::default();
        }
        for root in &changed {
            self.disks.known.remove(root);
            self.disks.asked_at.remove(root);
            self.disks.info.remove(root);
            if let Some(stale) = self.disks.asking.get_mut(root) {
                *stale = true;
            }
            if let Some(stale) = self.disks.asking_info.get_mut(root) {
                *stale = true;
            }
        }
        self.drives_updated(cx);
        self.ask_disks(changed, cx);

        let gone = |path: &Path| {
            drive_root(path).is_some_and(|root| before.contains(&root) && !now.contains(&root))
        };
        let panes: Vec<u64> = self.panes.keys().copied().collect();
        for id in panes {
            let lost = self.folder_of(id).is_some_and(|folder| gone(&folder));
            let this_pc = self
                .ws
                .pane_by_id(id)
                .is_some_and(|pane| pane.location == Location::ThisPc);
            // 監看已經自己發現的就不再處理一次。
            if lost && self.panes.get(&id).is_some_and(|ui| !ui.watch_lost) {
                self.folder_changed(id, true, cx);
            } else if this_pc {
                self.folder_changed(id, false, cx);
            }
        }
    }
}
