//! 清單欄位用的照片、影片資料：拍攝時間、尺寸、長度。只讀中繼資料，不解影像。
//! 一次一個檔、一個要求一條執行緒；呼叫端丟掉 `Receiver` 就停。雲端未下載的不讀。

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use async_channel::Receiver;
use fm_core::columns::{Media, MediaKind, media_kind};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, IWICImagingFactory, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{GUID, PCWSTR};

use crate::{link, path, preview, taken, thumbnail};

/// `System.Media.Duration`，單位 100 奈秒。
const DURATION: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440490_4c8b_11d1_8b70_080036b11a03),
    pid: 3,
};

pub(crate) fn start(files: Vec<PathBuf>) -> Receiver<(PathBuf, Media)> {
    let (sender, receiver) = async_channel::bounded(64);
    // 開不了執行緒：`sender` 跟著丟掉，呼叫端看到通道關閉。
    let _ = thread::Builder::new()
        .name("fm-media".into())
        .spawn(move || {
            let _com = crate::com::init_sta();
            for file in files {
                if sender.is_closed() {
                    return;
                }
                let media = read(&file).unwrap_or_default();
                if sender.send_blocking((file, media)).is_err() {
                    return;
                }
            }
        });
    receiver
}

fn read(file: &Path) -> Option<Media> {
    let stat = thumbnail::stat(file).ok()?;
    if stat.directory || stat.cloud_only {
        return None;
    }
    match media_kind(file)? {
        MediaKind::Picture => picture(file),
        MediaKind::Video => video(file),
    }
}

fn picture(file: &Path) -> Option<Media> {
    let opened = link::open(&path::absolute(file)?.verbatim()).ok()?;
    // SAFETY: 本執行緒已初始化 COM；file handle 在 decoder 用完之前都開著。
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFileHandle(
                opened.as_raw_handle() as usize,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).ok()?;
        // 手機直拍的照片寬高要照轉正之後的。
        if preview::orientation(&frame).0 & 1 != 0 {
            (width, height) = (height, width);
        }
        let taken = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|reader| taken::taken_of(&reader));
        Some(Media {
            taken,
            dimensions: Some((width, height)),
            duration: None,
        })
    }
}

fn video(file: &Path) -> Option<Media> {
    let plain = path::absolute(file)?.plain();
    let name: Vec<u16> = plain.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: 本執行緒已初始化 COM；`name` 以 0 結尾。
    let ticks = unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        item.GetUInt64(&DURATION).ok()?
    };
    Some(Media {
        duration: Some(Duration::from_nanos(ticks.saturating_mul(100))),
        ..Media::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taken::fixture::jpeg;

    #[test]
    fn reads_size_and_date_and_stops_when_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, data: &[u8]| {
            let file = folder.path().join(name);
            std::fs::write(&file, data).unwrap();
            file
        };
        let files = vec![
            file("a.jpg", &jpeg(Some("2026:11:07 09:05:30"))),
            file("broken.png", b"not a picture"),
        ];
        let receiver = start(files.clone());
        let (path, media) = receiver.recv_blocking().unwrap();
        assert_eq!(path, files[0]);
        assert_eq!(media.dimensions, Some((8, 8)));
        assert_eq!(media.taken.as_deref(), Some("2026:11:07 09:05:30"));
        // 讀不出來的也回一筆空的。
        assert_eq!(receiver.recv_blocking().unwrap().1, Media::default());
        assert!(receiver.recv_blocking().is_err());
        drop(start(files));
    }
}
