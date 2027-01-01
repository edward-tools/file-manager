//! 「搜尋檔案內容」要的 Office 與 PDF 文字。用預覽同一套讀法，但整份看完（預覽只畫一部分），
//! 一樣只在工作行程裡呼叫。

use std::path::Path;

use fm_core::markdown::Block;
use fm_core::preview::{RichKind, extension, rich_kind};
use fm_core::search::{ContentHit, Needle, Place};

use crate::{docx, old, pdf, pptx, sheet};

/// 第一個符合的地方。`Err` 是讀不懂的原因。
pub fn find(path: &Path, data: Vec<u8>, needle: &Needle) -> Result<Option<ContentHit>, String> {
    let extension = extension(path);
    // 副檔名舊、內容其實是新版的照新版讀。
    let old = matches!(extension.as_str(), "doc" | "dot" | "ppt" | "pps" | "pot")
        && !data.starts_with(b"PK");
    match rich_kind(path) {
        Some(RichKind::Word) if old => {
            let blocks = old::all_of_word(data)?;
            Ok(first(
                needle,
                blocks.iter().map(block_text),
                Place::Paragraph,
            ))
        }
        Some(RichKind::Word) => docx::find(data, needle),
        Some(RichKind::Slides) if old => {
            let slides = old::all_of_slides(data)?;
            Ok(slides.iter().zip(1u32..).find_map(|(lines, number)| {
                first(needle, lines.iter().cloned(), |_| Place::Slide(number))
            }))
        }
        Some(RichKind::Slides) => pptx::find(data, needle),
        Some(RichKind::Excel) if extension == "xls" && data.starts_with(b"PK") => {
            sheet::find(crate::zipped_excel(&data), data, needle)
        }
        Some(RichKind::Excel) => sheet::find(&extension, data, needle),
        Some(RichKind::Pdf) => pdf::find(data, needle),
        _ => Ok(None),
    }
}

/// 一段一段看，回第一個符合的；`place` 拿到從 1 起算的段號。
pub(crate) fn first(
    needle: &Needle,
    lines: impl Iterator<Item = String>,
    place: impl Fn(u32) -> Place,
) -> Option<ContentHit> {
    lines.zip(1u32..).find_map(|(line, number)| {
        // 段落裡手動換行的各算一行。
        line.lines()
            .find_map(|part| needle.line(part))
            .map(|text| ContentHit {
                place: place(number),
                text,
            })
    })
}

fn block_text(block: &Block) -> String {
    match block {
        Block::Heading(_, text)
        | Block::Paragraph(text)
        | Block::Item(_, _, text)
        | Block::Quote(text) => text.clone(),
        Block::Code(lines) => lines.join("\n"),
        Block::Row(cells, _) => cells.join("\t"),
        Block::Styled(inner, _) => block_text(inner),
        Block::Rule | Block::Image(_) => String::new(),
    }
}
