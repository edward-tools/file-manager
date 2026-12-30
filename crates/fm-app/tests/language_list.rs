//! 換語言時，清單這一區存起來的字要重取。改的是整個行程的語言，所以自己一個測試程式。

use std::sync::Arc;

use fm_app::demo::DemoBackend;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::api::Location;
use fm_core::group::GroupBy;
use fm_core::i18n::Language;
use gpui_kit::{AppContext as _, TestAppContext, VisualTestContext};

#[gpui_kit::test]
fn switching_refreshes_cached_texts(cx: &mut TestAppContext) {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("language-list");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    cx.update(fm_app::init);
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
        config_dir: Some(folder),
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
    let mut window = VisualTestContext::from_window(window.into(), cx);
    let main = main.unwrap();
    window.run_until_parked();
    // 元件自帶的字（輸入框右鍵選單）一開始就是中文。
    assert_eq!(&*gpui_kit::component::locale(), "zh-TW");

    main.update_in(&mut window, |m, _, cx| {
        m.set_group(Some(GroupBy::Size), cx);
        m.set_all_collapsed(true, cx);
    });
    let title = |window: &VisualTestContext| {
        main.read_with(window, |m, _| {
            let group = &m.ws.pane().listing.groups()[0];
            (group.title.clone(), group.is_collapsed())
        })
    };
    assert_eq!(title(&window), ("未指定".to_owned(), true));

    main.update_in(&mut window, |m, w, cx| {
        m.choose_language(Language::En, w, cx)
    });
    window.run_until_parked();
    assert_eq!(title(&window), ("Unspecified".to_owned(), true));
    assert_eq!(&*gpui_kit::component::locale(), "en");

    main.update_in(&mut window, |m, w, cx| {
        m.choose_language(Language::Zh, w, cx)
    });
    window.run_until_parked();
    assert_eq!(title(&window), ("未指定".to_owned(), true));
    assert_eq!(&*gpui_kit::component::locale(), "zh-TW");
}
