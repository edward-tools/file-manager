//! 空白鍵預覽。跟著作用欄的游標走。

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use fm_core::api::{
    Document, DocumentBody, DocumentRequest, Entry, EntryKind, ErrorKind, FmError, Location,
    Preview, no_web_view,
};
use fm_core::markdown::{self, Block};
use fm_core::preview::{self, Actual, Line, RichKind, TextLayout};
use fm_core::risky::ShortcutWarning;
use fm_core::search::Place;
use fm_core::{format, path, risky};
use gpui_kit::*;

use super::Main;
use super::drive_preview::DriveHealth;
use crate::images::render_image;

/// 捷徑預覽上方的提醒。
#[derive(Default)]
pub struct ShortcutNotes {
    pub elsewhere: bool,
    pub warnings: Vec<ShortcutWarning>,
}

/// 面板寬度跟著視窗走。
pub(crate) fn preview_width(window: f32) -> f32 {
    (window * 0.36).clamp(300., 560.)
}

/// 圖片預覽的最大邊長。
pub(super) const IMAGE_PIXELS: u32 = 1200;
fn folded_notice() -> &'static str {
    fm_core::t!(app_list::preview::folded)
}
const MAX_LINES: usize = 100_000;
const MAX_BLOCKS: usize = 1_500;
const MAX_ROWS: usize = 2_000;
const MAX_COLUMNS: usize = 30;
/// 窗格寬度停下來這麼久才重畫 PDF 與網頁。
const RESIZE_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);
fn word_notice() -> &'static str {
    fm_core::t!(app_list::preview::word)
}
fn cut_notice() -> &'static str {
    fm_core::t!(app_list::preview::cut)
}
fn page_cut_notice() -> &'static str {
    fm_core::t!(app_list::preview::page_cut)
}
fn web_notice() -> &'static str {
    fm_core::t!(app_list::preview::web)
}

pub enum PreviewBody {
    Loading,
    Lines {
        lines: Rc<Vec<Line>>,
        numbered: bool,
    },
    Markdown(Rc<Vec<Block>>),
    Table(Rc<Vec<Vec<String>>>),
    Image(Arc<RenderImage>),
    /// PDF 的一頁或整個網頁：貼齊窗格寬度、可上下捲。
    Page(Arc<RenderImage>),
    /// 不能預覽的原因；檔案資訊一直都在。
    Info(SharedString),
    /// 「本機」頁選到的磁碟：只有資訊列。
    Drive,
}

/// PDF、Office、網頁多出來的狀態。
pub struct DocView {
    pub kind: RichKind,
    pub page: u32,
    pub pages: u32,
    pub sheets: Vec<SharedString>,
    /// 網頁改看原始碼。
    pub source: bool,
    /// 副檔名不是網頁、內容是。
    web: bool,
    /// 網頁畫不出來才改看原始碼的：要說的那一行。
    failed: Option<SharedString>,
    /// 網路上的大檔案：等使用者按「載入預覽」。
    pub ask: bool,
    load_large: bool,
    /// `Block::Image` 指到的圖。
    pub images: Rc<Vec<Arc<RenderImage>>>,
    /// 上一次要求時的寬度（螢幕像素）與縮放；0 是還沒要過（要等畫面告訴寬度）。
    width: u32,
    scale: f32,
    /// 等寬度停下來再重畫。
    resizing: Option<(u32, Task<()>)>,
}

pub struct PreviewState {
    pub path: PathBuf,
    /// 文字的內容跟副檔名不一樣時，照這個排版。
    layout: Option<TextLayout>,
    pub(super) modified: Option<SystemTime>,
    pub(super) size: Option<u64>,
    pub name: SharedString,
    /// 名稱藏了左右反轉字元（`name` 已換成代號）。
    pub hidden_characters: bool,
    pub facts: Vec<(&'static str, SharedString)>,
    pub body: PreviewBody,
    pub shortcut: Option<ShortcutNotes>,
    /// 「只顯示開頭」之類的提醒。
    pub note: Option<SharedString>,
    pub is_log: bool,
    pub scroll: UniformListScrollHandle,
    /// 找檔案內容的結果：符合的地方。預覽跳過去。
    pub mark: Option<Place>,
    /// 純文字與程式碼的原文：（內容, 折行用的欄數, 讀的時候就截掉了）。
    source: Option<(String, usize, bool)>,
    pub doc: Option<DocView>,
    /// 磁碟預覽問過的健康狀態。
    pub(super) health: DriveHealth,
    /// 遠端檔案才有。
    pub remote: Option<super::remote_preview::RemoteFetch>,
    pub(super) _task: Option<Task<()>>,
}

pub(crate) fn local_time_text(time: SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = time.into();
    format::date_text(local.naive_local().and_utc().timestamp())
}

fn facts(entry: &Entry) -> Vec<(&'static str, SharedString)> {
    let mut facts = vec![(
        fm_core::t!(app_list::preview::kind),
        SharedString::from(entry.type_name.to_string()),
    )];
    if let Some(size) = entry.size {
        let text = fm_core::t!(app_list::preview::bytes(
            &format::size_text(size),
            &format::group_digits(size)
        ));
        facts.push((fm_core::t!(app_list::preview::size), text.into()));
    }
    if let Some(time) = entry.modified {
        facts.push((
            fm_core::t!(app_list::preview::modified),
            local_time_text(time).into(),
        ));
    }
    let place = if fm_core::site::is_key(&entry.location) {
        entry.remote.as_ref().map_or_else(
            || fm_core::t!(app_list::preview::remote_folder).to_owned(),
            |r| r.path.to_string(),
        )
    } else {
        path::text_of(&fm_core::api::Location::Folder(entry.location.clone()))
    };
    facts.push((fm_core::t!(app_list::preview::location), place.into()));
    facts
}

impl Main {
    /// `fits`：現在的視窗畫不畫得下預覽。
    pub(crate) fn toggle_preview_panel(&mut self, fits: bool, cx: &mut Context<Self>) {
        self.preview_folded = !fits;
        if !fits {
            // 看不到就不讀；記著要開，拉寬就出現。
            self.preview_open = true;
            self.drop_preview(cx);
            self.notice = Some(folded_notice().into());
        } else if self.preview_open {
            self.close_preview(cx);
        } else {
            self.preview_open = true;
            self.sync_preview(cx);
        }
        cx.notify();
    }

    /// 每次畫面更新時告訴這裡預覽有沒有被收起。
    pub(crate) fn preview_folds(&mut self, folded: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.preview_folded, folded) == folded {
            return;
        }
        if !folded && self.notice.as_deref() == Some(folded_notice()) {
            self.notice = None;
        }
        // 畫面畫到一半，等一下再收掉或補讀。
        let this = cx.entity();
        cx.defer(move |cx| this.update(cx, |main, cx| main.sync_preview(cx)));
    }

    pub(crate) fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_open = false;
        self.drop_preview(cx);
        cx.notify();
    }

    pub(crate) fn drop_preview(&mut self, cx: &mut Context<Self>) {
        let Some(mut state) = self.preview.take() else {
            return;
        };
        // 先取消還在做的，再請後端放掉它留著的檔案內容。
        state._task = None;
        self.cancel_remote_fetch(state.remote.take());
        self.backend.close_document();
        drop_images(state.body, cx);
        if let Some(doc) = state.doc {
            for image in doc.images.iter().cloned() {
                cx.defer(move |cx| cx.drop_image(image, None));
            }
        }
    }

    /// 游標換了檔案就換內容。
    pub(crate) fn sync_preview(&mut self, cx: &mut Context<Self>) {
        if !self.preview_open {
            return;
        }
        if self.preview_folded {
            self.drop_preview(cx);
            return;
        }
        let Some(entry) = self.ws.pane().listing.cursor_entry().cloned() else {
            self.drop_preview(cx);
            return;
        };
        // 資源回收筒裡的東西不打開來看。
        if self.in_bin(self.active_id()) {
            self.drop_preview(cx);
            return;
        }
        if self.is_held(&entry.location) {
            self.drop_preview(cx);
            return;
        }
        let mark = self
            .content_hit(self.active_id(), &entry.location)
            .map(|hit| hit.place.clone());
        if self.preview.as_ref().is_some_and(|p| {
            p.path == entry.location
                && p.modified == entry.modified
                && p.size == entry.size
                && p.mark == mark
        }) {
            return;
        }
        self.drop_preview(cx);
        let drive = entry.kind == EntryKind::Drive && self.ws.pane().location == Location::ThisPc;
        // 投影片、工作表、PDF 直接翻到符合的那一張（頁）。
        let page = match &mark {
            Some(Place::Slide(number) | Place::Page(number)) => number.saturating_sub(1),
            Some(Place::Row { sheet, .. }) => *sheet,
            _ => 0,
        };
        let remote = !drive && fm_core::site::is_key(&entry.location);
        let (body, task) = match drive {
            true => (PreviewBody::Drive, None),
            // 下面 `start_remote_preview` 決定。
            false if remote => (PreviewBody::Loading, None),
            false => self.request_preview(&entry, cx),
        };
        let doc = (!remote && matches!(body, PreviewBody::Loading))
            .then(|| preview::rich_kind(&entry.location))
            .flatten()
            .map(|kind| DocView {
                kind,
                page,
                pages: 0,
                sheets: Vec::new(),
                source: false,
                web: false,
                failed: None,
                ask: false,
                load_large: false,
                images: Rc::default(),
                width: 0,
                scale: 1.,
                resizing: None,
            });
        self.preview = Some(PreviewState {
            path: entry.location.clone(),
            modified: entry.modified,
            size: entry.size,
            name: risky::reveal_bidi(&entry.display).into_owned().into(),
            hidden_characters: risky::has_bidi_control(&entry.display),
            facts: if drive { Vec::new() } else { facts(&entry) },
            body,
            shortcut: None,
            note: None,
            is_log: preview::text_layout(&entry.location) == TextLayout::Log,
            layout: None,
            scroll: UniformListScrollHandle::new(),
            mark,
            source: None,
            doc,
            health: DriveHealth::default(),
            remote: None,
            _task: task,
        });
        if drive {
            self.refresh_drive_preview(cx);
        }
        if remote {
            self.start_remote_preview(&entry, cx);
        }
        cx.notify();
    }

    fn request_preview(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> (PreviewBody, Option<Task<()>>) {
        if entry.kind != EntryKind::File {
            return (
                PreviewBody::Info(fm_core::t!(app_list::preview::no_folder).into()),
                None,
            );
        }
        if entry.flags.cloud_only {
            let reason = fm_core::t!(app_list::preview::cloud_only);
            return (PreviewBody::Info(reason.into()), None);
        }
        let task = match preview::rich_kind(&entry.location) {
            None => self.request_content(&entry.location, cx),
            // 要等畫面告訴窗格多寬（`preview_sized`）。
            Some(_) => return (PreviewBody::Loading, None),
        };
        (PreviewBody::Loading, Some(task))
    }

    /// 文字與圖片。
    fn request_content(&mut self, file: &std::path::Path, cx: &mut Context<Self>) -> Task<()> {
        let receiver = self.backend.preview(file, IMAGE_PIXELS);
        let file = file.to_path_buf();
        cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| main.finish_preview(&file, result, cx));
        })
    }

    /// 照目前的頁次、寬度要一次 PDF、Office 或網頁。換掉 `_task` 就取消上一次。
    fn request_document(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(doc) = state.doc.as_mut() else {
            return;
        };
        doc.resizing = None;
        let request = DocumentRequest {
            page: doc.page,
            width: doc.width,
            scale: doc.scale,
            load_large: doc.load_large,
            web: doc.web,
        };
        let receiver = self.backend.document(&state.path, request);
        let file = state.path.clone();
        state._task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| main.finish_document(&file, result, cx));
        }));
        cx.notify();
    }

    /// 畫面每次畫預覽時告訴這裡內容能用多寬。第一次立刻要；之後只有 PDF 與網頁
    /// 要跟著寬度重畫，而且等寬度停下來。
    pub(crate) fn preview_sized(&mut self, pixels: u32, scale: f32, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(doc) = state.doc.as_mut().filter(|d| !d.source) else {
            return;
        };
        if doc.width == 0 {
            (doc.width, doc.scale) = (pixels, scale);
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |main, cx| main.request_document(cx)));
            return;
        }
        let redraws = matches!(doc.kind, RichKind::Pdf | RichKind::Html);
        if !redraws || (doc.width.abs_diff(pixels) <= 8 && doc.scale == scale) {
            doc.resizing = None;
            return;
        }
        if doc.resizing.as_ref().is_some_and(|(w, _)| *w == pixels) {
            return;
        }
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_SETTLE).await;
            let _ = this.update(cx, |main, cx| {
                if let Some(doc) = main.preview.as_mut().and_then(|p| p.doc.as_mut()) {
                    (doc.width, doc.scale) = (pixels, scale);
                    main.request_document(cx);
                }
            });
        });
        doc.resizing = Some((pixels, timer));
    }

    /// 換頁、換投影片、換工作表。
    pub(crate) fn preview_page(&mut self, page: u32, cx: &mut Context<Self>) {
        let Some(doc) = self.preview.as_mut().and_then(|p| p.doc.as_mut()) else {
            return;
        };
        if page >= doc.pages || page == doc.page {
            return;
        }
        doc.page = page;
        // 換頁、換工作表回到最上面。
        if let Some(state) = self.preview.as_mut() {
            state.scroll = UniformListScrollHandle::new();
        }
        self.request_document(cx);
    }

    /// 網路上的大檔案：使用者要看。
    pub(crate) fn preview_load_large(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(doc) = state.doc.as_mut().filter(|d| d.ask) else {
            return;
        };
        (doc.ask, doc.load_large) = (false, true);
        state.body = PreviewBody::Loading;
        self.request_document(cx);
    }

    /// 網頁的「網頁／原始碼」。
    pub(crate) fn preview_source(&mut self, source: bool, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let Some(doc) = state.doc.as_mut().filter(|d| d.source != source) else {
            return;
        };
        doc.source = source;
        if !source {
            (doc.failed, doc.ask) = (None, false);
        }
        doc.resizing = None;
        state.note = None;
        // 切回網頁後，拉寬不可以又換回原始碼。
        state.source = None;
        state
            .facts
            .retain(|(label, _)| !fm_core::either!(app_list::preview::encoding).contains(label));
        drop_images(std::mem::replace(&mut state.body, PreviewBody::Loading), cx);
        if source {
            let file = state.path.clone();
            let task = self.request_content(&file, cx);
            if let Some(state) = self.preview.as_mut() {
                state._task = Some(task);
            }
            cx.notify();
        } else {
            self.request_document(cx);
        }
    }

    fn finish_document(
        &mut self,
        file: &std::path::Path,
        result: Result<Document, FmError>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.preview.as_mut().filter(|p| p.path == file) else {
            return;
        };
        let Some(doc) = state.doc.as_mut().filter(|d| !d.source) else {
            return;
        };
        doc.ask = false;
        let document = match result {
            Ok(document) => document,
            // 網路上的大檔案：問過才讀。
            Err(error) if error.kind == ErrorKind::TooLarge => {
                doc.ask = true;
                drop_images(
                    std::mem::replace(&mut state.body, PreviewBody::Info(error.message.into())),
                    cx,
                );
                cx.notify();
                return;
            }
            // 網頁畫不出來就看原始碼。
            Err(error) if doc.kind == RichKind::Html && !fm_core::is_stale(&error.message) => {
                let why = if error.message == no_web_view() {
                    no_web_view()
                } else {
                    fm_core::t!(app_list::preview::web_failed)
                };
                doc.failed = Some(fm_core::t!(app_list::preview::source_shown(why)).into());
                self.preview_source(true, cx);
                return;
            }
            Err(error) => {
                drop_images(
                    std::mem::replace(&mut state.body, PreviewBody::Info(error.message.into())),
                    cx,
                );
                cx.notify();
                return;
            }
        };
        if let DocumentBody::Disguised(actual) = document.body {
            match actual {
                Actual::Web => {
                    (doc.kind, doc.web) = (RichKind::Html, true);
                    self.request_document(cx);
                }
                Actual::Text(layout) => {
                    (state.doc, state.layout) = (None, Some(layout));
                    let task = self.request_content(file, cx);
                    if let Some(state) = self.preview.as_mut() {
                        state._task = Some(task);
                    }
                    cx.notify();
                }
            }
            return;
        }
        doc.page = document.page;
        doc.pages = document.pages;
        doc.sheets = document.sheets.into_iter().map(Into::into).collect();
        for image in doc.images.iter().cloned() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
        let images: Vec<_> = document
            .pictures
            .into_iter()
            .filter_map(render_image)
            .collect();
        let body = match document.body {
            DocumentBody::Picture => images.into_iter().next().map_or_else(
                || PreviewBody::Info(fm_core::t!(app_list::preview::bad_picture).into()),
                PreviewBody::Page,
            ),
            DocumentBody::Blocks(blocks) => {
                doc.images = Rc::new(images);
                PreviewBody::Markdown(Rc::new(blocks))
            }
            DocumentBody::Table(rows) if rows.is_empty() => {
                PreviewBody::Info(fm_core::t!(app_list::preview::empty_sheet).into())
            }
            DocumentBody::Table(rows) => PreviewBody::Table(Rc::new(rows)),
            // 上面處理掉了。
            DocumentBody::Disguised(_) => return,
        };
        let mut note: Vec<&str> = Vec::new();
        if doc.kind == RichKind::Word {
            note.push(word_notice());
        }
        if doc.web {
            note.push(web_notice());
        }
        if document.truncated {
            note.push(match doc.kind {
                RichKind::Html => page_cut_notice(),
                _ => cut_notice(),
            });
        }
        state.note = (!note.is_empty()).then(|| note.join("\n").into());
        drop_images(std::mem::replace(&mut state.body, body), cx);
        cx.notify();
    }

    pub(super) fn finish_preview(
        &mut self,
        file: &std::path::Path,
        result: Result<Preview, FmError>,
        cx: &mut Context<Self>,
    ) {
        let columns = self.preview_columns;
        let Some(state) = self.preview.as_mut().filter(|p| p.path == file) else {
            return;
        };
        match result {
            Ok(Preview::Text {
                text,
                encoding,
                truncated,
            }) => {
                let (body, cut) = text_body(layout_of(state), &text, columns);
                if matches!(body, PreviewBody::Lines { .. }) {
                    state.source = Some((text, columns, truncated));
                }
                if let (PreviewBody::Lines { lines, .. }, Some(Place::Line(wanted))) =
                    (&body, &state.mark)
                    && let Some(at) = lines
                        .iter()
                        .position(|l| l.number == Some(*wanted as usize))
                {
                    state.scroll.scroll_to_item(at, ScrollStrategy::Center);
                }
                state.body = body;
                state
                    .facts
                    .push((fm_core::t!(app_list::preview::encoding), encoding.into()));
                state.note = text_note(state, truncated || cut);
            }
            Ok(Preview::Image { bitmap, original }) => {
                state.facts.push((
                    fm_core::t!(app_list::preview::dimensions),
                    format!("{} × {}", original.0, original.1).into(),
                ));
                state.body = render_image(bitmap).map_or_else(
                    || PreviewBody::Info(fm_core::t!(app_list::preview::bad_picture).into()),
                    PreviewBody::Image,
                );
            }
            Ok(Preview::Shortcut {
                target,
                arguments,
                elsewhere,
            }) => {
                let warnings = risky::shortcut_warnings(target.as_deref(), &arguments);
                state.shortcut = Some(ShortcutNotes {
                    elsewhere,
                    warnings,
                });
                let text = shortcut_text(target.as_deref(), &arguments);
                state.body = text_body(TextLayout::Plain, &text, columns).0;
                // 窗格變寬變窄時照這份原文重新折行。
                state.source = Some((text, columns, false));
            }
            Err(error) => {
                let text = match error.kind {
                    ErrorKind::Unsupported => error.message,
                    _ => format::error_text(&error),
                };
                state.body = PreviewBody::Info(text.into());
            }
        }
        cx.notify();
    }

    /// 預覽的寬度變了：照新的欄數重新折行。最大的檔（2 MB）約十幾毫秒，直接做。
    pub(crate) fn rewrap_preview(&mut self) {
        let columns = self.preview_columns;
        let Some(state) = self.preview.as_mut() else {
            return;
        };
        let layout = layout_of(state);
        let Some((text, used, truncated)) = state.source.as_mut() else {
            return;
        };
        if std::mem::replace(used, columns) != columns {
            let truncated = *truncated;
            let (body, cut) = text_body(layout, text, columns);
            state.note = text_note(state, truncated || cut);
            state.body = body;
        }
    }
}

/// 目標與完整參數；反轉字元換成代號。
fn shortcut_text(target: Option<&str>, arguments: &str) -> String {
    let target = target.unwrap_or_else(|| fm_core::t!(app_list::shortcut::no_target));
    let arguments = match arguments {
        "" => fm_core::t!(app_list::shortcut::no_arguments),
        other => other,
    };
    let arguments = arguments.replace("\r\n", "\n").replace('\r', "\n");
    format!(
        "{}\n{}\n\n{}\n{}",
        fm_core::t!(app_list::shortcut::target),
        risky::reveal_bidi(target),
        fm_core::t!(app_list::shortcut::arguments),
        risky::reveal_bidi(&arguments),
    )
}

/// 文字照哪一種排版：看副檔名，內容跟副檔名不一樣的看內容。
fn layout_of(state: &PreviewState) -> TextLayout {
    match state.layout {
        _ if state.doc.as_ref().is_some_and(|d| d.web) => TextLayout::Code,
        // 要跳到某一行：Markdown、表格也看原始的行。
        _ if matches!(state.mark, Some(Place::Line(_))) => TextLayout::Code,
        Some(layout) => layout,
        None => preview::text_layout(&state.path),
    }
}

/// 文字預覽下面的那幾行。
fn text_note(state: &PreviewState, cut: bool) -> Option<SharedString> {
    let failed = state.doc.as_ref().and_then(|d| d.failed.clone());
    let note = failed.or_else(|| cut.then(|| cut_notice().into()));
    match note {
        _ if !state.doc.as_ref().is_some_and(|d| d.web) => note,
        Some(note) => Some(format!("{}\n{note}", web_notice()).into()),
        None => Some(web_notice().into()),
    }
}

/// 換掉的內容如果是圖，把它從顯示卡丟掉。
fn drop_images(body: PreviewBody, cx: &mut Context<Main>) {
    if let PreviewBody::Image(image) | PreviewBody::Page(image) = body {
        cx.defer(move |cx| cx.drop_image(image, None));
    }
}

/// 照種類排版；第二個值表示有截掉。
fn text_body(layout: TextLayout, text: &str, columns: usize) -> (PreviewBody, bool) {
    match layout {
        TextLayout::Markdown => {
            let (blocks, cut) = markdown::parse(text, MAX_BLOCKS);
            (PreviewBody::Markdown(Rc::new(blocks)), cut)
        }
        layout @ (TextLayout::Csv | TextLayout::Tsv) => {
            let separator = if layout == TextLayout::Csv { ',' } else { '\t' };
            let (rows, cut) = preview::table(text, separator, MAX_ROWS, MAX_COLUMNS);
            (PreviewBody::Table(Rc::new(rows)), cut)
        }
        layout => {
            let numbered = matches!(layout, TextLayout::Code | TextLayout::Log);
            let gutter = if numbered { 7 } else { 0 };
            let (lines, cut) = preview::wrap(text, columns.saturating_sub(gutter), MAX_LINES);
            let lines = Rc::new(lines);
            (PreviewBody::Lines { lines, numbered }, cut)
        }
    }
}
