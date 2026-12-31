//! docx／pptx 共用：讀 zip 裡的部件、讀 XML、內嵌圖片、有粗斜體的文字。
//! 解開後的大小、節點數與巢狀深度都有上限。

use std::collections::HashMap;
use std::io::{Cursor, Read};

use fm_core::api::Bitmap;
use fm_core::markdown::{Block, Mark};
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::protocol::{LONGEST_SIDE, MOST_BLOCKS, MOST_PICTURES};

/// 單一部件、全部部件解開後的上限（擋壓縮炸彈）。
const PART_LIMIT: u64 = 64 << 20;
const TOTAL_LIMIT: u64 = 256 << 20;
const DEEPEST: usize = 256;
const MOST_NODES: usize = 1_500_000;
/// 一段文字最多顯示這麼多位元組。
const LONGEST_TEXT: usize = 20_000;

/// 有密碼的 Office 檔案外面包的是舊式的複合文件，不是 zip。
pub(crate) fn has_password(data: &[u8]) -> bool {
    data.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
}

pub(crate) struct Package {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    used: u64,
}

pub(crate) fn broken() -> String {
    fm_core::t!(preview::damaged).into()
}

impl Package {
    pub(crate) fn open(data: Vec<u8>) -> Result<Package, String> {
        if has_password(&data) {
            return Err(fm_core::t!(preview::password).into());
        }
        let zip = ZipArchive::new(Cursor::new(data)).map_err(|_| broken())?;
        Ok(Package { zip, used: 0 })
    }

    /// 整包每個部件解開一次看大小（給自己會讀 zip 的 calamine 之前用）。
    pub(crate) fn check(data: &[u8]) -> Result<(), String> {
        let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|_| broken())?;
        let mut total = 0;
        for index in 0..zip.len() {
            let part = zip.by_index(index).map_err(|_| broken())?;
            let size = std::io::copy(&mut part.take(PART_LIMIT + 1), &mut std::io::sink())
                .map_err(|_| broken())?;
            total += size;
            if size > PART_LIMIT || total > TOTAL_LIMIT {
                return Err(fm_core::t!(preview::too_large_unpacked).into());
            }
        }
        Ok(())
    }

    /// 沒有這個部件是 `Ok(None)`。
    pub(crate) fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Ok(part) = self.zip.by_name(name) else {
            return Ok(None);
        };
        let mut data = Vec::new();
        part.take(PART_LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|_| broken())?;
        self.used += data.len() as u64;
        if data.len() as u64 > PART_LIMIT || self.used > TOTAL_LIMIT {
            return Err(fm_core::t!(preview::too_large_unpacked).into());
        }
        Ok(Some(data))
    }

    /// 第二個值表示太大、只讀了前面。
    pub(crate) fn xml(&mut self, name: &str) -> Result<Option<(Node, bool)>, String> {
        self.read(name)?.map(|data| tree(&data)).transpose()
    }

    /// `part` 參照到的其他部件：編號 → 部件名稱。外部連結不收（絕不去開）。
    pub(crate) fn relations(&mut self, part: &str) -> Result<HashMap<String, String>, String> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let mut found = HashMap::new();
        if let Some((root, _)) = self.xml(&format!("{folder}/_rels/{file}.rels"))? {
            for node in root.children.iter().filter(|n| n.name == "Relationship") {
                if node.attr("TargetMode") != Some("External")
                    && let (Some(id), Some(target)) = (node.attr("Id"), node.attr("Target"))
                {
                    found.insert(id.to_owned(), resolve(folder, target));
                }
            }
        }
        Ok(found)
    }
}

fn resolve(folder: &str, target: &str) -> String {
    let mut parts: Vec<&str> = match target.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => folder.split('/').filter(|p| !p.is_empty()).collect(),
    };
    for part in target.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }
    parts.join("/")
}

#[derive(Default)]
pub(crate) struct Node {
    /// 不含前置詞的名稱。
    pub(crate) name: String,
    /// 屬性保留前置詞（`r:id` 與 `id` 是兩回事）。
    attributes: Vec<(String, String)>,
    pub(crate) children: Vec<Node>,
    pub(crate) text: String,
}

impl Node {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub(crate) fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// 自己與底下第一個叫這個名字的。
    pub(crate) fn find(&self, name: &str) -> Option<&Node> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }
}

fn start(element: &BytesStart) -> Node {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Node {
        name: text(element.local_name().as_ref()),
        attributes: element
            .attributes()
            .flatten()
            .map(|a| {
                let raw = text(&a.value);
                let value = quick_xml::escape::unescape(&raw).map(|v| v.into_owned());
                (text(a.key.as_ref()), value.unwrap_or(raw))
            })
            .collect(),
        ..Node::default()
    }
}

fn tree(data: &[u8]) -> Result<(Node, bool), String> {
    let mut reader = quick_xml::Reader::from_reader(data);
    let mut open = vec![Node::default()];
    let mut count = 0usize;
    let mut truncated = false;
    fn add_text(open: &mut [Node], text: &str) {
        if let Some(node) = open.last_mut() {
            node.text.push_str(text);
        }
    }
    loop {
        match reader.read_event().map_err(|_| broken())? {
            Event::Start(e) => {
                if open.len() > DEEPEST {
                    return Err(fm_core::t!(preview::too_deep).into());
                }
                count += 1;
                open.push(start(&e));
            }
            Event::Empty(e) => {
                count += 1;
                let node = start(&e);
                if let Some(parent) = open.last_mut() {
                    parent.children.push(node);
                }
            }
            Event::End(_) => {
                if open.len() < 2 {
                    return Err(broken());
                }
                // i18n-ok: 不會發生的斷言
                let node = open.pop().expect("剛檢查過");
                // i18n-ok: 不會發生的斷言
                open.last_mut().expect("剛檢查過").children.push(node);
            }
            Event::Text(t) => add_text(&mut open, &t.decode().map_err(|_| broken())?),
            Event::CData(t) => add_text(&mut open, &String::from_utf8_lossy(&t)),
            Event::GeneralRef(r) => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    add_text(&mut open, c.encode_utf8(&mut [0; 4]));
                } else if let Ok(name) = r.decode()
                    && let Some(value) = quick_xml::escape::resolve_predefined_entity(&name)
                {
                    add_text(&mut open, value);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if count > MOST_NODES {
            truncated = true;
            break;
        }
    }
    while open.len() > 1 {
        // i18n-ok: 不會發生的斷言
        let node = open.pop().expect("剛檢查過");
        // i18n-ok: 不會發生的斷言
        open.last_mut().expect("剛檢查過").children.push(node);
    }
    // i18n-ok: 不會發生的斷言
    let root = open.pop().expect("一定有最外層").children.pop();
    Ok((root.ok_or_else(broken)?, truncated))
}

/// 一段文字，記得哪幾截是粗體、斜體。
#[derive(Default)]
pub(crate) struct Rich {
    pub(crate) text: String,
    marks: Vec<Mark>,
}

impl Rich {
    pub(crate) fn push(&mut self, text: &str, bold: bool, italic: bool) {
        if self.text.len() >= LONGEST_TEXT || text.is_empty() {
            return;
        }
        let start = self.text.len();
        let room = LONGEST_TEXT - start;
        self.text.push_str(&text[..text.floor_char_boundary(room)]);
        let end = self.text.len();
        if !(bold || italic) || start == end {
            return;
        }
        match self.marks.last_mut() {
            Some(last) if last.end == start && last.bold == bold && last.italic == italic => {
                last.end = end;
            }
            _ => self.marks.push(Mark {
                start,
                end,
                bold,
                italic,
            }),
        }
    }

    /// 包成區塊；`make` 決定是哪一種。
    pub(crate) fn block(mut self, make: impl FnOnce(String) -> Block) -> Block {
        let length = self.text.trim_end().len();
        self.text.truncate(length);
        self.marks.retain(|m| m.start < length);
        for mark in &mut self.marks {
            mark.end = mark.end.min(length);
        }
        let block = make(self.text);
        if self.marks.is_empty() {
            block
        } else {
            Block::Styled(Box::new(block), self.marks)
        }
    }
}

// 搜尋內容用（見 [`Unlimited`]）。
thread_local! {
    static UNLIMITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 這個物件還在的時候，這條執行緒的 [`Output`] 不限段數（搜尋內容要整份看完）。
pub(crate) struct Unlimited;

impl Unlimited {
    pub(crate) fn new() -> Unlimited {
        UNLIMITED.set(true);
        Unlimited
    }
}

impl Drop for Unlimited {
    fn drop(&mut self) {
        UNLIMITED.set(false);
    }
}

/// 收集區塊與圖片，到上限就停。
pub(crate) struct Output {
    pub(crate) blocks: Vec<Block>,
    pub(crate) pictures: Vec<Bitmap>,
    pub(crate) truncated: bool,
    width: u32,
}

impl Output {
    pub(crate) fn new(width: u32) -> Output {
        Output {
            blocks: Vec::new(),
            pictures: Vec::new(),
            truncated: false,
            width: width.clamp(64, 2048),
        }
    }

    pub(crate) fn push(&mut self, block: Block) {
        if !self.full() {
            self.blocks.push(block);
        } else {
            self.truncated = true;
        }
    }

    pub(crate) fn full(&self) -> bool {
        self.blocks.len() >= MOST_BLOCKS && !UNLIMITED.get()
    }

    /// 內嵌圖片：縮到窗格寬度。解不開的格式（EMF、WMF…）寫一行代替。
    pub(crate) fn picture(&mut self, data: Option<Vec<u8>>) {
        if self.full() || self.pictures.len() >= MOST_PICTURES {
            self.truncated = true;
            return;
        }
        match data.and_then(|d| decode(&d, self.width)) {
            Some(bitmap) => {
                self.pictures.push(bitmap);
                self.push(Block::Image(self.pictures.len() - 1));
            }
            None => self.push(Block::Paragraph(fm_core::t!(preview::picture).into())),
        }
    }
}

pub(crate) fn decode(data: &[u8], width: u32) -> Option<Bitmap> {
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if picture.width() > width || picture.height() > LONGEST_SIDE {
        picture = picture.thumbnail(width, LONGEST_SIDE);
    }
    let mut pixels = picture.into_rgba8();
    let (width, height) = pixels.dimensions();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        pixel.swap(0, 2);
        for channel in &mut pixel[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    Some(Bitmap {
        width,
        height,
        bgra: pixels.into_raw().into(),
    })
}
