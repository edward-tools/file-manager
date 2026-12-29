//! 彩色的資料夾與檔案圖示：自己畫的 SVG（`assets/icons`），照實際像素畫一次就留著。
//! 程式（exe、lnk、ico、msi 等）與不認得的類型用系統的圖示，系統給不出來才畫這裡的。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use fm_core::api::{Bitmap, Entry, EntryKind};
use fm_core::preview;
use gpui_kit::*;
use resvg::{tiny_skia, usvg};

use crate::images::render_image;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    Folder,
    FolderLink,
    FolderShare,
    Drive,
    Sheet,
    Doc,
    Slides,
    Pdf,
    Image,
    Video,
    Audio,
    Archive,
    Disc,
    Code,
    Program,
    Text,
    File,
}

macro_rules! icons {
    ($($art:ident => $file:literal),+ $(,)?) => {
        fn source(art: Art) -> &'static [u8] {
            match art {
                $(Art::$art => include_bytes!(concat!("../assets/icons/", $file, ".svg")),)+
            }
        }
    };
}

icons! {
    Folder => "folder",
    FolderLink => "folder-link",
    FolderShare => "folder-share",
    Drive => "drive",
    Sheet => "sheet",
    Doc => "doc",
    Slides => "slides",
    Pdf => "pdf",
    Image => "image",
    Video => "video",
    Audio => "audio",
    Archive => "archive",
    Disc => "disc",
    Code => "code",
    Program => "program",
    Text => "text",
    File => "file",
}

impl Art {
    pub fn of(entry: &Entry) -> Self {
        match entry.kind {
            EntryKind::Drive => Self::Drive,
            EntryKind::Share => Self::FolderShare,
            EntryKind::Folder if entry.flags.link => Self::FolderLink,
            EntryKind::Folder => Self::Folder,
            EntryKind::File => Self::of_extension(&preview::extension(Path::new(&entry.name))),
        }
    }

    pub fn of_extension(extension: &str) -> Self {
        match extension {
            "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" => Self::Sheet,
            "doc" | "docx" | "odt" | "rtf" | "pages" => Self::Doc,
            "ppt" | "pptx" | "odp" => Self::Slides,
            "pdf" => Self::Pdf,
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "tif" | "tiff" | "svg"
            | "avif" | "raw" | "psd" => Self::Image,
            "mp4" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "ts2" => Self::Video,
            "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "wma" | "opus" => Self::Audio,
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "tgz" | "tbz" | "tbz2" | "txz"
            | "zst" | "tzst" | "cab" => Self::Archive,
            "iso" | "img" | "vhd" | "vhdx" => Self::Disc,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "cpp" | "h" | "cs" | "java"
            | "go" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "css" | "sh" | "ps1"
            | "sql" => Self::Code,
            "exe" | "msi" | "bat" | "cmd" | "com" | "dll" | "msix" | "appx" => Self::Program,
            "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "srt" => Self::Text,
            _ => Self::File,
        }
    }
}

/// 把 SVG 畫成 `pixels` 見方的點陣圖（BGRA、預乘透明度，跟後端給的圖同一種格式）。
fn rasterize(art: Art, pixels: u32) -> Option<Bitmap> {
    let tree = usvg::Tree::from_data(source(art), &usvg::Options::default()).ok()?;
    let mut canvas = tiny_skia::Pixmap::new(pixels, pixels)?;
    let scale = pixels as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut canvas.as_mut(),
    );
    let mut data = canvas.take();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Bitmap {
        width: pixels,
        height: pixels,
        bgra: data.into(),
    })
}

thread_local! {
    /// 種類與大小都有限，不用丟。
    static DRAWN: RefCell<HashMap<(Art, u32), Arc<RenderImage>>> = RefCell::default();
}

fn image(art: Art, pixels: u32) -> Option<Arc<RenderImage>> {
    DRAWN.with_borrow_mut(|drawn| {
        if let Some(found) = drawn.get(&(art, pixels)) {
            return Some(found.clone());
        }
        let made = render_image(rasterize(art, pixels)?)?;
        drawn.insert((art, pixels), made.clone());
        Some(made)
    })
}

/// 畫面上 `size` 見方的圖示；照螢幕縮放畫成剛好的像素，小圖不會糊。
pub fn element(art: Art, size: f32, window: &Window) -> AnyElement {
    let device = ((size * window.scale_factor()).round() as u32).clamp(8, 512);
    match image(art, device) {
        Some(image) => img(image).size(px(size)).flex_shrink_0().into_any_element(),
        None => div().size(px(size)).flex_shrink_0().into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Art, rasterize};

    #[test]
    fn every_icon_draws_something_at_small_and_large_sizes() {
        let all = [
            Art::Folder,
            Art::FolderLink,
            Art::FolderShare,
            Art::Drive,
            Art::Sheet,
            Art::Doc,
            Art::Slides,
            Art::Pdf,
            Art::Image,
            Art::Video,
            Art::Audio,
            Art::Archive,
            Art::Disc,
            Art::Code,
            Art::Program,
            Art::Text,
            Art::File,
        ];
        for art in all {
            for pixels in [16, 20, 35, 224] {
                let bitmap = rasterize(art, pixels).unwrap_or_else(|| panic!("{art:?}"));
                let solid = bitmap.bgra.chunks(4).filter(|p| p[3] > 0).count();
                assert!(solid > (pixels * pixels / 4) as usize, "{art:?} {pixels}");
            }
        }
    }
}
