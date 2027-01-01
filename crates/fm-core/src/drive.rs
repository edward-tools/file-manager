//! 「本機」頁、預覽與側欄要寫的磁碟資訊。

use std::cmp::Ordering;

use crate::api::DiskSpace;
use crate::format::size_text;
use crate::t;

/// 實體硬碟接在哪裡。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bus {
    Nvme,
    Sata,
    Ata,
    Usb,
    Sas,
    Scsi,
    Raid,
    Iscsi,
    Sd,
    Mmc,
    Ufs,
    /// Windows 的儲存空間。
    Spaces,
    #[default]
    Other,
}

impl Bus {
    pub fn text(self) -> &'static str {
        match self {
            Bus::Nvme => "NVMe",
            Bus::Sata => "SATA",
            Bus::Ata => "ATA",
            Bus::Usb => "USB",
            Bus::Sas => "SAS",
            Bus::Scsi => "SCSI",
            Bus::Raid => "RAID",
            Bus::Iscsi => "iSCSI",
            Bus::Sd => "SD",
            Bus::Mmc => "MMC",
            Bus::Ufs => "UFS",
            Bus::Spaces => t!(app_list::drive::spaces),
            Bus::Other => "",
        }
    }
}

/// 一顆實體硬碟。虛擬磁碟、掛載的映像不算。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhysicalDisk {
    /// Windows 給的第幾號。
    pub number: u32,
    /// 不含序號。
    pub model: String,
    pub bus: Bus,
    /// `Some(true)` 是 SSD；分不出來、抽換式媒體是 `None`。
    pub solid_state: Option<bool>,
    pub capacity: Option<u64>,
    /// 休眠中：沒有為了查它叫醒。
    pub asleep: bool,
}

impl PhysicalDisk {
    /// 「SSD」「傳統硬碟」；分不出來是 `None`。
    pub fn media_text(&self) -> Option<&'static str> {
        self.solid_state.map(|solid| match solid {
            true => "SSD",
            false => t!(app_list::drive::hdd),
        })
    }

    /// 「NVMe SSD」。
    pub fn kind_text(&self) -> String {
        let words = [self.bus.text(), self.media_text().unwrap_or_default()];
        let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
        words.join(" ")
    }
}

/// 一個磁碟代號查到的東西。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveInfo {
    pub network: bool,
    /// `NTFS`、`exFAT`…；讀不到是 `None`。
    pub format: Option<String>,
    /// 橫跨幾顆就有幾個；沒有實體硬碟可說的是空的。
    pub disks: Vec<PhysicalDisk>,
    /// 一般磁碟但硬體查詢失敗：和「本來就沒有實體硬碟」分開。
    pub unreadable: bool,
}

impl DriveInfo {
    /// 同一個磁碟代號重查到的結果。休眠中的硬碟這次什麼都沒問，
    /// 醒著時查到的同一顆沿用，只記下它睡了。
    pub fn keeping(mut self, old: Option<&DriveInfo>) -> DriveInfo {
        let Some(old) = old else {
            return self;
        };
        let mut kept = false;
        for disk in self.disks.iter_mut().filter(|d| d.asleep) {
            if let Some(known) = old.disks.iter().find(|d| d.number == disk.number) {
                *disk = PhysicalDisk {
                    asleep: true,
                    ..known.clone()
                };
                kept = true;
            }
        }
        if kept && self.format.is_none() {
            self.format.clone_from(&old.format);
        }
        self
    }
}

/// Windows 回報的健康狀態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Health {
    Normal,
    Warning,
    #[default]
    Unknown,
}

impl Health {
    pub fn text(self) -> &'static str {
        match self {
            Health::Normal => t!(app_list::drive::healthy),
            Health::Warning => t!(app_list::drive::warning),
            Health::Unknown => t!(app_list::drive::unreadable),
        }
    }
}

/// 清單上一顆磁碟背景查到的事；還沒查到的是 `None`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveFacts {
    pub space: Option<DiskSpace>,
    pub info: Option<DriveInfo>,
}

/// 用掉的比例（0 到 1）。
pub fn used_fraction(space: DiskSpace) -> f32 {
    if space.total == 0 {
        return 0.;
    }
    1. - (space.free.min(space.total) as f64 / space.total as f64) as f32
}

/// `377 GB／921 GB`
pub fn space_text(space: DiskSpace) -> String {
    t!(app_list::drive::space(
        &size_text(space.free),
        &size_text(space.total)
    ))
}

impl DriveFacts {
    pub fn format(&self) -> Option<&str> {
        self.info.as_ref()?.format.as_deref()
    }

    /// 「硬碟」欄。`type_name` 是沒有實體硬碟可說時的類型名稱。
    /// 還沒查到、查詢失敗、休眠中沒查的是 `None`。
    pub fn disk_text(&self, type_name: &str) -> Option<String> {
        let info = self.info.as_ref()?;
        if info.network {
            return Some(t!(app_list::drive::network).to_owned());
        }
        if info.disks.is_empty() {
            return (!info.unreadable).then(|| type_name.to_owned());
        }
        let each: Vec<String> = info
            .disks
            .iter()
            .filter_map(|disk| {
                let kind = disk.kind_text();
                match (disk.model.is_empty(), kind.is_empty()) {
                    (true, true) => None,
                    (true, false) => Some(kind),
                    (false, true) => Some(disk.model.clone()),
                    (false, false) => Some(t!(app_list::drive::model_and_kind(&disk.model, &kind))),
                }
            })
            .collect();
        (!each.is_empty()).then(|| each.join(t!(app_list::drive::and)))
    }
}

/// 讀不到的（`None`）不管遞增遞減都排最後；兩個都有才照 `descending` 反過來。
pub(crate) fn known_first<T>(
    a: Option<T>,
    b: Option<T>,
    descending: bool,
    order: impl FnOnce(&T, &T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = order(&a, &b);
            if descending { order.reverse() } else { order }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(model: &str, bus: Bus, solid_state: Option<bool>) -> PhysicalDisk {
        PhysicalDisk {
            model: model.into(),
            bus,
            solid_state,
            ..PhysicalDisk::default()
        }
    }

    #[test]
    fn a_sleeping_disk_keeps_what_was_read_while_awake() {
        let info = |format: Option<&str>, disk: PhysicalDisk| DriveInfo {
            format: format.map(str::to_owned),
            disks: vec![disk],
            ..DriveInfo::default()
        };
        let known = PhysicalDisk {
            number: 1,
            capacity: Some(1 << 40),
            ..disk("A", Bus::Sata, Some(false))
        };
        let awake = info(Some("NTFS"), known.clone());
        let asleep = |number| {
            info(
                None,
                PhysicalDisk {
                    number,
                    asleep: true,
                    ..PhysicalDisk::default()
                },
            )
        };
        let mut want = awake.clone();
        want.disks[0].asleep = true;
        assert_eq!(asleep(1).keeping(Some(&awake)), want);
        // 編號不同就是別顆。
        assert_eq!(asleep(2).keeping(Some(&awake)), asleep(2));
        // 一開始就睡著：沒有舊的可沿用。
        assert_eq!(asleep(1).keeping(None), asleep(1));
    }

    #[test]
    fn what_the_disk_column_says() {
        let mut facts = DriveFacts::default();
        assert_eq!(facts.disk_text("本機磁碟"), None);
        let mut info = DriveInfo::default();
        facts.info = Some(info.clone());
        assert_eq!(facts.disk_text("光碟機").as_deref(), Some("光碟機"));
        info.disks = vec![disk("A", Bus::Nvme, Some(true)), disk("B", Bus::Usb, None)];
        facts.info = Some(info.clone());
        assert_eq!(
            facts.disk_text("本機磁碟").as_deref(),
            Some("A，NVMe SSD；B，USB")
        );
        // 查詢失敗、休眠中沒查的留空，不寫類型名稱。
        let failed = DriveInfo {
            unreadable: true,
            ..DriveInfo::default()
        };
        let asleep = DriveInfo {
            disks: vec![PhysicalDisk {
                asleep: true,
                ..PhysicalDisk::default()
            }],
            ..DriveInfo::default()
        };
        for silent in [failed, asleep] {
            let facts = DriveFacts {
                info: Some(silent),
                ..DriveFacts::default()
            };
            assert_eq!(facts.disk_text("本機磁碟"), None);
        }
        info.network = true;
        facts.info = Some(info);
        assert_eq!(facts.disk_text("網路磁碟機").as_deref(), Some("網路磁碟"));
    }
}
