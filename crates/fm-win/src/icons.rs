//! 圖示：只看種類與副檔名（`SHGFI_USEFILEATTRIBUTES`、系統圖示清單），不開檔案；有快取。

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use fm_core::api::{Bitmap, ErrorKind, FmError, IconKey, Reply};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_FLAGS, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGSI_SYSICONINDEX,
    SHGetFileInfoW, SHGetImageList, SHGetStockIconInfo, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE,
    SHIL_SMALL, SHSTOCKICONINFO, SIID_DRIVEFIXED, SIID_DRIVENET, SIID_FOLDER,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
use windows::core::PCWSTR;

use crate::path::wide;
use crate::{bitmap, error, reply};

type Cache = Arc<Mutex<HashMap<(IconKey, u32), Bitmap>>>;
type Request = (IconKey, u32, reply::Once<Bitmap>);

pub(crate) struct Icons {
    cache: Cache,
    requests: mpsc::Sender<Request>,
}

impl Icons {
    pub(crate) fn start() -> Self {
        let cache = Cache::default();
        let shared = cache.clone();
        let (requests, incoming) = mpsc::channel::<Request>();
        // 開不了執行緒時 incoming 被丟掉，get 會回錯誤。
        let _ = thread::Builder::new()
            .name("fm-icons".into())
            .spawn(move || {
                let _com = crate::com::init_sta();
                for (key, pixels, once) in incoming {
                    if once.finished() {
                        continue;
                    }
                    let result = load(&key, pixels);
                    if let Ok(bitmap) = &result {
                        lock(&shared).insert((key, pixels), bitmap.clone());
                    }
                    once.send(result);
                }
            });
        Self { cache, requests }
    }

    pub(crate) fn get(&self, key: IconKey, pixels: u32) -> Reply<Bitmap> {
        let pixels = pixels.clamp(8, 256);
        let (once, receiver) = reply::channel();
        let entry = (key, pixels);
        let cached = lock(&self.cache).get(&entry).cloned();
        match cached {
            Some(bitmap) => once.send(Ok(bitmap)),
            None => {
                if let Err(failed) = self.requests.send((entry.0, pixels, once)) {
                    failed.0.2.send(Err(unavailable()));
                }
            }
        }
        receiver
    }
}

fn lock(cache: &Cache) -> std::sync::MutexGuard<'_, HashMap<(IconKey, u32), Bitmap>> {
    cache.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unavailable() -> FmError {
    error::new(ErrorKind::Other, fm_core::t!(win::icon::unavailable))
}

pub(crate) struct OwnedIcon(pub(crate) HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: IImageList::GetIcon 給的圖示由呼叫端釋放，只釋放一次。
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

fn system_index(key: &IconKey) -> Result<i32, FmError> {
    let stock = match key {
        IconKey::Drive => Some(SIID_DRIVEFIXED),
        IconKey::Share => Some(SIID_DRIVENET),
        IconKey::Folder => Some(SIID_FOLDER),
        IconKey::Extension(_) => None,
        // 這兩種會碰磁碟，走 `file_icon`：不在這條執行緒上做，也不進這裡的快取。
        IconKey::CustomFolder(_) | IconKey::File { .. } => return Err(unavailable()),
    };
    if let Some(id) = stock {
        let mut info = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: cbSize 已填，info 可寫。
        unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut info) }
            .map_err(|e| error::from_windows(&e))?;
        return Ok(info.iSysImageIndex);
    }
    let IconKey::Extension(extension) = key else {
        return Err(unavailable());
    };
    // 副檔名裡的分隔符號會變成路徑，擋掉。
    let name = if extension.is_empty() || extension.contains(['\\', '/', ':']) {
        wide("file")
    } else {
        wide(format!("file.{extension}"))
    };
    // USEFILEATTRIBUTES 不會開任何檔案。
    file_info(
        &name,
        FILE_ATTRIBUTE_NORMAL,
        SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
    )
}

/// 資料夾自己的圖示編號；跟一般資料夾一樣就當作沒有。
pub(crate) fn custom_folder(path: &Path) -> Result<i32, FmError> {
    let own = file_info(&wide(path), FILE_ATTRIBUTE_DIRECTORY, SHGFI_SYSICONINDEX)?;
    let plain = file_info(
        &wide("folder"),
        FILE_ATTRIBUTE_DIRECTORY,
        SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
    )?;
    if own == plain {
        return Err(unavailable());
    }
    Ok(own)
}

pub(crate) fn file_info(
    name: &[u16],
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    flags: SHGFI_FLAGS,
) -> Result<i32, FmError> {
    file_info_of(PCWSTR(name.as_ptr()), attributes, flags)
}

/// `name` 是以 0 結尾的路徑，或帶 `SHGFI_PIDL` 時的項目清單。
pub(crate) fn file_info_of(
    name: PCWSTR,
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    flags: SHGFI_FLAGS,
) -> Result<i32, FmError> {
    let mut info = SHFILEINFOW::default();
    // SAFETY: name 由呼叫端保證有效，info 可寫。
    let found = unsafe {
        SHGetFileInfoW(
            name,
            attributes,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if found == 0 {
        return Err(unavailable());
    }
    Ok(info.iIcon)
}

pub(crate) fn from_list(list: u32, index: i32, pixels: u32) -> Result<Bitmap, FmError> {
    // SAFETY: 取系統圖示清單的 COM 介面，本執行緒已初始化 COM。
    let images: IImageList =
        unsafe { SHGetImageList(list as i32) }.map_err(|e| error::from_windows(&e))?;
    // SAFETY: index 來自同一個系統圖示清單。
    let icon = OwnedIcon(
        unsafe { images.GetIcon(index, ILD_TRANSPARENT.0) }.map_err(|e| error::from_windows(&e))?,
    );
    bitmap::from_icon(icon.0, pixels)
}

/// 沒有大圖示的類型，256 的清單只在左上角放一個小圖。
fn only_in_corner(bitmap: &Bitmap) -> bool {
    // 有大圖示的會畫在中間、超過一半；沒有的整張只在左上那一塊。
    let corner = bitmap.width / 2;
    bitmap
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .all(|(i, p)| {
            let (x, y) = (i as u32 % bitmap.width, i as u32 / bitmap.width);
            p[3] == 0 || (x <= corner && y <= corner)
        })
}

pub(crate) fn load(key: &IconKey, pixels: u32) -> Result<Bitmap, FmError> {
    draw_index(system_index(key)?, pixels)
}

/// 這個大小該用哪一份系統圖示清單。
pub(crate) fn list_for(pixels: u32) -> u32 {
    match pixels {
        0..=16 => SHIL_SMALL,
        17..=32 => SHIL_LARGE,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    }
}

pub(crate) fn draw_index(index: i32, pixels: u32) -> Result<Bitmap, FmError> {
    let list = list_for(pixels);
    let bitmap = from_list(list, index, pixels)?;
    if list == SHIL_JUMBO && only_in_corner(&bitmap) {
        return from_list(SHIL_EXTRALARGE, index, pixels);
    }
    Ok(bitmap)
}
