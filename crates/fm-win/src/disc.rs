//! ISO 掛載、退出（`fm_core::archive::Discs`）。
//! 掛之前一定先查（重複掛會多出第二台光碟機）、退之前先鎖（直接退會強制拔掉開著的檔）。
//! 只以唯讀開啟，一般權限即可；不執行光碟裡的任何東西。

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::archive::{DISC_STOPPED, Discs, Release, Stop};
use windows::Win32::Foundation::{
    ERROR_DEV_NOT_EXIST, ERROR_SUCCESS, GENERIC_READ, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
    GetLogicalDrives, OPEN_EXISTING, QueryDosDeviceW,
};
use windows::Win32::Storage::Vhd::{
    ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME, ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY,
    AttachVirtualDisk, DETACH_VIRTUAL_DISK_FLAG_NONE, DetachVirtualDisk,
    GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES, GetStorageDependencyInformation,
    GetVirtualDiskPhysicalPath, OPEN_VIRTUAL_DISK_FLAG_NONE, OpenVirtualDisk,
    STORAGE_DEPENDENCY_INFO, STORAGE_DEPENDENCY_INFO_VERSION_2, VIRTUAL_DISK_ACCESS_ATTACH_RO,
    VIRTUAL_DISK_ACCESS_DETACH, VIRTUAL_DISK_ACCESS_GET_INFO, VIRTUAL_STORAGE_TYPE,
    VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{PCWSTR, PWSTR};

use crate::ops::identity;
use crate::{error, reply};

/// 掛好後等磁碟代號出現。
const LETTER_WAIT: Duration = Duration::from_secs(10);
/// 等畫面離開那個磁碟。
const RELEASE_WAIT: Duration = Duration::from_secs(5);
/// 鎖不到時再試這麼久（剛放掉的監看、防毒掃描）。
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// `GetDriveTypeW`：光碟機。
const DRIVE_CDROM: u32 = 5;

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn win32(code: WIN32_ERROR) -> FmError {
    let failure = windows::core::Error::from_hresult(code.to_hresult());
    error::from_windows(&failure)
}

fn check(code: WIN32_ERROR) -> Result<(), FmError> {
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    Err(match code.0 {
        // ERROR_FILE_CORRUPT、ERROR_DISK_CORRUPT。
        1392 | 1393 => error::new(
            ErrorKind::Other,
            "這個 ISO 檔是壞的（或不是光碟映像），掛不起來。",
        ),
        _ => win32(code),
    })
}

struct DiscLock(OwnedHandle);

impl Drop for DiscLock {
    fn drop(&mut self) {
        // SAFETY: 只有拿到鎖的執行緒會建立及丟掉 DiscLock。
        let _ = unsafe { ReleaseMutex(HANDLE(self.0.as_raw_handle())) };
    }
}

fn stopped() -> FmError {
    error::new(ErrorKind::Other, DISC_STOPPED)
}

fn go_on(stop: &dyn Fn() -> bool) -> Result<(), FmError> {
    if stop() { Err(stopped()) } else { Ok(()) }
}

/// 等同一個映像的上一件做完；等的時候一樣可以取消。
fn serialize(image: &Path, stop: &dyn Fn() -> bool) -> Result<DiscLock, FmError> {
    let file = std::fs::File::open(image).map_err(|e| error::from_io(&e))?;
    let key = match identity::archive_id(&file) {
        Some(id) => format!("{:016x}-{:032x}", id.volume, u128::from_le_bytes(id.file)),
        None => {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let path = std::fs::canonicalize(image).map_err(|e| error::from_io(&e))?;
            let mut hash = DefaultHasher::new();
            path.to_string_lossy().to_lowercase().hash(&mut hash);
            format!("path-{:016x}", hash.finish())
        }
    };
    let name = wide(format!(r"Local\FM.Iso.{key}").as_ref());
    // SAFETY: 字串以 0 結尾。這個鎖也可讓另一個 FM 視窗等同一個 ISO。
    let mutex = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
        .map_err(|e| error::from_windows(&e))?;
    // SAFETY: 成功時控制代碼是我們的。
    let owned = unsafe { OwnedHandle::from_raw_handle(mutex.0) };
    // SAFETY: 控制代碼在等待期間有效。
    loop {
        match unsafe { WaitForSingleObject(mutex, 100) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => return Ok(DiscLock(owned)),
            WAIT_TIMEOUT => go_on(stop)?,
            _ => return Err(error::from_io(&std::io::Error::last_os_error())),
        }
    }
}

/// 開著的虛擬光碟（還沒掛也可以開）。
fn open(iso: &Path) -> Result<OwnedHandle, FmError> {
    let path = wide(iso.as_os_str());
    let kind = VIRTUAL_STORAGE_TYPE {
        DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO,
        VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
    };
    let mut handle = HANDLE::default();
    // SAFETY: 字串以 0 結尾；輸出變數在呼叫期間有效。
    let code = unsafe {
        OpenVirtualDisk(
            &kind,
            PCWSTR(path.as_ptr()),
            VIRTUAL_DISK_ACCESS_ATTACH_RO
                | VIRTUAL_DISK_ACCESS_DETACH
                | VIRTUAL_DISK_ACCESS_GET_INFO,
            OPEN_VIRTUAL_DISK_FLAG_NONE,
            None,
            &mut handle,
        )
    };
    check(code)?;
    // SAFETY: 成功時控制代碼是我們的。
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// 掛著的話回 `\\.\CDROMn`。
fn device(disk: &OwnedHandle) -> Result<Option<String>, FmError> {
    let mut buffer = [0u16; 260];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: 緩衝區與大小相符。
    let code = unsafe {
        GetVirtualDiskPhysicalPath(
            HANDLE(disk.as_raw_handle()),
            &mut size,
            PWSTR(buffer.as_mut_ptr()),
        )
    };
    if code == ERROR_DEV_NOT_EXIST {
        return Ok(None);
    }
    check(code)?;
    let length = buffer.iter().position(|&c| c == 0).unwrap_or(0);
    Ok(Some(String::from_utf16_lossy(&buffer[..length])))
}

/// 哪個磁碟代號指到這台裝置。
fn letter_of(device: &str) -> Option<char> {
    let target = format!(r"\device\{}", device.trim_start_matches(r"\\.\")).to_lowercase();
    // SAFETY: 沒有參數。
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .find(|letter| {
            let name = wide(format!("{letter}:").as_ref());
            let mut buffer = [0u16; 512];
            // SAFETY: 名稱以 0 結尾；緩衝區大小由切片帶入。
            let length = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut buffer)) };
            let first = buffer.split(|&c| c == 0).next().unwrap_or_default();
            length != 0 && String::from_utf16_lossy(first).to_lowercase() == target
        })
}

fn root(letter: char) -> PathBuf {
    PathBuf::from(format!(r"{letter}:\"))
}

pub(crate) fn mounted(iso: &Path) -> Result<Option<PathBuf>, FmError> {
    let disk = open(iso)?;
    Ok(device(&disk)?.and_then(|d| letter_of(&d)).map(root))
}

fn mount(iso: &Path, stop: &dyn Fn() -> bool) -> Result<PathBuf, FmError> {
    mount_with(
        iso,
        LETTER_WAIT,
        |root| std::fs::read_dir(root).is_ok(),
        stop,
    )
}

/// `ready`：根目錄讀得到了沒。這次才掛上去的，等不到代號或讀不到就收回。
fn mount_with(
    iso: &Path,
    wait: Duration,
    ready: impl Fn(&Path) -> bool,
    stop: &dyn Fn() -> bool,
) -> Result<PathBuf, FmError> {
    let _lock = serialize(iso, stop)?;
    let disk = open(iso)?;
    let ours = device(&disk)?.is_none();
    if ours {
        go_on(stop)?;
        // SAFETY: 控制代碼有效；不帶安全描述子與參數。
        let code = unsafe {
            AttachVirtualDisk(
                HANDLE(disk.as_raw_handle()),
                None,
                ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME,
                0,
                None,
                None,
            )
        };
        check(code)?;
    }
    let started = Instant::now();
    let reason = loop {
        let found = device(&disk)
            .ok()
            .flatten()
            .and_then(|d| letter_of(&d))
            .map(root);
        // 代號出現到讀得到根目錄之間可能差一下。
        if let Some(path) = &found
            && ready(path)
        {
            return Ok(path.clone());
        }
        if started.elapsed() > wait {
            break match found {
                Some(_) => "光碟掛上了，但讀不到內容。",
                None => "光碟掛上了，但 Windows 沒有給它磁碟代號。",
            };
        }
        thread::sleep(Duration::from_millis(50));
    };
    if ours {
        // SAFETY: 控制代碼有效；只卸下自己剛掛的。
        let code = unsafe {
            DetachVirtualDisk(
                HANDLE(disk.as_raw_handle()),
                DETACH_VIRTUAL_DISK_FLAG_NONE,
                0,
            )
        };
        if code != ERROR_SUCCESS {
            return Err(rollback_failure(reason, code));
        }
    }
    Err(error::new(ErrorKind::Other, reason))
}

fn rollback_failure(reason: &str, code: WIN32_ERROR) -> FmError {
    error::new(
        ErrorKind::Other,
        format!("{reason} 收回失敗，ISO 仍掛載：{}", win32(code).message),
    )
}

fn volume(letter: char) -> Result<OwnedHandle, FmError> {
    open_device(&format!(r"\\.\{letter}:"))
}

fn open_device(path: &str) -> Result<OwnedHandle, FmError> {
    let name = wide(path.as_ref());
    // SAFETY: 名稱以 0 結尾；只要讀取權限。
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .map_err(|e| error::from_windows(&e))?;
    // SAFETY: 成功時控制代碼是我們的。
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

fn control(volume: &OwnedHandle, code: u32) -> Result<(), FmError> {
    let mut returned = 0;
    // SAFETY: 這幾個控制碼沒有輸入輸出緩衝區。
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            code,
            None,
            0,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }
    .map_err(|e| error::from_windows(&e))
}

/// 鎖住整個磁碟區：有任何檔案開著就鎖不到。鎖到關閉控制代碼為止。
/// `path` 是 `\\.\E:` 或裝置 `\\.\CDROMn`（沒有代號的）；`shown` 給使用者看。
fn lock(path: &str, shown: &str) -> Result<OwnedHandle, FmError> {
    let started = Instant::now();
    loop {
        let volume = open_device(path)?;
        match control(&volume, FSCTL_LOCK_VOLUME) {
            Ok(()) => return Ok(volume),
            Err(_) if started.elapsed() < LOCK_WAIT => thread::sleep(Duration::from_millis(100)),
            Err(_) => {
                return Err(error::new(
                    ErrorKind::InUse,
                    format!("{shown}上還有檔案或視窗開著，先關掉再退出。沒有退出。"),
                ));
            }
        }
    }
}

fn volume_path(letter: char) -> String {
    format!(r"\\.\{letter}:")
}

/// 這個磁碟區是哪個映像檔掛出來的；真的光碟片沒有。
fn backing(letter: char) -> Option<PathBuf> {
    let volume = volume(letter).ok()?;
    // 對齊到 8 位元組的緩衝區。
    let mut buffer = [0u64; 1024];
    let info = buffer.as_mut_ptr().cast::<STORAGE_DEPENDENCY_INFO>();
    // SAFETY: 緩衝區夠大、對齊；版本欄位是呼叫端要填的。
    let code = unsafe {
        (*info).Version = STORAGE_DEPENDENCY_INFO_VERSION_2;
        GetStorageDependencyInformation(
            HANDLE(volume.as_raw_handle()),
            GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES,
            size_of_val(&buffer) as u32,
            info,
            None,
        )
    };
    // SAFETY: 成功時 `NumberEntries` 有效。
    if code != ERROR_SUCCESS || unsafe { (*info).NumberEntries } == 0 {
        return None;
    }
    // SAFETY: 至少一筆第 2 版的資料；字串指向同一塊緩衝區。
    unsafe {
        let entry = &(&(*info).Anonymous.Version2Entries)[0];
        if entry.HostVolumeName.is_null() || entry.DependentVolumeRelativePath.is_null() {
            return None;
        }
        let host = entry.HostVolumeName.to_string().ok()?;
        let relative = entry.DependentVolumeRelativePath.to_string().ok()?;
        Some(PathBuf::from(format!(
            r"{}\{}",
            host.trim_end_matches('\\'),
            relative.trim_start_matches('\\')
        )))
    }
}

/// 這台光碟機是掛載的 ISO（退得掉）。
pub(crate) fn is_image(letter: char) -> bool {
    backing(letter).is_some()
}

/// 讓畫面先離開。
fn let_go(release: Release, root: &Path) {
    let done = release(root);
    let started = Instant::now();
    while started.elapsed() < RELEASE_WAIT {
        match done.try_recv() {
            Err(async_channel::TryRecvError::Empty) => thread::sleep(Duration::from_millis(20)),
            _ => break,
        }
    }
}

/// 只有根目錄（`E:`、`E:\`、`E:/`）才算光碟機；`E:a` 是那個磁碟目前資料夾裡的檔案。
fn drive_letter(target: &Path) -> Option<char> {
    match target.to_string_lossy().as_bytes() {
        [letter, b':'] | [letter, b':', b'\\' | b'/'] if letter.is_ascii_alphabetic() => {
            Some(char::from(letter.to_ascii_uppercase()))
        }
        _ => None,
    }
}

fn eject(target: &Path, release: Release, stop: &dyn Fn() -> bool) -> Result<(), FmError> {
    let Some(letter) = drive_letter(target) else {
        return detach(target, None, release, stop);
    };
    let path = root(letter);
    let name = wide(path.as_os_str());
    // SAFETY: 名稱以 0 結尾。
    if unsafe { GetDriveTypeW(PCWSTR(name.as_ptr())) } != DRIVE_CDROM {
        return Err(error::new(ErrorKind::Unsupported, "這不是光碟機。"));
    }
    // 掛起來的映像要卸掉虛擬光碟（只退片，它還掛著、換個代號又出現）。
    let Some(image) = backing(letter) else {
        return Err(error::new(
            ErrorKind::Unsupported,
            "無法確認這是掛載的 ISO，沒有退出。",
        ));
    };
    detach(&image, Some(letter), release, stop)
}

fn detach(
    image: &Path,
    expected_letter: Option<char>,
    release: Release,
    stop: &dyn Fn() -> bool,
) -> Result<(), FmError> {
    let _lock = serialize(image, stop)?;
    let disk = open(image)?;
    let Some(device) = device(&disk)? else {
        return Err(error::new(ErrorKind::NotFound, "這個 ISO 沒有掛載。"));
    };
    // 沒有代號（例如掛在資料夾上）一樣要鎖得到才退。
    let letter = letter_of(&device);
    if expected_letter.is_some() && expected_letter != letter {
        return Err(error::new(
            ErrorKind::Changed,
            "光碟機已換成別的裝置，沒有退出。",
        ));
    }
    go_on(stop)?;
    let held = match letter {
        Some(letter) => {
            let_go(release, &root(letter));
            if letter_of(&device) != Some(letter) {
                return Err(error::new(
                    ErrorKind::Changed,
                    "光碟機已換成別的裝置，沒有退出。",
                ));
            }
            let held = lock(&volume_path(letter), &format!("{letter}: "))?;
            if letter_of(&device) != Some(letter) {
                return Err(error::new(
                    ErrorKind::Changed,
                    "光碟機已換成別的裝置，沒有退出。",
                ));
            }
            held
        }
        None => lock(&device, "這個光碟")?,
    };
    // 鎖磁碟可能等了一下；這是最後一個可以反悔的地方。
    go_on(stop)?;
    control(&held, FSCTL_DISMOUNT_VOLUME)?;
    // SAFETY: 控制代碼有效。
    let code = unsafe {
        DetachVirtualDisk(
            HANDLE(disk.as_raw_handle()),
            DETACH_VIRTUAL_DISK_FLAG_NONE,
            0,
        )
    };
    drop(held);
    check(code)
}

#[derive(Default)]
pub struct WindowsDiscs;

impl Discs for WindowsDiscs {
    fn mounted(&self, iso: &Path) -> Reply<Option<PathBuf>> {
        let iso = iso.to_path_buf();
        reply::on_own_thread(move || mounted(&iso))
    }

    fn mount(&self, iso: &Path) -> Reply<PathBuf> {
        self.mount_unless(iso, Box::new(|| false))
    }

    fn eject(&self, target: &Path, release: Release) -> Reply<()> {
        self.eject_unless(target, release, Box::new(|| false))
    }

    fn mount_unless(&self, iso: &Path, stop: Stop) -> Reply<PathBuf> {
        let iso = iso.to_path_buf();
        reply::on_own_thread(move || mount(&iso, &stop))
    }

    fn eject_unless(&self, target: &Path, release: Release, stop: Stop) -> Reply<()> {
        let target = target.to_path_buf();
        reply::on_own_thread(move || eject(&target, release, &stop))
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn a_failed_mount_rollback_reports_the_disc_is_still_attached() {
        let error = rollback_failure(
            "讀不到內容",
            windows::Win32::Foundation::ERROR_ACCESS_DENIED,
        );
        assert!(error.message.contains("仍掛載"));
        assert!(error.message.contains("讀不到內容"));
    }

    #[test]
    fn only_a_root_is_a_drive() {
        let of = |text: &str| drive_letter(Path::new(text));
        assert_eq!(of("e:"), Some('E'));
        assert_eq!(of(r"E:\"), Some('E'));
        assert_eq!(of("E:/"), Some('E'));
        for other in ["E:a", r"E:\a", "E", "1:", r"\\s\x", ""] {
            assert_eq!(of(other), None, "{other}");
        }
    }

    /// 這次才掛上去、卻一直讀不到：要收回，不留一台光碟機在那裡。
    #[test]
    fn a_disc_that_never_becomes_readable_is_taken_back() {
        let dir = std::env::temp_dir().join(format!("fm-disc-unit-{}", std::process::id()));
        let source = dir.join("src");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.txt"), "x").unwrap();
        let image = dir.join("a.iso");
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("mkiso.ps1");
        let made = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script)
            .arg(&source)
            .arg(&image)
            .args(["-Fs", "4", "-Rev", "258"])
            .output()
            .unwrap();
        assert!(made.status.success() && image.is_file());
        let failure =
            mount_with(&image, Duration::from_millis(500), |_| false, &|| false).unwrap_err();
        let still = mounted(&image).unwrap();
        if still.is_some() {
            let _ = detach(
                &image,
                None,
                Box::new(|_| async_channel::bounded(1).1),
                &|| false,
            );
        }
        assert!(failure.message.contains("讀不到") || failure.message.contains("代號"));
        assert_eq!(still, None);
        std::fs::remove_file(&image).unwrap();
        std::fs::remove_file(source.join("a.txt")).unwrap();
        std::fs::remove_dir(&source).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
