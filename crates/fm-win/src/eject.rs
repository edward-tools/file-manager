//! 退出 USB 隨身碟、外接硬碟、記憶卡。
//!
//! 一般的 USB 裝置：請 Windows 移除 USB 那一層，由它問過所有分割區與開著檔案的程式，
//! 不需要系統管理員權限。
//! 讀卡機的一個插槽（上層裝置底下還有別的磁碟）與非 USB 的記憶卡：只退那張卡
//! （`eject_card.rs`），不可以把整個讀卡機移除。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, Reply};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Parent, CM_Request_Device_EjectW, CR_SUCCESS, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows::core::PCWSTR;

use crate::path::wide;
use crate::reply;

/// 一個磁碟代號背後是什麼。
#[derive(Clone, Copy, Debug)]
struct Volume {
    letter: char,
    /// （裝置類型、第幾號）；問不到是 `None`。
    number: Option<(u32, u32)>,
    drive_type: u32,
    usb: bool,
    removable_media: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// 移除 USB 那一層裝置。
    Device,
    /// 只退這張卡。
    Card,
    Not,
}

/// `group` 是同一顆磁碟的所有代號；`other_disks` 是同一個上層裝置底下還有別的磁碟。
fn choose(group: &[Volume], system: char, other_disks: bool) -> Way {
    let system = system.to_ascii_uppercase();
    let removable =
        |v: &Volume| v.drive_type == DRIVE_REMOVABLE || (v.drive_type == DRIVE_FIXED && v.usb);
    if group.is_empty()
        || group
            .iter()
            .any(|v| v.letter.to_ascii_uppercase() == system)
        || !group.iter().all(removable)
    {
        Way::Not
    } else if !other_disks && group.iter().all(|v| v.usb) {
        Way::Device
    } else if group.iter().all(|v| v.removable_media) {
        Way::Card
    } else {
        Way::Not
    }
}

fn system_letter() -> char {
    std::env::var("SystemDrive")
        .ok()
        .and_then(|drive| drive.chars().next())
        .unwrap_or('C')
}

pub(crate) fn start(root: &Path) -> Reply<()> {
    let letter = letter(root);
    reply::on_own_thread(move || match letter {
        Some(letter) => eject(letter),
        None => Err(not_ejectable()),
    })
}

/// 退出 `root` 會一起消失的磁碟代號（同一顆磁碟的所有分割區）。
pub(crate) fn drive_group(root: &Path) -> Reply<Vec<PathBuf>> {
    let root = root.to_path_buf();
    reply::on_own_thread(move || {
        Ok(match letter(&root) {
            Some(letter) => group_of(letter)
                .iter()
                .map(|v| PathBuf::from(format!("{}:\\", v.letter)))
                .collect(),
            None => vec![root],
        })
    })
}

fn error(kind: ErrorKind, message: &str) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: None,
    }
}

fn not_ejectable() -> FmError {
    error(
        ErrorKind::Unsupported,
        fm_core::t!(win::device::not_ejectable),
    )
}

fn letter(root: &Path) -> Option<char> {
    let text = root.to_str()?;
    let mut chars = text.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    (letter.is_ascii_alphabetic() && matches!(chars.as_str(), ":" | r":\")).then_some(letter)
}

/// 本機的卸除式或固定磁碟才問；網路磁碟、光碟不碰。
fn volume(letter: char) -> Option<Volume> {
    let root = wide(format!("{letter}:\\"));
    // SAFETY: root 以 0 結尾。
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    if drive_type != DRIVE_REMOVABLE && drive_type != DRIVE_FIXED {
        return None;
    }
    // 存取權 0：只問裝置資料，不需要權限、不會叫醒磁碟。
    let device = Device::open(&format!(r"\\.\{letter}:"), 0);
    let described = device.as_ref().and_then(Device::describe);
    Some(Volume {
        letter,
        number: device.as_ref().and_then(Device::number),
        drive_type,
        usb: described.is_some_and(|(usb, _)| usb),
        // 問不到的卸除式磁碟（空的插槽）照卸除式算。
        removable_media: described.map_or(drive_type == DRIVE_REMOVABLE, |(_, media)| media),
    })
}

/// 跟 `letter` 同一顆磁碟的所有代號（含自己）。
fn group_of(letter: char) -> Vec<Volume> {
    let Some(mine) = volume(letter) else {
        return Vec::new();
    };
    if mine.number.is_none() {
        return vec![mine];
    }
    // SAFETY: 沒有參數。
    let drives = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|bit| drives & (1 << bit) != 0)
        .map(|bit| char::from(b'A' + bit))
        .filter_map(|other| {
            if other == letter {
                return Some(mine);
            }
            volume(other).filter(|v| v.number == mine.number)
        })
        .collect()
}

/// 側欄要不要給「退出」：跟真的退出同一個判斷。只在磁碟清單更新時問（[`crate::places`]）。
pub(crate) fn is_removable(letter: char) -> bool {
    judge(&group_of(letter.to_ascii_uppercase())).0 != Way::Not
}

/// 這一組代號要怎麼退，以及它在裝置樹上的位置。
fn judge(group: &[Volume]) -> (Way, Option<Disk>) {
    let system = system_letter();
    // 怎麼都退不掉的（內接磁碟）不用去翻裝置樹。
    if choose(group, system, false) == Way::Not {
        return (Way::Not, None);
    }
    let disk = group
        .first()
        .and_then(|v| v.number)
        .and_then(|(_, number)| usb_disk(number));
    let way = choose(group, system, disk.is_some_and(|d| d.other_disks));
    (way, disk)
}

fn eject(letter: char) -> Result<(), FmError> {
    let group = group_of(letter);
    let (way, disk) = judge(&group);
    match way {
        Way::Device => match disk {
            Some(disk) if remove(disk.parent) => Ok(()),
            Some(_) => Err(error(ErrorKind::InUse, fm_core::t!(win::device::in_use))),
            None => Err(error(ErrorKind::Other, fm_core::t!(win::device::not_found))),
        },
        Way::Card => {
            let letters: Vec<char> = group.iter().map(|v| v.letter).collect();
            crate::eject_card::eject(&letters)
        }
        Way::Not => Err(not_ejectable()),
    }
}

pub(crate) struct Device(HANDLE);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: 自己開的，只關一次。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Device {
    pub(crate) fn open(path: &str, access: u32) -> Option<Self> {
        let path = wide(path);
        // SAFETY: path 以 0 結尾。
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            )
        }
        .ok()
        .map(Device)
    }

    pub(crate) fn control(&self, code: u32) -> bool {
        // 沒有 overlapped 時，回傳長度的位置一定要給。
        let mut returned = 0u32;
        // SAFETY: 沒有輸入與輸出緩衝區。
        unsafe { DeviceIoControl(self.0, code, None, 0, None, 0, Some(&mut returned), None) }
            .is_ok()
    }

    pub(crate) fn send<T>(&self, code: u32, input: &T) -> bool {
        let mut returned = 0u32;
        // SAFETY: 輸入是活著的 T，大小照傳。
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                Some((input as *const T).cast::<c_void>()),
                size_of::<T>() as u32,
                None,
                0,
                Some(&mut returned),
                None,
            )
        }
        .is_ok()
    }

    fn ask<I, O: Default>(&self, code: u32, input: Option<&I>) -> Option<O> {
        let mut out = O::default();
        let mut returned = 0u32;
        // SAFETY: 兩個緩衝區都活著，大小照傳。
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.map(|i| (i as *const I).cast::<c_void>()),
                input.map_or(0, |_| size_of::<I>() as u32),
                Some((&raw mut out).cast::<c_void>()),
                size_of::<O>() as u32,
                Some(&mut returned),
                None,
            )
        }
        .ok()?;
        Some(out)
    }

    /// （接在 USB 上、媒體抽得走）。
    fn describe(&self) -> Option<(bool, bool)> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        let found: STORAGE_DEVICE_DESCRIPTOR =
            self.ask(IOCTL_STORAGE_QUERY_PROPERTY, Some(&query))?;
        Some((found.BusType == BusTypeUsb, found.RemovableMedia))
    }

    fn number(&self) -> Option<(u32, u32)> {
        let found: STORAGE_DEVICE_NUMBER =
            self.ask::<(), _>(IOCTL_STORAGE_GET_DEVICE_NUMBER, None)?;
        Some((found.DeviceType, found.DeviceNumber))
    }
}

#[derive(Clone, Copy)]
struct Disk {
    /// 磁碟上面那一層裝置節點。
    parent: u32,
    /// 那一層底下還有別的磁碟（讀卡機的其他插槽、雙槽的硬碟座）。
    other_disks: bool,
}

/// 目前在的每一顆磁碟：（裝置節點、第幾號）。
fn disks() -> Vec<(u32, Option<(u32, u32)>)> {
    let mut found = Vec::new();
    // SAFETY: 只列目前在的磁碟裝置。
    let Ok(set) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_DISK),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }) else {
        return found;
    };
    for index in 0.. {
        let mut face = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: set 有效、face 的大小已填。
        if unsafe {
            SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVINTERFACE_DISK, index, &mut face)
        }
        .is_err()
        {
            break;
        }
        // u64 陣列：對齊足夠。
        let mut buffer = [0u64; 512];
        let detail = buffer
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        let mut info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: 緩衝區夠大且大小照傳；cbSize 是結構固定部分的大小。
        let got = unsafe {
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &face,
                Some(detail),
                size_of_val(&buffer) as u32,
                None,
                Some(&mut info),
            )
        };
        if got.is_err() {
            continue;
        }
        // SAFETY: DevicePath 是以 0 結尾的字串，在緩衝區裡。
        let path = unsafe { PCWSTR((&raw const (*detail).DevicePath).cast()).to_string() };
        let number = path
            .ok()
            .and_then(|path| Device::open(&path, 0))
            .and_then(|disk| disk.number());
        found.push((info.DevInst, number));
    }
    // SAFETY: 自己建的清單，只放一次。
    let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
    found
}

fn parent_of(node: u32) -> Option<u32> {
    let mut parent = 0u32;
    // SAFETY: node 是剛列到的裝置節點。
    (unsafe { CM_Get_Parent(&mut parent, node, 0) } == CR_SUCCESS).then_some(parent)
}

/// 第幾號實體磁碟在裝置樹上的位置。
fn usb_disk(number: u32) -> Option<Disk> {
    let disks = disks();
    let (node, mine) = disks
        .iter()
        .find(|(_, found)| found.is_some_and(|(_, n)| n == number))?;
    let parent = parent_of(*node)?;
    let other_disks = disks
        .iter()
        .any(|(other, found)| other != node && found != mine && parent_of(*other) == Some(parent));
    Some(Disk {
        parent,
        other_disks,
    })
}

/// 請 Windows 移除整個裝置。有程式開著上面的檔案時它會拒絕。
fn remove(device: u32) -> bool {
    // 剛放掉的監看可能還沒收完：多試幾次。
    (0..5).any(|attempt| {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(300));
        }
        let mut veto = [0u16; 260];
        let mut kind = Default::default();
        // SAFETY: 緩衝區長度由切片帶著；被否決時系統不會另外跳視窗。
        let done = unsafe { CM_Request_Device_EjectW(device, Some(&mut kind), Some(&mut veto), 0) };
        done == CR_SUCCESS && kind.0 == 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(letter: char, drive_type: u32, usb: bool, removable_media: bool) -> Volume {
        Volume {
            letter,
            number: Some((7, 1)),
            drive_type,
            usb,
            removable_media,
        }
    }

    #[test]
    fn which_way_each_kind_of_drive_is_ejected() {
        let stick = drive('E', DRIVE_REMOVABLE, true, true);
        let hard = drive('F', DRIVE_FIXED, true, false);
        let internal = drive('D', DRIVE_FIXED, false, false);
        let built_in_card = drive('G', DRIVE_REMOVABLE, false, true);
        assert_eq!(choose(&[stick], 'C', false), Way::Device);
        assert_eq!(
            choose(&[hard, drive('H', DRIVE_FIXED, true, false)], 'C', false),
            Way::Device
        );
        // 讀卡機還有別的插槽：只退這張卡。
        assert_eq!(choose(&[stick], 'C', true), Way::Card);
        assert_eq!(choose(&[built_in_card], 'C', false), Way::Card);
        // 雙槽硬碟座：不能整個移除，硬碟也沒有「只退媒體」。
        assert_eq!(choose(&[hard], 'C', true), Way::Not);
        assert_eq!(choose(&[internal], 'C', false), Way::Not);
        assert_eq!(choose(&[], 'C', false), Way::Not);
        // 同一顆上只要有一個分割區是系統碟（大小寫不分）或不可抽換，整顆都不退。
        assert_eq!(
            choose(&[hard, drive('C', DRIVE_FIXED, true, false)], 'c', false),
            Way::Not
        );
        assert_eq!(
            choose(&[drive('e', DRIVE_REMOVABLE, true, true)], 'E', false),
            Way::Not
        );
        assert_eq!(choose(&[hard, internal], 'C', false), Way::Not);
    }

    #[test]
    fn the_system_drive_is_never_ejected() {
        // 只問不動：系統磁碟在任何一步之前就被擋下。
        assert!(!is_removable('C'));
        assert_eq!(letter(Path::new(r"e:\")), Some('E'));
        assert_eq!(letter(Path::new(r"E:\資料夾")), None);
        let refused = start(Path::new(r"C:\")).recv_blocking().unwrap();
        assert_eq!(refused.unwrap_err().kind, ErrorKind::Unsupported);
    }
}
