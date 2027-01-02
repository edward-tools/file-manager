//! 預覽面板。只畫文字與後端給的點陣圖；Markdown 裡沒有任何會去載入的東西。

use std::ops::Range;
use std::rc::Rc;

use fm_core::markdown::{Block, Mark};
use fm_core::preview::{Line, RichKind};
use fm_core::risky::ShortcutWarning;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::marks::NameMarks;
use super::{icon, icon_button, line, text_button};
use crate::main_view::{DocView, Main, PreviewBody, ShortcutNotes};
use crate::theme::{MONO_FONT, Palette, SMALL};

const LINE_HEIGHT: f32 = 17.;
const CELL_WIDTH: f32 = 112.;
/// Consolas 12px 一個半形字的寬度。
const CHAR_WIDTH: f32 = 6.7;

fn text_lines(
    lines: Rc<Vec<Line>>,
    numbered: bool,
    scroll: &UniformListScrollHandle,
    mark: Option<usize>,
    colors: Palette,
) -> AnyElement {
    let count = lines.len();
    uniform_list("preview-lines", count, move |range: Range<usize>, _, _| {
        range
            .map(|row| {
                let item = &lines[row];
                let number = item.number.map(|n| n.to_string()).unwrap_or_default();
                div()
                    .w_full()
                    .h(px(LINE_HEIGHT))
                    .flex()
                    .px(px(8.))
                    // 搜尋內容符合的那一行。
                    .when(mark.is_some() && item.number == mark, |this| {
                        this.bg(colors.selected)
                    })
                    .when(numbered, |this| {
                        this.child(
                            div()
                                .w(px(40.))
                                .flex_shrink_0()
                                .pr(px(8.))
                                .text_right()
                                .text_color(colors.muted)
                                .child(number),
                        )
                    })
                    .child(
                        div()
                            .whitespace_nowrap()
                            .child(SharedString::from(item.text.clone())),
                    )
            })
            .collect::<Vec<_>>()
    })
    .size_full()
    .font_family(MONO_FONT)
    .text_size(px(SMALL))
    .line_height(px(LINE_HEIGHT))
    .track_scroll(scroll)
    .into_any_element()
}

fn table(
    rows: Rc<Vec<Vec<String>>>,
    scroll: &UniformListScrollHandle,
    colors: Palette,
) -> AnyElement {
    let count = rows.len();
    let widths = column_widths(&rows);
    // 橫向能捲多寬看欄位最多的那一列。
    let widest = (0..count).max_by_key(|&row| rows[row].len());
    uniform_list("preview-table", count, move |range: Range<usize>, _, _| {
        range
            .map(|row| {
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .border_b_1()
                    .border_color(colors.border)
                    .when(row == 0, |this| {
                        this.font_weight(FontWeight::BOLD).bg(colors.chrome)
                    })
                    .children(rows[row].iter().zip(&widths).enumerate().map(
                        |(column, (cell, &width))| {
                            // 格子裡的換行畫成空白，不然兩行字會疊在一起。
                            let text = cell.replace("\r\n", " ").replace(['\r', '\n'], " ");
                            let cut = text_width(&text) + 8. > width;
                            let shown = line(text).w(px(width)).flex_shrink_0().pr(px(8.));
                            if !cut {
                                return shown.into_any_element();
                            }
                            // 放不下的：滑鼠停上去看全部。
                            let full = SharedString::from(cell.clone());
                            // 很長的格子提示框放寬，兩千字才看得完。
                            let widest = if full.chars().count() > 300 {
                                900.
                            } else {
                                420.
                            };
                            shown
                                .id(("cell", row * 64 + column))
                                .tooltip(move |window, cx| {
                                    let full = full.clone();
                                    Tooltip::element(move |_, _| {
                                        div().max_w(px(widest)).child(full.clone())
                                    })
                                    .build(window, cx)
                                })
                                .into_any_element()
                        },
                    ))
            })
            .collect::<Vec<_>>()
    })
    .size_full()
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(widest)
    .text_size(px(SMALL))
    .track_scroll(scroll)
    .into_any_element()
}

/// 一行字大約多寬（中文字算兩格）。
fn text_width(text: &str) -> f32 {
    let units: usize = text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    units as f32 * CHAR_WIDTH
}

/// 欄寬照內容決定（中文字算兩格），窄表格不用左右捲就看得完。
fn column_widths(rows: &[Vec<String>]) -> Vec<f32> {
    let mut widths: Vec<f32> = Vec::new();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            let width = (text_width(cell) + 20.).clamp(48., CELL_WIDTH);
            match widths.get_mut(index) {
                Some(current) => *current = current.max(width),
                None => widths.push(width),
            }
        }
    }
    widths
}

/// 區塊裡的圖要多大：不超過可用寬度，也不放大。
fn fitted(image: &RenderImage, width: f32, scale: f32) -> (Pixels, Pixels) {
    let size = image.size(0);
    let (w, h) = (size.width.0 as f32, size.height.0 as f32);
    let shown = width.min(w / scale);
    (px(shown), px(shown * h / w.max(1.)))
}

/// 內嵌圖片要用到的東西。
struct Pictures<'a> {
    images: &'a [std::sync::Arc<RenderImage>],
    width: f32,
    scale: f32,
}

fn block(block: &Block, colors: Palette, pictures: &Pictures, marks: &[Mark]) -> Div {
    // Office 的粗體、斜體。
    let text = |t: &str| {
        StyledText::new(SharedString::from(t.to_owned())).with_highlights(marks.iter().map(|m| {
            (
                m.start..m.end,
                HighlightStyle {
                    font_weight: m.bold.then_some(FontWeight::BOLD),
                    font_style: m.italic.then_some(FontStyle::Italic),
                    ..HighlightStyle::default()
                },
            )
        }))
    };
    match block {
        Block::Heading(level, t) => div()
            .pt(px(6.))
            .font_weight(FontWeight::BOLD)
            .text_size(px(match level {
                1 => 19.,
                2 => 16.,
                _ => 14.,
            }))
            .line_height(px(24.))
            .child(text(t)),
        Block::Paragraph(t) => div().child(text(t)),
        Block::Item(depth, marker, t) => div()
            .flex()
            .gap(px(6.))
            .pl(px(4. + *depth as f32 * 16.))
            // 符號不套內文的粗斜體範圍。
            .child(
                div()
                    .flex_shrink_0()
                    .child(SharedString::from(marker.clone())),
            )
            .child(div().flex_1().min_w_0().child(text(t))),
        Block::Code(lines) => div()
            .p(px(8.))
            .rounded(px(5.))
            .bg(colors.chrome)
            .font_family(MONO_FONT)
            .text_size(px(SMALL))
            .overflow_hidden()
            .children(lines.iter().map(|l| {
                div()
                    .whitespace_nowrap()
                    .min_h(px(LINE_HEIGHT))
                    .child(text(l))
            })),
        Block::Quote(t) => div()
            .pl(px(10.))
            .border_l_2()
            .border_color(colors.accent)
            .text_color(colors.muted)
            .child(text(t)),
        Block::Row(cells, header) => div()
            .flex()
            .border_b_1()
            .border_color(colors.border)
            .when(*header, |this| this.font_weight(FontWeight::BOLD))
            .children(
                cells
                    .iter()
                    .map(|c| div().flex_1().min_w_0().pr(px(6.)).child(text(c))),
            ),
        Block::Rule => div().h(px(1.)).bg(colors.border),
        Block::Image(index) => match pictures.images.get(*index) {
            Some(image) => {
                let (w, h) = fitted(image, pictures.width, pictures.scale);
                div().child(img(image.clone()).w(w).h(h))
            }
            None => div(),
        },
        Block::Styled(inner, marks) => self::block(inner, colors, pictures, marks),
    }
}

/// 翻頁列、工作表、網頁／原始碼。沒有就是 `None`。
fn controls(doc: &DocView, colors: Palette, cx: &mut Context<Main>) -> Option<AnyElement> {
    let row = || {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px(px(16.))
            .py(px(6.))
    };
    match doc.kind {
        RichKind::Pdf | RichKind::Slides if doc.pages > 0 => {
            let (before, after, paged) = if doc.kind == RichKind::Pdf {
                (
                    fm_core::t!(app_list::preview::page_previous),
                    fm_core::t!(app_list::preview::page_next),
                    true,
                )
            } else {
                (
                    fm_core::t!(app_list::preview::slide_previous),
                    fm_core::t!(app_list::preview::slide_next),
                    false,
                )
            };
            let (page, pages) = (doc.page, doc.pages);
            let button = |id: &'static str, label, target: Option<u32>, cx: &mut Context<Main>| {
                text_button(id, label, false, colors)
                    .when(target.is_none(), |this| this.text_color(colors.muted))
                    .test_support()
                    .on_click(cx.listener(move |m, _, _, cx| {
                        if let Some(target) = target {
                            m.preview_page(target, cx);
                        }
                    }))
            };
            Some(
                row()
                    .justify_center()
                    .child(button("preview-previous", before, page.checked_sub(1), cx))
                    .child(div().text_size(px(SMALL)).child(if paged {
                        fm_core::t!(app_list::preview::page_of(
                            page as usize + 1,
                            pages as usize
                        ))
                    } else {
                        fm_core::t!(app_list::preview::slide_of(
                            page as usize + 1,
                            pages as usize
                        ))
                    }))
                    .child(button(
                        "preview-next",
                        after,
                        Some(page + 1).filter(|&p| p < pages),
                        cx,
                    ))
                    .into_any_element(),
            )
        }
        RichKind::Excel if !doc.sheets.is_empty() => Some(
            row()
                .id("preview-sheets")
                .overflow_x_scroll()
                .children(doc.sheets.iter().enumerate().map(|(index, name)| {
                    let current = index as u32 == doc.page;
                    text_button(
                        format!("preview-sheet-{index}"),
                        name.clone(),
                        current,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(move |m, _, _, cx| m.preview_page(index as u32, cx)))
                }))
                .into_any_element(),
        ),
        RichKind::Html => Some(
            row()
                .child(
                    text_button(
                        "preview-web",
                        fm_core::t!(app_list::preview::tab_web),
                        !doc.source,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(|m, _, _, cx| m.preview_source(false, cx))),
                )
                .child(
                    text_button(
                        "preview-source",
                        fm_core::t!(app_list::preview::tab_source),
                        doc.source,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(|m, _, _, cx| m.preview_source(true, cx))),
                )
                .into_any_element(),
        ),
        _ => None,
    }
}

/// 「在別台電腦」灰字；要注意的事琥珀色，一件一行。
fn shortcut_notes(notes: &ShortcutNotes, colors: Palette) -> impl IntoElement {
    let warnings = notes.warnings.iter().map(|warning| {
        let text = match warning {
            ShortcutWarning::RunsCommand => fm_core::t!(app_list::shortcut::runs_command),
            ShortcutWarning::ManyBlanks => fm_core::t!(app_list::shortcut::many_blanks),
            ShortcutWarning::LongArguments => fm_core::t!(app_list::shortcut::long_arguments),
        };
        div().text_color(colors.warning).child(text)
    });
    div()
        .id("preview-shortcut")
        .children(notes.elsewhere.then(|| {
            div()
                .id("preview-elsewhere")
                .text_color(colors.muted)
                .child(fm_core::t!(app_list::shortcut::elsewhere))
                .test_support()
        }))
        .children(warnings)
        .test_support()
}

impl Main {
    pub(super) fn preview_panel(
        &mut self,
        colors: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = self.sides(window).preview;
        self.preview_columns = ((width - 32.) / CHAR_WIDTH) as usize;
        self.rewrap_preview();
        // PDF 與網頁照這個寬度畫。
        let scale = window.scale_factor();
        let inner = width - 24.;
        self.preview_sized((inner * scale).round() as u32, scale, cx);
        let panel = div()
            .id("preview")
            .test_support()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .border_l_1()
            .border_color(colors.border);
        let close = icon_button(
            "preview-close",
            IconName::X,
            fm_core::t!(app_list::preview::close_tip),
            true,
            false,
            colors,
        )
        .on_click(cx.listener(|m, _, _, cx| m.close_preview(cx)));
        let title = |name: SharedString| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .pl(px(16.))
                .pr(px(10.))
                .pt(px(8.))
                .pb(px(2.))
                .child(
                    line(name)
                        .flex_1()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::BOLD),
                )
        };
        let Some(state) = &self.preview else {
            return panel
                .child(title(fm_core::t!(app_list::preview::title).into()).child(close))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.muted)
                        .child(fm_core::t!(app_list::preview::pick)),
                );
        };

        let facts = state.facts.iter().map(|(label, value)| {
            div()
                .flex()
                .gap_2()
                .min_h(px(24.))
                .items_center()
                .child(div().flex_shrink_0().text_color(colors.muted).child(*label))
                .child(div().flex_1().min_w_0().text_right().child(value.clone()))
        });
        let scroll = state.scroll.clone();
        let tools = state.doc.as_ref().and_then(|d| controls(d, colors, cx));
        let page = state.doc.as_ref().map_or(0, |d| d.page);
        let ask = state.doc.as_ref().is_some_and(|d| d.ask);
        let fetch = state.remote.as_ref().is_some_and(|r| r.ask);
        let stoppable = state.remote.as_ref().is_some_and(|r| r.large);
        let images = state
            .doc
            .as_ref()
            .map(|d| d.images.clone())
            .unwrap_or_default();
        let mut header = title(state.name.clone());
        if state.hidden_characters {
            header = header.children(NameMarks::hidden_only().tags("preview", colors));
        }
        if state.is_log && matches!(state.body, PreviewBody::Lines { .. }) {
            let (top, bottom) = (scroll.clone(), scroll.clone());
            header = header
                .child(
                    text_button(
                        "log-top",
                        fm_core::t!(app_list::preview::log_top),
                        false,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        top.scroll_to_item_strict(0, ScrollStrategy::Top);
                        cx.notify();
                    })),
                )
                .child(
                    text_button(
                        "log-end",
                        fm_core::t!(app_list::preview::log_end),
                        false,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(move |m, _, _, cx| {
                        if let Some(PreviewBody::Lines { lines, .. }) =
                            m.preview.as_ref().map(|p| &p.body)
                        {
                            let last = lines.len().saturating_sub(1);
                            bottom.scroll_to_item_strict(last, ScrollStrategy::Bottom);
                            cx.notify();
                        }
                    })),
                );
        }

        let centered = |content: AnyElement| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_4()
                .text_center()
                .text_color(colors.muted)
                .child(content)
                .into_any_element()
        };
        // 磁碟沒有內容可看：資訊列從最上面寫起。
        let drive = matches!(state.body, PreviewBody::Drive);
        let (facts, mut listed) = match drive {
            true => (Vec::new(), facts.collect()),
            false => (facts.collect::<Vec<_>>(), Vec::new()),
        };
        let (body, scrollbar) = match &state.body {
            PreviewBody::Drive => (
                div()
                    .id("preview-drive")
                    .test_support()
                    .size_full()
                    .overflow_y_scroll()
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(SMALL))
                    .children(std::mem::take(&mut listed))
                    .into_any_element(),
                false,
            ),
            PreviewBody::Loading => (
                centered(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(fm_core::t!(app_list::preview::loading))
                        .when(stoppable, |this| {
                            this.child(
                                text_button(
                                    "preview-stop",
                                    fm_core::t!(app_list::preview::stop),
                                    false,
                                    colors,
                                )
                                .test_support()
                                .on_click(cx.listener(|m, _, _, cx| m.preview_stop(cx))),
                            )
                        })
                        .into_any_element(),
                ),
                false,
            ),
            PreviewBody::Lines { lines, numbered } => {
                let mark = match state.mark {
                    Some(fm_core::search::Place::Line(line)) => Some(line as usize),
                    _ => None,
                };
                (
                    text_lines(lines.clone(), *numbered, &scroll, mark, colors),
                    true,
                )
            }
            PreviewBody::Table(rows) => (table(rows.clone(), &scroll, colors), true),
            PreviewBody::Markdown(blocks) => (
                div()
                    .id(("preview-markdown", page as usize))
                    .size_full()
                    .overflow_y_scroll()
                    .px(px(12.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .children(blocks.iter().map(|b| {
                        let pictures = Pictures {
                            images: &images,
                            width: inner,
                            scale,
                        };
                        block(b, colors, &pictures, &[]).flex_shrink_0()
                    }))
                    .into_any_element(),
                false,
            ),
            PreviewBody::Page(image) => {
                let size = image.size(0);
                let tall = inner * size.height.0 as f32 / (size.width.0 as f32).max(1.);
                (
                    div()
                        .id(("preview-page", page as usize))
                        .test_support()
                        .size_full()
                        .overflow_y_scroll()
                        .px(px(12.))
                        .py(px(8.))
                        .child(img(image.clone()).w(px(inner)).h(px(tall)))
                        .into_any_element(),
                    false,
                )
            }
            PreviewBody::Image(image) => (
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(image.clone())
                            .size_full()
                            .rounded(px(9.))
                            .object_fit(ObjectFit::ScaleDown),
                    )
                    .into_any_element(),
                false,
            ),
            PreviewBody::Info(message) => (
                centered(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(icon(IconName::Info, 28., colors.muted))
                        .child(message.clone())
                        .when(ask, |this| {
                            this.child(
                                text_button(
                                    "preview-load",
                                    fm_core::t!(app_list::preview::load),
                                    false,
                                    colors,
                                )
                                .test_support()
                                .on_click(cx.listener(|m, _, _, cx| m.preview_load_large(cx))),
                            )
                        })
                        .when(fetch, |this| {
                            this.child(
                                text_button(
                                    "preview-fetch",
                                    fm_core::t!(app_list::preview::fetch),
                                    false,
                                    colors,
                                )
                                .test_support()
                                .on_click(cx.listener(|m, _, _, cx| m.preview_fetch(cx))),
                            )
                        })
                        .into_any_element(),
                ),
                false,
            ),
        };

        let facts = div()
            .flex_shrink_0()
            .px(px(16.))
            .pb(px(8.))
            .text_size(px(SMALL))
            .children(facts)
            .children(state.shortcut.as_ref().map(|s| shortcut_notes(s, colors)))
            .children(
                state
                    .note
                    .clone()
                    .map(|note| div().text_color(colors.warning).child(note)),
            );
        let picture = matches!(state.body, PreviewBody::Image(_));
        let wide = matches!(state.body, PreviewBody::Table(_));
        let content = div()
            .relative()
            .min_h_0()
            .child(body)
            .when(wide, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(12.))
                        .child(Scrollbar::horizontal(&state.scroll)),
                )
            })
            .when(scrollbar, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .w(px(12.))
                        .child(Scrollbar::vertical(&state.scroll)),
                )
            });
        let header = header.child(close);
        if picture {
            // 圖片放最上面，名稱與資料在下面。
            let tall = ((width - 32.) * 0.72).round();
            // 視窗矮的時候先縮圖片，資料才不會蓋到下面的下載面板。
            panel
                .child(
                    content
                        .min_h(px(48.))
                        .h(px(tall + 16.))
                        .px(px(16.))
                        .pt(px(16.)),
                )
                .child(header)
                .child(facts)
        } else {
            panel
                .child(header)
                .child(facts.border_b_1().border_color(colors.border))
                .children(tools)
                .child(content.flex_1())
        }
    }
}
