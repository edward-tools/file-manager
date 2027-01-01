//! 照片的拍攝時間（EXIF `DateTimeOriginal`），給批次改名用。只讀中繼資料，不解影像；
//! 雲端未下載的不讀。

use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::thread;

use fm_core::api::Reply;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, IWICImagingFactory, IWICMetadataQueryReader,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VT_LPSTR;
use windows::core::{PCWSTR, w};

use crate::{link, path, reply, thumbnail};

/// JPEG 與 TIFF（多數相機的原始檔）放的位置不一樣。
const QUERIES: [PCWSTR; 2] = [
    w!("/app1/ifd/exif/{ushort=36867}"),
    w!("/ifd/exif/{ushort=36867}"),
];

pub(crate) fn start(files: Vec<PathBuf>) -> Reply<Vec<Option<String>>> {
    let (once, receiver) = reply::channel();
    // 失敗只可能是開不了執行緒：`once` 跟著丟掉，呼叫端收到通道關閉。
    let _ = thread::Builder::new()
        .name("fm-taken".into())
        .spawn(move || {
            let _com = crate::com::init_sta();
            let mut out = Vec::with_capacity(files.len());
            for file in &files {
                // 視窗關掉就不用再讀。
                if once.finished() {
                    return;
                }
                out.push(read(file));
            }
            once.send(Ok(out));
        });
    receiver
}

fn read(file: &Path) -> Option<String> {
    let stat = thumbnail::stat(file).ok()?;
    if stat.directory || stat.cloud_only {
        return None;
    }
    let opened = link::open(&path::absolute(file)?.verbatim()).ok()?;
    // SAFETY: 本執行緒已初始化 COM。file handle 在 decoder 用完之前都開著；查詢字串是
    // 靜態的；value 由 WIC 填入、用完以 PropVariantClear 釋放，型別是 VT_LPSTR 時才讀 pszVal。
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
        let reader = decoder.GetFrame(0).ok()?.GetMetadataQueryReader().ok()?;
        taken_of(&reader)
    }
}

/// 這張圖的中繼資料裡記的拍攝時間。
pub(crate) fn taken_of(reader: &IWICMetadataQueryReader) -> Option<String> {
    QUERIES.into_iter().find_map(|query| {
        // SAFETY: 查詢字串是靜態的；value 由 WIC 填入、用完以 PropVariantClear 釋放，
        // 型別是 VT_LPSTR 時才讀 pszVal。
        unsafe {
            let mut value = PROPVARIANT::default();
            reader.GetMetadataByName(query, &mut value).ok()?;
            let inner = &value.Anonymous.Anonymous;
            let text = (inner.vt == VT_LPSTR && !inner.Anonymous.pszVal.is_null())
                .then(|| inner.Anonymous.pszVal.to_string().ok())
                .flatten();
            let _ = PropVariantClear(&mut value);
            text
        }
    })
}

#[cfg(test)]
pub(crate) mod fixture {
    /// 8×8 灰階 JPEG，可以帶一個拍攝時間。
    pub(crate) fn jpeg(taken: Option<&str>) -> Vec<u8> {
        let segment = |marker: u8, body: &[u8]| {
            let mut out = vec![0xFF, marker];
            out.extend((body.len() as u16 + 2).to_be_bytes());
            out.extend(body);
            out
        };
        let mut out = vec![0xFF, 0xD8];
        if let Some(taken) = taken {
            let mut tiff = b"II*\0".to_vec();
            tiff.extend(8u32.to_le_bytes());
            // IFD0 只有一項：指向 Exif IFD（在 8 + 2 + 12 + 4 = 26）。
            tiff.extend(1u16.to_le_bytes());
            tiff.extend([0x69, 0x87, 4, 0, 1, 0, 0, 0]);
            tiff.extend(26u32.to_le_bytes());
            tiff.extend(0u32.to_le_bytes());
            // Exif IFD：DateTimeOriginal，20 個位元組放在 26 + 18 = 44。
            tiff.extend(1u16.to_le_bytes());
            tiff.extend([0x03, 0x90, 2, 0, 20, 0, 0, 0]);
            tiff.extend(44u32.to_le_bytes());
            tiff.extend(0u32.to_le_bytes());
            tiff.extend(taken.as_bytes());
            tiff.push(0);
            out.extend(segment(0xE1, &[b"Exif\0\0".as_slice(), &tiff].concat()));
        }
        out.extend(segment(0xDB, &[[0u8].as_slice(), &[1; 64]].concat()));
        out.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        // 兩張霍夫曼表各只有一個符號。
        for class in [0x00, 0x10] {
            let mut table = vec![class, 1];
            table.extend([0; 15]);
            table.push(0);
            out.extend(segment(0xC4, &table));
        }
        out.extend(segment(0xDA, &[1, 1, 0, 0, 63, 0]));
        out.extend([0x3F, 0xFF, 0xD9]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::jpeg;
    use super::*;

    #[test]
    fn reads_the_date_taken_and_gives_none_for_the_rest() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, data: &[u8]| {
            let file = folder.path().join(name);
            std::fs::write(&file, data).unwrap();
            file
        };
        let files = vec![
            file("a.jpg", &jpeg(Some("2026:11:07 09:05:30"))),
            file("b.jpg", &jpeg(None)),
            file("c.txt", b"not a picture"),
            folder.path().join("gone.jpg"),
        ];
        let got = start(files).recv_blocking().unwrap().unwrap();
        assert_eq!(
            got,
            [Some("2026:11:07 09:05:30".to_owned()), None, None, None]
        );
    }
}
