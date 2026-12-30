//! `--demo --bench`：量列目錄、捲動、過濾到「畫面重畫完」為止，印一行 JSON 後結束。
//! 用 `on_next_frame` 串起來，每一步都真的畫到視窗上。

use std::time::Instant;

use fm_core::api::Location;
use fm_core::pane::LoadState;
use gpui_kit::*;

use crate::main_view::Main;

const TEN_THOUSAND: &str = r"D:\一萬個檔案"; // i18n-ok: 量測用的示範資料夾
const HUGE: &str = r"D:\大量資料"; // i18n-ok: 量測用的示範資料夾
/// 每一格固定往下捲這麼多列，卡住也不會一次跳更遠。
const SCROLL_STEP: usize = 333;
const SCROLL_FRAMES: usize = 300;
const FILTERS: &[&str] = &[
    "a",
    "re",
    "report",
    "報告",     // i18n-ok: 量測用的示範搜尋字
    "會議紀錄", // i18n-ok: 量測用的示範搜尋字
    ".jpg",
    "_0999",
    "找不到的字串", // i18n-ok: 量測用的示範搜尋字
    "",
];
const WARMUP_FRAMES: u32 = 30;
const TIMEOUT_SECONDS: u64 = 90;

enum Step {
    Warmup(u32),
    /// 開資料夾，等第一批畫出來、再等列完。
    Open(usize),
    Loading {
        which: usize,
        started: Instant,
        first: Option<f64>,
        /// 看到清單有資料／列完時已畫過幾格；要等下一次畫完才算數。
        rows_at: Option<u64>,
        done_at: Option<u64>,
    },
    Scroll(usize, Instant),
    Filter(usize),
    Filtering {
        index: usize,
        started: Instant,
        paints: u64,
    },
}

struct Bench {
    main: Entity<Main>,
    step: Step,
    /// 每個資料夾的（第一批畫完, 列完畫完）毫秒。
    open_ms: Vec<(f64, f64)>,
    frame_ms: Vec<f64>,
    render_ms: Vec<f64>,
    filter_ms: Vec<(f64, usize)>,
}

fn millis(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}

fn summary(values: &[f64]) -> String {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let count = sorted.len().max(1);
    let average = sorted.iter().sum::<f64>() / count as f64;
    let p95 = sorted
        .get((sorted.len() * 95 / 100).min(count - 1))
        .copied()
        .unwrap_or_default();
    let worst = sorted.last().copied().unwrap_or_default();
    format!("{{\"avg\":{average:.2},\"p95\":{p95:.2},\"worst\":{worst:.2}}}")
}

pub(crate) fn start(main: Entity<Main>, window: &mut Window, cx: &mut App) {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(TIMEOUT_SECONDS));
        std::process::exit(3);
    });
    main.read(cx).probe.borrow_mut().enabled = true;
    Bench {
        main,
        step: Step::Warmup(WARMUP_FRAMES),
        open_ms: Vec::new(),
        frame_ms: Vec::new(),
        render_ms: Vec::new(),
        filter_ms: Vec::new(),
    }
    .schedule(window);
}

impl Bench {
    fn schedule(self, window: &mut Window) {
        window.on_next_frame(move |window, cx| self.tick(window, cx));
        window.refresh();
    }

    fn tick(mut self, window: &mut Window, cx: &mut App) {
        let main = self.main.clone();
        let (painted, paints, render_ms) = {
            let probe = main.read(cx).probe.borrow();
            (probe.painted, probe.paint_count, probe.render_ms)
        };
        let now = Instant::now();
        match self.step {
            Step::Warmup(0) => self.step = Step::Open(0),
            Step::Warmup(left) => self.step = Step::Warmup(left - 1),
            Step::Open(which) => {
                let path = [TEN_THOUSAND, HUGE][which];
                main.update(cx, |main, cx| {
                    main.go(Location::Folder(path.into()), window, cx);
                });
                self.step = Step::Loading {
                    which,
                    started: now,
                    first: None,
                    rows_at: None,
                    done_at: None,
                };
            }
            Step::Loading {
                which,
                started,
                mut first,
                mut rows_at,
                mut done_at,
            } => {
                let pane = main.read(cx).ws.pane();
                if !pane.listing.is_empty() {
                    rows_at.get_or_insert(paints);
                }
                if matches!(pane.state, LoadState::Done) {
                    done_at.get_or_insert(paints);
                }
                if let Some(at) = painted {
                    if rows_at.is_some_and(|before| paints > before) {
                        first.get_or_insert(millis(started, at));
                    }
                    if let (Some(first), true) = (first, done_at.is_some_and(|b| paints > b)) {
                        self.open_ms.push((first, millis(started, at)));
                        self.step = if which == 0 {
                            Step::Open(1)
                        } else {
                            Step::Scroll(0, now)
                        };
                        return self.schedule(window);
                    }
                }
                self.step = Step::Loading {
                    which,
                    started,
                    first,
                    rows_at,
                    done_at,
                };
            }
            Step::Scroll(frame, previous) => {
                if frame > 0 {
                    self.frame_ms.push(millis(previous, now));
                    self.render_ms.push(render_ms);
                }
                if frame >= SCROLL_FRAMES {
                    self.step = Step::Filter(0);
                } else {
                    let state = main.read(cx);
                    let id = state.ws.pane().id;
                    state.panes[&id]
                        .scroll
                        .scroll_to_item_strict((frame + 1) * SCROLL_STEP, ScrollStrategy::Top);
                    main.update(cx, |_, cx| cx.notify());
                    self.step = Step::Scroll(frame + 1, now);
                }
            }
            Step::Filter(index) => {
                let Some(text) = FILTERS.get(index) else {
                    return self.finish(window, cx);
                };
                let filter = main.read(cx).filter.clone();
                let started = Instant::now();
                // 跟打字走同一條路：整段換掉目前內容，元件自己發 Change。
                filter.update(cx, |input, cx| {
                    let all = 0..input.value().encode_utf16().count();
                    input.replace_text_in_range(Some(all), text, window, cx);
                });
                self.step = Step::Filtering {
                    index,
                    started,
                    paints,
                };
            }
            Step::Filtering {
                index,
                started,
                paints: before,
            } => {
                let listing = &main.read(cx).ws.pane().listing;
                if listing.filter() == FILTERS[index]
                    && paints > before
                    && let Some(at) = painted
                {
                    self.filter_ms.push((millis(started, at), listing.len()));
                    self.step = Step::Filter(index + 1);
                }
            }
        }
        self.schedule(window);
    }

    fn finish(self, window: &mut Window, cx: &mut App) {
        let filters: Vec<String> = FILTERS
            .iter()
            .zip(&self.filter_ms)
            .map(|(text, (ms, rows))| {
                format!("{{\"text\":\"{text}\",\"ms\":{ms:.1},\"rows\":{rows}}}")
            })
            .collect();
        let dropped = self.frame_ms.iter().filter(|&&ms| ms > 25.0).count();
        println!(
            "{{\"open_10k_first_ms\":{:.0},\"open_10k_done_ms\":{:.0},\"open_100k_first_ms\":{:.0},\"open_100k_done_ms\":{:.0},\"scroll_frames\":{},\"rows_per_frame\":{SCROLL_STEP},\"frame_interval_ms\":{},\"frames_over_25ms\":{dropped},\"render_paint_ms\":{},\"filters\":[{}],\"scale\":{:.2}}}",
            self.open_ms[0].0,
            self.open_ms[0].1,
            self.open_ms[1].0,
            self.open_ms[1].1,
            self.frame_ms.len(),
            summary(&self.frame_ms),
            summary(&self.render_ms),
            filters.join(","),
            window.scale_factor(),
        );
        cx.quit();
    }
}
