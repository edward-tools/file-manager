//! PDF 用 `hayro` 畫成點陣圖，一次一頁。沒有內嵌的中日韓字型向 Windows 的字型借。

use std::sync::Arc;

use unicode_normalization::UnicodeNormalization as _;

use fm_core::api::{Bitmap, Document, DocumentBody, DocumentRequest};
use fm_core::search::{ContentHit, NO_TEXT, Needle, Place};
use hayro::hayro_interpret::font::{FallbackFontQuery, FontQuery, Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::kurbo::{Affine, BezPath, Point, Rect, Vec2};
use hayro::{PixmapSettings, RenderCache, RenderSettings, render as render_page};

use crate::protocol::LONGEST_SIDE;

fn open(data: Vec<u8>) -> Result<Pdf, String> {
    Pdf::new(data).map_err(|failure| match failure {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            fm_core::t!(preview::pdf_password).to_owned()
        }
        LoadPdfError::Decryption(_) => fm_core::t!(preview::pdf_encryption).to_owned(),
        LoadPdfError::Invalid => fm_core::t!(preview::pdf_damaged).to_owned(),
    })
}

/// 內嵌字型之外，中日韓向 Windows 借。
fn settings() -> InterpreterSettings {
    let mut settings = InterpreterSettings::default();
    let built_in = settings.font_resolver.clone();
    settings.font_resolver = Arc::new(move |query| {
        if let FontQuery::Fallback(missing) = query
            && let Some(found) = system_font(missing)
        {
            return Some(found);
        }
        built_in(query)
    });
    settings
}

/// 「搜尋檔案內容」：一頁一頁抽字，回第一個符合的那一行與頁次。
/// 整份一個字都抽不到（多半是掃描的圖片）回 [`NO_TEXT`]。
pub(crate) fn find(data: Vec<u8>, needle: &Needle) -> Result<Option<ContentHit>, String> {
    let pdf = open(data)?;
    let pages = pdf.pages();
    if pages.is_empty() {
        return Err(fm_core::t!(preview::pdf_damaged).into());
    }
    let cache = InterpreterCache::new();
    let settings = settings();
    let mut any = false;
    for (page, number) in pages.iter().zip(1u32..) {
        let mut text = Text::default();
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            Affine::IDENTITY,
            Rect::new(0., 0., f64::from(width), f64::from(height)),
            &cache,
            page.xref(),
            settings.clone(),
        );
        interpret_page(page, &mut context, &mut text);
        any |= !text.done.trim().is_empty();
        if let Some(text) = page_hit(&text.done, needle) {
            return Ok(Some(ContentHit {
                place: Place::Page(number),
                text,
            }));
        }
    }
    if any { Ok(None) } else { Err(NO_TEXT.into()) }
}

/// 一頁的字裡找：先一行一行，沒中再把相鄰兩行接起來（自動換行拆開的詞）。
fn page_hit(text: &str, needle: &Needle) -> Option<String> {
    // 重音拆成兩個字的（e + ´）併回一個，才跟打的字一樣。
    let text: String = text.nfc().collect();
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.iter().find_map(|line| needle.line(line)).or_else(|| {
        lines
            .windows(2)
            .find_map(|two| needle.line(&joined(two[0], two[1])))
    })
}

/// 中日韓直接接，其他的中間補一個空格。
fn joined(first: &str, second: &str) -> String {
    // i18n-ok: 字碼範圍
    let wide = |c: char| c >= '\u{2e80}';
    let tight =
        first.chars().next_back().is_some_and(wide) || second.chars().next().is_some_and(wide);
    let space = if tight { "" } else { " " };
    format!("{first}{space}{second}")
}

/// 只收字的「畫布」：照字的位置決定哪裡換行、哪裡有空格。
#[derive(Default)]
struct Text {
    done: String,
    /// 上一個字的結尾位置、前進方向。
    last: Option<(Point, Vec2)>,
}

impl Text {
    fn add(&mut self, at: Affine, glyph: &Glyph<'_>, vertical: bool) {
        let Some(unicode) = glyph.as_unicode() else {
            return;
        };
        let advance = match glyph {
            Glyph::Outline(g) => g.advance_width(),
            Glyph::Type3(g) => g.advance_width(),
        };
        // 字形座標一個字身是 1000。
        let start = at * Point::ZERO;
        let end = match vertical {
            true => at * Point::new(0., -1000.),
            false => at * Point::new(f64::from(advance.unwrap_or(1000.)), 0.),
        };
        let size = (at * Point::new(0., 1000.) - start).hypot();
        let along = match vertical {
            true => at * Point::new(0., -1000.) - start,
            false => at * Point::new(1000., 0.) - start,
        };
        let size = if vertical { along.hypot() } else { size };
        let direction = if along.hypot() > 0. {
            along / along.hypot()
        } else {
            Vec2::new(1., 0.)
        };
        if let Some((from, direction)) = self.last {
            let gap = start - from;
            let forward = gap.dot(direction);
            if gap.cross(direction).abs() > size * 0.5 || forward < -size {
                self.done.push('\n');
            } else if forward > size * 0.2 && !self.done.ends_with(char::is_whitespace) {
                // 中日韓字距拉開很常見：拉得比一個字寬才算空格。
                let wide = self.done.ends_with(|c| c >= '\u{2e80}'); // i18n-ok: 字碼範圍
                if !wide || forward > size {
                    self.done.push(' ');
                }
            }
        }
        match unicode {
            BfString::Char(c) => push(&mut self.done, c),
            BfString::String(s) => s.chars().for_each(|c| push(&mut self.done, c)),
        }
        self.last = Some((end, direction));
    }
}

/// 部首補充區裡 NFKC 換不回來的常見字（Unicode 的 EquivalentUnifiedIdeograph.txt）。
fn radical(c: char) -> char {
    match c {
        '\u{2ea0}' => '\u{6c11}', // i18n-ok: 字碼對照
        '\u{2ea9}' => '\u{738b}', // i18n-ok: 字碼對照
        '\u{2ebc}' => '\u{8089}', // i18n-ok: 字碼對照
        '\u{2ec3}' => '\u{8980}', // i18n-ok: 字碼對照
        '\u{2ec4}' => '\u{897f}', // i18n-ok: 字碼對照
        '\u{2ec5}' => '\u{89c1}', // i18n-ok: 字碼對照
        '\u{2ec9}' => '\u{8d1d}', // i18n-ok: 字碼對照
        '\u{2ecb}' => '\u{8f66}', // i18n-ok: 字碼對照
        '\u{2ecf}' => '\u{9091}', // i18n-ok: 字碼對照
        '\u{2ed1}' => '\u{9577}', // i18n-ok: 字碼對照
        '\u{2ed2}' => '\u{9578}', // i18n-ok: 字碼對照
        '\u{2ed3}' => '\u{957f}', // i18n-ok: 字碼對照
        '\u{2ed4}' => '\u{95e8}', // i18n-ok: 字碼對照
        '\u{2ed7}' => '\u{96e8}', // i18n-ok: 字碼對照
        '\u{2ed8}' => '\u{9752}', // i18n-ok: 字碼對照
        '\u{2eda}' => '\u{9875}', // i18n-ok: 字碼對照
        '\u{2edb}' => '\u{98ce}', // i18n-ok: 字碼對照
        '\u{2edd}' => '\u{98df}', // i18n-ok: 字碼對照
        '\u{2ee2}' => '\u{9a6c}', // i18n-ok: 字碼對照
        '\u{2ee3}' => '\u{9aa8}', // i18n-ok: 字碼對照
        '\u{2ee4}' => '\u{9b3c}', // i18n-ok: 字碼對照
        '\u{2ee5}' => '\u{9c7c}', // i18n-ok: 字碼對照
        '\u{2ee6}' => '\u{9e1f}', // i18n-ok: 字碼對照
        '\u{2ee8}' => '\u{9ea6}', // i18n-ok: 字碼對照
        '\u{2ee9}' => '\u{9ec4}', // i18n-ok: 字碼對照
        '\u{2eeb}' => '\u{6589}', // i18n-ok: 字碼對照
        '\u{2eec}' => '\u{9f50}', // i18n-ok: 字碼對照
        '\u{2eed}' => '\u{6b6f}', // i18n-ok: 字碼對照
        '\u{2eee}' => '\u{9f7f}', // i18n-ok: 字碼對照
        '\u{2eef}' => '\u{7adc}', // i18n-ok: 字碼對照
        '\u{2ef0}' => '\u{9f99}', // i18n-ok: 字碼對照
        '\u{2ef1}' => '\u{9f9c}', // i18n-ok: 字碼對照
        '\u{2ef2}' => '\u{4e80}', // i18n-ok: 字碼對照
        c => c,
    }
}

/// 不少中文 PDF 把字記成部首或相容區的同形字（⼀、不是「一」），連字記成 ﬁ：換回一般的字。
fn push(text: &mut String, c: char) {
    match radical(c) {
        // i18n-ok: 字碼範圍
        '\u{2e80}'..='\u{2fdf}' | '\u{f900}'..='\u{faff}' | '\u{fb00}'..='\u{fb06}' => {
            text.extend(std::iter::once(c).nfkc());
        }
        '\r' | '\n' => text.push(' '),
        c => text.push(c),
    }
}

impl<'a> Device<'a> for Text {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let vertical = matches!(run.writing_mode(), WritingMode::Vertical);
        for glyph in run.glyphs() {
            self.add(props.transform * glyph.transform(), glyph, vertical);
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

pub(crate) fn render(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    let pdf = open(data)?;
    let pages = pdf.pages();
    let count = pages.len() as u32;
    if count == 0 {
        return Err(fm_core::t!(preview::pdf_damaged).into());
    }
    let index = request.page.min(count - 1);
    let page = &pages[index as usize];
    let (width, height) = page.render_dimensions();
    let wanted = request.width.clamp(64, LONGEST_SIDE) as f32;
    // 很長的頁面以高度為準。
    let scale = (wanted / width).min(LONGEST_SIDE as f32 / height);
    if !(scale.is_finite() && width * scale >= 1. && height * scale >= 1.) {
        return Err(fm_core::t!(preview::pdf_page_size).into());
    }

    let settings = settings();
    let pixmap = render_page(
        page,
        &RenderCache::new(),
        &settings,
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let mut bgra = pixmap.data_as_u8_slice().to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Document {
        body: DocumentBody::Picture,
        pictures: vec![Bitmap {
            width,
            height,
            bgra: bgra.into(),
        }],
        page: index,
        pages: count,
        sheets: Vec::new(),
        truncated: false,
    })
}

type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// 沒內嵌的中日韓字型，用 Windows 裡最接近的一套。西文字型交回內建的。
fn system_font(missing: &FallbackFontQuery) -> Option<(FontBytes, u32)> {
    let name = [&missing.post_script_name, &missing.font_name]
        .into_iter()
        .flatten()
        .map(|n| n.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let ordering = missing
        .character_collection
        .as_ref()
        .map(|c| format!("{:?}", c.family))
        .unwrap_or_default();
    let files = font_files(&name, &ordering)?;
    let fonts = std::path::PathBuf::from(std::env::var_os("WINDIR")?).join("Fonts");
    let bytes = files
        .iter()
        .find_map(|f| std::fs::read(fonts.join(f)).ok())?;
    Some((Arc::new(bytes), 0))
}

/// 依序試的字型檔。細明體、標楷體在有些 Windows 沒有裝，退回正黑體。
fn font_files(name: &str, ordering: &str) -> Option<&'static [&'static str]> {
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    // i18n-ok: 比對 PDF 的字型名稱
    Some(if has(&["kai", "標楷"]) {
        &["kaiu.ttf", "mingliu.ttc", "msjh.ttc"]
    // i18n-ok: 比對 PDF 的字型名稱
    } else if has(&["jhenghei", "正黑"]) {
        &["msjh.ttc", "mingliu.ttc"]
    // i18n-ok: 比對 PDF 的字型名稱
    } else if ordering.contains("CNS1") || has(&["mingliu", "細明", "新細明"]) {
        &["mingliu.ttc", "msjh.ttc"]
    } else if ordering.contains("GB1") || has(&["simsun", "stsong", "songti"]) {
        &["simsun.ttc"]
    } else if ordering.contains("Japan1") || has(&["mincho", "msgothic", "ms-gothic"]) {
        &["msgothic.ttc"]
    } else if ordering.contains("Korea1") || has(&["malgun", "batang", "dotum"]) {
        &["malgun.ttf"]
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::{Needle, page_hit, push};
    #[test]
    fn a_word_broken_by_wrapping_is_found() {
        let needle = |text| Needle::new(text).unwrap();
        let hit = page_hit(
            "本週要確認採購預\n算上限\nthe quarterly\nbudget",
            &needle("預算"),
        );
        assert_eq!(hit.as_deref(), Some("本週要確認採購預算上限"));
        let hit = page_hit("the quarterly\nbudget is set", &needle("Quarterly Budget"));
        assert_eq!(hit.as_deref(), Some("the quarterly budget is set"));
        assert_eq!(page_hit("預\n\n別的\n算", &needle("預算")), None);
    }

    #[test]
    fn lookalike_and_decomposed_characters_are_found() {
        let mut text = String::new();
        // 部首補充區的「长」「门」「青」，和拆開的 é。
        for c in "\u{2ed3}\u{2ed4}\u{2ed8} cafe\u{301}".chars() {
            push(&mut text, c);
        }
        let needle = |text| Needle::new(text).unwrap();
        assert!(page_hit(&text, &needle("长门青")).is_some(), "{text}");
        assert!(page_hit(&text, &needle("caf\u{e9}")).is_some(), "{text}");
    }

    #[test]
    fn chinese_fonts_have_a_fallback() {
        let files = |name, ordering| super::font_files(name, ordering).unwrap();
        assert_eq!(files("microsoftjhenghei", "AdobeCNS1")[0], "msjh.ttc");
        assert_eq!(files("mingliu", "AdobeCNS1"), ["mingliu.ttc", "msjh.ttc"]);
        assert!(files("dfkaishu", "AdobeCNS1").contains(&"msjh.ttc"));
        assert!(super::font_files("helvetica", "").is_none());
    }
}
