//! Word（docx）→ Markdown 區塊：標題、段落、粗斜體、清單、表格、內嵌圖片。版面不照做。

use std::collections::HashMap;

use fm_core::api::{Document, DocumentBody, DocumentRequest};
use fm_core::markdown::Block;
use fm_core::search::{ContentHit, Needle, Place};

use crate::ooxml::{Node, Output, Package, Rich, broken};
use crate::protocol::{MOST_BLOCKS, MOST_COLUMNS};
use crate::search;

const MAIN: &str = "word/document.xml";

#[derive(Default)]
struct Style {
    heading: Option<u8>,
    list: ListOf,
    /// 「項目符號 2」這類樣式：清單層數寫在名稱裡，編號那邊仍是第 0 層。
    depth: usize,
}

/// (清單編號, 層)；段落與樣式可能各只寫一半。
type ListOf = (Option<String>, Option<usize>);

struct Reader {
    styles: HashMap<String, Style>,
    /// (清單編號, 層) → 是不是編號清單。
    ordered: HashMap<(String, usize), bool>,
    /// 編號清單各層數到幾。
    counters: HashMap<(String, usize), u32>,
    pictures: HashMap<String, String>,
}

/// 搜尋內容：表格一列算一行，其他一段一行。
pub(crate) fn find(data: Vec<u8>, needle: &Needle) -> Result<Option<ContentHit>, String> {
    let mut package = Package::open(data)?;
    let (root, _) = package.xml(MAIN)?.ok_or_else(broken)?;
    let mut lines = Vec::new();
    paragraphs(root.child("body").ok_or_else(broken)?, &mut lines);
    Ok(search::first(needle, lines.into_iter(), Place::Paragraph))
}

fn paragraphs(node: &Node, lines: &mut Vec<String>) {
    for child in &node.children {
        match child.name.as_str() {
            "p" | "tr" => {
                let mut text = Rich::default();
                runs(child, false, false, &mut text, &mut Vec::new());
                // 一列裡各格的段落接成一行。
                lines.push(match child.name.as_str() {
                    "tr" => text.text.replace('\n', "\t"),
                    _ => text.text,
                });
            }
            "sectPr" | "del" | "Fallback" => {}
            _ => paragraphs(child, lines),
        }
    }
}

pub(crate) fn parse(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    let mut package = Package::open(data)?;
    let (root, cut) = package.xml(MAIN)?.ok_or_else(broken)?;
    let body = root.child("body").ok_or_else(broken)?;
    let mut reader = Reader {
        styles: styles(&mut package)?,
        ordered: numbering(&mut package)?,
        counters: HashMap::new(),
        pictures: package.relations(MAIN)?,
    };
    let mut out = Output::new(request.width);
    out.truncated = cut;
    reader.blocks(body, &mut package, &mut out)?;
    Ok(Document {
        body: DocumentBody::Blocks(out.blocks),
        pictures: out.pictures,
        page: 0,
        pages: 1,
        sheets: Vec::new(),
        truncated: out.truncated,
    })
}

fn value<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.child(name)?.attr("w:val")
}

fn list_of(properties: &Node) -> ListOf {
    let Some(list) = properties.child("numPr") else {
        return (None, None);
    };
    let id = value(list, "numId").map(str::to_owned);
    let level = value(list, "ilvl").and_then(|v| v.parse().ok());
    (id, level)
}

fn styles(package: &mut Package) -> Result<HashMap<String, Style>, String> {
    let mut found = HashMap::new();
    let Some((root, _)) = package.xml("word/styles.xml")? else {
        return Ok(found);
    };
    for style in root.all("style") {
        let Some(id) = style.attr("w:styleId") else {
            continue;
        };
        let name = value(style, "name").unwrap_or_default().to_lowercase();
        let properties = style.child("pPr");
        let outline = properties
            .and_then(|p| value(p, "outlineLvl"))
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|&v| v < 6);
        let heading = if name == "title" {
            Some(1)
        } else {
            name.strip_prefix("heading ")
                .and_then(|n| n.parse::<u8>().ok())
                .or(outline.map(|v| v + 1))
        };
        let list = properties.map(list_of).unwrap_or_default();
        let depth = ["list bullet ", "list number ", "list continue ", "list "]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix)?.parse::<usize>().ok())
            .map_or(0, |n| n.clamp(1, 9) - 1);
        found.insert(
            id.to_owned(),
            Style {
                heading,
                list,
                depth,
            },
        );
    }
    Ok(found)
}

fn numbering(package: &mut Package) -> Result<HashMap<(String, usize), bool>, String> {
    let mut found = HashMap::new();
    let Some((root, _)) = package.xml("word/numbering.xml")? else {
        return Ok(found);
    };
    let mut shapes: HashMap<&str, Vec<(usize, bool)>> = HashMap::new();
    for shape in root.all("abstractNum") {
        let levels = shape.all("lvl").filter_map(|level| {
            let index: usize = level.attr("w:ilvl")?.parse().ok()?;
            let format = value(level, "numFmt").unwrap_or("bullet");
            Some((index, !matches!(format, "bullet" | "none")))
        });
        if let Some(id) = shape.attr("w:abstractNumId") {
            shapes.insert(id, levels.collect());
        }
    }
    for list in root.all("num") {
        let levels = value(list, "abstractNumId").and_then(|a| shapes.get(a));
        if let (Some(id), Some(levels)) = (list.attr("w:numId"), levels) {
            for &(level, ordered) in levels {
                found.insert((id.to_owned(), level), ordered);
            }
        }
    }
    Ok(found)
}

/// 粗體、斜體：有這個元素、值又不是關閉。
fn on(properties: Option<&Node>, name: &str) -> bool {
    properties
        .and_then(|p| p.child(name))
        .is_some_and(|n| !matches!(n.attr("w:val"), Some("0" | "false" | "off")))
}

/// 一段裡的文字與圖片。刪除的修訂、欄位指令、相容用的重複內容不算。
fn runs(node: &Node, bold: bool, italic: bool, text: &mut Rich, pictures: &mut Vec<String>) {
    for child in &node.children {
        match child.name.as_str() {
            "t" => text.push(&child.text, bold, italic),
            "tab" => text.push("\t", false, false),
            "br" | "cr" => text.push("\n", false, false),
            "noBreakHyphen" => text.push("-", bold, italic),
            "blip" => pictures.extend(child.attr("r:embed").map(str::to_owned)),
            "imagedata" => pictures.extend(child.attr("r:id").map(str::to_owned)),
            "pPr" | "rPr" | "del" | "moveFrom" | "instrText" | "Fallback" => {}
            "r" => {
                let style = child.child("rPr");
                runs(child, on(style, "b"), on(style, "i"), text, pictures);
            }
            // 文字方塊裡的段落：跟前面的字分行。
            "p" => {
                if !text.text.is_empty() {
                    text.push("\n", false, false);
                }
                runs(child, bold, italic, text, pictures);
            }
            _ => runs(child, bold, italic, text, pictures),
        }
    }
}

impl Reader {
    fn blocks(
        &mut self,
        node: &Node,
        package: &mut Package,
        out: &mut Output,
    ) -> Result<(), String> {
        for child in &node.children {
            if out.full() {
                out.truncated = true;
                break;
            }
            match child.name.as_str() {
                "p" => self.paragraph(child, package, out)?,
                "tbl" => self.table(child, package, out)?,
                "sectPr" | "del" | "Fallback" => {}
                _ => self.blocks(child, package, out)?,
            }
        }
        Ok(())
    }

    fn paragraph(
        &mut self,
        node: &Node,
        package: &mut Package,
        out: &mut Output,
    ) -> Result<(), String> {
        let properties = node.child("pPr");
        let style = properties
            .and_then(|p| value(p, "pStyle"))
            .and_then(|id| self.styles.get(id));
        let heading = style.and_then(|s| s.heading).or_else(|| {
            let level: u8 = value(properties?, "outlineLvl")?.parse().ok()?;
            (level < 6).then_some(level + 1)
        });
        let own = properties.map(list_of).unwrap_or_default();
        let inherited = style.map(|s| s.list.clone()).unwrap_or_default();
        let depth = style.map_or(0, |s| s.depth);
        let level = own.1.or(inherited.1).unwrap_or(0).min(8);
        let list = own
            .0
            .or(inherited.0)
            // 編號 0 是「這段取消清單」。
            .filter(|id| id != "0")
            .map(|id| (id, level));
        let mut text = Rich::default();
        let mut pictures = Vec::new();
        runs(node, false, false, &mut text, &mut pictures);
        if !text.text.trim().is_empty() {
            out.push(if let Some(level) = heading {
                text.block(|t| Block::Heading(level, t))
            } else if let Some((id, level)) = list {
                let marker = self.marker(id, level);
                text.block(|t| Block::Item(level.max(depth), marker, t))
            } else {
                text.block(Block::Paragraph)
            });
        }
        self.pictures(&pictures, package, out)
    }

    fn marker(&mut self, id: String, level: usize) -> String {
        if !self
            .ordered
            .get(&(id.clone(), level))
            .copied()
            .unwrap_or(false)
        {
            return "•".into();
        }
        // 上層往下數，更深的層重新開始。
        self.counters.retain(|(i, l), _| *i != id || *l <= level);
        let count = self.counters.entry((id, level)).or_insert(0);
        *count += 1;
        format!("{count}.")
    }

    fn pictures(
        &self,
        ids: &[String],
        package: &mut Package,
        out: &mut Output,
    ) -> Result<(), String> {
        for id in ids {
            let data = match self.pictures.get(id) {
                Some(part) => package.read(part)?,
                None => None,
            };
            out.picture(data);
        }
        Ok(())
    }

    fn table(
        &mut self,
        node: &Node,
        package: &mut Package,
        out: &mut Output,
    ) -> Result<(), String> {
        let mut pictures = Vec::new();
        // 列可能包在內容控制項裡。
        let mut rows = Vec::new();
        collect(node, "tr", &mut rows);
        let count = |node: Option<&Node>, name: &str| {
            node.and_then(|n| value(n, name))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
                .min(MOST_COLUMNS)
        };
        let mut table = Vec::new();
        for row in rows.into_iter().take(MOST_BLOCKS) {
            let mut cells = Vec::new();
            collect(row, "tc", &mut cells);
            // 前面跳過的欄、跨欄的儲存格都補上空格，欄位才對得齊。
            let mut texts = vec![String::new(); count(row.child("trPr"), "gridBefore")];
            for cell in cells {
                if texts.len() >= MOST_COLUMNS {
                    break;
                }
                let mut text = Rich::default();
                runs(cell, false, false, &mut text, &mut pictures);
                texts.push(text.text.trim().to_owned());
                let span = count(cell.child("tcPr"), "gridSpan");
                texts.extend((1..span).map(|_| String::new()));
            }
            texts.truncate(MOST_COLUMNS);
            table.push(texts);
        }
        let widest = table.iter().map(Vec::len).max().unwrap_or(0);
        for (index, mut cells) in table.into_iter().enumerate() {
            cells.resize(widest, String::new());
            out.push(Block::Row(cells, index == 0));
        }
        self.pictures(&pictures, package, out)
    }
}

fn collect<'a>(node: &'a Node, name: &str, found: &mut Vec<&'a Node>) {
    for child in &node.children {
        if child.name == name {
            found.push(child);
        } else if child.name != "tbl" {
            collect(child, name, found);
        }
    }
}
