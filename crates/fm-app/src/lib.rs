//! 檔案總管的畫面。只透過 `fm_core::api::Backend` 碰檔案系統。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_core::api::{Backend, Location};
use fm_core::archive::{Archives, Discs};
use fm_core::download::Downloads;
use fm_core::external::Exchange;
use fm_core::net::Servers;
use fm_core::ops::FileOps;
use fm_core::remote::Remote;
use fm_core::search::{Search, Sizes};
use fm_core::settings::{Screen, Store, WindowSize};
use fm_core::shell::Shell;
use fm_core::shell_menu::ShellMenu;
use fm_core::tools::Tools;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

mod art;
mod bench;
pub mod demo;
mod images;
pub mod keys;
pub mod main_view;
pub mod theme;
mod ui;

pub use main_view::Main;
pub use main_view::language::LanguageContext;
pub use theme::ThemeChoice;
pub use ui::{JobWords, download_buttons, job_status, transfer_status, web_page_help};

pub struct Options {
    pub backend: Arc<dyn Backend>,
    /// 改檔案的那一半。`None`：這次只能看，檔案動作都不能用。
    pub ops: Option<Arc<dyn FileOps>>,
    /// 跟別的程式互相拖檔案。`None`：拖放只在視窗裡。
    pub exchange: Option<Arc<dyn Exchange>>,
    /// 以下五個是 `None` 時，那個功能的按鈕與選單就不出現。
    pub search: Option<Arc<dyn Search>>,
    pub sizes: Option<Arc<dyn Sizes>>,
    pub remote: Option<Arc<dyn Remote>>,
    pub downloads: Option<Arc<dyn Downloads>>,
    /// 「遠端連線」。沒有附 `fm-net.exe` 時是 `None`。
    pub servers: Option<Arc<dyn Servers>>,
    /// `None`：不讀也不寫設定。
    pub config_dir: Option<PathBuf>,
    /// 命令列指定要開的資料夾。
    pub start: Option<Location>,
    pub theme: ThemeChoice,
    pub bench: bool,
    /// 看壓縮檔內容。`None`：壓縮與解壓的選單項目不出現。
    pub archives: Option<Arc<dyn Archives>>,
    /// ISO 掛載與退出。`None`：掛載的選單項目不出現。
    pub discs: Option<Arc<dyn Discs>>,
    /// 右鍵選單的 Windows 功能；`None` 就不出現。
    pub shell: Option<Arc<dyn Shell>>,
    /// 「顯示其他選項」（其他程式的右鍵項目）；`None` 就不出現。
    pub shell_menu: Option<Arc<dyn ShellMenu>>,
    /// 「工具」裡只讀的部分與 Git 狀態；`None` 就不出現。
    pub tools: Option<Arc<dyn Tools>>,
    /// 另開的視窗：只開指定的資料夾，不改記住的分頁。
    pub secondary: bool,
}

/// 全域初始化：元件、快速鍵、字型。測試也用它。
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    keys::bind(cx);
}

/// `--select`：開好之後選哪個檔案、接不接別的 `fm.exe` 轉來的。
#[derive(Default)]
pub struct Handover {
    pub select: Option<PathBuf>,
    /// `fm_win::identity`；`None`（示範模式）不接。
    pub id: Option<String>,
    /// 截圖用（只有示範模式）：開好後擺出計畫的某個樣子。
    pub demo_plan: Option<String>,
}

/// `beside`：另開視窗時，原本那個視窗的左上角。
pub fn run(
    options: Options,
    language: LanguageContext,
    beside: Option<(f32, f32)>,
    handover: Handover,
) {
    let backend = options.backend.clone();
    gpui_kit::application()
        // 完整圖示集：預設那一包缺很多檔案類型的圖示，缺了只會畫空白。
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            init(cx);
            cx.set_global(language);
            let watcher = follow_system_look(cx);
            let size = options.config_dir.as_deref().and_then(saved_window_size);
            let (window_bounds, display_id) = match options.secondary {
                true => beside_bounds(size, beside, cx),
                false => bounds(size, cx),
            };
            // 量測與截圖腳本用：不搶焦點，視窗從一開始就在所有螢幕之外、不進工作列。
            let quiet = std::env::var_os("FM_QUIET_WINDOW").is_some();
            if quiet {
                fm_win::keep_windows_off_screen();
            }
            let window_options = WindowOptions {
                focus: !quiet,
                window_bounds: Some(window_bounds),
                display_id,
                window_min_size: Some(gpui_kit::size(px(560.), px(360.))),
                ..TitleBar::window_options()
            };
            let bench = options.bench;
            let window = gpui_kit::open_window(window_options, cx, |window, cx| {
                cx.new(|cx| Main::new(options, window, cx))
            });
            if !quiet {
                cx.activate(true);
            }
            cx.spawn(async move |cx| {
                let Ok((handle, main)) = window.await else {
                    std::process::exit(4);
                };
                // 視窗開好、根元件在了，才塗得到底色。
                let _ = handle.update(cx, |_, window, cx| theme::backdrop(window, cx));
                let _ = handle.update(cx, |_, window, cx| {
                    main.update(cx, |main, cx| {
                        if let Some(id) = &handover.id {
                            main.listen_for_selects(id, window, cx);
                        }
                        if let Some(item) = handover.select {
                            main.open_and_select(item, window, cx);
                        }
                        if let Some(stage) = &handover.demo_plan {
                            main.demo_plan(stage, window, cx);
                        }
                    });
                });
                if let Some(watcher) = watcher {
                    let main = main.clone();
                    cx.spawn(async move |cx| {
                        while watcher.changes.recv().await.is_ok() {
                            let applied = handle.update(cx, |_, window, cx| {
                                theme::set_effects(current_effects(), cx);
                                let choice = main.read(cx).theme_choice();
                                theme::apply(choice, window, cx);
                            });
                            if applied.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                }
                if bench {
                    let _ = handle.update(cx, |_, window, cx| {
                        bench::start(main, window, cx);
                    });
                }
            })
            .detach();
        });
    // 畫面關掉了：停掉還在做的預覽、清掉它的暫存資料。
    backend.shutdown();
}

/// 系統現在的透明效果與高對比。`FM_LOOK=opaque|contrast` 是檢查畫面用的：只影響這個程式。
fn current_effects() -> theme::Effects {
    let look = fm_win::system_look();
    let forced = std::env::var("FM_LOOK").unwrap_or_default();
    theme::Effects {
        transparency: look.transparency && forced != "opaque",
        high_contrast: look.high_contrast || forced == "contrast",
        build: look.build,
    }
}

fn follow_system_look(cx: &mut App) -> Option<fm_win::LookWatcher> {
    theme::set_effects(current_effects(), cx);
    fm_win::watch_look()
}

/// 開視窗前只看大小。壞掉的設定檔要留給 `Main`，它才能告訴使用者。
pub fn saved_window_size(config_dir: &Path) -> Option<WindowSize> {
    Store::new(config_dir).window_size()
}

/// 新視窗跟原本的錯開多少。
const STEP: f32 = 32.;

/// 一個方向上的位置：往後錯開，超出螢幕就往前；`(start, length)` 是螢幕可用範圍。
fn stepped(from: f32, size: f32, start: f32, length: f32) -> f32 {
    let end = start + length;
    let at = if from + STEP + size <= end {
        from + STEP
    } else {
        from - STEP
    };
    at.min(end - size).max(start)
}

/// 另開的視窗：一般大小（放到最大會整個蓋住原本那個），跟原本的錯開。
fn beside_bounds(
    saved: Option<WindowSize>,
    beside: Option<(f32, f32)>,
    cx: &mut App,
) -> (WindowBounds, Option<DisplayId>) {
    let saved = saved.map(|s| WindowSize {
        maximized: false,
        at: None,
        ..s
    });
    let mut wanted = bounds(saved, cx).0.get_bounds();
    let from = beside.map(|(x, y)| point(px(x), px(y)));
    // 沒有給位置的話，原本那個視窗就在正中間。
    let from = from.unwrap_or(wanted.origin);
    let display = cx
        .displays()
        .into_iter()
        .find(|d| d.bounds().contains(&(from + point(px(STEP), px(STEP)))))
        .or_else(|| cx.primary_display());
    if let Some(display) = &display {
        let area = display.visible_bounds();
        let one = |from: Pixels, size: Pixels, start: Pixels, length: Pixels| {
            px(stepped(
                from.into(),
                size.into(),
                start.into(),
                length.into(),
            ))
        };
        wanted.origin = point(
            one(from.x, wanted.size.width, area.origin.x, area.size.width),
            one(from.y, wanted.size.height, area.origin.y, area.size.height),
        );
    }
    (WindowBounds::Windowed(wanted), display.map(|d| d.id()))
}

fn screen_of(display: &dyn PlatformDisplay) -> Screen {
    let area = display.visible_bounds();
    Screen {
        id: display.uuid().map_or(0, |id| id.as_u128() as u64),
        x: area.origin.x.into(),
        y: area.origin.y.into(),
        width: area.size.width.into(),
        height: area.size.height.into(),
    }
}

/// 開在上次的位置；沒記過、或那個螢幕不在了就放主螢幕中間。
#[doc(hidden)]
pub fn bounds(saved: Option<WindowSize>, cx: &mut App) -> (WindowBounds, Option<DisplayId>) {
    let mut saved = saved.unwrap_or(WindowSize {
        width: 1100.,
        height: 720.,
        maximized: false,
        at: None,
    });
    saved.width = saved.width.clamp(560., 8000.);
    saved.height = saved.height.clamp(360., 6000.);
    let displays = cx.displays();
    let screens: Vec<Screen> = displays.iter().map(|d| screen_of(d.as_ref())).collect();
    let placed = saved.placed(&screens);
    let mut display = placed.map(|(index, _)| displays[index].id());
    let saved = match placed {
        Some((_, placed)) => placed,
        None => match cx.primary_display() {
            Some(primary) => {
                display = Some(primary.id());
                saved.centered(&screen_of(primary.as_ref()))
            }
            None => WindowSize { at: None, ..saved },
        },
    };
    let size = size(px(saved.width), px(saved.height));
    let bounds = match saved.at {
        Some(at) => Bounds::new(point(px(at.x), px(at.y)), size),
        None => Bounds::centered(None, size, cx),
    };
    let bounds = if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (bounds, display)
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn a_new_window_is_offset_and_stays_on_screen() {
        assert_eq!(stepped(100., 800., 0., 1920.), 132.);
        // 右邊放不下就往左。
        assert_eq!(stepped(1100., 800., 0., 1920.), 1068.);
        // 左邊的第二個螢幕。
        assert_eq!(stepped(-1900., 800., -1920., 1920.), -1868.);
        // 視窗比螢幕寬。
        assert_eq!(stepped(10., 2000., 0., 1920.), 0.);
    }
}
