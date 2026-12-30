//! Markdown → 純文字區塊。
//!
//! 安全規則：圖片與網址一律不載入。這裡產出的結構根本沒有放網址的欄位，
//! 連結只留顯示文字，圖片只留替代文字，原始 HTML 整段丟掉。

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Block {
    Heading(u8, String),
    Paragraph(String),
    /// 清單項目：縮排層數、符號、文字。
    Item(usize, String, String),
    Code(Vec<String>),
    Quote(String),
    /// 表格的一列；第二個值表示是表頭。
    Row(Vec<String>, bool),
    Rule,
    // 下面兩種只有 Office 預覽會產生。
    /// 內嵌圖片：文件帶出來的第幾張圖。
    Image(usize),
    /// 裡面那一段文字有粗體或斜體。
    Styled(Box<Block>, Vec<Mark>),
}

/// 一段文字裡粗體、斜體的範圍（位元組位置）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    text: String,
    /// 每層清單的下一個號碼；無序清單是 `None`。
    lists: Vec<Option<u64>>,
    marker: Option<String>,
    cells: Vec<String>,
    quote: usize,
    heading: Option<u8>,
    in_code: bool,
}

impl Builder {
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        let text = text.trim_end();
        if let Some(marker) = self.marker.take() {
            let depth = self.lists.len().saturating_sub(1);
            self.blocks
                .push(Block::Item(depth, marker, text.to_owned()));
        } else if text.is_empty() {
        } else if let Some(level) = self.heading {
            self.blocks.push(Block::Heading(level, text.to_owned()));
        } else if self.quote > 0 {
            self.blocks.push(Block::Quote(text.to_owned()));
        } else {
            self.blocks.push(Block::Paragraph(text.to_owned()));
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quote += 1;
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.in_code = true;
            }
            Tag::List(start) => {
                self.flush();
                self.lists.push(start);
            }
            Tag::Item => {
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => "•".to_owned(),
                };
                self.marker = Some(marker);
            }
            Tag::Image { .. } => self.text.push_str(crate::t!(core::misc::image_open)),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                // 清單項目裡的段落併入項目本身。
                if self.marker.is_none() {
                    self.flush();
                }
            }
            TagEnd::Heading(_) => {
                self.flush();
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                let code = std::mem::take(&mut self.text);
                self.blocks
                    .push(Block::Code(code.lines().map(str::to_owned).collect()));
                self.in_code = false;
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item if self.marker.is_some() => self.flush(),
            TagEnd::Image => self.text.push_str(crate::t!(core::misc::image_close)),
            TagEnd::TableCell => self.cells.push(std::mem::take(&mut self.text)),
            TagEnd::TableHead => {
                let cells = std::mem::take(&mut self.cells);
                self.blocks.push(Block::Row(cells, true));
            }
            TagEnd::TableRow => {
                let cells = std::mem::take(&mut self.cells);
                self.blocks.push(Block::Row(cells, false));
            }
            _ => {}
        }
    }
}

/// 最多回傳 `max_blocks` 個區塊；第二個值表示後面還有。
pub fn parse(source: &str, max_blocks: usize) -> (Vec<Block>, bool) {
    let options = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut builder = Builder::default();
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(tag) => builder.start(tag),
            Event::End(tag) => builder.end(tag),
            Event::Text(text) | Event::Code(text) => builder.text.push_str(&text),
            Event::SoftBreak => builder.text.push(' '),
            Event::HardBreak => builder.text.push('\n'),
            Event::TaskListMarker(done) => {
                builder.text.push_str(if done { "[x] " } else { "[ ] " });
            }
            Event::Rule => {
                builder.flush();
                builder.blocks.push(Block::Rule);
            }
            // 原始 HTML 可能帶 <img src>，整段不顯示。
            _ => {}
        }
        if builder.blocks.len() > max_blocks {
            builder.blocks.truncate(max_blocks);
            return (builder.blocks, true);
        }
    }
    builder.flush();
    (builder.blocks, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure() {
        let (blocks, cut) = parse(
            "# 標題\n\n段落 `code`\n\n1. 一\n2. 二\n   - 子\n\n```\nlet a;\n```\n\n> 引言\n\n---\n\n|a|b|\n|-|-|\n|1|2|\n",
            100,
        );
        assert!(!cut);
        assert_eq!(
            blocks,
            vec![
                Block::Heading(1, "標題".into()),
                Block::Paragraph("段落 code".into()),
                Block::Item(0, "1.".into(), "一".into()),
                Block::Item(0, "2.".into(), "二".into()),
                Block::Item(1, "•".into(), "子".into()),
                Block::Code(vec!["let a;".into()]),
                Block::Quote("引言".into()),
                Block::Rule,
                Block::Row(vec!["a".into(), "b".into()], true),
                Block::Row(vec!["1".into(), "2".into()], false),
            ]
        );
    }

    /// 打開預覽不可以讓任何網址或 UNC 路徑離開這個函式。
    #[test]
    fn no_image_or_link_target_survives() {
        let source = concat!(
            "![圖](\\\\\\\\evil-host\\share\\a.png) ![遠端](http://evil-host/a.png)\n\n",
            "[連結文字](file://evil-host/x) <img src=\"http://evil-host/b.png\">\n\n",
            "<div style=\"background:url(//evil-host/c)\">\n</div>\n\n",
            "![ref][r]\n\n[r]: http://evil-host/d.png \"evil-host\"\n",
        );
        let (blocks, _) = parse(source, 100);
        let dump = format!("{blocks:?}");
        assert!(!dump.contains("evil-host"), "{dump}");
        assert!(dump.contains("［圖片：圖］"), "{dump}");
        assert!(dump.contains("連結文字"));
    }

    #[test]
    fn block_limit() {
        let (blocks, cut) = parse(&"段\n\n".repeat(50), 10);
        assert_eq!(blocks.len(), 10);
        assert!(cut);
    }
}
