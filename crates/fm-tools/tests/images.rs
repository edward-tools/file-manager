//! E2：轉檔、縮放、旋轉；手機照片八種拍攝方向。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use fm_core::tools::{ImageEdit, ImageKind, Make, Resize, Turn};
use fm_tools::{Made, make};
use image::{ImageDecoder, ImageEncoder, ImageReader, Rgb, RgbImage, metadata::Orientation};

const RED: [u8; 3] = [220, 20, 20];
const GREEN: [u8; 3] = [20, 200, 20];
const BLUE: [u8; 3] = [20, 20, 220];
const WHITE: [u8; 3] = [240, 240, 240];

/// 64×32，四個象限：左上紅、右上綠、左下藍、右下白。
fn quadrants() -> RgbImage {
    RgbImage::from_fn(64, 32, |x, y| {
        Rgb(match (x < 32, y < 16) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => WHITE,
        })
    })
}

/// 只有方向標籤（0x0112）的最小 EXIF。
fn exif(orientation: u8) -> Vec<u8> {
    let mut chunk = b"II*\0\x08\0\0\0\x01\0".to_vec();
    chunk.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
    chunk.extend_from_slice(&[0, 0, 0, 0]);
    chunk
}

fn photo(t: &Temp, name: &str, orientation: u8) -> PathBuf {
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
    encoder.set_exif_metadata(exif(orientation)).unwrap();
    quadrants().write_with_encoder(encoder).unwrap();
    t.file(name, &bytes)
}

fn run(items: &[PathBuf], edit: ImageEdit) -> Made {
    let mut made = Made::default();
    make(
        &Make::Images {
            items: items.to_vec(),
            edit,
        },
        &mut made,
        &mut go(),
    )
    .unwrap();
    made
}

fn pixels(path: &Path) -> RgbImage {
    image::open(path).unwrap().to_rgb8()
}

fn orientation_of(path: &Path) -> Orientation {
    ImageReader::open(path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap()
        .orientation()
        .unwrap()
}

/// 四個象限中心各是什麼顏色（左上、右上、左下、右下）。
fn corners(picture: &RgbImage) -> [[u8; 3]; 4] {
    let (w, h) = picture.dimensions();
    [
        (w / 4, h / 4),
        (w * 3 / 4, h / 4),
        (w / 4, h * 3 / 4),
        (w * 3 / 4, h * 3 / 4),
    ]
    .map(|(x, y)| {
        let found = picture.get_pixel(x, y).0;
        *[RED, GREEN, BLUE, WHITE]
            .iter()
            .min_by_key(|c| {
                c.iter()
                    .zip(found)
                    .map(|(a, b)| u32::from(a.abs_diff(b)))
                    .sum::<u32>()
            })
            .unwrap()
    })
}

#[test]
fn all_eight_camera_orientations_come_out_upright() {
    let (r, g, b, w) = (RED, GREEN, BLUE, WHITE);
    let expected = [
        (64, [r, g, b, w]),
        (64, [g, r, w, b]),
        (64, [w, b, g, r]),
        (64, [b, w, r, g]),
        (32, [r, b, g, w]),
        (32, [b, r, w, g]),
        (32, [w, g, b, r]),
        (32, [g, w, r, b]),
    ];
    let t = Temp::new("exif");
    for (n, (width, colors)) in expected.into_iter().enumerate() {
        let n = n as u8 + 1;
        let item = photo(&t, &format!("手機 {n}.jpg"), n);
        let before = read(&item);
        for format in [None, Some(ImageKind::Png)] {
            let made = run(
                std::slice::from_ref(&item),
                ImageEdit {
                    format,
                    quality: 100,
                    ..Default::default()
                },
            );
            assert!(made.failed.is_empty(), "{:?}", made.failed);
            let out = &made.created[0];
            assert_eq!(pixels(out).width(), width, "方向 {n}");
            assert_eq!(corners(&pixels(out)), colors, "方向 {n}");
            assert_eq!(orientation_of(out), Orientation::NoTransforms, "標記要拿掉");
        }
        assert_eq!(read(&item), before, "原檔不變");
    }
}

#[test]
fn rotate_flip_and_resize() {
    let t = Temp::new("edit");
    let item = t.path("圖 & 'a';.png");
    quadrants().save(&item).unwrap();
    let edit = |edit| {
        let made = run(std::slice::from_ref(&item), edit);
        assert!(made.failed.is_empty(), "{:?}", made.failed);
        let picture = pixels(&made.created[0]);
        std::fs::remove_file(&made.created[0]).unwrap();
        (picture.dimensions(), corners(&picture))
    };
    let base = ImageEdit::default();
    let (r, g, b, w) = (RED, GREEN, BLUE, WHITE);
    assert_eq!(
        edit(ImageEdit {
            turn: Turn::Right,
            ..base
        }),
        ((32, 64), [b, r, w, g])
    );
    assert_eq!(
        edit(ImageEdit {
            turn: Turn::Left,
            ..base
        }),
        ((32, 64), [g, w, r, b])
    );
    assert_eq!(
        edit(ImageEdit {
            turn: Turn::Half,
            ..base
        }),
        ((64, 32), [w, b, g, r])
    );
    assert_eq!(
        edit(ImageEdit {
            flip_horizontal: true,
            ..base
        }),
        ((64, 32), [g, r, w, b])
    );
    assert_eq!(
        edit(ImageEdit {
            flip_vertical: true,
            ..base
        }),
        ((64, 32), [b, w, r, g])
    );
    assert_eq!(
        edit(ImageEdit {
            resize: Resize::Percent(50),
            ..base
        })
        .0,
        (32, 16)
    );
    let fit = |width, height| {
        edit(ImageEdit {
            resize: Resize::Fit { width, height },
            ..base
        })
        .0
    };
    assert_eq!(fit(Some(128), None), (128, 64));
    assert_eq!(fit(None, Some(8)), (16, 8));
    assert_eq!(fit(Some(100), Some(100)), (100, 50));
}

#[test]
fn every_output_format_is_written_and_readable() {
    let t = Temp::new("formats");
    let item = t.path("來源.png");
    image::RgbaImage::from_fn(40, 20, |x, _| {
        if x < 20 {
            image::Rgba([220, 20, 20, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    })
    .save(&item)
    .unwrap();
    for kind in ImageKind::ALL {
        let made = run(
            std::slice::from_ref(&item),
            ImageEdit {
                format: Some(kind),
                ..Default::default()
            },
        );
        assert!(made.failed.is_empty(), "{kind:?} {:?}", made.failed);
        let out = &made.created[0];
        if kind != ImageKind::Png {
            assert_eq!(out.extension().unwrap(), kind.extension());
        } else {
            assert_eq!(out, &t.path("來源 (2).png"), "不蓋掉原檔");
        }
        let back = image::open(out).unwrap();
        assert_eq!((back.width(), back.height()), (40, 20), "{kind:?}");
        if kind == ImageKind::Jpeg {
            // 透明處鋪白底。
            assert!(back.to_rgb8().get_pixel(35, 10).0.iter().all(|&c| c > 250));
        }
    }
}

#[test]
fn jpeg_quality_changes_the_size() {
    let t = Temp::new("quality");
    let item = t.path("雜訊.png");
    RgbImage::from_raw(128, 128, noise(128 * 128 * 3, 3))
        .unwrap()
        .save(&item)
        .unwrap();
    let size = |quality| {
        let made = run(
            std::slice::from_ref(&item),
            ImageEdit {
                format: Some(ImageKind::Jpeg),
                quality,
                ..Default::default()
            },
        );
        read(&made.created[0]).len()
    };
    assert!(size(30) * 2 < size(95));
}

#[test]
fn many_at_once_report_the_ones_that_fail() {
    let t = Temp::new("many");
    let good = photo(&t, &format!("{}\\好.jpg", t.deep()), 6);
    let broken = t.file("壞.jpg", b"not a picture");
    let locked = photo(&t, "鎖.jpg", 1);
    let denied = photo(&t, "權.jpg", 1);
    let large = t.path("大.png");
    RgbImage::new(300, 300).save(&large).unwrap();
    let _lock = lock(&locked);
    let _denied = Denied::new(&denied);
    let made = run(
        &[good, broken, locked, denied],
        ImageEdit {
            format: Some(ImageKind::Png),
            ..Default::default()
        },
    );
    assert_eq!(made.created.len(), 1);
    let why: Vec<_> = made.failed.iter().map(|s| s.why.as_str()).collect();
    assert_eq!(
        why,
        ["圖片內容壞掉或不完整。", "正在被其他程式使用", "沒有權限"]
    );
    let made = run(
        &[large],
        ImageEdit {
            format: Some(ImageKind::Ico),
            ..Default::default()
        },
    );
    assert!(made.failed[0].why.contains("256"), "{:?}", made.failed);
    assert!(
        !std::fs::read_dir(&t.0).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|x| x == "tmp" || x == "ico")),
        "失敗的不留半成品"
    );
}

/// 只有格式本身的邊長上限與記憶體：超過 30000 像素照做；放不下時說清楚。
#[test]
fn only_the_format_and_memory_limit_the_size() {
    use fm_core::tools::{ImageEdit, ImageKind, Make, Resize};
    let t = Temp::new("size");
    let mut bmp = Vec::new();
    RgbImage::new(100, 1)
        .write_to(&mut std::io::Cursor::new(&mut bmp), image::ImageFormat::Bmp)
        .unwrap();
    let item = t.file("a.bmp", &bmp);
    let run = |format, resize| {
        let mut made = fm_tools::Made::default();
        let edit = ImageEdit {
            format: Some(format),
            resize,
            ..ImageEdit::default()
        };
        let what = Make::Images {
            items: vec![item.clone()],
            edit,
        };
        fm_tools::make(&what, &mut made, &mut go()).unwrap();
        made
    };
    let wide = Resize::Fit {
        width: Some(40_000),
        height: None,
    };
    assert_eq!(run(ImageKind::Png, wide).created.len(), 1);
    let past = Resize::Fit {
        width: Some(70_000),
        height: None,
    };
    let jpg = run(ImageKind::Jpeg, past);
    let said = "JPG 最大 65535×65535，這張是 70000×700，請同時指定縮小。";
    assert!(jpg.failed[0].why.contains(said), "{:?}", jpg.failed);
    {
        let _en = fm_core::i18n::pin(fm_core::i18n::Lang::En);
        let jpg = run(ImageKind::Jpeg, past);
        let said = "JPG allows at most 65535×65535. This one is 70000×700, ";
        assert!(jpg.failed[0].why.contains(said), "{:?}", jpg.failed);
    }
    let webp = run(ImageKind::Webp, wide);
    assert!(webp.failed[0].why.contains("16383"), "{:?}", webp.failed);
    let memory = run(ImageKind::Png, Resize::Percent(u32::MAX));
    assert!(
        memory.failed[0].why.contains("記憶體"),
        "{:?}",
        memory.failed
    );
}
