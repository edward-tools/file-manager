//! 預覽：文字（最多 2 MB）與圖片（WIC 解碼並縮小）。讀檔允許別人讀、寫、刪除，讀完就關。

use std::fs::File;
use std::io::{Read, Seek};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use encoding_rs::{BIG5, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use fm_core::api::{Bitmap, ErrorKind, FmError, Preview};
use fm_core::preview::IMAGES;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapDecoder,
    IWICBitmapFrameDecode, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICBitmapTransformFlipHorizontal,
    WICBitmapTransformFlipVertical, WICBitmapTransformOptions, WICBitmapTransformRotate90,
    WICBitmapTransformRotate180, WICBitmapTransformRotate270, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VT_UI2;
use windows::core::{Interface, w};

use crate::{error, far, link, link_target, meta, path, thumbnail};

const TEXT_LIMIT: u64 = 2 * 1024 * 1024;
const PIXEL_LIMIT: u64 = 200_000_000;

/// 開頭可能全是可讀字元，但內容不是給人看的。
const BINARY: &[&str] = &[
    "exe", "dll", "sys", "msi", "zip", "7z", "rar", "gz", "iso", "pdf", "doc", "docx", "xls",
    "xlsx", "ppt", "pptx", "mp3", "mp4", "mkv", "avi", "mov", "wav", "flac", "db", "sqlite", "bin",
    "dat", "pdb", "lib", "obj", "class", "jar",
];

pub(crate) fn load(file: &Path, max_pixels: u32) -> Result<Preview, FmError> {
    let stat = thumbnail::stat(file)?;
    if stat.directory {
        return Err(unsupported());
    }
    if stat.cloud_only {
        return Err(error::new(
            ErrorKind::CloudOnly,
            fm_core::t!(win::preview::cloud_only),
        ));
    }
    let extension = file.file_name().map(meta::extension).unwrap_or_default();
    let absolute = path::absolute(file).ok_or_else(unsupported)?;
    // 連結在這裡被拒絕。
    let mut opened = link::open(&absolute.verbatim())?;
    if BINARY.contains(&extension.as_str()) {
        // 名字是舊版 Office、內容是文字或網頁的照樣看得到。
        let mut head = Vec::new();
        (&mut opened)
            .take(fm_core::preview::HEAD as u64)
            .read_to_end(&mut head)
            .and_then(|_| opened.rewind())
            .map_err(|e| error::from_io(&e))?;
        if fm_core::preview::actual(file, &head).is_none() {
            return Err(unsupported());
        }
    }
    if extension == "lnk" {
        drop(opened);
        shortcut(file)
    } else if IMAGES.contains(&extension.as_str()) {
        image(&opened, max_pixels)
    } else {
        text(opened)
    }
}

/// 記憶體裡的內容（遠端抓下來的）：圖片照同一套解碼與限制，其他當文字。
pub(crate) fn load_data(
    name: &Path,
    data: &[u8],
    truncated: bool,
    max_pixels: u32,
) -> Result<Preview, FmError> {
    let extension = name.file_name().map(meta::extension).unwrap_or_default();
    if !IMAGES.contains(&extension.as_str()) {
        let (text, encoding) = decode(data, truncated).ok_or_else(unsupported)?;
        return Ok(Preview::Text {
            text,
            encoding,
            truncated,
        });
    }
    // SAFETY: 串流只指向 `data`，`data` 活到解碼結束。
    failed(decode_image(max_pixels.max(1), |factory| unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
    }))
}

/// 捷徑看它寫了什麼。目標只看字面與本機的連線表，不連過去。
fn shortcut(file: &Path) -> Result<Preview, FmError> {
    let (target, arguments) = link_target::written(file)?;
    let elsewhere = target
        .as_deref()
        .is_some_and(|t| far::server_of(t).is_some());
    Ok(Preview::Shortcut {
        target: target.map(|t| t.to_string_lossy().into_owned()),
        arguments,
        elsewhere,
    })
}

fn unsupported() -> FmError {
    error::new(
        ErrorKind::Unsupported,
        fm_core::t!(win::preview::unsupported),
    )
}

fn text(file: File) -> Result<Preview, FmError> {
    let mut bytes = Vec::new();
    // 多讀 1 位元組，用來知道後面還有沒有。
    file.take(TEXT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| error::from_io(&e))?;
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT as usize);
    let (text, encoding) = decode(&bytes, truncated).ok_or_else(unsupported)?;
    Ok(Preview::Text {
        text,
        encoding,
        truncated,
    })
}

/// 依序看 BOM、UTF-8、Big5。`None` 表示看起來是二進位。
pub(crate) fn decode(bytes: &[u8], truncated: bool) -> Option<(String, &'static str)> {
    let (text, label) = if let Some((encoding, skip)) = Encoding::for_bom(bytes) {
        let label = match encoding {
            e if e == UTF_16LE => "UTF-16 LE",
            e if e == UTF_16BE => "UTF-16 BE",
            _ => "UTF-8 BOM",
        };
        (with(encoding, &bytes[skip..], truncated), label)
    } else {
        // 含大量 NUL（超過 0.5%）視為二進位。
        if bytes.iter().filter(|&&b| b == 0).count() * 200 > bytes.len() {
            return None;
        }
        match std::str::from_utf8(bytes) {
            Ok(valid) => (valid.to_owned(), "UTF-8"),
            // 只是 2 MB 切在字中間。
            Err(e) if truncated && e.error_len().is_none() => {
                (with(UTF_8, &bytes[..e.valid_up_to()], false), "UTF-8")
            }
            Err(_) => (with(BIG5, bytes, truncated), "Big5"),
        }
    };
    let mut total = 0usize;
    let odd = text
        .chars()
        .inspect(|_| total += 1)
        .filter(|&c| c == '\u{FFFD}' || (c.is_control() && !"\t\r\n\u{c}\u{1b}\0".contains(c)))
        .count();
    (odd * 20 <= total).then_some((text, label))
}

fn with(encoding: &'static Encoding, bytes: &[u8], truncated: bool) -> String {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let capacity = decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(0);
    let mut out = String::with_capacity(capacity);
    // 被截斷時不算最後一塊，切一半的字就不會變成亂碼。
    let _ = decoder.decode_to_string(bytes, &mut out, !truncated);
    out
}

fn image(file: &File, max_pixels: u32) -> Result<Preview, FmError> {
    // SAFETY: file handle 在 decoder 用完之前都開著。
    failed(decode_image(max_pixels.max(1), |factory| unsafe {
        factory.CreateDecoderFromFileHandle(
            file.as_raw_handle() as usize,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )
    }))
}

fn failed(result: Result<Preview, Failure>) -> Result<Preview, FmError> {
    result.map_err(|failure| match failure {
        Failure::Fm(e) => e,
        Failure::Windows(e) => FmError {
            kind: ErrorKind::Unsupported,
            message: fm_core::t!(win::preview::bad_image(e.code().0)),
            code: Some(e.code().0 as u32),
        },
    })
}

enum Failure {
    Fm(FmError),
    Windows(windows::core::Error),
}

impl From<windows::core::Error> for Failure {
    fn from(e: windows::core::Error) -> Self {
        Failure::Windows(e)
    }
}

fn decode_image(
    max_side: u32,
    open: impl FnOnce(&IWICImagingFactory) -> windows::core::Result<IWICBitmapDecoder>,
) -> Result<Preview, Failure> {
    // SAFETY: 本執行緒已初始化 COM。以下 WIC 呼叫的指標都指向呼叫期間有效的區域變數；
    // decoder 的來源由 `open` 的呼叫端保證活到函式結束。
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = open(&factory)?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        if u64::from(width) * u64::from(height) > PIXEL_LIMIT {
            return Err(Failure::Fm(error::new(
                ErrorKind::TooLarge,
                fm_core::t!(win::preview::too_many_pixels),
            )));
        }
        if width == 0 || height == 0 {
            return Err(Failure::Fm(unsupported()));
        }

        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut source: IWICBitmapSource = converter.cast()?;

        let longest = width.max(height);
        let (mut out_width, mut out_height) = (width, height);
        if longest > max_side {
            let scale =
                |v: u32| ((u64::from(v) * u64::from(max_side) / u64::from(longest)) as u32).max(1);
            (out_width, out_height) = (scale(width), scale(height));
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(
                &source,
                out_width,
                out_height,
                WICBitmapInterpolationModeFant,
            )?;
            source = scaler.cast()?;
        }

        // 手機照片的方向記在 EXIF，照內建檔案總管的樣子轉正。
        let transform = orientation(&frame);
        if transform.0 != 0 {
            // 旋轉器要隨機讀取，先整張放進記憶體。
            let cached = factory.CreateBitmapFromSource(
                &source,
                windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad,
            )?;
            let rotator = factory.CreateBitmapFlipRotator()?;
            rotator.Initialize(&cached, transform)?;
            source = rotator.cast()?;
            if transform.0 & 1 != 0 {
                (out_width, out_height) = (out_height, out_width);
                (width, height) = (height, width);
            }
        }

        let stride = out_width * 4;
        let mut pixels = vec![0u8; stride as usize * out_height as usize];
        source.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        Ok(Preview::Image {
            bitmap: Bitmap {
                width: out_width,
                height: out_height,
                bgra: pixels.into(),
            },
            original: (width, height),
        })
    }
}

/// EXIF 方向 → WIC 變換。沒有資訊就不動。
pub(crate) fn orientation(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    let none = WICBitmapTransformOptions(0);
    // SAFETY: 查詢字串是靜態的；value 由 WIC 填入、用完以 PropVariantClear 釋放；
    // 只有型別是 VT_UI2 時才讀 uiVal。
    let code = unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else {
            return none;
        };
        let mut value = PROPVARIANT::default();
        if reader
            .GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)
            .is_err()
        {
            return none;
        }
        let inner = &value.Anonymous.Anonymous;
        let code = if inner.vt == VT_UI2 {
            inner.Anonymous.uiVal
        } else {
            1
        };
        let _ = PropVariantClear(&mut value);
        code
    };
    let flip_h = WICBitmapTransformFlipHorizontal.0;
    match code {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => WICBitmapTransformFlipVertical,
        5 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | flip_h),
        6 => WICBitmapTransformRotate90,
        7 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | flip_h),
        8 => WICBitmapTransformRotate270,
        _ => none,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_characters_do_not_become_garbage() {
        let utf8 = "中文".as_bytes();
        assert_eq!(decode(&utf8[..5], true).unwrap(), ("中".into(), "UTF-8"));
        let (big5, _, _) = BIG5.encode("中文測試");
        assert_eq!(decode(&big5[..3], true).unwrap(), ("中".into(), "Big5"));
    }

    #[test]
    fn binary_is_refused() {
        assert!(decode(&[0, 1, 2, 3, 0, 0, 9, 0], false).is_none());
        assert!(decode(&[1, 2, 3, 4, 5, 6, 7, 8], false).is_none());
        assert_eq!(decode(b"", false).unwrap(), (String::new(), "UTF-8"));
    }

    /// 遠端抓下來的內容只在記憶體裡解。
    #[test]
    fn downloaded_bytes_are_decoded_without_a_file() {
        use fm_core::api::Backend as _;
        // 2×1 的 24 位元 BMP。
        let mut bmp = b"BM".to_vec();
        for n in [62u32, 0, 54, 40, 2, 1] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.extend([1, 0, 24, 0]);
        bmp.extend([0; 24]);
        bmp.extend([0, 0, 255, 0, 255, 0, 0, 0]);
        let backend = crate::WindowsBackend::new();
        let show = |name: &str, data: Vec<u8>| {
            backend
                .preview_bytes(Path::new(name), data, false, 100)
                .recv_blocking()
                .unwrap()
        };
        let got = show("a.bmp", bmp);
        assert!(
            matches!(
                got,
                Ok(Preview::Image {
                    original: (2, 1),
                    ..
                })
            ),
            "{got:?}"
        );
        assert!(show("a.png", b"not a picture".to_vec()).is_err());
        let (big5, _, _) = BIG5.encode("中文");
        let got = show("a.txt", big5.into_owned());
        assert!(
            matches!(&got, Ok(Preview::Text { text, .. }) if text == "中文"),
            "{got:?}"
        );
    }
}
