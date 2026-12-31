//! 矮視窗的下方面板：合起來最多占內容區一半；放不下時各收成一行，一次展開一個。
//! 平常高度的視窗完全照原本的排法。

use fm_core::download::ItemState;
use fm_core::t;
use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::activity::{band, row};
use super::chrome::stacked;
use super::{icon, line, text_button};
use crate::main_view::Main;
use crate::main_view::net_work::Stage;
use crate::theme::{self, Palette};

/// 視窗比這個矮才需要收合。
const SHORT: f32 = 700.;
/// 收起來的一行多高（含間距）。
const LINE: f32 = 32.;
/// 展開的那一個至少給這麼高。
const ROOM_MIN: f32 = 96.;

/// 可以收合的面板；順序就是「自己展開哪一個」的優先順序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Reports,
    Jobs,
    Transfers,
    Downloads,
    Shelf,
}

/// 這一格怎麼排。
#[derive(Clone, Copy, Default)]
pub(super) struct Fold {
    /// 放得下（或視窗夠高）就是 `false`，什麼都不改。
    folded: bool,
    expanded: Option<Panel>,
    /// 展開的那一個最多多高。
    room: f32,
}

impl Fold {
    /// 這個面板要收成一行。
    pub(super) fn closed(self, panel: Panel) -> bool {
        self.folded && self.expanded != Some(panel)
    }

    /// 展開的那一個的高度上限；不用限制是 `None`。
    pub(super) fn cap(self, panel: Panel) -> Option<f32> {
        (self.folded && self.expanded == Some(panel)).then_some(self.room)
    }
}

struct Present {
    panel: Panel,
    /// 不限制的話大約多高。
    height: f32,
    /// 正在跑或出錯。
    active: bool,
}

impl Main {
    /// 現在有哪些面板、各多高。
    fn panels(&self, window: &Window) -> Vec<Present> {
        let mut out = Vec::new();
        let mut add = |panel, height: f32, active| {
            if height > 0. {
                out.push(Present {
                    panel,
                    height,
                    active,
                });
            }
        };
        let reports: f32 = self
            .files
            .reports
            .iter()
            .map(|r| 36. + (r.lines.len() as f32 * 20.).min(108.))
            .sum();
        add(Panel::Reports, reports, true);
        if self.files.jobs_open {
            let rows = self.files.running.len()
                + self.files.receiving.iter().filter(|r| !r.cancelled).count()
                + self.files.preparing.len()
                + self.ai.rows.iter().filter(|r| r.shown()).count();
            let active = self.files.running.iter().any(|r| r.show && !r.paused());
            if rows > 0 {
                add(Panel::Jobs, (rows as f32 * 30. + 10.).min(166.), active);
            }
        }
        let jobs = self
            .net
            .jobs
            .iter()
            .filter(|j| j.stage != Stage::Asking && !j.hidden());
        let moving = jobs.clone().any(|j| !j.paused);
        let ai = self.net.ai.iter().filter(|j| j.shown()).count();
        let rows = jobs.count() + ai;
        let mut transfers = match rows {
            0 => 0.,
            n => (n as f32 * 50. + 4.).min(132.) + 6.,
        };
        // 每一筆錯誤：標題一行、訊息最多 90，加上邊距。
        let failed = self.net.reports.len();
        transfers += self
            .net
            .reports
            .iter()
            .map(|r| 42. + (r.report.lines.len() as f32 * 22.).min(94.))
            .sum::<f32>();
        add(Panel::Transfers, transfers, moving || ai > 0 || failed > 0);
        if self.loads.open && (!self.loads.items.is_empty() || self.loads.trouble.is_some()) {
            let viewport = f32::from(window.viewport_size().height);
            let list = (self.loads.items.len() as f32 * 56.).min((viewport * 0.3).clamp(96., 210.));
            let active = self.loads.trouble.is_some()
                || self.loads.items.iter().any(|i| {
                    matches!(
                        i.state,
                        ItemState::Running
                            | ItemState::Waiting { .. }
                            | ItemState::Failed { .. }
                            | ItemState::Changed
                            | ItemState::WebPage
                            | ItemState::Unsure
                    )
                });
            add(Panel::Downloads, list + 40., active);
        }
        if !self.shelf.items.is_empty() {
            add(Panel::Shelf, 68., false);
        }
        out
    }

    /// 決定這一格要不要收合、展開哪一個。
    pub(super) fn fold_panels(&mut self, window: &Window) -> Fold {
        let present = self.panels(window);
        // 使用者挑的那一個關掉了就忘記。
        if let Some(pick) = self.panel_pick
            && !present.iter().any(|p| p.panel == pick)
        {
            self.panel_pick = None;
        }
        let viewport = f32::from(window.viewport_size().height);
        if viewport >= SHORT || present.is_empty() {
            return Fold::default();
        }
        // 問句（上傳回去、剪貼簿的網址）不收，但占位置。
        let asking = self.edits.items.iter().filter(|i| i.asks()).count()
            + usize::from(self.loads.hint.is_some());
        let fixed = asking as f32 * 38.;
        let toolbar = match stacked(window) {
            true => theme::TOOLBAR_HEIGHT * 1.7,
            false => theme::TOOLBAR_HEIGHT,
        };
        let content =
            viewport - theme::TITLE_HEIGHT - toolbar - theme::STATUS_HEIGHT - theme::CARD_GAP;
        let half = content / 2.;
        let total: f32 = present.iter().map(|p| p.height).sum::<f32>() + fixed;
        if total <= half {
            return Fold::default();
        }
        let expanded = self
            .panel_pick
            .or_else(|| present.iter().find(|p| p.active).map(|p| p.panel))
            .or_else(|| (present.len() == 1).then(|| present[0].panel));
        let lines = present.len() - usize::from(expanded.is_some());
        Fold {
            folded: true,
            expanded,
            room: (half - fixed - lines as f32 * LINE).max(ROOM_MIN),
        }
    }

    /// 收起來的一行：標題加「展開」。
    pub(super) fn panel_line(
        &self,
        panel: Panel,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (symbol, title, id) = match panel {
            Panel::Reports => {
                let title = self
                    .files
                    .reports
                    .first()
                    .map_or_else(String::new, |r| r.title.to_string());
                let title = match self.files.reports.len() {
                    0 | 1 => title,
                    n => format!("{title} (+{})", n - 1),
                };
                (IconName::TriangleAlert, title, "reports")
            }
            Panel::Jobs => {
                let count = self.files.running.len()
                    + self.files.receiving.iter().filter(|r| !r.cancelled).count()
                    + self.files.preparing.len()
                    + self.ai.rows.iter().filter(|r| r.shown()).count();
                (IconName::Copy, t!(app_archive::panel_jobs(count)), "jobs")
            }
            Panel::Transfers => {
                let count = self
                    .net
                    .jobs
                    .iter()
                    .filter(|j| j.stage != Stage::Asking && !j.hidden())
                    .count()
                    + self.net.ai.iter().filter(|j| j.shown()).count()
                    + self.net.reports.len();
                (
                    IconName::Server,
                    t!(app_archive::panel_transfers(count)),
                    "transfers",
                )
            }
            Panel::Downloads => (
                IconName::Download,
                t!(app_archive::panel_downloads(self.loads.items.len())),
                "downloads",
            ),
            Panel::Shelf => (
                IconName::File,
                t!(app_main::shelf::count(self.shelf.items.len())),
                "shelf",
            ),
        };
        let button = SharedString::from(format!("panel-expand-{id}"));
        band(colors)
            .id(SharedString::from(format!("panel-line-{id}")))
            .mb(px(4.))
            .py(px(0.))
            .child(
                row()
                    .py(px(1.))
                    .child(icon(symbol, 14., colors.accent))
                    .child(line(title).flex_1())
                    .child(
                        text_button(button, t!(app_archive::expand), false, colors)
                            .on_click(cx.listener(move |m, _, _, cx| {
                                m.panel_pick = Some(panel);
                                cx.notify();
                            }))
                            .test_support(),
                    ),
            )
            .test_support()
            .into_any_element()
    }
}
