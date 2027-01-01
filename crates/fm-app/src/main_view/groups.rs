//! 分組清單：版面、捲動、組的收合與選取，以及每個資料夾記住的顯示方式。

use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveTime, TimeZone};
use fm_core::group::{DateCuts, GroupBy};
use fm_core::layout::{Layout, Metrics};
use fm_core::pane::{Pane, ViewMode};
use gpui_kit::*;

use super::{Main, PaneUi};
use crate::theme;

/// 縮圖檢視的組標題高度。
const GRID_HEADER: f32 = 34.;

/// 這一欄現在的版面（框選、分組的畫面與鍵盤移動共用）。
pub(crate) fn layout_for(pane: &Pane, ui: &PaneUi) -> Layout {
    let listing = &pane.listing;
    let grouped = !listing.groups().is_empty();
    let metrics = match pane.view {
        ViewMode::Details | ViewMode::Compact => Metrics {
            sideways: false,
            line: theme::row_height(pane.view),
            cell: f32::from(ui.size.width),
            per_line: 1,
            pad: 0.,
            header: theme::row_height(pane.view),
            inset: [theme::ROW_INSET, 1., crate::ui::SCROLLBAR, 1.],
        },
        ViewMode::Thumbnails => {
            let thumb = pane.thumb.pixels();
            Metrics {
                sideways: false,
                line: crate::ui::cell_height(thumb),
                cell: crate::ui::cell_width(thumb),
                per_line: ui.per_row,
                pad: crate::ui::GRID_PAD,
                header: GRID_HEADER,
                inset: [0., 0., 0., 4.],
            }
        }
        ViewMode::List => Metrics {
            sideways: true,
            line: ui.column,
            cell: theme::row_height(ViewMode::List),
            per_line: ui.per_row,
            // 分組時標題佔欄上面那一格。
            pad: match grouped {
                true => theme::row_height(ViewMode::List),
                false => 0.,
            },
            header: 0.,
            inset: [theme::ROW_INSET, 1., 0., 1.],
        },
    };
    match grouped {
        true => Layout::grouped(metrics, listing.groups().iter().map(|g| g.len)),
        false => Layout::flat(metrics, listing.len()),
    }
}

/// 捲動方向上捲了多少。
pub(crate) fn offset(ui: &PaneUi, sideways: bool) -> f32 {
    let offset = ui.scroll.0.borrow().base_handle.offset();
    -f32::from(if sideways { offset.x } else { offset.y })
}

pub(crate) fn set_offset(ui: &PaneUi, sideways: bool, at: f32) {
    let handle = ui.scroll.0.borrow().base_handle.clone();
    let mut offset = handle.offset();
    let value = px(-at.max(0.));
    if sideways {
        offset.x = value;
    } else {
        offset.y = value;
    }
    handle.set_offset(offset);
}

/// 清單區在捲動方向上有多長。
fn shown(ui: &PaneUi, sideways: bool) -> f32 {
    f32::from(if sideways {
        ui.size.width
    } else {
        ui.size.height
    })
}

/// 分組時捲到第 `row` 列看得見；每組第一行連標題一起露出來。
pub(crate) fn reveal(pane: &Pane, ui: &PaneUi, row: usize, strategy: ScrollStrategy) {
    let layout = layout_for(pane, ui);
    let Some((mut start, end)) = layout.span(row) else {
        return;
    };
    let sideways = layout.metrics.sideways;
    if layout.position(row).is_some_and(|(_, line, _)| line == 0) {
        start -= layout.metrics.header;
    }
    let (shown, now) = (shown(ui, sideways), offset(ui, sideways));
    let next = match strategy {
        ScrollStrategy::Nearest if start >= now && end <= now + shown => return,
        ScrollStrategy::Nearest if start > now => end - shown,
        ScrollStrategy::Center => start - (shown - (end - start)) / 2.,
        _ => start,
    };
    set_offset(ui, sideways, next);
}

/// 畫面最上面那一列，與它已經捲過去多少。
pub(crate) fn top_row(pane: &Pane, ui: &PaneUi) -> Option<(usize, f32)> {
    let layout = layout_for(pane, ui);
    let sideways = layout.metrics.sideways;
    let at = offset(ui, sideways);
    if at <= 0. {
        return None;
    }
    let lines = layout.visible(at, at + shown(ui, sideways));
    let (section, lines) = lines.into_iter().find(|(_, lines)| !lines.is_empty())?;
    let row = layout.sections[section].first + lines.start * layout.metrics.per_line;
    let start = layout.span(row)?.0;
    Some((row, at - start))
}

/// 本地時間某一天零點。
fn midnight(day: NaiveDate) -> std::time::SystemTime {
    Local
        .from_local_datetime(&day.and_time(NaiveTime::MIN))
        .earliest()
        .map_or(std::time::SystemTime::UNIX_EPOCH, Into::into)
}

/// 這一週的第一天；`first` 是 0（星期一）到 6（星期日）。分組與搜尋篩選共用。
pub(crate) fn week_start(today: NaiveDate, first: u32) -> NaiveDate {
    let into = (today.weekday().num_days_from_monday() + 7 - first) % 7;
    today
        .checked_sub_days(Days::new(into.into()))
        .unwrap_or(today)
}

/// 今天算起的日期分界；一週從哪天開始照 Windows 的地區設定。
pub(crate) fn date_cuts() -> DateCuts {
    let today = Local::now().date_naive();
    let back = |days: u64| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    let week = week_start(today, fm_win::first_day_of_week());
    let month = today.with_day(1).unwrap_or(today);
    DateCuts {
        today: midnight(today),
        yesterday: midnight(back(1)),
        week: midnight(week),
        last_week: midnight(week.checked_sub_days(Days::new(7)).unwrap_or(week)),
        month: midnight(month),
        last_month: midnight(month.checked_sub_months(Months::new(1)).unwrap_or(month)),
        year: midnight(today.with_ordinal(1).unwrap_or(today)),
    }
}

impl Main {
    /// 使用者改了檢視、排序或分組：記到這個資料夾。
    pub(crate) fn remember_view(&mut self) {
        let id = self.active_id();
        if !self.showing_results(id) {
            self.ws.pane_mut().chose(&mut self.settings);
        }
    }

    /// 「所有資料夾都用這個顯示方式」。
    pub(crate) fn use_view_everywhere(&mut self, cx: &mut Context<Self>) {
        self.stop_typing();
        let prefs = self.ws.pane().prefs().for_folders();
        self.settings.use_view_everywhere(prefs);
        // 開著的其他資料夾欄也一起換。
        let open: Vec<u64> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|tab| &tab.panes)
            .map(|pane| pane.id)
            .collect();
        for id in open {
            if self.showing_results(id) {
                continue;
            }
            let Some(pane) = self.ws.pane_by_id_mut(id) else {
                continue;
            };
            if !pane.is_folder() || pane.prefs() == prefs {
                continue;
            }
            pane.listing.set_date_cuts(date_cuts());
            pane.set_prefs(prefs);
            if let Some(ui) = self.panes.get_mut(&id) {
                ui.scroll = UniformListScrollHandle::new();
                ui.per_row = 1;
            }
        }
        self.sync_preview(cx);
        self.save_soon(cx);
        self.say(fm_core::t!(app_list::groups::view_everywhere_done), cx);
    }

    pub fn set_group(&mut self, group: Option<GroupBy>, cx: &mut Context<Self>) {
        let id = self.active_id();
        self.stop_typing();
        let listing = &mut self.ws.pane_mut().listing;
        listing.set_date_cuts(date_cuts());
        listing.set_group(group);
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = UniformListScrollHandle::new();
        }
        self.remember_view();
        self.sync_preview(cx);
        self.save_soon(cx);
        cx.notify();
    }

    /// 收合或展開一組。
    pub fn set_collapsed(&mut self, index: usize, collapsed: bool, cx: &mut Context<Self>) {
        self.stop_typing();
        self.ws.pane_mut().listing.set_collapsed(index, collapsed);
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.stop_typing();
        self.ws.pane_mut().listing.set_all_collapsed(collapsed);
        self.sync_preview(cx);
        cx.notify();
    }

    /// 點組的標題：選整組；連點兩下收合或展開。
    pub(crate) fn press_group(
        &mut self,
        index: usize,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.stop_typing();
        let listing = &mut self.ws.pane_mut().listing;
        if event.click_count == 2 {
            let collapsed = listing
                .groups()
                .get(index)
                .is_some_and(|g| g.is_collapsed());
            return self.set_collapsed(index, !collapsed, cx);
        }
        listing.select_group(index, event.modifiers.control);
        self.sync_preview(cx);
        cx.notify();
    }
}
