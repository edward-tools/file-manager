//! Excel（xlsx、xlsm、xls、xlsb）一次一張工作表：存檔時算好的值，照儲存格的格式顯示。
//! 隱藏的工作表不列出。
//!
//! 值交給 `calamine` 讀。xls 與 xlsb 的數字格式它不給，另外讀那幾種紀錄。

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::rc::Rc;

use calamine::{
    Data, DataRef, ExcelDateTime, ExcelDateTimeType, Reader as _, Sheet, SheetVisible, Xls, Xlsb,
    Xlsx,
};
use fm_core::api::{Document, DocumentBody, DocumentRequest};
use fm_core::search::{ContentHit, Needle, Place};

use crate::numfmt;
use crate::ooxml::{Package, broken, has_password};
use crate::protocol::{MOST_COLUMNS, MOST_ROWS, MOST_SHEETS};

/// 一格最多顯示這麼多個字。
const LONGEST_CELL: usize = 2_000;
/// 整張表的字加起來最多這麼多位元組（送回主程式的結果有上限）。
const MOST_TEXT: usize = 12 << 20;
/// 只看最左邊到這一欄的儲存格。
const FARTHEST_COLUMN: u32 = 1_000;

/// (列, 欄) → 數字格式。
type Formats = HashMap<(u32, u32), Rc<str>>;

/// 收集到的儲存格，只留前面幾列。
#[derive(Default)]
struct Cells {
    rows: BTreeMap<(u32, u32), String>,
    first_row: Option<u32>,
    truncated: bool,
    bytes: usize,
}

impl Cells {
    /// 回傳 `false` 表示後面的列都不要了（儲存格是一列一列來的）。
    fn add(&mut self, (row, column): (u32, u32), text: String) -> bool {
        // 只有格式沒有值的格子不算：不然前面一大段空列會把後面的資料擠掉。
        if text.is_empty() {
            return true;
        }
        let first = *self.first_row.get_or_insert(row);
        if row.saturating_sub(first) >= MOST_ROWS as u32 {
            self.truncated = true;
            return false;
        }
        if column >= FARTHEST_COLUMN {
            self.truncated = true;
        } else {
            let text = match text.char_indices().nth(LONGEST_CELL) {
                Some((end, _)) => format!("{}…", &text[..end]),
                None => text,
            };
            self.bytes += text.len();
            if self.bytes > MOST_TEXT {
                self.truncated = true;
                return false;
            }
            self.rows.insert((row, column), text);
        }
        true
    }

    fn table(mut self) -> (Vec<Vec<String>>, bool) {
        let top = self.rows.keys().map(|k| k.0).min().unwrap_or(0);
        let left = self.rows.keys().map(|k| k.1).min().unwrap_or(0);
        let mut table: Vec<Vec<String>> = Vec::new();
        for ((row, column), text) in std::mem::take(&mut self.rows) {
            let (row, column) = ((row - top) as usize, (column - left) as usize);
            if row >= MOST_ROWS || column >= MOST_COLUMNS {
                self.truncated = true;
                continue;
            }
            if table.len() <= row {
                table.resize(row + 1, Vec::new());
            }
            if table[row].len() <= column {
                table[row].resize(column + 1, String::new());
            }
            table[row][column] = text;
        }
        (table, self.truncated)
    }
}

pub(crate) fn parse(
    extension: &str,
    data: Vec<u8>,
    request: DocumentRequest,
) -> Result<Document, String> {
    // 有密碼的 xlsx／xlsb 外面包的是舊式複合文件。
    if extension != "xls" && has_password(&data) {
        return Err(fm_core::t!(preview::password).into());
    }
    if extension != "xls" {
        Package::check(&data)?;
    }
    let mut cells = Cells::default();
    let (names, index) = match extension {
        "xls" => {
            let mut book = Xls::new(Cursor::new(data.clone())).map_err(|e| match e {
                calamine::XlsError::Password => fm_core::t!(preview::password).to_owned(),
                _ => broken(),
            })?;
            let (names, index, at) = pick(book.sheets_metadata(), request.page)?;
            let (formats, late) = xls_formats(data, at);
            // 圖表工作表沒有格子。
            if let Ok(range) = book.worksheet_range(&names[index]) {
                let (top, left) = range.start().unwrap_or((0, 0));
                for (row, column, value) in range.used_cells() {
                    let at = (top + row as u32, left + column as u32);
                    if !cells.add(at, shown(value, formats.get(&at).map(|f| &**f), late)) {
                        break;
                    }
                }
            }
            (names, index)
        }
        "xlsb" => {
            let mut book = Xlsb::new(Cursor::new(data.clone())).map_err(|_| broken())?;
            let (names, index, at) = pick(book.sheets_metadata(), request.page)?;
            let (formats, late) = xlsb_formats(data, at);
            if let Ok(mut reader) = book.worksheet_cells_reader(&names[index]) {
                while let Some(cell) = reader.next_cell().map_err(|_| broken())? {
                    let at = cell.get_position();
                    let format = formats.get(&at).map(|f| &**f);
                    let text = shown(&owned(cell.get_value()), format, late);
                    if !cells.add(at, text) {
                        break;
                    }
                }
            }
            (names, index)
        }
        _ => {
            let late = xlsx_1904(data.clone());
            let mut book = Xlsx::new(Cursor::new(data)).map_err(|_| broken())?;
            let (names, index, _) = pick(book.sheets_metadata(), request.page)?;
            xlsx_cells(&mut book, &names[index], late, |at, text| {
                cells.add(at, text)
            })?;
            (names, index)
        }
    };
    let (table, truncated) = cells.table();
    Ok(Document {
        body: DocumentBody::Table(table),
        pictures: Vec::new(),
        page: index as u32,
        pages: names.len() as u32,
        sheets: names,
        truncated,
    })
}

/// 一張 xlsx 工作表的每一格，照格式顯示的字；`each` 回 false 就停。
fn xlsx_cells<R: std::io::Read + std::io::Seek>(
    book: &mut Xlsx<R>,
    name: &str,
    late: bool,
    mut each: impl FnMut((u32, u32), String) -> bool,
) -> Result<(), String> {
    let Ok(mut reader) = book.worksheet_cells_reader(name) else {
        return Ok(());
    };
    while let Some((cell, style)) = reader.next_cell_with_style_id().map_err(|_| broken())? {
        // 中文版的內建編號 calamine 不認得，給的是 General。
        let format = reader
            .styles()
            .get(style)
            .and_then(|s| s.number_format.as_ref())
            .and_then(|f| {
                let id = f.format_id.and_then(|id| u16::try_from(id).ok());
                match (id, f.format_code.as_str()) {
                    // 系統短日期：calamine 給的是美式寫法，照原本的方式顯示。
                    (Some(14 | 22), _) => None,
                    (Some(id), "General") => numfmt::builtin(id),
                    (_, code) => Some(code),
                }
            });
        let text = shown(&owned(cell.get_value()), format, late);
        if !each(cell.get_position(), text) {
            break;
        }
    }
    Ok(())
}

/// 把一格一格的字接成一列一列，找到符合的那一列就停。
struct Rows<'a> {
    needle: &'a Needle,
    sheet: u32,
    name: &'a str,
    row: u32,
    text: String,
    hit: Option<ContentHit>,
}

impl<'a> Rows<'a> {
    fn new(needle: &'a Needle, sheet: u32, name: &'a str) -> Self {
        Rows {
            needle,
            sheet,
            name,
            row: 0,
            text: String::new(),
            hit: None,
        }
    }

    fn add(&mut self, (row, _): (u32, u32), text: String) -> bool {
        if row != self.row {
            self.end();
            self.row = row;
        }
        if !text.is_empty() {
            if !self.text.is_empty() {
                self.text.push('\t');
            }
            self.text.push_str(&text);
        }
        self.hit.is_none()
    }

    fn end(&mut self) {
        if self.hit.is_none() && !self.text.is_empty() {
            self.hit = self.needle.line(&self.text).map(|text| ContentHit {
                place: Place::Row {
                    sheet: self.sheet,
                    name: self.name.to_owned(),
                    row: self.row.saturating_add(1),
                },
                text,
            });
        }
        self.text.clear();
    }
}

/// 搜尋內容：看得到的每一張工作表，一列算一行。
pub(crate) fn find(
    extension: &str,
    data: Vec<u8>,
    needle: &Needle,
) -> Result<Option<ContentHit>, String> {
    if extension != "xls" && has_password(&data) {
        return Err(fm_core::t!(preview::password).into());
    }
    if extension != "xls" {
        Package::check(&data)?;
    }
    let visible = |all: &[Sheet]| -> Vec<(usize, String)> {
        let shown = all.iter().enumerate();
        shown
            .filter(|(_, s)| s.visible == SheetVisible::Visible)
            .take(MOST_SHEETS)
            .map(|(at, s)| (at, s.name.clone()))
            .collect()
    };
    match extension {
        "xls" => {
            let mut book = Xls::new(Cursor::new(data.clone())).map_err(|e| match e {
                calamine::XlsError::Password => fm_core::t!(preview::password).to_owned(),
                _ => broken(),
            })?;
            for ((at, name), sheet) in visible(book.sheets_metadata()).into_iter().zip(0u32..) {
                let (formats, late) = xls_formats(data.clone(), at);
                let Ok(range) = book.worksheet_range(&name) else {
                    continue;
                };
                let mut found = Rows::new(needle, sheet, &name);
                let (top, left) = range.start().unwrap_or((0, 0));
                for (row, column, value) in range.used_cells() {
                    let at = (top + row as u32, left + column as u32);
                    if !found.add(at, shown(value, formats.get(&at).map(|f| &**f), late)) {
                        break;
                    }
                }
                found.end();
                if found.hit.is_some() {
                    return Ok(found.hit);
                }
            }
        }
        "xlsb" => {
            let mut book = Xlsb::new(Cursor::new(data.clone())).map_err(|_| broken())?;
            for ((at, name), sheet) in visible(book.sheets_metadata()).into_iter().zip(0u32..) {
                let (formats, late) = xlsb_formats(data.clone(), at);
                let Ok(mut reader) = book.worksheet_cells_reader(&name) else {
                    continue;
                };
                let mut found = Rows::new(needle, sheet, &name);
                while let Some(cell) = reader.next_cell().map_err(|_| broken())? {
                    let at = cell.get_position();
                    let format = formats.get(&at).map(|f| &**f);
                    if !found.add(at, shown(&owned(cell.get_value()), format, late)) {
                        break;
                    }
                }
                found.end();
                if found.hit.is_some() {
                    return Ok(found.hit);
                }
            }
        }
        _ => {
            let late = xlsx_1904(data.clone());
            let mut book = Xlsx::new(Cursor::new(data)).map_err(|_| broken())?;
            for ((_, name), sheet) in visible(book.sheets_metadata()).into_iter().zip(0u32..) {
                let mut found = Rows::new(needle, sheet, &name);
                xlsx_cells(&mut book, &name, late, |at, text| found.add(at, text))?;
                found.end();
                if found.hit.is_some() {
                    return Ok(found.hit);
                }
            }
        }
    }
    Ok(None)
}

/// 看得到的工作表名稱、要看的是其中第幾張、它在檔案裡是第幾張。
fn pick(all: &[Sheet], wanted: u32) -> Result<(Vec<String>, usize, usize), String> {
    let shown: Vec<(usize, &Sheet)> = all
        .iter()
        .enumerate()
        .filter(|(_, sheet)| sheet.visible == SheetVisible::Visible)
        .take(MOST_SHEETS)
        .collect();
    if shown.is_empty() {
        return Err(broken());
    }
    let index = (wanted as usize).min(shown.len() - 1);
    let at = shown[index].0;
    let names = shown.into_iter().map(|(_, s)| s.name.clone()).collect();
    Ok((names, index, at))
}

fn owned(value: &DataRef<'_>) -> Data {
    match value {
        DataRef::Int(v) => Data::Int(*v),
        DataRef::Float(v) => Data::Float(*v),
        DataRef::String(v) => Data::String(v.clone()),
        DataRef::SharedString(v) => Data::String((*v).to_owned()),
        DataRef::Bool(v) => Data::Bool(*v),
        DataRef::DateTime(v) => Data::DateTime(*v),
        DataRef::DateTimeIso(v) => Data::DateTimeIso(v.clone()),
        DataRef::DurationIso(v) => Data::DurationIso(v.clone()),
        DataRef::Error(v) => Data::Error(v.clone()),
        DataRef::Empty => Data::Empty,
    }
}

/// 活頁簿的日期是不是從 1904 年起算（舊的 Mac 版 Excel）。
fn xlsx_1904(data: Vec<u8>) -> bool {
    let book = Package::open(data).and_then(|mut p| p.xml("xl/workbook.xml"));
    let Ok(Some((root, _))) = book else {
        return false;
    };
    let flag = root.child("workbookPr").and_then(|p| p.attr("date1904"));
    matches!(flag, Some("1" | "true"))
}

/// 畫面上的樣子。`format` 是儲存格的數字格式，認不得就照一般的寫法。
/// `late` 是日期從 1904 年起算。
fn shown(value: &Data, format: Option<&str>, late: bool) -> String {
    let number = |v: f64| {
        format
            .and_then(|code| numfmt::format(v, late, code))
            .unwrap_or_else(|| numfmt::general(v))
    };
    match value {
        Data::Int(v) => number(*v as f64),
        Data::Float(v) => number(*v),
        Data::Bool(v) => if *v { "TRUE" } else { "FALSE" }.into(),
        Data::DateTime(v) => format
            .and_then(|code| numfmt::format(v.as_f64(), late, code))
            .unwrap_or_else(|| date(v, late)),
        Data::DateTimeIso(v) => v.replace('T', " "),
        Data::Empty => String::new(),
        other => other.to_string().replace('\r', ""),
    }
}

fn date(value: &ExcelDateTime, late: bool) -> String {
    let serial = value.as_f64();
    // 負的日期或時間（時間相減）顯示原來的數字，不可以變成某一天。
    if serial < 0. {
        return numfmt::general(serial);
    }
    if value.is_duration() {
        let seconds = (serial * 86_400.).round() as i64;
        return format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
    }
    // 進位到秒。
    let serial = (serial * 86_400.).round() / 86_400.;
    let value = ExcelDateTime::new(serial, ExcelDateTimeType::DateTime, late);
    let (year, month, day, hour, minute, second, _) = value.to_ymd_hms_milli();
    let time = if second == 0 {
        format!("{hour:02}:{minute:02}")
    } else {
        format!("{hour:02}:{minute:02}:{second:02}")
    };
    if (0.0..1.0).contains(&serial) {
        time
    } else if hour == 0 && minute == 0 && second == 0 {
        format!("{year}/{month:02}/{day:02}")
    } else {
        format!("{year}/{month:02}/{day:02} {time}")
    }
}

/// 樣式用的格式編號 → 格式代碼：檔案自己定義的優先，再來是內建的。
fn code_of(formats: &HashMap<u16, String>, id: u16) -> Option<Rc<str>> {
    let custom = formats.get(&id).map(String::as_str);
    custom.or_else(|| numfmt::builtin(id)).map(Rc::from)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn utf16(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
}

/// 舊版 Excel 的紀錄：兩位元組種類、兩位元組長度。
fn biff(data: &[u8], mut at: usize) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let kind = u16_at(data, at)?;
        let length = usize::from(u16_at(data, at + 2)?);
        let body = data.get(at + 4..at + 4 + length)?;
        at += 4 + length;
        Some((kind, body))
    })
}

/// Excel 5／95 的格式代碼照活頁簿的碼頁存。
fn code_page(number: u16) -> &'static encoding_rs::Encoding {
    use encoding_rs::*;
    match number {
        950 => BIG5,
        936 => GBK,
        932 => SHIFT_JIS,
        949 => EUC_KR,
        874 => WINDOWS_874,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        _ => WINDOWS_1252,
    }
}

/// 讀不出來就當沒有格式，值照樣顯示。第二個值是日期從 1904 年起算。
fn xls_formats(data: Vec<u8>, sheet: usize) -> (Formats, bool) {
    let mut stream = Vec::new();
    let mut late = false;
    let Ok(mut file) = cfb::CompoundFile::open(Cursor::new(data)) else {
        return (Formats::new(), late);
    };
    let opened = file.open_stream("/Workbook");
    let opened = opened.or_else(|_| file.open_stream("/Book"));
    if opened.and_then(|mut s| s.read_to_end(&mut stream)).is_err() {
        return (Formats::new(), late);
    }
    // 開頭那筆寫版本：0x0500 是 Excel 5／95，格式紀錄的排法不一樣。
    let old = u16_at(&stream, 4) == Some(0x0500);
    let mut page = 1252;
    let mut formats: HashMap<u16, String> = HashMap::new();
    let mut styles: Vec<u16> = Vec::new();
    let mut sheets: Vec<usize> = Vec::new();
    for (kind, body) in biff(&stream, 0) {
        match kind {
            0x0042 => page = u16_at(body, 0).unwrap_or(page),
            0x0022 => late = u16_at(body, 0) == Some(1),
            // Excel 5／95 的 FORMAT：編號、位元組數、字。
            0x041E if old && body.len() >= 3 => {
                let text = body.get(3..3 + usize::from(body[2])).unwrap_or_default();
                let (text, _) = code_page(page).decode_without_bom_handling(text);
                formats.insert(u16_at(body, 0).unwrap_or(0), text.into_owned());
            }
            // FORMAT：編號、字數、是否雙位元組、字。
            0x041E if !old && body.len() >= 5 => {
                let (id, text) = (u16_at(body, 0).unwrap_or(0), &body[5..]);
                let text = if body[4] & 1 == 0 {
                    text.iter().map(|&b| char::from(b)).collect()
                } else {
                    utf16(text)
                };
                formats.insert(id, text);
            }
            0x00E0 => styles.push(u16_at(body, 2).unwrap_or(0)),
            0x0085 => sheets.push(u32_at(body, 0).unwrap_or(0) as usize),
            0x000A => break,
            _ => {}
        }
    }
    let codes: Vec<Option<Rc<str>>> = styles.iter().map(|&id| code_of(&formats, id)).collect();
    let mut found = Formats::new();
    let Some(&start) = sheets.get(sheet) else {
        return (found, late);
    };
    for (kind, body) in biff(&stream, start) {
        let (Some(row), Some(column)) = (u16_at(body, 0), u16_at(body, 2)) else {
            if kind == 0x000A {
                break;
            }
            continue;
        };
        let mut put = |column: u16, style: Option<u16>| {
            if let Some(Some(code)) = style.and_then(|s| codes.get(usize::from(s))) {
                found.insert((u32::from(row), u32::from(column)), code.clone());
            }
        };
        match kind {
            // NUMBER、FORMULA、RK。
            0x0203 | 0x0006 | 0x027E => put(column, u16_at(body, 4)),
            // MULRK：一串（樣式、值）。
            0x00BD => {
                for (i, pair) in body[4..body.len().saturating_sub(2)].chunks(6).enumerate() {
                    put(column.saturating_add(i as u16), u16_at(pair, 0));
                }
            }
            _ => {}
        }
    }
    (found, late)
}

/// xlsb 的紀錄：種類與長度都是每位元組 7 位元的變長數字。
fn xlsb_records(data: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    fn number(data: &[u8], at: &mut usize, most: usize) -> Option<u32> {
        let mut value = 0;
        for i in 0..most {
            let byte = *data.get(*at)?;
            *at += 1;
            value |= u32::from(byte & 0x7F) << (7 * i);
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some(value)
    }
    let mut at = 0;
    std::iter::from_fn(move || {
        let kind = number(data, &mut at, 2)?;
        let length = number(data, &mut at, 4)? as usize;
        let body = data.get(at..at + length)?;
        at += length;
        Some((kind, body))
    })
}

/// 寬字串：四位元組字數加 UTF-16。回傳字與用掉的位元組數。
fn wide_string(data: &[u8], at: usize) -> Option<(String, usize)> {
    let count = u32_at(data, at)?;
    // 0xFFFFFFFF 是沒有值。
    let bytes = if count == u32::MAX {
        0
    } else {
        count as usize * 2
    };
    Some((utf16(data.get(at + 4..at + 4 + bytes)?), 4 + bytes))
}

fn xlsb_formats(data: Vec<u8>, sheet: usize) -> (Formats, bool) {
    let mut found = Formats::new();
    let Ok(mut package) = Package::open(data) else {
        return (found, false);
    };
    let mut part = |name: &str| package.read(name).ok().flatten().unwrap_or_default();
    let styles = part("xl/styles.bin");
    let book = part("xl/workbook.bin");

    let mut formats: HashMap<u16, String> = HashMap::new();
    let mut codes: Vec<Option<Rc<str>>> = Vec::new();
    let mut in_cells = false;
    for (kind, body) in xlsb_records(&styles) {
        match kind {
            44 => {
                if let (Some(id), Some((code, _))) = (u16_at(body, 0), wide_string(body, 2)) {
                    formats.insert(id, code);
                }
            }
            617 => in_cells = true,
            618 => in_cells = false,
            47 if in_cells => {
                let id = u16_at(body, 2).unwrap_or(0);
                codes.push(code_of(&formats, id));
            }
            _ => {}
        }
    }
    // BrtWbProp 的第一個位元是「日期從 1904 年起算」。
    let late = xlsb_records(&book)
        .any(|(kind, body)| kind == 153 && body.first().is_some_and(|f| f & 1 != 0));
    // 第幾張工作表 → 它的部件。
    let id = xlsb_records(&book)
        .filter(|(kind, _)| *kind == 156)
        .nth(sheet)
        .and_then(|(_, body)| wide_string(body, 8))
        .map(|(id, _)| id);
    let target = id.and_then(|id| package.relations("xl/workbook.bin").ok()?.remove(&id));
    let Some(cells) = target.and_then(|t| package.read(&t).ok().flatten()) else {
        return (found, late);
    };
    let mut row = 0;
    for (kind, body) in xlsb_records(&cells) {
        match kind {
            0 => row = u32_at(body, 0).unwrap_or(0),
            1..=11 => {
                if let (Some(column), Some(style)) = (u32_at(body, 0), u32_at(body, 4))
                    && let Some(Some(code)) = codes.get((style & 0x00FF_FFFF) as usize)
                {
                    found.insert((row, column), code.clone());
                }
            }
            _ => {}
        }
        if found.len() > MOST_ROWS * MOST_COLUMNS * 4 {
            break;
        }
    }
    (found, late)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_without_a_known_format_stay_as_before() {
        assert_eq!(shown(&Data::Float(0.1 + 0.2), None, false), "0.3");
        assert_eq!(
            shown(&Data::Float(0.1 + 0.2), Some("General"), false),
            "0.3"
        );
        assert_eq!(shown(&Data::Float(0.256), Some("0.0%"), false), "25.6%");
        assert_eq!(shown(&Data::Float(1.5), Some("# ?/?"), false), "1 1/2");
    }

    /// 讀得到日期格式的儲存格走的是 `Data::DateTime` 這條路。
    #[test]
    fn a_negative_date_cell_shows_its_number() {
        let cell = |v, kind| Data::DateTime(ExcelDateTime::new(v, kind, false));
        for kind in [ExcelDateTimeType::DateTime, ExcelDateTimeType::TimeDelta] {
            for format in [None, Some("h:mm"), Some("yyyy/m/d"), Some("[h]:mm:ss")] {
                for late in [false, true] {
                    let text = shown(&cell(-0.25, kind), format, late);
                    assert_eq!(text, "-0.25", "{kind:?} {format:?}");
                }
            }
        }
        assert_eq!(
            shown(&Data::Int(4_710_000_000_000), None, false),
            "4710000000000"
        );
    }

    #[test]
    fn hidden_sheets_are_not_listed() {
        let sheet = |name: &str, visible| Sheet {
            name: name.into(),
            typ: calamine::SheetType::WorkSheet,
            visible,
        };
        let all = [
            sheet("藏", SheetVisible::Hidden),
            sheet("甲", SheetVisible::Visible),
            sheet("深藏", SheetVisible::VeryHidden),
            sheet("乙", SheetVisible::Visible),
        ];
        let (names, index, at) = pick(&all, 1).unwrap();
        assert_eq!((names, index, at), (vec!["甲".into(), "乙".into()], 1, 3));
        assert_eq!(pick(&all, 0).unwrap().2, 1);
        assert!(pick(&all[..1], 0).is_err());
    }
}
