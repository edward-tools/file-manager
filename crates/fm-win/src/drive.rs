//! 磁碟的格式、實體硬碟與健康狀態。全部用一般權限、只問不寫；每個磁碟另開執行緒，
//! 卡住的不影響別的。先看電源狀態，休眠中的硬碟什麼都不查。

use std::ffi::c_void;
use std::path::PathBuf;

use fm_core::api::{FmError, Reply};
use fm_core::drive::{Bus, DriveInfo, Health, PhysicalDisk};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_FUNCTION, ERROR_NO_MEDIA_IN_DRIVE, ERROR_NOT_READY, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetVolumeInformationW,
    OPEN_EXISTING,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::Power::GetDevicePowerState;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VariantToString, VariantToUInt32};
use windows::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, WBEM_FLAG_CONNECT_USE_MAX_WAIT, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WbemLocator,
};
use windows::core::{BSTR, HRESULT, PCWSTR, w};

use crate::path::{from_wide, wide};
use crate::reply;

/// `CTL_CODE(IOCTL_VOLUME_BASE, 0, METHOD_BUFFERED, FILE_ANY_ACCESS)`。
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

pub(crate) fn start(root: PathBuf) -> Reply<DriveInfo> {
    reply::on_own_thread(move || query(&root))
}

pub(crate) fn health(disks: Vec<u32>) -> Reply<Vec<Health>> {
    // 這條執行緒已經初始化過 COM（STA），WMI 直接用，不可以再換模式。
    reply::on_own_thread(move || storage_health(&disks))
}

/// `C:\` 的 `C`。
fn letter(root: &std::path::Path) -> Option<char> {
    match root.as_os_str().as_encoded_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => Some(*letter as char),
        _ => None,
    }
}

fn query(root: &std::path::Path) -> Result<DriveInfo, FmError> {
    let Some(letter) = letter(root) else {
        return Ok(DriveInfo::default());
    };
    // SAFETY: 只影響本執行緒：空光碟機、空讀卡機不跳「磁碟機裡沒有磁片」。
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
    }
    let path = wide(format!("{letter}:\\"));
    // SAFETY: 以 0 結尾；只問本機的磁碟表。
    let kind = unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) };
    let network = kind == DRIVE_REMOTE;
    // 網路磁碟不查對方的硬體；光碟機寫類型就好。
    let (disks, failed) = if network || kind == DRIVE_CDROM {
        (Vec::new(), false)
    } else {
        hardware(disk_numbers(letter), physical)
    };
    // 問格式可能讓停著的硬碟轉起來：有休眠的就不問。
    let format = match disks.iter().any(|d| d.asleep) {
        true => Ok(None),
        false => format_of(&path),
    };
    // 沒放片不是查詢失敗：寫類型名稱就好。
    let no_media = format.as_ref().is_err_and(|&code| is_no_media(code));
    Ok(DriveInfo {
        network,
        format: format.ok().flatten(),
        disks,
        unreadable: failed && !no_media,
    })
}

fn is_no_media(code: HRESULT) -> bool {
    code == ERROR_NOT_READY.to_hresult() || code == ERROR_NO_MEDIA_IN_DRIVE.to_hresult()
}

/// 檔案系統名稱；鎖住的、沒放片的、連不上的回錯誤碼。
fn format_of(root: &[u16]) -> Result<Option<String>, HRESULT> {
    let mut name = [0u16; 64];
    // SAFETY: 路徑以 0 結尾；輸出長度由切片帶著。
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut name),
        )
    }
    .map_err(|e| e.code())?;
    Ok(Some(from_wide(&name).to_string_lossy().into_owned()).filter(|n| !n.is_empty()))
}

struct Device(HANDLE);

impl Device {
    /// 存取權 0：只問屬性，不讀寫內容。
    fn open(path: &str) -> Option<Self> {
        let path = wide(path);
        // SAFETY: 路徑以 0 結尾。
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            )
        }
        .ok()
        .map(Self)
    }

    /// 回傳值是裝置實際寫回的部分；超出的不可以拿來解讀。
    fn ask(
        &self,
        code: u32,
        input: Option<&STORAGE_PROPERTY_QUERY>,
    ) -> windows::core::Result<Vec<u8>> {
        // `u64` 陣列：對齊足夠。
        let mut out = [0u64; 128];
        let mut returned = 0u32;
        // SAFETY: 兩個緩衝區都活著，大小照傳。
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.map(|i| (i as *const STORAGE_PROPERTY_QUERY).cast::<c_void>()),
                input.map_or(0, |i| size_of_val(i) as u32),
                Some(out.as_mut_ptr().cast()),
                size_of_val(&out) as u32,
                Some(&mut returned),
                None,
            )
        }?;
        let bytes = out.iter().flat_map(|v| v.to_le_bytes());
        Ok(bytes.take(returned as usize).collect())
    }

    fn property(&self, id: STORAGE_PROPERTY_ID) -> Option<Vec<u8>> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: id,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        self.ask(IOCTL_STORAGE_QUERY_PROPERTY, Some(&query)).ok()
    }
}

/// 問一顆實體硬碟的幾件事。
trait Ask {
    /// 明確回報沒通電才算休眠；查不到電源狀態（很多裝置不支援）當作醒著。
    fn asleep(&self) -> bool;
    fn descriptor(&self) -> Option<Vec<u8>>;
    fn seek_penalty(&self) -> Option<Vec<u8>>;
    fn geometry(&self) -> Option<Vec<u8>>;
}

impl Ask for Device {
    fn asleep(&self) -> bool {
        let mut on = windows::core::BOOL(0);
        // SAFETY: 只問電源狀態。
        let known = unsafe { GetDevicePowerState(self.0, &mut on) };
        known.as_bool() && !on.as_bool()
    }

    fn descriptor(&self) -> Option<Vec<u8>> {
        self.property(StorageDeviceProperty)
    }

    fn seek_penalty(&self) -> Option<Vec<u8>> {
        self.property(StorageDeviceSeekPenaltyProperty)
    }

    fn geometry(&self) -> Option<Vec<u8>> {
        self.ask(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None).ok()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: 自己開的控制代碼，只關一次。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// 磁碟代號背後的實體硬碟。
#[derive(Debug, PartialEq)]
enum Extents {
    Disks(Vec<u32>),
    /// 背後沒有實體硬碟（記憶體磁碟之類的虛擬磁碟）。
    Virtual,
    Failed,
}

/// 這個磁碟代號在第幾號實體硬碟上（橫跨多顆就有多個）。
fn disk_numbers(letter: char) -> Extents {
    let Some(volume) = Device::open(&format!(r"\\.\{letter}:")) else {
        return Extents::Failed;
    };
    match volume.ask(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None) {
        Ok(data) => extents(&data).map_or(Extents::Failed, Extents::Disks),
        Err(error) if error.code() == ERROR_INVALID_FUNCTION.to_hresult() => Extents::Virtual,
        Err(_) => Extents::Failed,
    }
}

/// `VOLUME_DISK_EXTENTS`：開頭是幾段；每段 24 位元組，從 +8 開始，開頭是第幾號。
/// 長度裝不下宣告的段數就當讀不到。
fn extents(data: &[u8]) -> Option<Vec<u32>> {
    let count = u32_at(data, 0)? as usize;
    if count == 0 || count > data.len().saturating_sub(8) / 24 {
        return None;
    }
    let mut numbers: Vec<u32> = (0..count)
        .map(|i| u32_at(data, 8 + i * 24))
        .collect::<Option<_>>()?;
    numbers.sort_unstable();
    numbers.dedup();
    Some(numbers)
}

/// 一顆硬碟問到的結果。
#[derive(Debug, PartialEq)]
enum Found {
    Disk(PhysicalDisk),
    Virtual,
    Failed,
}

/// 每一顆各問一次；回傳說得出來的硬碟，以及有沒有哪裡問不到。
fn hardware(extents: Extents, each: impl Fn(u32) -> Found) -> (Vec<PhysicalDisk>, bool) {
    let numbers = match extents {
        Extents::Disks(numbers) => numbers,
        Extents::Virtual => return (Vec::new(), false),
        Extents::Failed => return (Vec::new(), true),
    };
    let mut failed = false;
    let disks = numbers
        .into_iter()
        .filter_map(|number| match each(number) {
            Found::Disk(disk) => Some(disk),
            Found::Virtual => None,
            Found::Failed => {
                failed = true;
                None
            }
        })
        .collect();
    (disks, failed)
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    bytes.try_into().ok().map(u32::from_le_bytes)
}

/// 偏移 0 是沒有這個字串；超出回傳長度的讀不到。兩種都是空的。
fn text_at(data: &[u8], offset: u32) -> String {
    if offset == 0 {
        return String::new();
    }
    let tail = data.get(offset as usize..).unwrap_or_default();
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    String::from_utf8_lossy(&tail[..end]).trim().to_owned()
}

/// `STORAGE_BUS_TYPE`。虛擬磁碟（14）與映像檔掛出來的（15）是 `None`。
fn bus_of(kind: u32) -> Option<Bus> {
    Some(match kind {
        1 => Bus::Scsi,
        3 => Bus::Ata,
        7 => Bus::Usb,
        8 => Bus::Raid,
        9 => Bus::Iscsi,
        10 => Bus::Sas,
        11 => Bus::Sata,
        12 => Bus::Sd,
        13 => Bus::Mmc,
        14 | 15 => return None,
        16 => Bus::Spaces,
        17 => Bus::Nvme,
        19 => Bus::Ufs,
        _ => Bus::Other,
    })
}

fn physical(number: u32) -> Found {
    match Device::open(&format!(r"\\.\PhysicalDrive{number}")) {
        Some(device) => describe(number, &device),
        None => Found::Failed,
    }
}

/// 第幾號實體硬碟是什麼。
/// 型號與類型是驅動程式記著的，問了不會讓硬碟轉。
fn describe(number: u32, device: &impl Ask) -> Found {
    // 先看電源：休眠中的其他什麼都不問。
    if device.asleep() {
        return Found::Disk(PhysicalDisk {
            number,
            asleep: true,
            ..PhysicalDisk::default()
        });
    }
    let Some(data) = device.descriptor() else {
        return Found::Failed;
    };
    // `STORAGE_DEVICE_DESCRIPTOR`：Removable +10、Vendor +12、Product +16、BusType +28。
    let (Some(kind), Some(vendor), Some(product)) =
        (u32_at(&data, 28), u32_at(&data, 12), u32_at(&data, 16))
    else {
        return Found::Failed;
    };
    let Some(bus) = bus_of(kind) else {
        return Found::Virtual;
    };
    let removable = data.get(10) == Some(&1);
    let model = format!("{} {}", text_at(&data, vendor), text_at(&data, product));
    // `DEVICE_SEEK_PENALTY_DESCRIPTOR`：IncursSeekPenalty +8。
    let solid_state = device
        .seek_penalty()
        .filter(|_| !removable)
        .and_then(|d| d.get(8).map(|&b| b == 0));
    Found::Disk(PhysicalDisk {
        number,
        model: model.trim().to_owned(),
        bus,
        solid_state,
        capacity: device.geometry().and_then(|d| capacity(&d)),
        asleep: false,
    })
}

fn capacity(data: &[u8]) -> Option<u64> {
    let at = std::mem::offset_of!(DISK_GEOMETRY_EX, DiskSize);
    let bytes = data.get(at..at + size_of::<u64>())?;
    let size = u64::from_le_bytes(bytes.try_into().ok()?);
    (size > 0).then_some(size)
}

/// 只問這幾顆，不列舉全部：其他硬碟不去碰。
fn health_query(disks: &[u32]) -> String {
    let wanted: Vec<String> = disks.iter().map(|d| format!("DeviceId='{d}'")).collect();
    format!(
        "SELECT DeviceId, HealthStatus FROM MSFT_PhysicalDisk WHERE {}",
        wanted.join(" OR ")
    )
}

/// Windows 儲存管理（`MSFT_PhysicalDisk`）回報的健康狀態，一般權限讀得到。
/// 呼叫的執行緒要先初始化過 COM。
fn storage_health(disks: &[u32]) -> Result<Vec<Health>, FmError> {
    let failed = |error: windows::core::Error| crate::error::from_windows(&error);
    if disks.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = vec![Health::Unknown; disks.len()];
    // SAFETY: 傳進去的字串與輸出變數在呼叫期間都活著。
    unsafe {
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
        let none = BSTR::new();
        let services = locator
            .ConnectServer(
                &BSTR::from(r"ROOT\Microsoft\Windows\Storage"),
                &none,
                &none,
                &none,
                // 服務沒回應時限時返回，不會一直等。
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &none,
                None,
            )
            .map_err(failed)?;
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .map_err(failed)?;
        let rows = services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(health_query(disks)),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .map_err(failed)?;
        loop {
            let mut row: [Option<IWbemClassObject>; 1] = [None];
            let mut count = 0;
            // 最多等 10 秒。
            let status = rows.Next(10_000, &mut row, &mut count);
            status.ok().map_err(failed)?;
            let Some(row) = row[0].take().filter(|_| count == 1) else {
                break;
            };
            let mut id = VARIANT::default();
            let mut status = VARIANT::default();
            row.Get(w!("DeviceId"), 0, &mut id, None, None)
                .map_err(failed)?;
            row.Get(w!("HealthStatus"), 0, &mut status, None, None)
                .map_err(failed)?;
            let mut text = [0u16; 32];
            if VariantToString(&id, &mut text).is_err() {
                continue;
            }
            let number = from_wide(&text).to_string_lossy().parse::<u32>().ok();
            if let Some(at) = disks.iter().position(|&d| Some(d) == number) {
                found[at] = health_of(VariantToUInt32(&status).ok());
            }
        }
    }
    Ok(found)
}

/// 0 正常、1 警告、2 不健康，其他是不知道。
fn health_of(status: Option<u32>) -> Health {
    match status {
        Some(0) => Health::Normal,
        Some(1 | 2) => Health::Warning,
        _ => Health::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `VOLUME_DISK_EXTENTS` 的位元組。
    fn volume(count: u32, numbers: &[u32]) -> Vec<u8> {
        let mut data = vec![0; 8 + numbers.len() * 24];
        data[..4].copy_from_slice(&count.to_le_bytes());
        for (i, number) in numbers.iter().enumerate() {
            data[8 + i * 24..][..4].copy_from_slice(&number.to_le_bytes());
        }
        data
    }

    #[test]
    fn a_volume_can_span_disks() {
        // 三段，其中兩段在同一顆。
        assert_eq!(extents(&volume(3, &[2, 0, 2])), Some(vec![0, 2]));
        assert_eq!(health_of(Some(2)), Health::Warning);
        assert_eq!(health_of(Some(5)), Health::Unknown);
        assert_eq!(bus_of(15), None);
    }

    #[test]
    fn a_short_answer_is_not_read_as_zeros() {
        // 回傳長度裝不下宣告的段數：不可以變成第 0 號。
        assert_eq!(extents(&[]), None);
        assert_eq!(extents(&volume(1, &[1])[..8]), None);
        assert_eq!(extents(&volume(2, &[1])), None);
        assert_eq!(capacity(&[0; 24]), None);
        // 尋道代價那一格沒回來：分不出類型，不是 SSD。
        let short = Fake {
            seek: Some(vec![0; 8]),
            ..Fake::awake()
        };
        let Found::Disk(disk) = describe(0, &short) else {
            panic!("要有硬碟");
        };
        assert_eq!(disk.solid_state, None);
        // 描述本身太短：當作讀不到。
        let short = Fake {
            descriptor: Some(vec![0; 20]),
            ..Fake::awake()
        };
        assert_eq!(describe(0, &short), Found::Failed);
        // 字串偏移超出回傳長度：那個字串讀不到。
        assert_eq!(text_at(&[b'A'; 8], 40), "");
    }

    #[derive(Default)]
    struct Fake {
        asleep: bool,
        descriptor: Option<Vec<u8>>,
        seek: Option<Vec<u8>>,
        asked: std::cell::Cell<u32>,
    }

    impl Fake {
        fn awake() -> Self {
            let mut descriptor = vec![0; 40];
            descriptor[28] = 17;
            Self {
                descriptor: Some(descriptor),
                ..Self::default()
            }
        }

        fn count<T>(&self, answer: T) -> T {
            self.asked.set(self.asked.get() + 1);
            answer
        }
    }

    impl Ask for Fake {
        fn asleep(&self) -> bool {
            self.asleep
        }
        fn descriptor(&self) -> Option<Vec<u8>> {
            self.count(self.descriptor.clone())
        }
        fn seek_penalty(&self) -> Option<Vec<u8>> {
            self.count(self.seek.clone())
        }
        fn geometry(&self) -> Option<Vec<u8>> {
            self.count(None)
        }
    }

    #[test]
    fn a_sleeping_disk_is_asked_nothing_but_its_power() {
        let sleeping = Fake {
            asleep: true,
            ..Fake::awake()
        };
        let Found::Disk(disk) = describe(3, &sleeping) else {
            panic!("要有硬碟");
        };
        assert!(disk.asleep && disk.model.is_empty() && disk.capacity.is_none());
        assert_eq!(sleeping.asked.get(), 0);
    }

    #[test]
    fn health_asks_only_for_the_chosen_disks() {
        assert!(health_query(&[1, 4]).ends_with("WHERE DeviceId='1' OR DeviceId='4'"));
    }

    #[test]
    fn a_failed_query_is_told_apart_from_a_virtual_disk() {
        let none = |_| Found::Virtual;
        assert!(hardware(Extents::Failed, none).1);
        assert!(!hardware(Extents::Virtual, none).1);
        assert!(!hardware(Extents::Disks(vec![0]), none).1);
        assert!(hardware(Extents::Disks(vec![0]), |_| Found::Failed).1);
    }

    /// 在這台經由畫面用的介面讀系統磁碟（手動跑，印出畫面上會寫的東西）。
    #[test]
    #[ignore = "實機"]
    fn print_this_machine() {
        use fm_core::api::Backend;

        let backend = crate::WindowsBackend::new();
        for letter in ['C', 'D'] {
            let root = PathBuf::from(format!(r"{letter}:\"));
            let info = backend.drive_info(&root).recv_blocking().unwrap().unwrap();
            let space = backend.disk_space(&root).recv_blocking().unwrap().unwrap();
            let numbers: Vec<u32> = info.disks.iter().map(|d| d.number).collect();
            let health = backend
                .drive_health(numbers)
                .recv_blocking()
                .unwrap()
                .map_err(|e| e.message);
            let facts = fm_core::drive::DriveFacts {
                space: Some(space),
                info: Some(info.clone()),
            };
            println!(
                "{letter}: {:.1}% {} {:?} {:?}\n   {info:?}\n   health {health:?}",
                fm_core::drive::used_fraction(space) * 100.,
                fm_core::drive::space_text(space),
                info.format,
                facts.disk_text("local"),
            );
            assert_eq!(health, Ok(vec![Health::Normal]));
        }
    }
}
