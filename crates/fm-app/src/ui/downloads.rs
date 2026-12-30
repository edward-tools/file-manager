//! 下方的下載清單。

use fm_core::STALE;
use fm_core::download::{Command, Item, ItemState};
use fm_core::format::size_text;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{icon, line, progress_bar, text_button};
use crate::main_view::Main;
use crate::theme::{self, Palette, SMALL};

const BAR: f32 = 120.;

/// 這個下載接不起來：再開始就是整份重來。
fn starts_over(item: &Item) -> bool {
    item.single && item.done > 0
}

fn state_text(item: &Item) -> String {
    match &item.state {
        ItemState::Queued => "排隊中".into(),
        ItemState::Running => "下載中".into(),
        ItemState::Waiting {
            seconds,
            offline: false,
            ..
        } => format!("網站要求慢一點，{seconds} 秒後再試"),
        ItemState::Waiting { attempt, .. } => {
            let next = if item.single {
                "重新下載"
            } else {
                "自己接著下載"
            };
            format!("連不上這台伺服器，正在重試（第 {attempt} 次）；連上後會{next}")
        }
        ItemState::Paused => "已暫停".into(),
        ItemState::Checking => "核對中".into(),
        ItemState::Done => "完成".into(),
        ItemState::Changed => "網站上的檔案換過了，要重新下載嗎？".into(),
        ItemState::WebPage => web_page_help(item).0.into(),
        ItemState::Failed { message } => format!("失敗：{message}"),
        ItemState::Unknown(_) => STALE.into(),
    }
}

/// 拿到網頁那一列的短句，與滑鼠停上去看到的完整說明。
/// 還沒下載任何東西時沒有「繼續」鈕（那一顆是「照樣存」）。
pub fn web_page_help(item: &Item) -> (&'static str, &'static str) {
    if item.done > 0 {
        (
            "拿到網頁：Wi-Fi 登入後按「繼續」，網站登入請用瀏覽器",
            "如果是 Wi-Fi 要先登入，登入後按「繼續」。\n\
             如果是這個網站要登入，FM 用不到瀏覽器的登入，請改用瀏覽器下載。",
        )
    } else {
        (
            "伺服器給的是網頁，可能要先登入",
            "如果是 Wi-Fi 要先登入，登入後按「取消」，再新增下載一次。\n\
             如果是這個網站要登入，FM 用不到瀏覽器的登入，請改用瀏覽器下載。\n\
             要把這個網頁存下來，就按「照樣存」。",
        )
    }
}

/// 剩多久；不知道總大小或沒在動就沒有。
fn remaining(item: &Item) -> Option<String> {
    let left = item.total?.checked_sub(item.done)?;
    let seconds = left.checked_div(item.bytes_per_second)?;
    Some(match seconds {
        0..60 => format!("剩 {} 秒", seconds.max(1)),
        60..3600 => format!("剩 {} 分 {} 秒", seconds / 60, seconds % 60),
        _ => format!("剩 {} 小時 {} 分", seconds / 3600, seconds % 3600 / 60),
    })
}

fn details(item: &Item) -> String {
    let done = size_text(item.done);
    let mut parts = vec![match item.total {
        Some(total) if item.state != ItemState::Done => format!("{done}／{}", size_text(total)),
        _ => done,
    }];
    if item.state == ItemState::Running {
        parts.push(format!("{}/秒", size_text(item.bytes_per_second)));
        parts.extend(remaining(item));
        parts.push(format!("{} 條連線", item.connections));
    }
    parts.push(item.host.clone());
    parts.join("　")
}

/// 這個狀況下能按的鈕。
fn actions(item: &Item) -> Vec<(&'static str, &'static str, Command)> {
    let id = item.id.clone();
    let cancel = ("cancel", "取消", Command::Cancel { id: id.clone() });
    let remove = ("remove", "從清單移除", Command::Remove { id: id.clone() });
    match item.state {
        ItemState::Queued | ItemState::Running | ItemState::Waiting { .. } => {
            vec![("pause", "暫停", Command::Pause { id }), cancel]
        }
        ItemState::Checking => vec![cancel],
        ItemState::Paused => vec![("resume", "繼續", Command::Resume { id }), cancel],
        ItemState::Changed => vec![("restart", "重新下載", Command::Restart { id }), cancel],
        // 下載到一半的不能拿網頁接上去，只能再要一次原本的檔案。
        ItemState::WebPage => {
            let label = if item.done > 0 { "繼續" } else { "照樣存" };
            vec![("resume", label, Command::Resume { id }), cancel]
        }
        ItemState::Failed { .. } if !item.retryable => vec![remove],
        ItemState::Failed { .. } => vec![
            ("resume", "繼續", Command::Resume { id: id.clone() }),
            ("restart", "重新下載", Command::Restart { id }),
            remove,
        ],
        ItemState::Done => vec![remove],
        ItemState::Unknown(_) => Vec::new(),
    }
}

/// 那一列現在有哪些鈕（給測試看文字）。
pub fn download_buttons(item: &Item) -> Vec<&'static str> {
    actions(item).iter().map(|(_, label, _)| *label).collect()
}

/// 這一列正在問的事：問句、「是」與「否」的鈕。狀況變了、那個鈕不在了就不問。
fn question(asking: &Command, item: &Item) -> Option<(String, &'static str, &'static str)> {
    if !actions(item)
        .iter()
        .any(|(_, _, command)| command == asking)
    {
        return None;
    }
    Some(match asking {
        Command::Resume { .. } if starts_over(item) => (
            "這個下載不能續傳，繼續會從頭下載。".into(),
            "從頭下載",
            "先不要",
        ),
        Command::Remove { .. } => (
            format!("已經下載了 {}，移除會刪掉這些部分。", size_text(item.done)),
            "刪掉並移除",
            "不移除",
        ),
        Command::Restart { .. } => (
            format!(
                "已經下載了 {}，重新下載會刪掉這些部分。",
                size_text(item.done)
            ),
            "刪掉重新下載",
            "先不要",
        ),
        Command::Pause { .. } => (
            "這個下載不能續傳，暫停後要從頭下載。".into(),
            "仍要暫停",
            "繼續下載",
        ),
        _ => (
            format!("已經下載了 {}，取消會刪掉這些部分。", size_text(item.done)),
            "刪掉並取消",
            "不取消",
        ),
    })
}

fn tag(text: &'static str, colors: Palette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(colors.warning)
        .text_color(colors.warning)
        .child(text)
}

impl Main {
    pub(super) fn download_panel(
        &self,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.loads.open || (self.loads.items.is_empty() && self.loads.trouble.is_none()) {
            return None;
        }
        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(6.))
            .child(icon(IconName::Download, 14., colors.accent))
            .child(div().flex_1().child("下載"))
            .child(
                text_button("dl-new", "新增下載", false, colors)
                    .on_click(cx.listener(|m, _, w, cx| m.new_download(w, cx)))
                    .test_support(),
            )
            .child(
                text_button("dl-hide", "收起", false, colors)
                    .on_click(cx.listener(|m, _, _, cx| {
                        m.loads.open = false;
                        cx.notify();
                    }))
                    .test_support(),
            );
        // 小視窗只佔一部分，清單還看得到。
        let height = (f32::from(window.viewport_size().height) * 0.3).clamp(96., 210.);
        let mut list = div()
            .id("dl-list")
            .max_h(px(height))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (index, item) in self.loads.items.iter().enumerate() {
            list = list.child(self.download_row(index, item, colors, cx));
        }
        Some(
            div()
                .id("downloads")
                .flex_shrink_0()
                .border_t_1()
                .border_color(colors.border)
                .pb(px(4.))
                .text_size(px(SMALL))
                .child(header)
                .when_some(self.loads.trouble.clone(), |this, trouble| {
                    this.child(div().px(px(16.)).text_color(colors.warning).child(trouble))
                })
                .child(list)
                .test_support()
                .into_any_element(),
        )
    }

    fn download_row(
        &self,
        index: usize,
        item: &Item,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut top = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(line(item.name.clone()).max_w(px(360.)))
            .when(item.plain, |this| this.child(tag("未加密", colors)))
            .when(item.single && item.state != ItemState::Done, |this| {
                this.child(tag("不能續傳", colors))
            })
            .child(
                line(state_text(item))
                    .id(("dl-state", index))
                    .when(item.state == ItemState::WebPage, |this| {
                        let help = web_page_help(item).1;
                        this.tooltip(move |window, cx| Tooltip::new(help).build(window, cx))
                    })
                    .flex_1()
                    .when(
                        matches!(
                            item.state,
                            ItemState::Failed { .. }
                                | ItemState::Changed
                                | ItemState::WebPage
                                | ItemState::Unknown(_)
                        ),
                        |this| this.text_color(colors.warning),
                    )
                    .when(item.state == ItemState::Done, |this| {
                        this.text_color(colors.accent)
                    }),
            );
        if item.state == ItemState::Done {
            let (folder, file) = (item.folder.clone(), item.file.clone());
            top = top.child(
                text_button(("dl-show", index), "開啟所在資料夾", false, colors)
                    .on_click(cx.listener(move |m, _, w, cx| {
                        m.show_download(folder.clone(), file.clone(), w, cx);
                    }))
                    .test_support(),
            );
        }
        let asking = self
            .loads
            .asking
            .as_ref()
            .and_then(|asking| question(asking, item));
        // 正在問的時候只留回答的鈕。
        let shown = if asking.is_some() {
            Vec::new()
        } else {
            actions(item)
        };
        for (kind, label, command) in shown {
            let id = SharedString::from(format!("dl-{kind}-{index}"));
            top = top.child(
                text_button(id, label, false, colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.press_download(command.clone(), cx)))
                    .test_support(),
            );
        }
        let fraction = item
            .total
            .filter(|&t| t > 0)
            .map(|total| (item.done.min(total) as f64 / total as f64) as f32);
        let bar = progress_bar(BAR, fraction, colors);
        let bottom = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(colors.muted)
            .child(bar)
            .child(line(details(item)).flex_1());
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .mx(px(theme::ROW_INSET))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(theme::ITEM_RADIUS))
            .hover(|s| s.bg(colors.hover))
            .child(top)
            .child(bottom)
            .when_some(asking, |this, (text, yes, no)| {
                let answer = |kind: &str, label: &'static str, yes: bool| {
                    let id = SharedString::from(format!("dl-{kind}-{index}"));
                    text_button(id, label, false, colors)
                        .on_click(cx.listener(move |m, _, _, cx| m.answer_download(yes, cx)))
                        .test_support()
                };
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_color(colors.warning).child(text))
                        .child(answer("yes", yes, true))
                        .child(answer("no", no, false)),
                )
            })
            .when_some(item.note.clone(), |this, note| {
                this.child(div().text_color(colors.warning).child(note))
            })
    }
}
