//! 縮圖：`IShellItemImageFactory`，在排程器的 STA 執行緒上跑。

use std::path::Path;

use fm_core::api::{Bitmap, ErrorKind, FmError};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesExW, GetFileExInfoStandard,
    WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

use crate::path::{self, wide};
use crate::{bitmap, error, link, list, meta};

pub(crate) const NETWORK_LIMIT: u64 = 50 * 1024 * 1024;

pub(crate) struct Stat {
    pub(crate) directory: bool,
    pub(crate) cloud_only: bool,
    pub(crate) size: u64,
    /// 最後修改時間（系統的原始刻度）。
    pub(crate) modified: u64,
}

/// 只查屬性，不開檔案內容，不會讓雲端檔案下載。
pub(crate) fn stat(file: &Path) -> Result<Stat, FmError> {
    let absolute = path::absolute(file)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?;
    let name = wide(absolute.verbatim());
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: name 以 0 結尾；data 是 GetFileExInfoStandard 要求的結構。
    unsafe {
        GetFileAttributesExW(
            PCWSTR(name.as_ptr()),
            GetFileExInfoStandard,
            (&raw mut data).cast(),
        )
    }
    .map_err(|e| error::from_windows(&e))?;
    Ok(Stat {
        directory: data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        cloud_only: list::is_cloud_only(data.dwFileAttributes),
        size: u64::from(data.nFileSizeHigh) << 32 | u64::from(data.nFileSizeLow),
        modified: u64::from(data.ftLastWriteTime.dwHighDateTime) << 32
            | u64::from(data.ftLastWriteTime.dwLowDateTime),
    })
}

fn refuse(file: &Path, network: bool) -> Result<(), FmError> {
    let unsupported = |text: &str| Err(error::new(ErrorKind::Unsupported, text));
    let extension = file.file_name().map(meta::extension).unwrap_or_default();
    if extension == "lnk" || extension == "url" {
        return unsupported(fm_core::t!(win::thumbnail::shortcut));
    }
    let stat = stat(file)?;
    if stat.directory {
        return unsupported(fm_core::t!(win::thumbnail::folder));
    }
    if stat.cloud_only {
        return Err(error::new(
            ErrorKind::CloudOnly,
            fm_core::t!(win::thumbnail::cloud_only),
        ));
    }
    if network && stat.size > NETWORK_LIMIT {
        return Err(error::new(
            ErrorKind::TooLarge,
            fm_core::t!(win::thumbnail::network_large),
        ));
    }
    Ok(())
}

pub(crate) fn load(file: &Path, pixels: u32, network: bool) -> Result<Bitmap, FmError> {
    refuse(file, network)?;
    let absolute = path::absolute(file)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?;
    // Shell 會吃掉結尾的空白與點，可能拿到另一個檔案的縮圖。
    if absolute.shell_would_rename() {
        return Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::thumbnail::trailing_space),
        ));
    }
    link::refuse(&absolute.verbatim())?;
    let name = wide(absolute.plain());
    let side = pixels.clamp(16, 1024) as i32;
    // SAFETY: name 以 0 結尾；本執行緒是 STA。
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
            .map_err(|e| error::from_windows(&e))?;
    // SAFETY: factory 有效；回傳的 HBITMAP 交給 OwnedBitmap 釋放。
    let image = unsafe {
        factory.GetImage(
            SIZE { cx: side, cy: side },
            SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY,
        )
    }
    .map_err(|_| error::new(ErrorKind::Unsupported, fm_core::t!(win::thumbnail::none)))?;
    bitmap::from_hbitmap(&bitmap::OwnedBitmap(image))
}
