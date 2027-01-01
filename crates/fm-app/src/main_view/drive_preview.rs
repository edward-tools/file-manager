//! 在「本機」頁選一顆磁碟時，預覽寫什麼。健康狀態只有預覽開著時才問。

use std::collections::HashMap;

use fm_core::api::{Entry, Location};
use fm_core::drive::{Health, PhysicalDisk, space_text};
use fm_core::format::size_text;
use gpui_kit::*;

use super::Main;
use super::preview::PreviewBody;

/// 背景的健康查詢：整個視窗同時只有一個。
#[derive(Default)]
pub(crate) struct HealthQuery {
    running: bool,
    /// 磁碟插拔過幾次；之前問的答案不收。
    generation: u64,
}

impl HealthQuery {
    pub(super) fn forget(&mut self) {
        self.generation += 1;
    }
}

#[derive(Default)]
pub(crate) struct DriveHealth {
    /// 問過哪幾顆。
    asked: Vec<u32>,
    found: HashMap<u32, Health>,
}

type Rows = Vec<(&'static str, SharedString)>;

/// 同一顆硬碟上的其他磁碟代號（`D:`）。
fn others(all: &[Entry], entry: &Entry, disk: u32) -> String {
    let mut found: Vec<String> = all
        .iter()
        .filter(|other| other.location != entry.location)
        .filter(|other| {
            let info = other.drive.as_ref().and_then(|d| d.info.as_ref());
            info.is_some_and(|i| i.disks.iter().any(|d| d.number == disk))
        })
        .map(|other| {
            let root = other.location.to_string_lossy();
            root.trim_end_matches('\\').to_owned()
        })
        .collect();
    found.sort();
    match found.is_empty() {
        true => fm_core::t!(app_list::drive::none).to_owned(),
        false => found.join(" "),
    }
}

fn disk_rows(rows: &mut Rows, disk: &PhysicalDisk, others: String, health: Option<&Health>) {
    if !disk.model.is_empty() {
        rows.push((
            fm_core::t!(app_list::drive::model),
            disk.model.clone().into(),
        ));
    }
    if let Some(media) = disk.media_text() {
        rows.push((fm_core::t!(app_list::preview::kind), media.into()));
    }
    if !disk.bus.text().is_empty() {
        rows.push((fm_core::t!(app_list::drive::bus), disk.bus.text().into()));
    }
    if let Some(capacity) = disk.capacity {
        let text = size_text(capacity).into();
        rows.push((fm_core::t!(app_list::drive::capacity), text));
    }
    rows.push((fm_core::t!(app_list::drive::others), others.into()));
    // 休眠中的不問，也不寫。
    if disk.asleep {
        return;
    }
    let health = match health {
        Some(health) => health.text(),
        None => fm_core::t!(app_list::drive::reading),
    };
    rows.push((fm_core::t!(app_list::drive::health), health.into()));
}

fn rows(all: &[Entry], entry: &Entry, health: &DriveHealth) -> Rows {
    let mut rows = Rows::new();
    let facts = entry.drive.as_deref();
    let info = facts.and_then(|f| f.info.as_ref());
    match info {
        Some(info) if !info.disks.is_empty() => {
            let count = info.disks.len();
            for (at, disk) in info.disks.iter().enumerate() {
                // 橫跨幾顆就逐顆寫。
                if count > 1 {
                    let nth = fm_core::t!(app_list::drive::nth(at + 1, count));
                    rows.push((fm_core::t!(app_list::drive::disk), nth.into()));
                }
                let others = others(all, entry, disk.number);
                disk_rows(&mut rows, disk, others, health.found.get(&disk.number));
            }
        }
        // 沒有硬碟可說的（網路磁碟、光碟機、虛擬磁碟）只寫類型。
        _ => {
            let kind = match info {
                Some(info) if info.network => fm_core::t!(app_list::drive::network).into(),
                _ => SharedString::from(entry.type_name.to_string()),
            };
            rows.push((fm_core::t!(app_list::preview::kind), kind));
        }
    }
    if let Some(format) = facts.and_then(|f| f.format()) {
        let format = SharedString::from(format.to_owned());
        rows.push((fm_core::t!(app_list::drive::format), format));
    }
    if let Some(space) = facts.and_then(|f| f.space) {
        let text = space_text(space).into();
        rows.push((fm_core::t!(app_list::drive::free_total), text));
    }
    rows
}

impl Main {
    /// 磁碟預覽開著時，照清單上最新的資訊重寫；還沒問過健康狀態的硬碟去問。
    pub(crate) fn refresh_drive_preview(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let pane = self.ws.pane();
        if !matches!(state.body, PreviewBody::Drive) || pane.location != Location::ThisPc {
            return;
        }
        let all = pane.listing.all_entries();
        let Some(entry) = all.iter().find(|e| e.location == state.path) else {
            return;
        };
        let info = entry.drive.as_ref().and_then(|d| d.info.as_ref());
        let awake: Vec<u32> = info
            .map(|info| info.disks.iter().filter(|d| !d.asleep))
            .into_iter()
            .flatten()
            .map(|d| d.number)
            .collect();
        state.facts = rows(all, entry, &state.health);
        cx.notify();
        // 已經有一個在查：等它回來再看現在要查哪幾顆。
        if awake.is_empty() || awake == state.health.asked || self.health_query.running {
            return;
        }
        self.health_query.running = true;
        let generation = self.health_query.generation;
        let receiver = self.backend.drive_health(awake.clone());
        cx.spawn(async move |this, cx| {
            let found = receiver.recv().await.ok().and_then(Result::ok);
            let _ = this.update(cx, |main, cx| {
                main.health_query.running = false;
                if main.health_query.generation == generation
                    && let Some(state) = main.preview.as_mut()
                {
                    // 問不到的當作讀不到。
                    let mut found = found.unwrap_or_default().into_iter();
                    state.health = DriveHealth {
                        found: awake
                            .iter()
                            .map(|&disk| (disk, found.next().unwrap_or_default()))
                            .collect(),
                        asked: awake,
                    };
                }
                main.refresh_drive_preview(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use fm_core::drive::PhysicalDisk;

    use super::{Rows, disk_rows};

    #[test]
    fn a_sleeping_disk_has_no_health_row() {
        let disk = PhysicalDisk {
            asleep: true,
            ..PhysicalDisk::default()
        };
        let mut rows = Rows::new();
        disk_rows(&mut rows, &disk, "無".into(), None);
        let health = fm_core::t!(app_list::drive::health);
        assert!(rows.iter().all(|row| row.0 != health), "{rows:?}");
    }
}
