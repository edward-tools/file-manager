//! 下方的下載清單。

use fm_core::download::{Command, Item, ItemState};
use fm_core::format::size_text;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::panels::{Fold, Panel};
use super::{icon, line, progress_bar, text_button};
use crate::main_view::Main;
use crate::main_view::download_url::clock_text;
use crate::main_view::downloads_more::resumable;
use crate::theme::{self, Palette, SMALL};

const BAR: f32 = 120.;
/// 視窗比這個窄，清單一列分成比較多行。
const NARROW: f32 = 760.;
/// 窄視窗時檔名最少的寬度：大約 8 個字。
const NAME_MIN: f32 = 110.;
const STATE_MIN: f32 = 80.;

/// 這個下載接不起來：再開始就是整份重來。
fn starts_over(item: &Item) -> bool {
    item.single && item.done > 0
}

fn state_text(item: &Item) -> String {
    match &item.state {
        ItemState::Queued => match item.extra.when {
            Some(when) => match (when.start, when.window) {
                (Some(start), _) => {
                    fm_core::t!(app_downloads_more::starts_at(clock_text(start)))
                }
                (None, Some((from, to))) => fm_core::t!(app_downloads_more::waits_for(
                    clock_text(from),
                    clock_text(to)
                )),
                (None, None) => fm_core::t!(app_downloads::queued).into(),
            },
            None => fm_core::t!(app_downloads::queued).into(),
        },
        ItemState::Running => fm_core::t!(app_downloads::running).into(),
        ItemState::Waiting {
            seconds,
            offline: false,
            ..
        } => fm_core::t!(app_downloads::slow_down(&seconds)),
        ItemState::Waiting { attempt, .. } => {
            let next = if item.single {
                fm_core::t!(app_downloads::restart_over)
            } else {
                fm_core::t!(app_downloads::resume_by_itself)
            };
            fm_core::t!(app_downloads::offline_retry(&attempt, &next))
        }
        ItemState::Paused if item.extra.missing_login => {
            fm_core::t!(app_downloads_more::needs_sign_in).into()
        }
        ItemState::Paused => fm_core::t!(app_downloads::paused).into(),
        ItemState::Unsure => fm_core::t!(app_downloads_more::unsure).into(),
        ItemState::Checking => fm_core::t!(app_downloads::checking).into(),
        ItemState::Done => fm_core::t!(app_downloads::done).into(),
        ItemState::Changed => fm_core::t!(app_downloads::changed).into(),
        ItemState::WebPage => web_page_help(item).0.into(),
        ItemState::Failed { message } => fm_core::t!(app_downloads::failed(&message)),
        ItemState::Unknown(_) => fm_core::stale().into(),
    }
}

/// 拿到網頁那一列的短句，與滑鼠停上去看到的完整說明。
/// 還沒下載任何東西時沒有「繼續」鈕（那一顆是「照樣存」）。
pub fn web_page_help(item: &Item) -> (&'static str, &'static str) {
    if item.done > 0 {
        (
            fm_core::t!(app_downloads::web_after_short),
            fm_core::t!(app_downloads::web_after_full),
        )
    } else {
        (
            fm_core::t!(app_downloads::web_first_short),
            fm_core::t!(app_downloads::web_first_full),
        )
    }
}

/// 剩多久；不知道總大小或沒在動就沒有。
fn remaining(item: &Item) -> Option<String> {
    let left = item.total?.checked_sub(item.done)?;
    let seconds = left.checked_div(item.bytes_per_second)?;
    Some(match seconds {
        0..60 => fm_core::t!(app_downloads::left_secs(seconds.max(1))),
        60..3600 => fm_core::t!(app_downloads::left_mins(seconds / 60, seconds % 60)),
        _ => fm_core::t!(app_downloads::left_hours(
            seconds / 3600,
            seconds % 3600 / 60
        )),
    })
}

fn details(item: &Item) -> String {
    let done = size_text(item.done);
    let mut parts = vec![match item.total {
        Some(total) if item.state != ItemState::Done => {
            fm_core::t!(app_downloads::done_of_total(&done, size_text(total)))
        }
        _ => done,
    }];
    if item.state == ItemState::Running {
        parts.push(fm_core::t!(app_downloads::per_second(size_text(
            item.bytes_per_second
        ))));
        parts.extend(remaining(item));
        parts.push(fm_core::t!(app_downloads::connections(item.connections)));
    }
    parts.push(item.host.clone());
    parts.join(fm_core::t!(app_downloads::part_gap))
}

/// 這個狀況下能按的鈕。
fn actions(item: &Item) -> Vec<(&'static str, &'static str, Command)> {
    let id = item.id.clone();
    let cancel = (
        "cancel",
        fm_core::t!(app_downloads::cancel),
        Command::Cancel { id: id.clone() },
    );
    let remove = (
        "remove",
        fm_core::t!(app_downloads::remove),
        Command::Remove { id: id.clone() },
    );
    let sign_in = (
        "signin",
        fm_core::t!(app_downloads_more::sign_in),
        Command::SignIn {
            id: id.clone(),
            secrets: Default::default(),
        },
    );
    match item.state {
        ItemState::Paused | ItemState::Changed | ItemState::Unsure | ItemState::WebPage
            if item.extra.missing_login =>
        {
            vec![sign_in, cancel]
        }
        ItemState::Failed { .. } if item.extra.missing_login && item.retryable => {
            vec![sign_in, remove]
        }
        ItemState::Unsure => vec![
            (
                "accept",
                fm_core::t!(app_downloads_more::accept),
                Command::Accept { id: id.clone() },
            ),
            (
                "restart",
                fm_core::t!(app_downloads::restart),
                Command::Restart { id },
            ),
            cancel,
        ],
        ItemState::Queued | ItemState::Running | ItemState::Waiting { .. } => {
            vec![
                (
                    "pause",
                    fm_core::t!(app_downloads::pause),
                    Command::Pause { id },
                ),
                cancel,
            ]
        }
        ItemState::Checking => vec![cancel],
        ItemState::Paused => vec![
            (
                "resume",
                fm_core::t!(app_downloads::resume),
                Command::Resume { id },
            ),
            cancel,
        ],
        ItemState::Changed => vec![
            (
                "restart",
                fm_core::t!(app_downloads::restart),
                Command::Restart { id },
            ),
            cancel,
        ],
        // 下載到一半的不能拿網頁接上去，只能再要一次原本的檔案。
        ItemState::WebPage => {
            let label = if item.done > 0 {
                fm_core::t!(app_downloads::resume)
            } else {
                fm_core::t!(app_downloads::save_anyway)
            };
            vec![("resume", label, Command::Resume { id }), cancel]
        }
        ItemState::Failed { .. } if !item.retryable => vec![remove],
        ItemState::Failed { .. } => vec![
            (
                "resume",
                fm_core::t!(app_downloads::resume),
                Command::Resume { id: id.clone() },
            ),
            (
                "restart",
                fm_core::t!(app_downloads::restart),
                Command::Restart { id },
            ),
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
            fm_core::t!(app_downloads::restart_from_scratch_body).into(),
            fm_core::t!(app_downloads::start_over),
            fm_core::t!(app_downloads::not_now),
        ),
        Command::Remove { .. } => (
            fm_core::t!(app_downloads::remove_partial(size_text(item.done))),
            fm_core::t!(app_downloads::delete_remove),
            fm_core::t!(app_downloads::keep_in_list),
        ),
        Command::Restart { .. } => (
            fm_core::t!(app_downloads::restart_partial(size_text(item.done))),
            fm_core::t!(app_downloads::delete_restart),
            fm_core::t!(app_downloads::not_now),
        ),
        Command::Pause { .. } => (
            fm_core::t!(app_downloads::pause_body).into(),
            fm_core::t!(app_downloads::pause_anyway),
            fm_core::t!(app_downloads::keep_downloading),
        ),
        _ => (
            fm_core::t!(app_downloads::cancel_partial(size_text(item.done))),
            fm_core::t!(app_downloads::delete_cancel),
            fm_core::t!(app_downloads::keep_download),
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
        fold: Fold,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hint = self.download_hint(colors, cx);
        if !self.loads.open || (self.loads.items.is_empty() && self.loads.trouble.is_none()) {
            return hint.map(IntoElement::into_any_element);
        }
        if fold.closed(Panel::Downloads) {
            let line = self.panel_line(Panel::Downloads, colors, cx);
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .children(hint)
                    .child(line)
                    .into_any_element(),
            );
        }
        let any = |wanted: fn(&Item) -> bool| self.loads.items.iter().any(wanted);
        let busy = any(|i| {
            matches!(
                i.state,
                ItemState::Queued | ItemState::Running | ItemState::Waiting { .. }
            )
        });
        let header = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(6.))
            .child(icon(IconName::Download, 14., colors.accent))
            .child(div().flex_1().child(fm_core::t!(app_downloads::title)))
            .when(busy, |this| {
                this.child(
                    text_button(
                        "dl-pause-all",
                        fm_core::t!(app_downloads_more::pause_all),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.pause_all(w, cx)))
                    .test_support(),
                )
            })
            .when(any(resumable), |this| {
                this.child(
                    text_button(
                        "dl-resume-all",
                        fm_core::t!(app_downloads_more::resume_all),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.resume_all(cx)))
                    .test_support(),
                )
            })
            .when(any(|i| i.state == ItemState::Done), |this| {
                this.child(
                    text_button(
                        "dl-clear-done",
                        fm_core::t!(app_downloads_more::clear_done),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, _, cx| m.clear_done(cx)))
                    .test_support(),
                )
            })
            .child(
                text_button(
                    "dl-panel-settings",
                    fm_core::t!(app_downloads_more::settings_short),
                    false,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.download_settings(w, cx)))
                .test_support(),
            )
            .child(
                text_button(
                    "dl-new",
                    fm_core::t!(app_downloads::new_download),
                    false,
                    colors,
                )
                .on_click(cx.listener(|m, _, w, cx| m.new_download(w, cx)))
                .test_support(),
            )
            .child(
                text_button("dl-hide", fm_core::t!(app_downloads::hide), false, colors)
                    .on_click(cx.listener(|m, _, _, cx| {
                        m.loads.open = false;
                        cx.notify();
                    }))
                    .test_support(),
            );
        let narrow = f32::from(window.viewport_size().width) < NARROW;
        // 小視窗只佔一部分，清單還看得到。
        let mut height = (f32::from(window.viewport_size().height) * 0.3).clamp(96., 210.);
        if let Some(room) = fold.cap(Panel::Downloads) {
            height = height.min((room - 40.).max(56.));
        }
        // 只畫看得到的那幾列：筆數變了就補上或拿掉，列高每格重量（只量畫得到的）。
        let state = self.loads.list.clone();
        let (known, count) = (state.item_count(), self.loads.items.len());
        if known < count {
            state.splice(known..known, count - known);
        } else if known > count {
            state.splice(count..known, 0);
        }
        state.remeasure_items(0..count);
        let rows = list(
            state,
            cx.processor(move |main, index: usize, _, cx| {
                let row = main
                    .loads
                    .items
                    .get(index)
                    .map(|item| main.download_row(index, item, narrow, colors, cx));
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .children(row)
                    .into_any_element()
            }),
        )
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .min_h_0()
        .max_h(px(height));
        let list = div()
            .id("dl-list")
            .min_h_0()
            // 外層也要限高：版面估內容高度時不看清單自己的上限。
            .max_h(px(height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(rows)
            .test_support();
        Some(
            div()
                .id("downloads")
                // 矮視窗放不下時由下載清單先縮。
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .border_t_1()
                .border_color(colors.border)
                .pb(px(4.))
                .text_size(px(SMALL))
                .children(hint)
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
        narrow: bool,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // 窄視窗：檔名至少留約 8 個字，放不下的標籤與鈕換行。
        let name_width = |name: Div| match narrow {
            true => name.min_w(px(NAME_MIN)).max_w(px(200.)),
            false => name.max_w(px(360.)),
        };
        let mut top = div()
            .flex()
            .when(narrow, |this| this.flex_wrap())
            .items_center()
            .gap(px(8.))
            .child(name_width(line(item.name.clone())))
            .when(item.plain, |this| {
                this.child(tag(fm_core::t!(app_downloads::not_encrypted), colors))
            })
            .when(item.single && item.state != ItemState::Done, |this| {
                this.child(tag(fm_core::t!(app_downloads::no_resume), colors))
            })
            .when(item.extra.login, |this| {
                this.child(tag(fm_core::t!(app_downloads_more::login_tag), colors))
            })
            .child(
                line(state_text(item))
                    .id(("dl-state", index))
                    .when(item.state == ItemState::WebPage, |this| {
                        let help = web_page_help(item).1;
                        this.tooltip(move |window, cx| Tooltip::new(help).build(window, cx))
                    })
                    .flex_1()
                    // 窄視窗：剩下的位置只夠一兩個字就整段換到下一行。
                    .when(narrow, |this| this.min_w(px(STATE_MIN)))
                    .when(
                        matches!(
                            item.state,
                            ItemState::Failed { .. }
                                | ItemState::Changed
                                | ItemState::WebPage
                                | ItemState::Unsure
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
                text_button(
                    ("dl-show", index),
                    fm_core::t!(app_downloads::show_in_folder),
                    false,
                    colors,
                )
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
                    .on_click(cx.listener(move |m, _, w, cx| {
                        m.press_download(command.clone(), w, cx);
                    }))
                    .test_support(),
            );
        }
        // 寬視窗跟其他鈕同一排，列不會變高；窄視窗放下面。
        let extras = asking.is_none();
        if extras && !narrow {
            top = self.row_extras(top, index, item, colors, cx);
        }
        let fraction = item
            .total
            .filter(|&t| t > 0)
            .map(|total| (item.done.min(total) as f64 / total as f64) as f32);
        let bar = progress_bar(BAR, fraction, colors);
        let mut bottom = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(colors.muted)
            .child(bar)
            .child(line(details(item)).flex_1());
        if extras && narrow {
            bottom = self.row_extras(bottom.flex_wrap(), index, item, colors, cx);
        }
        let queued = item.state == ItemState::Queued;
        let (dragged, onto) = (item.id.clone(), item.id.clone());
        let name = SharedString::from(item.name.clone());
        div()
            .id(("dl-row", index))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .mx(px(theme::ROW_INSET))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(theme::ITEM_RADIUS))
            .hover(|s| s.bg(colors.hover))
            // 排隊中的拖到另一列調順序。
            .when(queued, |this| {
                this.on_drag(Dragged(dragged), move |_, _, _, cx| {
                    cx.new(|_| Ghost(name.clone(), colors))
                })
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(colors.hover))
            .on_drop(cx.listener(move |m, dragged: &Dragged, _, cx| {
                m.drop_download(&dragged.0, &onto, cx);
            }))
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

    /// 那一列下面的小鈕：換網址、SHA-256、現在開始、排隊順序。
    fn row_extras(
        &self,
        mut row: Div,
        index: usize,
        item: &Item,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = |kind: &str| SharedString::from(format!("dl-{kind}-{index}"));
        let new_url = match item.state {
            ItemState::Paused | ItemState::Changed | ItemState::Unsure => true,
            ItemState::Failed { .. } => item.retryable,
            ItemState::WebPage => item.done > 0,
            _ => false,
        };
        if new_url {
            let command = Command::Retarget {
                id: item.id.clone(),
                url: String::new(),
            };
            row = row.child(
                text_button(
                    id("newurl"),
                    fm_core::t!(app_downloads_more::new_url),
                    false,
                    colors,
                )
                .on_click(cx.listener(move |m, _, w, cx| m.press_download(command.clone(), w, cx)))
                .test_support(),
            );
        }
        if item.state == ItemState::Done
            && self.shell.is_some()
            && let Some(file) = item.file.clone()
        {
            row = row.child(
                text_button(id("sha"), "SHA-256", false, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.show_hash(file.clone(), w, cx)))
                    .test_support(),
            );
        }
        if item.state != ItemState::Queued {
            return row;
        }
        if item.extra.when.is_some() {
            let command = Command::Resume {
                id: item.id.clone(),
            };
            row = row.child(
                text_button(
                    id("now"),
                    fm_core::t!(app_downloads_more::start_now),
                    false,
                    colors,
                )
                .on_click(cx.listener(move |m, _, _, cx| m.download_command(command.clone(), cx)))
                .test_support(),
            );
        }
        let queued = |i: &&Item| i.state == ItemState::Queued;
        if self.loads.items.iter().filter(queued).count() < 2 {
            return row;
        }
        for (kind, label, up) in [
            ("up", fm_core::t!(app_downloads_more::move_up), true),
            ("down", fm_core::t!(app_downloads_more::move_down), false),
        ] {
            let item = item.id.clone();
            row = row.child(
                text_button(id(kind), label, false, colors)
                    .on_click(cx.listener(move |m, _, _, cx| m.step_download(&item, up, cx)))
                    .test_support(),
            );
        }
        row
    }
}

/// 拖著的那一列。
struct Dragged(String);

/// 拖曳時跟著游標的名稱。
struct Ghost(SharedString, Palette);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(theme::ITEM_RADIUS))
            .border_1()
            .border_color(self.1.border)
            .bg(self.1.menu)
            .text_size(px(SMALL))
            .child(self.0.clone())
    }
}
