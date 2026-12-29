//! 下方的下載清單。

use fm_core::STALE;
use fm_core::download::{Command, Item, ItemState};
use fm_core::format::size_text;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{icon, line, progress_bar, text_button};
use crate::main_view::Main;
use crate::theme::{self, Palette, SMALL};

const BAR: f32 = 120.;

fn state_text(item: &Item) -> String {
    match &item.state {
        ItemState::Queued => "排隊中".into(),
        ItemState::Running => "下載中".into(),
        ItemState::Waiting { seconds } => format!("網站要求慢一點，{seconds} 秒後再試"),
        ItemState::Paused => "已暫停".into(),
        ItemState::Checking => "核對中".into(),
        ItemState::Done => "完成".into(),
        ItemState::Changed => "網站上的檔案換過了，要重新下載嗎？".into(),
        ItemState::Failed { message } if message == STALE => message.clone(),
        ItemState::Failed { message } => format!("失敗：{message}"),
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
        // 認不得的那一列：這個視窗不知道它在做什麼，不給按鈕。
        ItemState::Failed { ref message } if message == STALE => Vec::new(),
        ItemState::Failed { .. } if !item.retryable => vec![remove],
        ItemState::Failed { .. } => vec![
            ("resume", "繼續", Command::Resume { id: id.clone() }),
            ("restart", "重新下載", Command::Restart { id }),
            remove,
        ],
        ItemState::Done => vec![remove],
    }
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
            .child(
                line(state_text(item))
                    .flex_1()
                    .when(
                        matches!(item.state, ItemState::Failed { .. } | ItemState::Changed),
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
        for (kind, label, command) in actions(item) {
            let id = SharedString::from(format!("dl-{kind}-{index}"));
            top = top.child(
                text_button(id, label, false, colors)
                    .on_click(
                        cx.listener(move |m, _, _, cx| m.download_command(command.clone(), cx)),
                    )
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
            .when_some(item.note.clone(), |this, note| {
                this.child(div().text_color(colors.warning).child(note))
            })
    }
}
