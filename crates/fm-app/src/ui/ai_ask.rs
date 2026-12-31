//! AI 提議與要求下載的確認視窗。

use fm_core::t;

use super::dialogs::note;
use super::overlay::{button, buttons, card, disabled};
use super::*;
use crate::main_view::ai_propose::{AiAsk, AskRow, What, url_file_name};
use crate::main_view::download_url::host;
use gpui_kit::component::tooltip::Tooltip;

/// 解壓縮的清單最多列幾個。
const LISTED: usize = 200;
/// 檔名與網址超過這個寬度就省略中間（副檔名看得到）。
const NAME_WIDTH: f32 = 420.;

fn text(content: impl Into<SharedString>) -> Div {
    div().child(content.into())
}

pub(super) fn short(value: &str) -> String {
    fit_middle(&fm_core::format::visible(value), NAME_WIDTH)
}

/// `shown` 是省略過的字；滑過去看得到全部。
pub(super) fn hover(id: impl Into<ElementId>, shown: String, full: &str) -> Stateful<Div> {
    let full = SharedString::from(fm_core::format::visible(full));
    div()
        .id(id)
        .child(shown)
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
}

/// 標題下面那一句。`startup`：會寫進「啟動」資料夾。
fn by_ai(what: &What, startup: bool) -> &'static str {
    match what {
        What::Startup { .. } => t!(app_ai::startup_by_ai),
        // 復原、下載網址沒有勾選框。
        What::Undo { .. } if !startup => t!(app_ai::ask_undo_by_ai),
        What::Download { .. } if !startup => t!(app_ai::ask_fetch_by_ai),
        _ if !startup => t!(app_ai::ask_by_ai),
        // 按鈕改叫「允許這一次」，說明跟著改。
        What::Download { .. } | What::Undo { .. } => t!(app_ai::startup_by_ai),
        _ => t!(app_ai::startup_by_ai_rows),
    }
}

impl Main {
    pub(super) fn ai_ask_card(&self, ask: &AiAsk, colors: Palette, cx: &mut Context<Self>) -> Div {
        let shown = |p: &std::path::Path| fm_core::format::visible(&p.to_string_lossy());
        let count = ask.rows.len();
        let title = match &ask.what {
            What::Rename => t!(app_ai::ask_rename_title(count)),
            What::Move { .. } => t!(app_ai::ask_move_title(count)),
            What::Trash => t!(app_ai::ask_trash_title(count)),
            What::Download { .. } => t!(app_ai::ask_fetch_title).to_owned(),
            What::Undo { label, .. } => t!(app_ai::ask_undo_title(label)),
            What::Startup { .. } => t!(app_ai::startup_title).to_owned(),
        };
        let places = ask.startup();
        let by_ai = by_ai(&ask.what, !places.is_empty());
        let mut body = card(title, colors).w(px(640.)).child(note(by_ai, colors));
        if !places.is_empty() {
            let warning = match places.iter().any(|p| p.all_users) {
                true => t!(app_ai::startup_warning_all),
                false => t!(app_ai::startup_warning),
            };
            body = body.child(
                div()
                    .id("ai-ask-startup")
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.danger)
                    .child(warning)
                    .test_support(),
            );
        }
        let ok = match places.is_empty() {
            true => t!(app_ai::ask_ok),
            false => t!(app_ai::startup_ok),
        };
        match &ask.what {
            What::Startup { .. } => {
                let mut left = LISTED;
                let mut lines: Vec<AnyElement> = Vec::new();
                let mut hidden = 0;
                for place in &places {
                    let folder = t!(app_ai::ask_save_to(&shown(&place.folder)));
                    lines.push(text(folder).flex_shrink_0().into_any_element());
                    for name in place.names.iter().take(left) {
                        let line = format!("• {}", short(name));
                        let id = ("ai-ask-name", lines.len());
                        lines.push(hover(id, line, name).flex_shrink_0().into_any_element());
                    }
                    hidden += place.names.len().saturating_sub(left);
                    left = left.saturating_sub(place.names.len());
                }
                if hidden > 0 {
                    let more = text(t!(app_ai::ask_more(hidden))).flex_shrink_0();
                    lines.push(more.into_any_element());
                }
                body = body.child(
                    div()
                        .id("ai-ask-list")
                        .min_h_0()
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(lines)
                        .test_support(),
                );
            }
            What::Download { url, into } => {
                // 放進「啟動」資料夾的是實際要寫的那個名字（撞名時已經編號）。
                let listed = places.first().and_then(|place| place.names.first());
                let file = listed.map_or_else(|| url_file_name(url), String::as_str);
                let file_line = match file {
                    "" => t!(app_ai::ask_file(t!(app_ai::ask_file_unknown))),
                    // 放進「啟動」資料夾的固定用這個名字。
                    name if !places.is_empty() => t!(app_ai::ask_file_exact(&short(name))),
                    name => t!(app_ai::ask_file(&short(name))),
                };
                let lines = [
                    hover("ai-ask-url", t!(app_ai::ask_url(&short(url))), url).into_any_element(),
                    text(t!(app_ai::ask_host(&short(host(url))))).into_any_element(),
                    hover("ai-ask-file", file_line, file).into_any_element(),
                    text(t!(app_ai::ask_size_unknown).to_owned()).into_any_element(),
                    text(t!(app_ai::ask_save_to(&shown(into)))).into_any_element(),
                ];
                body = body.child(
                    div()
                        .id("ai-ask-list")
                        .min_h_0()
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(lines.map(|l| div().flex_shrink_0().child(l)))
                        .test_support(),
                );
            }
            What::Undo { .. } => {
                let lines: Vec<AnyElement> = ask
                    .rows
                    .iter()
                    .take(LISTED)
                    .enumerate()
                    .map(|(at, row)| {
                        let full = row.from.to_string_lossy();
                        hover(("ai-ask-undo", at), short(&full), &full)
                            .flex_shrink_0()
                            .into_any_element()
                    })
                    .collect();
                body = body.child(
                    div()
                        .id("ai-ask-list")
                        .min_h_0()
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(lines)
                        .test_support(),
                );
                if count > LISTED {
                    body = body.child(text(t!(app_ai::ask_more(count - LISTED))).flex_shrink_0());
                }
            }
            what => {
                if let What::Move { into, .. } = what {
                    body = body.child(text(t!(app_ai::ask_move_to(&shown(into)))).flex_shrink_0());
                }
                let chosen = ask.rows.iter().filter(|r| r.checked).count();
                body = body
                    .child(
                        div()
                            .id("ai-ask-list")
                            .min_h_0()
                            .max_h(px(300.))
                            .overflow_y_scroll()
                            .track_scroll(&ask.scroll)
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(
                                ask.rows
                                    .iter()
                                    .enumerate()
                                    .map(|(at, row)| ask_row(at, row, what, colors, cx)),
                            )
                            .test_support(),
                    )
                    .child(note(t!(app_ai::ask_count(chosen, count)), colors));
            }
        }
        // 一項都沒勾就沒有事可以確定。
        let ready = ask.rows.is_empty() || ask.rows.iter().any(|r| r.checked);
        let ok = button("ai-ask-ok", ok, false, colors);
        let ok = if ready {
            ok.on_click(cx.listener(|m, _, w, cx| m.answer_ai_ask(true, w, cx)))
        } else {
            disabled(ok, colors)
        };
        body.child(
            buttons()
                .child(
                    button("dialog-cancel", t!(app_remote::cancel), true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                )
                .child(ok.test_support()),
        )
    }
}

fn ask_row(
    at: usize,
    row: &AskRow,
    what: &What,
    colors: Palette,
    cx: &mut Context<Main>,
) -> AnyElement {
    let symbol = if row.checked {
        IconName::SquareCheck
    } else {
        IconName::Square
    };
    let tint = if row.checked {
        colors.accent
    } else {
        colors.muted
    };
    let name =
        |p: Option<&std::ffi::OsStr>| p.map(|n| short(&n.to_string_lossy())).unwrap_or_default();
    let folder = row
        .from
        .parent()
        .map(|p| short(&p.to_string_lossy()))
        .unwrap_or_default();
    let mut full = row.from.to_string_lossy().into_owned();
    if let (What::Rename, Some(new)) = (what, &row.name) {
        full = format!("{full} → {}", new.to_string_lossy());
    }
    let full = SharedString::from(fm_core::format::visible(&full));
    let warn = row.blocked || row.replaces.is_some();
    div()
        .id(("ai-ask-row", at))
        .flex()
        .flex_shrink_0()
        .items_start()
        .gap(px(6.))
        .when(row.blocked, |this| this.opacity(0.6))
        .on_click(cx.listener(move |m, _, _, cx| m.toggle_ai_row(at, cx)))
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .child(icon(symbol, 15., tint))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(line(name(row.from.file_name())))
                .when(matches!(what, What::Rename), |this| {
                    this.child(line(format!("→ {}", name(row.name.as_deref()))))
                })
                .child(line(folder).text_size(px(SMALL)).text_color(colors.muted))
                .when_some(row.note.clone(), |this, note| {
                    this.child(
                        div()
                            .text_size(px(SMALL))
                            .text_color(if warn { colors.danger } else { colors.muted })
                            .child(note),
                    )
                }),
        )
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 沒有勾選框的視窗不提「沒勾的」。
    #[::core::prelude::v1::test]
    fn only_windows_with_ticks_mention_them() {
        let download = What::Download {
            url: String::new(),
            into: r"D:\x".into(),
        };
        let undo = What::Undo {
            id: 1,
            label: String::new(),
        };
        for what in [download, undo] {
            for startup in [false, true] {
                assert!(!by_ai(&what, startup).contains("沒勾"));
            }
        }
        assert!(by_ai(&What::Rename, false).contains("沒勾"));
    }
}
