//! 換畫面語言。語言是整個行程一個值，所以自己一個測試程式、一個測試跑到底。

use std::sync::Arc;

use fm_app::demo::DemoBackend;
use fm_app::{LanguageContext, Main, Options, ThemeChoice};
use fm_core::api::Location;
use fm_core::i18n::{self, Lang, Language};
use fm_core::settings::Store;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};

fn open(cx: &mut TestAppContext, config: std::path::PathBuf) -> (Entity<Main>, VisualTestContext) {
    let options = Options {
        backend: Arc::new(DemoBackend::new()),
        ops: None,
        exchange: None,
        search: None,
        sizes: None,
        remote: None,
        downloads: None,
        servers: None,
        archives: None,
        discs: None,
        config_dir: Some(config),
        start: Some(Location::ThisPc),
        theme: ThemeChoice::Light,
        bench: false,
        shell: None,
        shell_menu: None,
        tools: None,
        secondary: false,
    };
    let mut main = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|cx| Main::new(options, window, cx));
        main = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.executor().run_until_parked();
    (main.unwrap(), cx)
}

#[gpui_kit::test]
fn the_first_run_asks_once_and_switching_is_immediate(cx: &mut TestAppContext) {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("language");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();

    cx.update(fm_app::init);
    cx.update(|cx| {
        cx.set_global(LanguageContext {
            ask: true,
            ..Default::default()
        });
    });
    let (main, mut window) = open(cx, folder.clone());
    assert!(
        window.update(|w, _| w.try_find("ask-language-en").is_some()),
        "第一次要問"
    );

    main.update_in(&mut window, |m, w, cx| {
        m.choose_language(Language::En, w, cx)
    });
    window.run_until_parked();
    assert_eq!(i18n::screen(), Lang::En);
    assert!(window.update(|w, _| w.try_find("ask-language-en").is_none()));
    assert!(main.read_with(&window, |m, _| {
        m.version_text().starts_with("File Manager FM")
    }));

    window
        .executor()
        .advance_clock(std::time::Duration::from_secs(5));
    window.run_until_parked();
    assert_eq!(Store::new(folder.clone()).language(), Some(Language::En));

    main.update_in(&mut window, |m, w, cx| {
        m.choose_language(Language::Zh, w, cx)
    });
    window.run_until_parked();
    assert_eq!(i18n::screen(), Lang::Zh);
}
