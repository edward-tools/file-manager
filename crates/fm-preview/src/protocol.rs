//! 主程式與預覽工作行程之間：主程式寫一行 JSON（[`Task`]）；工作行程回一行 JSON
//! （[`Answer`]），後面接著每張圖的 BGRA 位元組。
//!
//! 工作行程碰的是不明檔案，主程式不能全信它：大小與數量都在 [`read_answer`] 再檢查一次。

use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

use fm_core::api::{Bitmap, Document, DocumentBody, DocumentRequest};
use fm_core::markdown::{Block, Mark};
use fm_core::preview::RichKind;
use serde::{Deserialize, Serialize};

pub const WORKER_ARG: &str = "--preview-worker";
/// 搜尋內容的工作行程：一行一件（[`SearchTask`]，後面接檔案內容），做完回一行
/// （[`SearchAnswer`]），再等下一件，讀到結尾就結束。
pub const SEARCH_ARG: &str = "--search-worker";

#[derive(Serialize, Deserialize)]
pub struct SearchTask {
    /// UTF-16，同 [`Task::path`]。
    pub path: Vec<u16>,
    /// 使用者打的字。
    pub text: String,
    pub size: u64,
}

/// `Err` 是讀不懂。
pub type SearchAnswer = Result<Option<fm_core::search::ContentHit>, String>;

/// 回答那一行最長這麼多（主程式不能全信工作行程）。
pub const LONGEST_ANSWER: u64 = 64 << 10;

/// 圖的邊長上限。
pub const LONGEST_SIDE: u32 = 8192;
/// 一次最多送回這麼多張圖、這麼多位元組。
pub const MOST_PICTURES: usize = 100;
pub const MOST_PICTURE_BYTES: u64 = 256 << 20;
/// 第一行（文字內容都在裡面）的上限。
const LONGEST_HEAD: u64 = 32 << 20;
pub const MOST_BLOCKS: usize = 1_500;
pub const MOST_ROWS: usize = 2_000;
pub const MOST_COLUMNS: usize = 30;
pub const MOST_SHEETS: usize = 512;

#[derive(Serialize, Deserialize)]
pub struct Task {
    /// UTF-16：檔名可能含不成對的字元。
    pub path: Vec<u16>,
    pub kind: RichKind,
    pub request: DocumentRequest,
    /// 這一行後面接著檔案內容，有這麼多位元組。
    pub size: u64,
    /// WebView2 放資料的資料夾。
    pub data_dir: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
pub enum Answer {
    Done {
        body: DocumentBody,
        page: u32,
        pages: u32,
        sheets: Vec<String>,
        truncated: bool,
        sizes: Vec<(u32, u32)>,
    },
    Failed(String),
}

pub fn write_answer(out: &mut impl Write, result: &Result<Document, String>) -> io::Result<()> {
    let answer = match result {
        Ok(d) => Answer::Done {
            body: d.body.clone(),
            page: d.page,
            pages: d.pages,
            sheets: d.sheets.clone(),
            truncated: d.truncated,
            sizes: d.pictures.iter().map(|p| (p.width, p.height)).collect(),
        },
        Err(message) => Answer::Failed(message.clone()),
    };
    serde_json::to_writer(&mut *out, &answer)?;
    out.write_all(b"\n")?;
    if let Ok(document) = result {
        for picture in &document.pictures {
            out.write_all(&picture.bgra)?;
        }
    }
    out.flush()
}

fn bad() -> io::Error {
    io::Error::other(fm_core::t!(preview::too_big))
}

pub fn read_answer(input: &mut impl BufRead) -> io::Result<Result<Document, String>> {
    let mut head = Vec::new();
    Read::take(&mut *input, LONGEST_HEAD).read_until(b'\n', &mut head)?;
    if head.last() != Some(&b'\n') {
        return Err(bad());
    }
    let answer = match serde_json::from_slice(&head) {
        Ok(answer) => answer,
        // 看得懂是一行完整的資料、卻不是認得的狀態：工作行程比這個視窗新。
        Err(_) if serde_json::from_slice::<serde::de::IgnoredAny>(&head).is_ok() => {
            return Ok(Err(fm_core::stale().to_owned()));
        }
        Err(e) => return Err(e.into()),
    };
    let (mut body, page, pages, mut sheets, truncated, sizes) = match answer {
        Answer::Failed(message) => return Ok(Err(message.chars().take(200).collect())),
        Answer::Done {
            body,
            page,
            pages,
            sheets,
            truncated,
            sizes,
        } => (body, page, pages, sheets, truncated, sizes),
    };
    let total: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w) * u64::from(h) * 4)
        .fold(0, u64::saturating_add);
    let odd = |&(w, h): &(u32, u32)| w == 0 || h == 0 || w > LONGEST_SIDE || h > LONGEST_SIDE;
    if sizes.len() > MOST_PICTURES || total > MOST_PICTURE_BYTES || sizes.iter().any(odd) {
        return Err(bad());
    }
    match &mut body {
        // 只有主程式自己會產生。
        DocumentBody::Disguised(_) => return Err(bad()),
        DocumentBody::Picture if sizes.len() != 1 => return Err(bad()),
        DocumentBody::Picture => {}
        DocumentBody::Blocks(blocks) => {
            if blocks.len() > MOST_BLOCKS {
                return Err(bad());
            }
            for block in blocks {
                check(block, sizes.len())?;
            }
        }
        DocumentBody::Table(rows) => {
            if rows.len() > MOST_ROWS || rows.iter().any(|r| r.len() > MOST_COLUMNS) {
                return Err(bad());
            }
        }
    }
    if sheets.len() > MOST_SHEETS {
        return Err(bad());
    }
    for name in &mut sheets {
        *name = name.chars().take(64).collect();
    }
    let mut pictures = Vec::with_capacity(sizes.len());
    for (width, height) in sizes {
        let mut bgra = vec![0; width as usize * height as usize * 4];
        input.read_exact(&mut bgra)?;
        pictures.push(Bitmap {
            width,
            height,
            bgra: bgra.into(),
        });
    }
    Ok(Ok(Document {
        body,
        pictures,
        page,
        pages,
        sheets,
        truncated,
    }))
}

/// 圖的編號要在範圍內；粗斜體的範圍要切在字的邊界上，不然畫面會當掉。
fn check(block: &mut Block, pictures: usize) -> io::Result<()> {
    match block {
        Block::Image(index) if *index >= pictures => Err(bad()),
        Block::Styled(inner, marks) => {
            let text = match &**inner {
                Block::Heading(_, t)
                | Block::Paragraph(t)
                | Block::Item(_, _, t)
                | Block::Quote(t) => t.as_str(),
                _ => return Err(bad()),
            };
            let mut after = 0;
            let fine = |m: &Mark, after: usize| {
                m.start >= after
                    && m.start < m.end
                    && text.is_char_boundary(m.start)
                    && text.is_char_boundary(m.end)
            };
            for mark in marks {
                if !fine(mark, after) {
                    return Err(bad());
                }
                after = mark.end;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> io::Result<Result<Document, String>> {
        read_answer(&mut io::Cursor::new(text.as_bytes().to_vec()))
    }

    #[test]
    fn oversized_answers_are_refused() {
        let done = |body: &str, sizes: &str| {
            format!(
                "{{\"Done\":{{\"body\":{body},\"page\":0,\"pages\":1,\"sheets\":[],\
                 \"truncated\":false,\"sizes\":{sizes}}}}}\n"
            )
        };
        assert!(answer(&done("\"Picture\"", "[[100000,100000]]")).is_err());
        assert!(answer(&done("\"Picture\"", "[]")).is_err());
        assert!(answer(&done("{\"Blocks\":[{\"Image\":0}]}", "[]")).is_err());
        // 「中」佔 3 個位元組：切在中間的範圍不收。
        let styled = "{\"Blocks\":[{\"Styled\":[{\"Paragraph\":\"中\"},\
                      [{\"start\":0,\"end\":1,\"bold\":true,\"italic\":false}]]}]}";
        assert!(answer(&done(styled, "[]")).is_err());
        // 更新後的工作行程回了認不得的狀態或內容。
        let newer = ["{\"Later\":1}\n".to_owned(), done("{\"Video\":[]}", "[]")];
        for text in newer {
            assert_eq!(
                answer(&text).unwrap().unwrap_err(),
                fm_core::stale(),
                "{text}"
            );
        }
        // 不是資料的（工作行程壞了）照舊是錯誤。
        assert!(answer("panic\n").is_err());
        // 沒有換行（被切掉）的也不收。
        assert!(answer("{\"Failed\":\"x\"}").is_err());
        assert_eq!(answer("{\"Failed\":\"x\"}\n").unwrap().unwrap_err(), "x");
    }
}
