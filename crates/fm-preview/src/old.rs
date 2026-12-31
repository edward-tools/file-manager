//! 舊版 Word（doc、dot）與 PowerPoint（ppt、pps、pot）。
//!
//! Word 97-2003 與 PowerPoint 97-2003 交給 `office_oxide` 讀。Word 95 的字是照
//! 碼頁存的（`office_oxide` 一個位元組當一個字，中文會變亂碼），所以自己讀。
//! 讀出來的字看起來不對就說看不了，寧可不顯示也不顯示亂碼。

use std::io::{Cursor, Read};

use encoding_rs::{
    BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
use fm_core::api::{Document, DocumentBody, DocumentRequest};
use fm_core::markdown::Block;
use office_oxide::doc::DocError;
use office_oxide::ir::{Element, InlineContent, List, Table};
use office_oxide::ppt::{PptDocument, PptError, SlideText, TextRun, TextType};
use office_oxide::{DocumentFormat, OfficeError};

use crate::ooxml::{self, Output, Rich, broken};
use crate::protocol::{MOST_BLOCKS, MOST_COLUMNS};

type Compound<'a> = cfb::CompoundFile<Cursor<&'a [u8]>>;

/// 打開舊版 Office 的複合文件。
fn open(data: &[u8]) -> Result<Compound<'_>, String> {
    let file = cfb::CompoundFile::open(Cursor::new(data)).map_err(|_| broken())?;
    // 有密碼的新版檔案改成舊版副檔名。
    if file.exists("/EncryptedPackage") {
        return Err(fm_core::t!(preview::password).into());
    }
    Ok(file)
}

fn stream(file: &mut Compound, name: &str) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    file.open_stream(name).ok()?.read_to_end(&mut data).ok()?;
    Some(data)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// 中文的 Big5／GBK 被當成西歐文字時，幾乎每個字都落在 U+0080～U+00FF。
fn readable<'a>(texts: impl Iterator<Item = &'a str>) -> bool {
    let (mut all, mut high, mut bad) = (0u64, 0u64, 0u64);
    for c in texts.flat_map(str::chars).filter(|c| !c.is_whitespace()) {
        all += 1;
        high += u64::from(('\u{80}'..='\u{ff}').contains(&c));
        bad += u64::from(c == '\u{fffd}');
    }
    high * 10 <= all * 3 && bad * 100 <= all
}

fn document(out: Output, page: u32, pages: u32) -> Document {
    Document {
        body: DocumentBody::Blocks(out.blocks),
        pictures: out.pictures,
        page,
        pages,
        sheets: Vec::new(),
        truncated: out.truncated,
    }
}

fn texts(blocks: &[Block]) -> impl Iterator<Item = &str> {
    blocks.iter().flat_map(|block| {
        let inner = match block {
            Block::Styled(inner, _) => inner,
            other => other,
        };
        match inner {
            Block::Heading(_, t) | Block::Paragraph(t) | Block::Item(_, _, t) => {
                std::slice::from_ref(t)
            }
            Block::Row(cells, _) => cells,
            _ => &[],
        }
        .iter()
        .map(String::as_str)
    })
}

// ---- Word ----

/// 搜尋內容：整份的段落（預覽只留前面一部分）。
pub(crate) fn all_of_word(data: Vec<u8>) -> Result<Vec<Block>, String> {
    let request = DocumentRequest {
        page: 0,
        width: 0,
        scale: 1.,
        load_large: true,
        web: false,
    };
    let _all = ooxml::Unlimited::new();
    Ok(match word(data, request)?.body {
        DocumentBody::Blocks(blocks) => blocks,
        _ => Vec::new(),
    })
}

/// 搜尋內容：每一張投影片的每一行。
pub(crate) fn all_of_slides(data: Vec<u8>) -> Result<Vec<Vec<String>>, String> {
    let deck = PptDocument::from_reader(Cursor::new(data)).map_err(|e| match e {
        PptError::Encrypted => fm_core::t!(preview::password).to_owned(),
        _ => broken(),
    })?;
    Ok(deck.slides.iter().map(slide_lines).collect())
}

/// 一張投影片要找的行：文字方塊的每一行，再加表格的每一列。
fn slide_lines(slide: &SlideText) -> Vec<String> {
    let runs = slide.text_runs.iter();
    let mut lines: Vec<String> = runs
        .flat_map(|run| run.text.split(['\r', '\n', '\u{b}']))
        .map(str::to_owned)
        .collect();
    for row in slide.tables.iter().flat_map(|table| &table.rows) {
        let cells: Vec<String> = row
            .iter()
            .map(|runs| {
                let text: Vec<&str> = runs.iter().map(|r| r.text.trim()).collect();
                text.join(" ").replace(['\r', '\n', '\u{b}'], " ")
            })
            .collect();
        lines.push(cells.join("\t"));
    }
    lines
}

pub(crate) fn word(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    if data.starts_with(b"{\\rtf") {
        return Err(fm_core::t!(preview::rtf).into());
    }
    let main = stream(&mut open(&data)?, "/WordDocument").ok_or_else(broken)?;
    let (magic, flags) = (u16_at(&main, 0), u16_at(&main, 0x0A).ok_or_else(broken)?);
    if flags & 0x0100 != 0 {
        return Err(fm_core::t!(preview::password).into());
    }
    let out = match magic {
        Some(0xA5EC) => word97(data, request)?,
        Some(0xA5DC) => word95(&main, flags, request)?,
        _ => return Err(fm_core::t!(preview::old_word).into()),
    };
    if !readable(texts(&out.blocks)) {
        return Err(fm_core::t!(preview::unknown_text).into());
    }
    Ok(document(out, 0, 1))
}

fn word97(data: Vec<u8>, request: DocumentRequest) -> Result<Output, String> {
    let read = office_oxide::Document::from_reader(Cursor::new(data), DocumentFormat::Doc);
    let ir = read
        .map_err(|e| match e {
            OfficeError::Doc(DocError::Encrypted) => fm_core::t!(preview::password).to_owned(),
            _ => broken(),
        })?
        .to_ir();
    let mut out = Output::new(request.width);
    out.truncated = ir.metadata.text_truncated;
    for section in &ir.sections {
        elements(&section.elements, &mut out);
    }
    Ok(out)
}

fn rich(content: &[InlineContent]) -> Rich {
    let mut text = Rich::default();
    for part in content {
        match part {
            InlineContent::Text(span) => text.push(&span.text, span.bold, span.italic),
            InlineContent::LineBreak => text.push("\n", false, false),
            _ => {}
        }
    }
    text
}

fn add(out: &mut Output, text: Rich, make: impl FnOnce(String) -> Block) {
    if !text.text.trim().is_empty() {
        out.push(text.block(make));
    }
}

fn elements(list: &[Element], out: &mut Output) {
    for element in list {
        if out.full() {
            out.truncated = true;
            return;
        }
        match element {
            Element::Heading(h) => {
                let level = h.level.clamp(1, 6);
                add(out, rich(&h.content), |t| Block::Heading(level, t));
            }
            Element::Paragraph(p) => add(out, rich(&p.content), Block::Paragraph),
            Element::List(l) => items(l, usize::from(l.level), out),
            Element::Table(t) => table(t, out),
            Element::TextBox(b) => elements(&b.content, out),
            Element::Image(image) => {
                if let Some(data) = &image.data {
                    out.picture(Some(data.clone()));
                }
            }
            _ => {}
        }
    }
}

/// 一律寫圓點：套件讀舊檔的清單定義會錯位，照它的說法項目符號可能變成數字。
fn items(list: &List, level: usize, out: &mut Output) {
    let level = level.min(8);
    for item in &list.items {
        if out.full() {
            out.truncated = true;
            return;
        }
        for (at, element) in item.content.iter().enumerate() {
            match element {
                Element::Paragraph(p) if at == 0 => {
                    add(out, rich(&p.content), |t| Block::Item(level, "•".into(), t));
                }
                other => elements(std::slice::from_ref(other), out),
            }
        }
        if let Some(nested) = &item.nested {
            items(nested, level + 1, out);
        }
    }
}

/// 儲存格裡的字接成一行。
fn plain(list: &[Element]) -> String {
    let mut inner = Output::new(64);
    elements(list, &mut inner);
    let lines: Vec<&str> = texts(&inner.blocks).collect();
    lines.join(" ")
}

fn table(table: &Table, out: &mut Output) {
    let mut rows = Vec::new();
    for row in table.rows.iter().take(MOST_BLOCKS) {
        let mut cells = Vec::new();
        for cell in &row.cells {
            if cells.len() >= MOST_COLUMNS {
                break;
            }
            cells.push(plain(&cell.content));
            let span = (cell.col_span as usize).min(MOST_COLUMNS);
            cells.extend((1..span).map(|_| String::new()));
        }
        cells.truncate(MOST_COLUMNS);
        rows.push(cells);
    }
    rows_to_blocks(rows, out);
}

fn rows_to_blocks(rows: Vec<Vec<String>>, out: &mut Output) {
    let widest = rows.iter().map(Vec::len).max().unwrap_or(0);
    for (index, mut cells) in rows.into_iter().enumerate() {
        cells.resize(widest, String::new());
        out.push(Block::Row(cells, index == 0));
    }
}

/// Word 95 的語言代碼 → 字用的碼頁。
fn encoding(language: u16) -> &'static Encoding {
    match language {
        0x0404 | 0x0C04 | 0x1404 => BIG5,
        0x0804 | 0x1004 => GBK,
        0x0411 => SHIFT_JIS,
        0x0412 => EUC_KR,
        _ => match language & 0x3FF {
            0x19 | 0x02 | 0x22 | 0x23 => WINDOWS_1251,
            0x15 | 0x05 | 0x1B | 0x0E | 0x24 | 0x1A | 0x18 => WINDOWS_1250,
            0x08 => WINDOWS_1253,
            0x1F => WINDOWS_1254,
            0x0D => WINDOWS_1255,
            0x01 => WINDOWS_1256,
            0x25..=0x27 => WINDOWS_1257,
            0x2A => WINDOWS_1258,
            0x1E => WINDOWS_874,
            _ => WINDOWS_1252,
        },
    }
}

/// 快速儲存過的檔案：正文分成好幾段，依序列在 CLX 裡。回傳（位置、字數）。
fn pieces(clx: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut at = 0;
    while *clx.get(at)? == 1 {
        at += 3 + usize::from(u16_at(clx, at + 1)?);
    }
    if *clx.get(at)? != 2 {
        return None;
    }
    let length = u32_at(clx, at + 1)? as usize;
    let table = clx.get(at + 5..(at + 5).checked_add(length)?)?;
    let count = length.checked_sub(4)? / 12;
    (0..count)
        .map(|i| {
            let start = u32_at(table, i * 4)?;
            let chars = u32_at(table, i * 4 + 4)?.checked_sub(start)?;
            let offset = u32_at(table, (count + 1) * 4 + i * 8 + 2)?;
            Some((offset as usize, chars as usize))
        })
        .collect()
}

fn word95(main: &[u8], flags: u16, request: DocumentRequest) -> Result<Output, String> {
    let number = |at| u32_at(main, at).map(|v| v as usize).ok_or_else(broken);
    let language = u16_at(main, 6).ok_or_else(broken)?;
    let (from, to) = (number(0x18)?, number(0x1C)?);
    let all = main.get(from..to).ok_or_else(broken)?;
    // 兩個位元組一個字的版本，結尾的換段記號是 0D 00。
    let wide = flags & 0x1000 != 0 && all.ends_with(&[0x0D, 0]);
    let unit = if wide { 2 } else { 1 };
    let parts = if flags & 0x0004 != 0 && number(0x164)? != 0 {
        let start = number(0x160)?;
        let clx = main.get(start..start.saturating_add(number(0x164)?));
        clx.and_then(pieces).ok_or_else(broken)?
    } else {
        vec![(from, all.len() / unit)]
    };
    // 只要正文（後面是註腳、頁首頁尾）。
    let mut left = number(0x34)?;
    let mut bytes = Vec::new();
    for (offset, chars) in parts {
        let chars = chars.min(left);
        left -= chars;
        let end = offset.saturating_add(chars.saturating_mul(unit));
        bytes.extend_from_slice(main.get(offset..end).ok_or_else(broken)?);
        if bytes.len() > main.len() {
            return Err(broken());
        }
    }
    let encoding = if wide {
        encoding_rs::UTF_16LE
    } else {
        encoding(language)
    };
    let (text, _) = encoding.decode_without_bom_handling(&bytes);
    Ok(paragraphs(&text, request))
}

/// Word 正文裡的控制字元：換段、表格格子、欄位指令。
fn paragraphs(text: &str, request: DocumentRequest) -> Output {
    let mut out = Output::new(request.width);
    let mut line = String::new();
    // 每一層欄位：還在指令那一段嗎（指令不顯示，結果才顯示）。
    let mut fields: Vec<bool> = Vec::new();
    let mut cell = false;
    let end = |line: &mut String, out: &mut Output| {
        let mut rich = Rich::default();
        rich.push(line.trim_end(), false, false);
        add(out, rich, Block::Paragraph);
        line.clear();
    };
    for c in text.chars() {
        if out.full() {
            out.truncated = true;
            break;
        }
        let after_cell = std::mem::take(&mut cell);
        match c {
            '\u{13}' => fields.push(true),
            '\u{14}' => {
                if let Some(code) = fields.last_mut() {
                    *code = false;
                }
            }
            '\u{15}' => {
                fields.pop();
            }
            _ if fields.contains(&true) => {}
            '\r' | '\u{c}' => end(&mut line, &mut out),
            // 一格的結尾；連著兩個是一列的結尾。
            '\u{7}' if after_cell => end(&mut line, &mut out),
            '\u{7}' => {
                line.push('\t');
                cell = true;
            }
            '\u{b}' => line.push('\n'),
            '\t' => line.push('\t'),
            c if c < ' ' => {}
            c => line.push(c),
        }
    }
    end(&mut line, &mut out);
    out
}

// ---- PowerPoint ----

pub(crate) fn slides(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    let mut file = open(&data)?;
    // PowerPoint 95 以前的格式不一樣，中文會讀成亂碼。
    if !file.exists("/PP97_DUALSTORAGE/PowerPoint Document")
        && let Some(user) = stream(&mut file, "/Current User")
        && u32_at(&user, 12) == Some(0xE391_C05F)
        && u16_at(&user, 22) != Some(0x03F4)
    {
        return Err(fm_core::t!(preview::old_powerpoint).into());
    }
    let deck = PptDocument::from_reader(Cursor::new(data)).map_err(|e| match e {
        PptError::Encrypted => fm_core::t!(preview::password).to_owned(),
        _ => broken(),
    })?;
    let count = deck.slides.len() as u32;
    if count == 0 {
        return Err(fm_core::t!(preview::no_slides).into());
    }
    let all = deck.slides.iter().flat_map(|s| &s.text_runs);
    if !readable(all.map(|r| r.text.as_str())) {
        return Err(fm_core::t!(preview::unknown_text).into());
    }
    let index = request.page.min(count - 1);
    let mut out = Output::new(request.width);
    out.truncated = !deck.text_complete();
    slide(&deck.slides[index as usize], &mut out);
    Ok(document(out, index, count))
}

/// 一段文字的段落：（標題以外的層數、有粗斜體的字）。
fn lines(run: &TextRun) -> Vec<(usize, Rich)> {
    let mut found = Vec::new();
    let mut text = Rich::default();
    let mut start = 0;
    let level = |at: usize| {
        let span = run
            .para_formats
            .iter()
            .find(|p| p.start <= at && at < p.end);
        usize::from(span.and_then(|p| p.format.indent_level).unwrap_or(0)).min(8)
    };
    let mut styles = run.char_formats.iter().peekable();
    for (at, c) in run.text.chars().enumerate() {
        while styles.next_if(|s| s.end <= at).is_some() {}
        let style = styles.peek().filter(|s| s.start <= at).map(|s| &s.format);
        match c {
            '\r' | '\n' => {
                found.push((level(start), std::mem::take(&mut text)));
                start = at + 1;
            }
            '\u{b}' => text.push("\n", false, false),
            c => text.push(
                c.encode_utf8(&mut [0; 4]),
                style.and_then(|s| s.bold).unwrap_or(false),
                style.and_then(|s| s.italic).unwrap_or(false),
            ),
        }
    }
    found.push((level(start), text));
    found.retain(|(_, t)| !t.text.trim().is_empty());
    found
}

fn slide(slide: &SlideText, out: &mut Output) {
    let mut titles = Vec::new();
    for run in &slide.text_runs {
        if run.text_type == TextType::Notes {
            continue;
        }
        // 有的檔案只在版面配置框上寫它是標題或內文，文字種類是「其他」。
        let role = run.placeholder_role.as_deref();
        let title = matches!(run.text_type, TextType::Title | TextType::CenterTitle)
            || matches!(role, Some("title" | "ctrTitle"));
        let body = matches!(
            run.text_type,
            TextType::Body | TextType::HalfBody | TextType::QuarterBody
        ) || matches!(role, Some("body" | "obj"));
        for (level, text) in lines(run) {
            if title {
                titles.push(text.block(|t| Block::Heading(2, t)));
            } else if body {
                add(out, text, |t| Block::Item(level, "•".into(), t));
            } else {
                add(out, text, Block::Paragraph);
            }
        }
    }
    for table in &slide.tables {
        let rows = table.rows.iter().take(MOST_BLOCKS).map(|row| {
            let cells = row.iter().take(MOST_COLUMNS).map(|runs| {
                let text: Vec<&str> = runs.iter().map(|r| r.text.trim()).collect();
                text.join(" ").replace(['\r', '\n', '\u{b}'], " ")
            });
            cells.collect()
        });
        rows_to_blocks(rows.collect(), out);
    }
    // 標題放最上面。
    out.blocks.splice(0..0, titles);
    out.blocks.truncate(MOST_BLOCKS);
    if out.blocks.is_empty() {
        out.push(Block::Quote(fm_core::t!(preview::old_slide_no_text).into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_oxide::ppt::TableBlock;

    /// 舊 .ppt 的表格另外放，搜尋要跟預覽一樣看得到。
    #[test]
    fn slide_tables_are_searched_row_by_row() {
        let run = |text: &str| TextRun {
            text: text.into(),
            ..TextRun::default()
        };
        let slide = SlideText {
            text_runs: vec![run("標題\r內文")],
            tables: vec![TableBlock {
                rows: vec![
                    vec![vec![run("場地")], vec![run("王小明")]],
                    vec![vec![run("時間")], vec![]],
                ],
            }],
            ..SlideText::default()
        };
        assert_eq!(
            slide_lines(&slide),
            ["標題", "內文", "場地\t王小明", "時間\t"]
        );
    }
}
