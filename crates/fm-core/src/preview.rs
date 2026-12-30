//! 預覽的文字處理：依副檔名決定版面、斷行、CSV。

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextLayout {
    Plain,
    Code,
    Markdown,
    Csv,
    Tsv,
    Log,
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn text_layout(path: &Path) -> TextLayout {
    match extension(path).as_str() {
        "md" | "markdown" => TextLayout::Markdown,
        "csv" => TextLayout::Csv,
        "tsv" => TextLayout::Tsv,
        "log" => TextLayout::Log,
        "rs" | "c" | "h" | "cpp" | "cs" | "go" | "java" | "js" | "ts" | "tsx" | "jsx" | "py"
        | "rb" | "php" | "swift" | "kt" | "sql" | "sh" | "ps1" | "bat" | "cmd" | "json"
        | "toml" | "yaml" | "yml" | "xml" | "html" | "htm" | "css" => TextLayout::Code,
        _ => TextLayout::Plain,
    }
}

/// 文字與圖片以外、有自己預覽方式的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RichKind {
    Pdf,
    Word,
    Excel,
    Slides,
    Html,
}

pub fn rich_kind(path: &Path) -> Option<RichKind> {
    Some(match extension(path).as_str() {
        "pdf" => RichKind::Pdf,
        "docx" | "doc" | "dot" => RichKind::Word,
        "xlsx" | "xlsm" | "xls" | "xlsb" => RichKind::Excel,
        "pptx" | "ppt" | "pps" | "pot" => RichKind::Slides,
        "html" | "htm" => RichKind::Html,
        _ => return None,
    })
}

/// 副檔名是舊版 Office、內容其實是別種東西。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Actual {
    /// 網頁（公司系統匯出的報表常這樣）。
    Web,
    Text(TextLayout),
}

/// 判斷內容是什麼時只看開頭這麼多位元組。
pub const HEAD: usize = 4096;

/// 照開頭的內容看：`.doc`、`.dot`、`.xls`、`.pot`、`.ppt` 其實是網頁或純文字。
/// `None` 是照副檔名處理。
pub fn actual(path: &Path, data: &[u8]) -> Option<Actual> {
    let extension = extension(path);
    if !matches!(extension.as_str(), "doc" | "dot" | "xls" | "pot" | "ppt") {
        return None;
    }
    let head = &data[..data.len().min(HEAD)];
    let utf16 = |rest: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|&c| read(c)).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match head {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(head).into_owned(),
    };
    // 二進位的格式開頭一定有 NUL 之類的控制字元。
    let binary = text
        .chars()
        .any(|c| c.is_control() && !"\t\r\n\u{c}\u{1a}\u{1b}".contains(c));
    let text = text.trim_start();
    if binary || text.starts_with("{\\rtf") || text.starts_with("%PDF") {
        return None;
    }
    if is_web(text) {
        return Some(Actual::Web);
    }
    let first = text.lines().next().unwrap_or_default();
    Some(Actual::Text(match extension.as_str() {
        "xls" if first.contains('\t') => TextLayout::Tsv,
        "xls" if first.contains(',') => TextLayout::Csv,
        _ => TextLayout::Plain,
    }))
}

/// 跳過開頭的宣告與註解後，是不是網頁的標籤。
fn is_web(mut text: &str) -> bool {
    loop {
        let skipped = [("<?xml", "?>"), ("<!--", "-->")]
            .into_iter()
            .find_map(|(open, close)| text.strip_prefix(open)?.split_once(close));
        match skipped {
            Some((_, rest)) => text = rest.trim_start(),
            None => break,
        }
    }
    let start: String = text
        .chars()
        .take(14)
        .collect::<String>()
        .to_ascii_lowercase();
    [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<meta",
        "<table",
        "<style",
        "<title",
    ]
    .iter()
    .any(|tag| start.starts_with(tag))
}

/// 切好的一行。`number` 是原始行號，折行的後半段為 `None`。
#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub number: Option<usize>,
    pub text: String,
}

/// 依欄寬折行（中日韓字算兩欄），最多 `max_lines` 行。回傳是否有截掉。
pub fn wrap(text: &str, columns: usize, max_lines: usize) -> (Vec<Line>, bool) {
    let columns = columns.max(8);
    let mut lines = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let mut current = String::new();
        let mut used = 0;
        let mut number = Some(index + 1);
        for ch in raw.chars() {
            let (ch, width) = match ch {
                '\t' => (' ', 4 - used % 4),
                c if c.is_control() => (' ', 1),
                c => (c, char_width(c)),
            };
            if used + width > columns {
                if lines.len() >= max_lines {
                    return (lines, true);
                }
                lines.push(Line {
                    number: number.take(),
                    text: std::mem::take(&mut current),
                });
                used = 0;
            }
            if ch == ' ' && width > 1 {
                current.extend(std::iter::repeat_n(' ', width));
            } else {
                current.push(ch);
            }
            used += width;
        }
        if lines.len() >= max_lines {
            return (lines, true);
        }
        lines.push(Line {
            number,
            text: current,
        });
    }
    (lines, false)
}

fn char_width(c: char) -> usize {
    match c {
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{a4cf}' // i18n-ok: 字元範圍
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ff60}' // i18n-ok: 字元範圍
        | '\u{ffe0}'..='\u{ffe6}' // i18n-ok: 字元範圍
        | '\u{1f300}'..='\u{1faff}'
        | '\u{20000}'..='\u{3fffd}' => 2,
        _ => 1,
    }
}

/// 解析 CSV／TSV，支援引號。最多 `max_rows` 列、`max_columns` 欄。回傳是否有截掉。
pub fn table(
    text: &str,
    separator: char,
    max_rows: usize,
    max_columns: usize,
) -> (Vec<Vec<String>>, bool) {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut truncated = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else if ch != '\r' || chars.peek() != Some(&'\n') {
                cell.push(ch);
            }
        } else if ch == '"' && cell.is_empty() {
            quoted = true;
        } else if ch == separator || ch == '\n' {
            if row.len() < max_columns {
                row.push(std::mem::take(&mut cell));
            } else {
                truncated = true;
                cell.clear();
            }
            if ch == '\n' {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= max_rows {
                    return (rows, truncated || chars.peek().is_some());
                }
            }
        } else if ch != '\r' {
            cell.push(ch);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        if row.len() < max_columns {
            row.push(cell);
        }
        rows.push(row);
    }
    (rows, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_by_display_width() {
        let (lines, cut) = wrap("abcdefgh中文字\n\tx", 8, 100);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["abcdefgh", "中文字", "    x"]);
        assert_eq!(lines[1].number, None);
        assert_eq!(lines[2].number, Some(2));
        assert!(!cut);
        assert!(wrap("a\nb\nc", 8, 2).1);
    }

    #[test]
    fn parses_quoted_csv() {
        let (rows, cut) = table("a,\"b,\"\"c\"\"\"\r\n1,\"兩\n行\"\n", ',', 10, 10);
        assert_eq!(rows, vec![vec!["a", "b,\"c\""], vec!["1", "兩\n行"]]);
        assert!(!cut);
        let (rows, _) = table("\"兩\r\n行\",x\r\n", ',', 10, 10);
        assert_eq!(rows, vec![vec!["兩\n行", "x"]]);
        assert!(table("a\nb\nc", ',', 2, 10).1);
        assert!(table("a,b,c\n", ',', 10, 2).1);
    }

    #[test]
    fn old_office_names_with_other_contents() {
        let of = |name: &str, data: &[u8]| actual(Path::new(name), data);
        let text = |layout| Some(Actual::Text(layout));
        for web in [
            &b"<html xmlns:o=\"urn:x\"><body></body></html>"[..],
            b"\xEF\xBB\xBF\r\n<!DOCTYPE HTML><p>",
            b"<?xml version=\"1.0\"?><!-- x --><HTML>",
            b"<table border=1><tr><td>\xA4\xA4</td></tr></table>",
            b"\xFF\xFE<\0h\0t\0m\0l\0>\0",
        ] {
            assert_eq!(of("a.xls", web), Some(Actual::Web), "{web:?}");
            assert_eq!(of("a.DOC", web), Some(Actual::Web), "{web:?}");
        }
        assert_eq!(of("a.xls", b"a\tb\r\n1\t2"), text(TextLayout::Tsv));
        assert_eq!(of("a.xls", b"a,b\n1,2"), text(TextLayout::Csv));
        assert_eq!(of("a.xls", b"\xFF\xFEa\0\t\0b\0"), text(TextLayout::Tsv));
        assert_eq!(of("a.dot", b"digraph { a -> b }"), text(TextLayout::Plain));
        assert_eq!(
            of("a.pot", b"msgid \"\"\nmsgstr \"\""),
            text(TextLayout::Plain)
        );
        assert_eq!(of("a.ppt", b"a,b"), text(TextLayout::Plain));
        for other in [
            &b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0\0"[..],
            b"PK\x03\x04\x14\0",
            b"{\\rtf1 x}",
            b"%PDF-1.7",
        ] {
            assert_eq!(of("a.doc", other), None, "{other:?}");
        }
        // 別的副檔名不看內容。
        assert_eq!(of("a.docx", b"<html>"), None);
    }

    #[test]
    fn layout_by_extension() {
        assert_eq!(text_layout(Path::new("a.MD")), TextLayout::Markdown);
        assert_eq!(text_layout(Path::new("a.rs")), TextLayout::Code);
        assert_eq!(text_layout(Path::new("readme")), TextLayout::Plain);
    }
}
