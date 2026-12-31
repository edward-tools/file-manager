//! `fm.exe [路徑] [--demo] [--config-dir 資料夾] [--dark|--light] [--lang zh|en] [--bench]
//! [--new-window] [--select 完整路徑]`

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_app::demo::{DemoBackend, DemoDownloads, DemoRemote, DemoServers, DemoShell, DemoShellMenu};
use fm_app::{LanguageContext, Options, ThemeChoice};
use fm_core::api::Backend;
use fm_core::archive::{Archives, Discs};
use fm_core::download::Downloads;
use fm_core::i18n::{self, Lang};
use fm_core::net::Servers;
use fm_core::ops::FileOps;
use fm_core::path;
use fm_core::remote::Remote;
use fm_core::search::{Search, Sizes};
use fm_core::settings::Store;
use fm_core::tools::Tools;
use fm_win::{
    WindowsArchives, WindowsBackend, WindowsDiscs, WindowsDownloads, WindowsFileOps, WindowsRemote,
    WindowsSearch, WindowsServers, WindowsShell, WindowsShellMenu, WindowsSizes,
};

struct Args {
    demo: bool,
    bench: bool,
    theme: ThemeChoice,
    config_dir: Option<PathBuf>,
    path: Option<String>,
    /// 開它所在的資料夾並選好它；已經開著就交給那個視窗。
    select: Option<PathBuf>,
    new_window: bool,
    lang: Option<Lang>,
    /// 開出這個視窗的那個視窗的左上角。
    beside: Option<(f32, f32)>,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Args {
    let mut parsed = Args {
        demo: false,
        bench: false,
        theme: ThemeChoice::System,
        config_dir: None,
        path: None,
        select: None,
        new_window: false,
        lang: None,
        beside: None,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => parsed.demo = true,
            "--bench" => parsed.bench = true,
            "--new-window" => parsed.new_window = true,
            "--select" => {
                parsed.select = args
                    .next()
                    .map(|p| std::path::absolute(&p).unwrap_or_else(|_| p.into()))
                    .and_then(|p| fm_win::select_target(&p));
            }
            "--beside" => {
                parsed.beside = args.next().and_then(|at| {
                    let (x, y) = at.split_once(',')?;
                    Some((x.parse().ok()?, y.parse().ok()?))
                });
            }
            "--dark" => parsed.theme = ThemeChoice::Dark,
            "--light" => parsed.theme = ThemeChoice::Light,
            "--config-dir" => parsed.config_dir = args.next().map(PathBuf::from),
            "--lang" => parsed.lang = args.next().and_then(|code| Lang::from_code(&code)),
            _ => parsed.path = Some(arg),
        }
    }
    parsed
}

/// 選後端只在這裡：平常用真的磁碟，`--demo` 用假資料。
fn make_options(args: Args) -> Options {
    let config_dir = config_dir(&args);
    let start = args.path.as_deref().map(|text| {
        // 打錯的路徑照樣開成分頁，由清單說明找不到。
        path::parse(text, |name| std::env::var(name).ok())
            .unwrap_or_else(|_| fm_core::api::Location::Folder(text.into()))
    });
    let mut options = Options {
        backend: Arc::new(WindowsBackend::new().preview_data(config_dir.clone()))
            as Arc<dyn Backend>,
        ops: None,
        exchange: None,
        search: None,
        sizes: None,
        remote: None,
        // 接上遠端連線引擎時，在 `use_windows` 改成 `fm_win::WindowsServers`。
        servers: None,
        downloads: None,
        archives: None,
        discs: None,
        config_dir,
        start,
        theme: args.theme,
        bench: args.bench,
        shell: None,
        shell_menu: None,
        tools: None,
        secondary: args.new_window,
    };
    if !args.demo {
        options.shell = Some(Arc::new(WindowsShell::new(window_args(&args))));
        options.shell_menu = Some(Arc::new(WindowsShellMenu::new()));
    }
    if args.demo {
        use_demo(&mut options);
    } else {
        use_windows(&mut options);
    }
    options
}

/// 建立時都不掃描、不開管道、不啟動別的程式，用到才動。
fn use_windows(options: &mut Options) {
    options.sizes = Some(Arc::new(WindowsSizes::new()));
    // 沒有地方放操作紀錄、索引與下載進度，就不提供這些功能。
    let Some(dir) = options.config_dir.clone() else {
        return;
    };
    let search: Arc<dyn Search> = Arc::new(WindowsSearch::new(dir.clone()));
    if beside_me("fm-ai.exe") {
        // 跟 `fm-ai` 用同一個變數換管道名稱：同一台電腦上可以另開一份互不相干的來測。
        // 測試用的另一個管道名稱：正式版不看，免得被環境變數導到別處。
        let pipe = std::env::var("FM_AI_PIPE")
            .ok()
            .filter(|p| cfg!(debug_assertions) && !p.is_empty());
        let remote = WindowsRemote::new(options.backend.clone(), search.clone(), pipe);
        remote.follow(dir.clone());
        options.remote = Some(Arc::new(remote));
    }
    options.search = Some(search);
    options.downloads =
        WindowsDownloads::find(dir.clone()).map(|found| Arc::new(found) as Arc<dyn Downloads>);
    options.servers =
        WindowsServers::find(dir.clone()).map(|found| Arc::new(found) as Arc<dyn Servers>);
    let ops = WindowsFileOps::new(dir);
    options.exchange = Some(ops.exchange());
    options.ops = Some(Arc::new(ops));
    // 放在最後：解壓與壓縮要有操作紀錄的地方。
    options.archives = Some(Arc::new(WindowsArchives::new()));
    options.discs = Some(Arc::new(WindowsDiscs));
    options.tools = Some(Arc::new(fm_tools::LocalTools) as Arc<dyn Tools>);
}

/// 沒有附這個 exe 時，功能就不出現。
fn beside_me(name: &str) -> bool {
    std::env::current_exe().is_ok_and(|me| me.with_file_name(name).is_file())
}

fn use_demo(options: &mut Options) {
    let backend = DemoBackend::new();
    options.ops = Some(Arc::new(backend.file_ops()) as Arc<dyn FileOps>);
    options.search = Some(Arc::new(backend.search()) as Arc<dyn Search>);
    options.sizes = Some(Arc::new(backend.sizes()) as Arc<dyn Sizes>);
    options.remote = Some(Arc::new(DemoRemote::new(false)) as Arc<dyn Remote>);
    options.downloads = Some(Arc::new(DemoDownloads::new(false)) as Arc<dyn Downloads>);
    let servers = DemoServers::new(false);
    // 打開副本幾秒後假裝使用者存了檔。
    let edits = servers.demo_edits();
    edits.save_after(std::time::Duration::from_secs(3));
    if std::env::var_os("FM_DEMO_EDITS").is_some() {
        edits.leave_unsent();
    }
    options.servers = Some(Arc::new(servers) as Arc<dyn Servers>);
    let shell = DemoShell::default();
    // 截圖用：假裝裝了工作管理員。
    if std::env::var_os("FM_DEMO_TM").is_some()
        && let Ok(mut tm) = shell.task_manager.lock()
    {
        *tm = Some("tm.exe".into());
    }
    options.shell = Some(Arc::new(shell));
    options.shell_menu = Some(Arc::new(DemoShellMenu::default()));
    options.tools = Some(Arc::new(backend.tools()) as Arc<dyn Tools>);
    options.archives = Some(Arc::new(backend.archives()) as Arc<dyn Archives>);
    options.discs = Some(Arc::new(backend.discs()) as Arc<dyn Discs>);
    // 截圖用：這個資料夾開起來幾秒後，像被別的程式大量改名。
    if let Some(folder) = std::env::var_os("FM_DEMO_LOCKED") {
        backend.lock_later(Path::new(&folder), std::time::Duration::from_secs(4));
    }
    options.backend = Arc::new(backend);
}

/// 另開視窗時沿用的參數。
fn window_args(args: &Args) -> Vec<std::ffi::OsString> {
    let mut out: Vec<std::ffi::OsString> = Vec::new();
    if let Some(folder) = &args.config_dir {
        out.push("--config-dir".into());
        out.push(
            std::path::absolute(folder)
                .unwrap_or_else(|_| folder.clone())
                .into(),
        );
    }
    match args.theme {
        ThemeChoice::Dark => out.push("--dark".into()),
        ThemeChoice::Light => out.push("--light".into()),
        ThemeChoice::System => {}
    }
    if let Some(lang) = args.lang {
        out.extend(["--lang".into(), lang.code().into()]);
    }
    out
}

/// 示範模式不指定資料夾就完全不存檔，假的分頁不會混進真的設定。
fn config_dir(args: &Args) -> Option<PathBuf> {
    // 另外啟動的 `fm-dl.exe`、`fm-net.exe` 只收完整路徑。
    let given = args.config_dir.clone();
    given
        .map(|d| std::path::absolute(&d).unwrap_or(d))
        .or_else(|| {
            if args.demo {
                return None;
            }
            let local = std::env::var_os("LOCALAPPDATA")?;
            Some(PathBuf::from(local).join("FileManagerFm"))
        })
}

/// 決定這次的畫面語言。裝好的版本跟安裝時選的；免安裝版第一次開啟問一次。
fn language(args: &Args) -> LanguageContext {
    let installed = fm_win::installed();
    let chosen = config_dir(args).and_then(|dir| Store::new(dir).language());
    let installer = installed.then(fm_win::installer_language).flatten();
    let ask = !installed
        && !args.demo
        && !args.bench
        && !args.new_window
        && args.lang.is_none()
        && chosen.is_none();
    let context = LanguageContext {
        installer,
        windows: fm_win::windows_language(),
        forced: args.lang,
        ask,
    };
    i18n::set(context.effective(chosen));
    context
}

fn main() {
    // 要在任何事之前。
    fm_win::system_dlls_only();
    // 工作行程用啟動它的那一方的語言。
    i18n::set_from_args();
    // 解壓、壓縮的工作行程：最先判斷，不初始化畫面。
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--archive-worker")
    {
        std::process::exit(fm_win::run_archive_worker());
    }
    // PDF、Office、網頁預覽的工作行程。
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == fm_win::PREVIEW_WORKER_ARG)
    {
        std::process::exit(fm_win::run_preview_worker());
    }
    // 搜尋檔案內容時讀 Office 檔的工作行程。
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == fm_win::SEARCH_WORKER_ARG)
    {
        std::process::exit(fm_win::run_search_worker());
    }
    // 其他程式的右鍵項目在這個行程裡執行（同樣不初始化畫面）。
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == fm_win::SHELL_MENU_WORKER_ARG)
    {
        std::process::exit(fm_win::run_shell_menu_worker());
    }
    let args = parse_args(
        std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned()),
    );
    let beside = args.beside;
    let id = config_dir(&args).map(|dir| fm_win::identity(&dir));
    let quiet = std::env::var_os("FM_QUIET_WINDOW").is_some();
    // 已經開著就交給它，自己結束；要在開任何視窗之前。
    if let (Some(item), Some(id)) = (&args.select, &id)
        && !args.new_window
        && !args.bench
        && fm_win::forward(id, item, quiet)
    {
        return;
    }
    let handover = fm_app::Handover {
        select: args.select.clone(),
        id: if args.bench { None } else { id },
        demo_plan: std::env::var("FM_DEMO_PLAN")
            .ok()
            .filter(|stage| args.demo && !stage.is_empty()),
    };
    // 畫面的任何字組出來之前就要定好。
    let language = language(&args);
    fm_app::run(make_options(args), language, beside, handover);
}
