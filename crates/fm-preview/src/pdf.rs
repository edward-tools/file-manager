//! PDF 用 `hayro` 畫成點陣圖，一次一頁。沒有內嵌的中日韓字型向 Windows 的字型借。

use std::sync::Arc;

use fm_core::api::{Bitmap, Document, DocumentBody, DocumentRequest};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::font::{FallbackFontQuery, FontQuery};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render as render_page};

use crate::protocol::LONGEST_SIDE;

pub(crate) fn render(data: Vec<u8>, request: DocumentRequest) -> Result<Document, String> {
    let pdf = Pdf::new(data).map_err(|failure| match failure {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            fm_core::t!(preview::pdf_password).to_owned()
        }
        LoadPdfError::Decryption(_) => fm_core::t!(preview::pdf_encryption).to_owned(),
        LoadPdfError::Invalid => fm_core::t!(preview::pdf_damaged).to_owned(),
    })?;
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
    #[test]
    fn chinese_fonts_have_a_fallback() {
        let files = |name, ordering| super::font_files(name, ordering).unwrap();
        assert_eq!(files("microsoftjhenghei", "AdobeCNS1")[0], "msjh.ttc");
        assert_eq!(files("mingliu", "AdobeCNS1"), ["mingliu.ttc", "msjh.ttc"]);
        assert!(files("dfkaishu", "AdobeCNS1").contains(&"msjh.ttc"));
        assert!(super::font_files("helvetica", "").is_none());
    }
}
