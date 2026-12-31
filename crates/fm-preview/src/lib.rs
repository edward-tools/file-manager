//! PDF 與 Office 預覽的解析。檔案可能是壞的或惡意的，所以只在 `fm.exe --preview-worker`
//! 裡呼叫（行程有記憶體上限與時間上限），主程式再檢查一次送回來的東西（[`protocol`]）。

mod docx;
mod numfmt;
mod old;
mod ooxml;
mod pdf;
mod pptx;
pub mod protocol;
pub mod search;
mod sheet;

use std::path::Path;

use fm_core::api::{Bitmap, Document, DocumentRequest};
use fm_core::preview::{RichKind, extension};

/// 一次預覽最多讀這麼大的檔案。
pub const FILE_LIMIT: u64 = 256 << 20;

/// zip 包著的 Excel 是哪一種。
fn zipped_excel(data: &[u8]) -> &'static str {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(data));
    match zip {
        Ok(zip) if zip.index_for_name("xl/workbook.bin").is_some() => "xlsb",
        _ => "xlsx",
    }
}

/// 把網頁截下來的 PNG 轉成畫面要的點陣圖。
pub fn picture_from_png(data: &[u8]) -> Option<Bitmap> {
    ooxml::decode(data, protocol::LONGEST_SIDE)
}

/// 解析一個檔案。`Err` 是給使用者看的原因。網頁不在這裡畫。
pub fn parse(
    path: &Path,
    kind: RichKind,
    data: Vec<u8>,
    request: DocumentRequest,
) -> Result<Document, String> {
    // 舊版 Office 是另一種格式（副檔名舊、內容其實是新版的照新版讀）。
    let extension = extension(path);
    let old = matches!(extension.as_str(), "doc" | "dot" | "ppt" | "pps" | "pot")
        && !data.starts_with(b"PK");
    let open_instead = |reason: String| fm_core::t!(preview::open_instead(&reason));
    match kind {
        RichKind::Pdf => pdf::render(data, request),
        RichKind::Word if old => old::word(data, request).map_err(open_instead),
        RichKind::Slides if old => old::slides(data, request).map_err(open_instead),
        RichKind::Word => docx::parse(data, request),
        RichKind::Slides => pptx::parse(data, request),
        // 副檔名是 .xls、內容其實是新版的。
        RichKind::Excel if extension == "xls" && data.starts_with(b"PK") => {
            sheet::parse(zipped_excel(&data), data, request)
        }
        RichKind::Excel => sheet::parse(&extension, data, request),
        RichKind::Html => Err(fm_core::t!(preview::no_preview).into()),
    }
}
