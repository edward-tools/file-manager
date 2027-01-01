//! 「本機」頁的詳細檢視：名稱、使用比例、可用／總共、格式、硬碟。

use fm_core::api::{Entry, Location};
use fm_core::drive::{space_text, used_fraction};
use fm_core::listing::SortColumn;
use fm_core::pane::ViewMode;
use gpui_kit::*;

use super::{Look, Main, NAME_MIN};
use crate::theme::Palette;
use crate::ui::{line, sidebar::usage_color};

const USAGE: f32 = 140.;
const SPACE: f32 = 150.;
const FORMAT: f32 = 76.;
const DISK_MIN: f32 = 200.;
const DISK_MAX: f32 = 440.;

/// 各欄多寬；放不下的是 0。窄的時候先收「硬碟」再收「格式」。
#[derive(Clone, Copy, Default)]
pub(super) struct DriveWidths {
    usage: f32,
    space: f32,
    format: f32,
    disk: f32,
}

impl DriveWidths {
    fn of(available: f32) -> Self {
        let fits = |before: f32, width: f32| match available >= NAME_MIN + before + width {
            true => width,
            false => 0.,
        };
        let fixed = USAGE + SPACE + FORMAT;
        let disk = match fits(fixed, DISK_MIN) > 0. {
            true => ((available - fixed) * 0.5)
                .min(available - fixed - NAME_MIN)
                .clamp(DISK_MIN, DISK_MAX),
            false => 0.,
        };
        Self {
            usage: fits(0., USAGE),
            space: fits(USAGE, SPACE),
            format: fits(USAGE + SPACE, FORMAT),
            disk,
        }
    }

    /// 畫得下的欄：（排序用的欄、寬）。
    pub(super) fn columns(self) -> impl Iterator<Item = (SortColumn, f32)> {
        [
            (SortColumn::Usage, self.usage),
            (SortColumn::Space, self.space),
            (SortColumn::Format, self.format),
            (SortColumn::Disk, self.disk),
        ]
        .into_iter()
        .filter(|column| column.1 > 0.)
    }
}

pub(super) fn column_title(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Usage => fm_core::t!(app_list::drive::usage),
        SortColumn::Space => fm_core::t!(app_list::drive::free_total),
        SortColumn::Format => fm_core::t!(app_list::drive::format),
        _ => fm_core::t!(app_list::drive::disk),
    }
}

/// 一格；背景還沒查到、讀不到的空著。
fn cell(entry: &Entry, column: SortColumn, width: f32, colors: Palette) -> Div {
    let facts = entry.drive.as_deref();
    let space = facts.and_then(|f| f.space);
    let text = |text: String| {
        line(text)
            .w(px(width))
            .flex_shrink_0()
            .px(px(8.))
            .text_color(colors.muted)
    };
    match column {
        SortColumn::Usage => {
            let cell = div()
                .w(px(width))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.));
            let Some(used) = space.map(used_fraction) else {
                return cell;
            };
            cell.child(
                div()
                    .flex_1()
                    .h(px(6.))
                    .rounded(px(3.))
                    .bg(colors.border)
                    .child(
                        div()
                            .h_full()
                            .w(relative(used))
                            .rounded(px(3.))
                            .bg(usage_color(used, colors)),
                    ),
            )
            .child(
                div()
                    .w(px(36.))
                    .flex_shrink_0()
                    .text_right()
                    .text_color(colors.muted)
                    .child(format!("{:.0}%", used * 100.)),
            )
        }
        SortColumn::Space => text(space.map(space_text).unwrap_or_default()),
        SortColumn::Format => text(
            facts
                .and_then(|f| f.format())
                .unwrap_or_default()
                .to_owned(),
        ),
        _ => text(
            facts
                .and_then(|f| f.disk_text(&entry.type_name))
                .unwrap_or_default(),
        ),
    }
}

impl Main {
    /// 這一欄是不是要畫「本機」的磁碟欄位。
    pub(super) fn drive_widths(&self, pane: u64, available: f32) -> Option<DriveWidths> {
        let state = self.ws.pane_by_id(pane)?;
        let drives = state.location == Location::ThisPc
            && state.view == ViewMode::Details
            && !self.showing_results(pane);
        drives.then(|| DriveWidths::of(available))
    }

    pub(super) fn drive_cells(
        &self,
        look: Look,
        entry: &Entry,
        widths: DriveWidths,
    ) -> impl Iterator<Item = Div> {
        widths
            .columns()
            .map(move |(column, width)| cell(entry, column, width, look.colors))
    }
}

#[cfg(test)]
mod tests {
    use fm_core::listing::SortColumn;

    use super::DriveWidths;

    #[test]
    fn a_narrow_list_drops_the_disk_first_then_the_format() {
        let shown = |available| {
            DriveWidths::of(available)
                .columns()
                .map(|c| c.0)
                .collect::<Vec<_>>()
        };
        use SortColumn::*;
        assert_eq!(shown(900.), [Usage, Space, Format, Disk]);
        assert_eq!(shown(700.), [Usage, Space, Format]);
        assert_eq!(shown(540.), [Usage, Space]);
    }
}
