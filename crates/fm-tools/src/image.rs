//! 圖片轉檔、縮放、旋轉翻轉。原檔不動；拍攝方向（EXIF）先套用再做其他的。

use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

use ::image::codecs::gif::{GifDecoder, GifEncoder};
use ::image::codecs::jpeg::JpegEncoder;
use ::image::codecs::png::PngEncoder;
use ::image::codecs::webp::WebPEncoder;
use ::image::imageops::FilterType;
use ::image::metadata::Orientation;
use ::image::{
    AnimationDecoder, DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError,
    ImageFormat, ImageReader, RgbImage,
};
use fm_core::tools::{ImageEdit, ImageKind, Resize, ToolError, Turn};

use crate::util::{self, Output};

/// 格式本身寫得下的邊長。
fn side_limit(kind: ImageKind) -> Option<u32> {
    match kind {
        ImageKind::Jpeg | ImageKind::Gif | ImageKind::Tga => Some(65_535),
        ImageKind::Webp => Some(16_383),
        ImageKind::Ico => Some(256),
        _ => None,
    }
}

/// 縮放到這個大小要的記憶體拿不拿得到（拿不到時程式會直接中止，要先問）。
fn fits_in_memory(from_width: u32, width: u32, height: u32) -> bool {
    // 縮放中途的浮點暫存（每像素 16 位元組），加上成品與寫出前的一份。
    let middle = u128::from(from_width.max(width)) * u128::from(height) * 16;
    let result = u128::from(width) * u128::from(height) * 16;
    usize::try_from(middle + result)
        .is_ok_and(|bytes| Vec::<u8>::new().try_reserve_exact(bytes).is_ok())
}

/// 縮放後的大小。
pub fn target_size(width: u32, height: u32, resize: Resize) -> (u32, u32) {
    let scale = |ratio: f64| {
        (
            ((f64::from(width) * ratio).round() as u32).max(1),
            ((f64::from(height) * ratio).round() as u32).max(1),
        )
    };
    match resize {
        Resize::Keep => (width, height),
        Resize::Percent(p) => scale(f64::from(p) / 100.0),
        Resize::Fit {
            width: w,
            height: h,
        } => {
            let by_width = w.map(|w| f64::from(w) / f64::from(width));
            let by_height = h.map(|h| f64::from(h) / f64::from(height));
            match (by_width, by_height) {
                (Some(a), Some(b)) => scale(a.min(b)),
                (Some(a), None) | (None, Some(a)) => scale(a),
                (None, None) => (width, height),
            }
        }
    }
}

pub fn kind_of(format: ImageFormat) -> Option<ImageKind> {
    Some(match format {
        ImageFormat::Jpeg => ImageKind::Jpeg,
        ImageFormat::Png => ImageKind::Png,
        ImageFormat::WebP => ImageKind::Webp,
        ImageFormat::Bmp => ImageKind::Bmp,
        ImageFormat::Gif => ImageKind::Gif,
        ImageFormat::Tiff => ImageKind::Tiff,
        ImageFormat::Ico => ImageKind::Ico,
        ImageFormat::Tga => ImageKind::Tga,
        ImageFormat::Qoi => ImageKind::Qoi,
        _ => return None,
    })
}

fn explain(error: ImageError) -> String {
    match error {
        ImageError::IoError(e) => util::why(&e),
        ImageError::Limits(_) => fm_core::t!(tools::image_too_big).into(),
        ImageError::Unsupported(_) => fm_core::t!(tools::image_unsupported).into(),
        ImageError::Decoding(_) => fm_core::t!(tools::image_damaged).into(),
        other => other.to_string(),
    }
}

struct Source {
    pixels: DynamicImage,
    format: ImageKind,
    exif: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    animated: bool,
}

fn load(path: &Path) -> Result<Source, String> {
    let file = util::open(path).map_err(|e| util::why(&e))?;
    let mut reader = ImageReader::new(BufReader::new(file));
    // TGA 沒有特徵碼，靠副檔名；其他看內容。
    if let Ok(format) = ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    let reader = reader.with_guessed_format().map_err(|e| util::why(&e))?;
    let format = reader
        .format()
        .and_then(kind_of)
        .ok_or_else(|| fm_core::t!(tools::image_unsupported).to_owned())?;
    let mut decoder = reader.into_decoder().map_err(explain)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut exif = decoder.exif_metadata().ok().flatten();
    if let Some(exif) = exif.as_mut() {
        // 方向已經套到像素上，標記拿掉，免得看圖程式再轉一次。
        let _ = Orientation::remove_from_exif_chunk(exif);
    }
    let icc = decoder.icc_profile().ok().flatten();
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(explain)?;
    pixels.apply_orientation(orientation);
    let animated = format == ImageKind::Gif && frames_over_one(path);
    Ok(Source {
        pixels,
        format,
        exif,
        icc,
        animated,
    })
}

fn frames_over_one(path: &Path) -> bool {
    util::open(path)
        .ok()
        .and_then(|f| GifDecoder::new(BufReader::new(f)).ok())
        .is_some_and(|d| d.into_frames().take(2).count() > 1)
}

/// 做好一張寫到 `output`。回傳（建議檔名, 要告訴使用者的事）。
pub(crate) fn convert(
    path: &Path,
    edit: &ImageEdit,
    output: &mut Output,
) -> Result<(String, Option<String>), ToolError> {
    let fail = |why: String| ToolError::Failed(why);
    let source = load(path).map_err(fail)?;
    let kind = edit.format.unwrap_or(source.format);
    let mut pixels = source.pixels;
    pixels = match edit.turn {
        Turn::None => pixels,
        Turn::Right => pixels.rotate90(),
        Turn::Half => pixels.rotate180(),
        Turn::Left => pixels.rotate270(),
    };
    if edit.flip_horizontal {
        pixels = pixels.fliph();
    }
    if edit.flip_vertical {
        pixels = pixels.flipv();
    }
    let (width, height) = target_size(pixels.width(), pixels.height(), edit.resize);
    if let Some(limit) = side_limit(kind)
        && (width > limit || height > limit)
    {
        return Err(fail(fm_core::t!(tools::side_limit(
            &kind.label(),
            &limit,
            &width,
            &height
        ))));
    }
    if (width, height) != (pixels.width(), pixels.height()) {
        if !fits_in_memory(pixels.width(), width, height) {
            return Err(fail(fm_core::t!(tools::resize_memory(&width, &height))));
        }
        pixels = pixels.resize_exact(width, height, FilterType::Lanczos3);
    }
    let original = util::name_of(path);
    let stem = path
        .file_stem()
        .map_or_else(|| original.clone(), |s| s.to_string_lossy().into_owned());
    let name = if edit.format.is_none() {
        original
    } else {
        format!("{stem}.{}", kind.extension())
    };
    encode(pixels, kind, edit.quality, source.exif, source.icc, output)?;
    let note = source
        .animated
        .then(|| fm_core::t!(tools::animation_first_frame(&util::name_of(path))));
    Ok((name, note))
}

/// 色彩描述檔跟像素的種類對不上（例如 CMYK 解成 RGB）就不能帶。
fn matching_icc(icc: Option<Vec<u8>>, gray: bool) -> Option<Vec<u8>> {
    icc.filter(|p| p.get(16..20) == Some(if gray { b"GRAY" } else { b"RGB " }))
}

fn on_white(pixels: &DynamicImage) -> RgbImage {
    let rgba = pixels.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = u32::from(p[3]);
        let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        ::image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// 8 位元的 L／LA／RGB／RGBA。
fn eight_bit(pixels: DynamicImage) -> DynamicImage {
    use ::image::ColorType as C;
    match pixels.color() {
        C::L8 | C::La8 | C::Rgb8 | C::Rgba8 => pixels,
        C::L16 => DynamicImage::ImageLuma8(pixels.to_luma8()),
        C::La16 => DynamicImage::ImageLumaA8(pixels.to_luma_alpha8()),
        other if other.has_alpha() => DynamicImage::ImageRgba8(pixels.to_rgba8()),
        _ => DynamicImage::ImageRgb8(pixels.to_rgb8()),
    }
}

fn encode(
    pixels: DynamicImage,
    kind: ImageKind,
    quality: u8,
    exif: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    output: &mut Output,
) -> Result<(), ToolError> {
    let gray = !pixels.color().has_color();
    let icc = matching_icc(icc, gray);
    let mut writer = BufWriter::new(output.file());
    // 中繼資料寫不進去（格式不支援）不算失敗。
    fn carry(encoder: &mut impl ImageEncoder, exif: Option<Vec<u8>>, icc: Option<Vec<u8>>) {
        if let Some(icc) = icc {
            let _ = encoder.set_icc_profile(icc);
        }
        if let Some(exif) = exif {
            let _ = encoder.set_exif_metadata(exif);
        }
    }
    let result: Result<(), ImageError> = match kind {
        ImageKind::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality.clamp(1, 100));
            // JPEG 沒有透明：透明處鋪白底。
            let flat = match eight_bit(pixels) {
                p @ (DynamicImage::ImageLuma8(_) | DynamicImage::ImageRgb8(_)) => p,
                p => DynamicImage::ImageRgb8(on_white(&p)),
            };
            // EXIF 一段最多 64 KB。
            carry(&mut encoder, exif.filter(|e| e.len() < 65_000), icc);
            flat.write_with_encoder(encoder)
        }
        ImageKind::Png => {
            let mut encoder = PngEncoder::new(&mut writer);
            carry(&mut encoder, exif, icc);
            pixels.write_with_encoder(encoder)
        }
        ImageKind::Webp => {
            let mut encoder = WebPEncoder::new_lossless(&mut writer);
            carry(&mut encoder, exif, icc);
            eight_bit(pixels).write_with_encoder(encoder)
        }
        ImageKind::Gif => {
            let rgba = pixels.to_rgba8();
            GifEncoder::new(&mut writer).encode(
                &rgba,
                rgba.width(),
                rgba.height(),
                ExtendedColorType::Rgba8,
            )
        }
        other => {
            let format = match other {
                ImageKind::Bmp => ImageFormat::Bmp,
                ImageKind::Tiff => ImageFormat::Tiff,
                ImageKind::Ico => ImageFormat::Ico,
                ImageKind::Tga => ImageFormat::Tga,
                _ => ImageFormat::Qoi,
            };
            let ready = match other {
                ImageKind::Ico | ImageKind::Qoi => {
                    if pixels.color().has_alpha() || other == ImageKind::Ico {
                        DynamicImage::ImageRgba8(pixels.to_rgba8())
                    } else {
                        DynamicImage::ImageRgb8(pixels.to_rgb8())
                    }
                }
                ImageKind::Tiff => pixels,
                _ => eight_bit(pixels),
            };
            let mut buffer = std::io::Cursor::new(Vec::new());
            ready.write_to(&mut buffer, format).and_then(|()| {
                writer
                    .write_all(buffer.get_ref())
                    .map_err(ImageError::IoError)
            })
        }
    };
    result
        .and_then(|()| writer.flush().map_err(ImageError::IoError))
        .map_err(|e| ToolError::Failed(fm_core::t!(tools::cant_write_out(&explain(e)))))
}
