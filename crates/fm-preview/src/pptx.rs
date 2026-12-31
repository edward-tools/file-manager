//! PowerPoint（pptx）一次一張投影片：標題、文字、圖片、表格。

use std::collections::HashMap;

use fm_core::api::{Document, DocumentBody, DocumentRequest};
use fm_core::markdown::Block;
use fm_core::search::{ContentHit, Needle, Place};

use crate::ooxml::{Node, Output, Package, Rich, broken};
use crate::protocol::MOST_COLUMNS;
use crate::search;

const MAIN: &str = "ppt/presentation.xml";

/// 搜尋內容：每一張投影片，表格一列算一行。
pub(crate) fn find(data: Vec<u8>, needle: &Needle) -> Result<Option<ContentHit>, String> {
    let mut package = Package::open(data)?;
    let (root, _) = package.xml(MAIN)?.ok_or_else(broken)?;
    let targets = package.relations(MAIN)?;
    let slides = root
        .child("sldIdLst")
        .into_iter()
        .flat_map(|list| list.all("sldId"))
        .filter_map(|s| targets.get(s.attr("r:id")?));
    for (part, number) in slides.zip(1u32..) {
        let (slide, _) = package.xml(part)?.ok_or_else(broken)?;
        let mut lines = Vec::new();
        texts(&slide, &mut lines);
        let found = search::first(needle, lines.into_iter(), |_| Place::Slide(number));
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

fn texts(node: &Node, lines: &mut Vec<String>) {
    for child in &node.children {
        match child.name.as_str() {
            "p" => lines.push(paragraph(child).text),
            "tr" => {
                let mut cells = Vec::new();
                texts(child, &mut cells);
                lines.push(cells.join("\t"));
            }
            "Fallback" => {}
            _ => texts(child, lines),
        }
    }
}

pub(crate) fn parse(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    let mut package = Package::open(data)?;
    let (root, _) = package.xml(MAIN)?.ok_or_else(broken)?;
    let targets = package.relations(MAIN)?;
    let slides: Vec<&String> = root
        .child("sldIdLst")
        .into_iter()
        .flat_map(|list| list.all("sldId"))
        .filter_map(|s| targets.get(s.attr("r:id")?))
        .collect();
    let count = slides.len() as u32;
    if count == 0 {
        return Err(fm_core::t!(preview::no_slides).into());
    }
    let index = request.page.min(count - 1);
    let part = slides[index as usize];
    let (slide, cut) = package.xml(part)?.ok_or_else(broken)?;
    let pictures = package.relations(part)?;
    let mut out = Output::new(request.width);
    out.truncated = cut;
    let mut titles = Vec::new();
    if let Some(tree) = slide.find("spTree") {
        shapes(tree, &pictures, &mut package, &mut titles, &mut out)?;
    }
    // 標題放最上面。
    out.blocks.splice(0..0, titles);
    if out.blocks.is_empty() {
        out.push(Block::Quote(fm_core::t!(preview::slide_empty).into()));
    }
    Ok(Document {
        body: DocumentBody::Blocks(out.blocks),
        pictures: out.pictures,
        page: index,
        pages: count,
        sheets: Vec::new(),
        truncated: out.truncated,
    })
}

fn shapes(
    node: &Node,
    pictures: &HashMap<String, String>,
    package: &mut Package,
    titles: &mut Vec<Block>,
    out: &mut Output,
) -> Result<(), String> {
    for child in &node.children {
        match child.name.as_str() {
            "sp" => text_box(child, titles, out),
            "pic" => {
                let part = child
                    .find("blip")
                    .and_then(|b| b.attr("r:embed"))
                    .and_then(|id| pictures.get(id));
                let data = match part {
                    Some(part) => package.read(part)?,
                    None => None,
                };
                out.picture(data);
            }
            "tbl" => table(child, out),
            "Fallback" => {}
            // 群組、圖表框、相容用的包裝。
            _ => shapes(child, pictures, package, titles, out)?,
        }
    }
    Ok(())
}

fn flag(node: Option<&Node>, name: &str) -> bool {
    matches!(node.and_then(|n| n.attr(name)), Some("1" | "true"))
}

fn paragraph(node: &Node) -> Rich {
    let mut text = Rich::default();
    for child in &node.children {
        match child.name.as_str() {
            "r" | "fld" => {
                let style = child.child("rPr");
                if let Some(t) = child.child("t") {
                    text.push(&t.text, flag(style, "b"), flag(style, "i"));
                }
            }
            "br" => text.push("\n", false, false),
            _ => {}
        }
    }
    text
}

fn text_box(shape: &Node, titles: &mut Vec<Block>, out: &mut Output) {
    let Some(body) = shape.child("txBody") else {
        return;
    };
    let placeholder = shape.find("ph");
    let kind = placeholder.and_then(|p| p.attr("type"));
    let title = matches!(kind, Some("title" | "ctrTitle"));
    // 版面配置裡的內文框，沒特別關掉就有項目符號。
    let bulleted = placeholder.is_some() && matches!(kind, None | Some("body" | "obj"));
    for node in body.all("p") {
        let text = paragraph(node);
        if text.text.trim().is_empty() {
            continue;
        }
        let properties = node.child("pPr");
        let level = properties
            .and_then(|p| p.attr("lvl"))
            .and_then(|l| l.parse::<usize>().ok())
            .unwrap_or(0)
            .min(8);
        let has = |name: &str| properties.is_some_and(|p| p.child(name).is_some());
        if title {
            titles.push(text.block(|t| Block::Heading(2, t)));
        } else if (bulleted && !has("buNone")) || has("buChar") || has("buAutoNum") {
            out.push(text.block(|t| Block::Item(level, "•".into(), t)));
        } else {
            out.push(text.block(Block::Paragraph));
        }
    }
}

fn table(node: &Node, out: &mut Output) {
    for (index, row) in node.all("tr").enumerate() {
        let cells = row
            .all("tc")
            .take(MOST_COLUMNS)
            .map(|cell| {
                let lines: Vec<String> = cell
                    .child("txBody")
                    .into_iter()
                    .flat_map(|b| b.all("p"))
                    .map(|p| paragraph(p).text)
                    .collect();
                lines.join(" ").trim().to_owned()
            })
            .collect();
        out.push(Block::Row(cells, index == 0));
    }
}
