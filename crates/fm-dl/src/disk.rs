//! 這個程式對磁碟做的事都在這裡。原則：只用「不存在才建立」；
//! 改名與刪除一律對著已經開啟、核對過檔案 ID 的控制代碼做，不覆蓋任何東西。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FILE_SET_SPARSE_BUFFER, FSCTL_SET_SPARSE};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};
use windows::core::HSTRING;

const GENERIC_READ_WRITE: u32 = 0xC000_0000;
const DELETE_ACCESS: u32 = 0x0001_0000;
const NAMED_STREAMS: u32 = 0x0004_0000;
pub const DISK_FULL: [i32; 2] = [39, 112];

/// 可以在測試裡換掉的部分（模擬磁碟滿）。
pub trait Disk: Send + Sync {
    fn free_space(&self, folder: &Path) -> io::Result<u64>;
    fn write_at(&self, file: &File, mut offset: u64, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let written = file.seek_write(data, offset)?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            offset += written as u64;
            data = &data[written..];
        }
        Ok(())
    }

    /// 這個資料夾所在的磁碟做得到什麼。
    fn volume(&self, folder: &Path) -> io::Result<Volume> {
        volume(folder)
    }

    /// 標記「來自網際網路」。
    fn mark(&self, file_path: &Path, origin: &str) -> io::Result<()> {
        mark_from_internet(file_path, origin)
    }
}

/// 磁碟的檔案系統能力。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    /// 支援資料流（存得了 `Zone.Identifier`）。
    pub streams: bool,
    /// 單一檔案的上限（FAT、FAT32）。
    pub max_file: Option<u64>,
    /// 沒有稀疏檔（FAT、FAT32、exFAT）：跳著寫會先把中間補零，只能從頭依序寫。
    pub sequential: bool,
}

impl Volume {
    /// `system` 是檔案系統名稱，`flags` 是 `GetVolumeInformationW` 的旗標。
    pub fn new(system: &str, flags: u32) -> Volume {
        Volume {
            streams: flags & NAMED_STREAMS != 0,
            max_file: matches!(system, "FAT" | "FAT32").then_some(u64::from(u32::MAX)),
            sequential: matches!(system, "FAT" | "FAT32" | "exFAT"),
        }
    }
}

fn volume_root(folder: &Path) -> Option<HSTRING> {
    let mut root = [0u16; 261];
    // SAFETY: 輸出緩衝區長度由切片帶入。
    unsafe { GetVolumePathNameW(&HSTRING::from(folder.as_os_str()), &mut root) }.ok()?;
    let end = root.iter().position(|&c| c == 0).unwrap_or(0);
    Some(HSTRING::from_wide(&root[..end]))
}

fn volume(folder: &Path) -> io::Result<Volume> {
    let root = volume_root(folder).ok_or_else(io::Error::last_os_error)?;
    let mut flags = 0u32;
    let mut system = [0u16; 32];
    // SAFETY: root 有效；旗標與名稱緩衝區在呼叫期間有效。
    unsafe { GetVolumeInformationW(&root, None, None, None, Some(&mut flags), Some(&mut system)) }?;
    let end = system.iter().position(|&c| c == 0).unwrap_or(0);
    Ok(Volume::new(
        &String::from_utf16_lossy(&system[..end]),
        flags,
    ))
}

pub struct RealDisk;

impl Disk for RealDisk {
    fn free_space(&self, folder: &Path) -> io::Result<u64> {
        let mut free = 0u64;
        // SAFETY: 路徑字串與輸出變數在呼叫期間有效。
        unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(folder.as_os_str()),
                Some(&mut free),
                None,
                None,
            )
        }?;
        Ok(free)
    }
}

/// 稀疏檔：跳著寫不用先把中間補零（大檔多線下載在傳統硬碟上會停很久）。
/// 全部寫完之後可以再關掉。
pub fn set_sparse(file: &File, sparse: bool) -> io::Result<()> {
    let info = FILE_SET_SPARSE_BUFFER { SetSparse: sparse };
    let mut returned = 0u32;
    // SAFETY: 控制代碼可寫；輸入結構大小正確，沒有輸出。
    unsafe {
        DeviceIoControl(
            handle(file),
            FSCTL_SET_SPARSE,
            Some(std::ptr::from_ref(&info).cast()),
            size_of::<FILE_SET_SPARSE_BUFFER>() as u32,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }?;
    Ok(())
}

/// 這個檔實際占了磁碟多少位元組。
pub fn allocated(file: &File) -> io::Result<u64> {
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: 控制代碼由 file 持有；輸出結構大小正確。
    unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileStandardInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    }?;
    Ok(u64::try_from(info.AllocationSize).unwrap_or(0))
}

/// 同一顆磁碟區上唯一辨識一個檔案。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileId {
    pub volume: u32,
    pub index: u64,
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

pub fn file_id(file: &File) -> io::Result<FileId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: 控制代碼由 file 持有，輸出結構在呼叫期間有效。
    unsafe { GetFileInformationByHandle(handle(file), &mut info) }?;
    Ok(FileId {
        volume: info.dwVolumeSerialNumber,
        index: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
    })
}

/// 別人可以讀，但不能寫、不能改名、不能刪。
fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .access_mode(GENERIC_READ_WRITE | DELETE_ACCESS)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    options
}

pub fn create_new(path: &Path) -> io::Result<File> {
    options().create_new(true).open(path)
}

/// 開記錄裡的那個檔；不是同一個檔案 ID 就當作不在。
pub fn open_same(path: &Path, expected: FileId) -> io::Result<File> {
    let file = options().open(path)?;
    if file_id(&file)? != expected {
        return Err(io::Error::other(fm_core::download::Note::Replaced.code()));
    }
    Ok(file)
}

/// 刪掉「這個控制代碼指到的那個檔」，不靠路徑，所以不會刪錯。
pub fn delete(file: File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: 控制代碼有 DELETE 權限；結構大小正確。
    unsafe {
        SetFileInformationByHandle(
            handle(&file),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }?;
    Ok(())
}

/// 改成 `target`；已經有同名就回 `false`，絕不覆蓋。
pub fn rename_new(file: &File, target: &Path) -> io::Result<bool> {
    let name: Vec<u16> = target.as_os_str().encode_wide().collect();
    let bytes = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    // 用 u64 配置，確保結構需要的對齊。
    let mut buffer = vec![0u64; bytes.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: 緩衝區足以放結構加上整個名稱；ReplaceIfExists 保持 false（全零）。
    unsafe {
        (*info).FileNameLength = (name.len() * 2) as u32;
        let first = std::ptr::addr_of_mut!((*info).FileName).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), first, name.len());
    }
    // SAFETY: 控制代碼有 DELETE 權限，緩衝區大小即 bytes。
    let result = unsafe {
        SetFileInformationByHandle(handle(file), FileRenameInfo, info.cast(), bytes as u32)
    };
    match result {
        Ok(()) => Ok(true),
        Err(e)
            if e.code() == ERROR_ALREADY_EXISTS.to_hresult()
                || e.code() == ERROR_FILE_EXISTS.to_hresult() =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

/// 標記「來自網際網路」；網址只留到主機名稱。
pub fn mark_from_internet(file_path: &Path, origin: &str) -> io::Result<()> {
    let mut stream = file_path.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let text = format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={origin}\r\n");
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(PathBuf::from(stream))?;
    RealDisk.write_at(&file, 0, text.as_bytes())?;
    file.sync_all()
}

/// 目的資料夾要是本機磁碟上的資料夾。回傳真正的路徑（`\\?\` 開頭）。
pub fn destination(folder: &Path) -> Result<PathBuf, String> {
    if !folder.is_absolute() {
        return Err(fm_core::download::Note::NeedFullFolder.code());
    }
    let real = folder
        .canonicalize()
        .map_err(|_| fm_core::download::Note::FolderMissing.code())?;
    if !real.is_dir() {
        return Err(fm_core::download::Note::NotAFolder.code());
    }
    let local = matches!(
        real.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_))
    );
    // SAFETY: root 是有效的字串。
    let kind = volume_root(&real).map(|root| unsafe { GetDriveTypeW(&root) });
    if !local || !kind.is_some_and(|k| [DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_RAMDISK].contains(&k)) {
        return Err(fm_core::download::Note::LocalDiskOnly.code());
    }
    Ok(real)
}
