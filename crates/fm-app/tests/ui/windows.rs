//! 兩個視窗（兩個行程）共用同一份設定。這裡用兩個 `Main` 指到同一個資料夾。

use fm_app::demo::DemoRemote;
use fm_core::remote::Remote;
use fm_core::settings::{SavedLocation, Store};

use super::*;

const DOWNLOADS: &str = r"C:\Users\demo\Downloads";

fn config(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata/windows")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn window(cx: &mut TestAppContext, folder: &Path) -> App {
    open_extra(cx, PROJECT, Some(folder.into()), |_, options| {
        options.remote = Some(Arc::new(DemoRemote::new(false)) as Arc<dyn Remote>);
    })
}

/// 等到另一個視窗的設定寫完、讀到。
fn pass(app: &mut App) {
    for _ in 0..4 {
        app.advance(600);
    }
}

fn pin(app: &mut App, folder: &str) {
    app.submit(folder);
    app.main.update(&mut app.cx, |m, cx| m.toggle_pin(cx));
    app.settle();
}

fn stored(folder: &Path) -> fm_core::settings::Settings {
    Store::new(folder).load().unwrap().0
}

fn pins(settings: &fm_core::settings::Settings) -> Vec<SavedLocation> {
    settings.pins.clone()
}

fn saved(folder: &str) -> SavedLocation {
    SavedLocation::from(&Location::Folder(folder.into()))
}

#[gpui_kit::test]
fn two_windows_do_not_overwrite_each_other(cx: &mut TestAppContext) {
    let folder = config("overwrite");
    let start = fm_core::settings::Settings {
        remote: fm_core::remote::RemoteSettings {
            allow: Default::default(),
            enabled: true,
            folders: vec![r"D:\甲".into(), r"D:\乙".into()],
        },
        ..Default::default()
    };
    Store::new(&folder).save(&start).unwrap();
    let mut a = window(cx, &folder);
    let mut b = window(cx, &folder);

    // B 釘選、A 關掉 AI 連線、移除一個資料夾。
    pin(&mut b, r"D:\相片");
    pass(&mut b);
    a.main
        .update(&mut a.cx, |m, cx| m.set_ai_enabled(false, cx));
    a.main.update(&mut a.cx, |m, cx| m.disallow_folder(0, cx));
    a.settle();
    pass(&mut a);
    let now = stored(&folder);
    assert_eq!(pins(&now), [saved(r"D:\相片")], "B 的釘選不可以不見");
    assert!(!now.remote.enabled);

    // B 跟上，然後再存一次：不可以自己打開。
    pass(&mut b);
    assert!(!b.read(|m| m.settings.remote.enabled), "B 要跟上");
    assert_eq!(
        b.read(|m| m.settings.remote.folders.clone()),
        [PathBuf::from(r"D:\乙")]
    );
    assert_eq!(a.read(|m| m.settings.pins.len()), 1, "A 也看得到釘選");
    pin(&mut b, DOWNLOADS);
    b.main.update(&mut b.cx, |m, cx| m.toggle_hidden(cx));
    pass(&mut b);
    let now = stored(&folder);
    assert!(!now.remote.enabled, "AI 連線不可以自己打開");
    assert_eq!(now.remote.folders, [PathBuf::from(r"D:\乙")]);
    assert_eq!(pins(&now), [saved(r"D:\相片"), saved(DOWNLOADS)]);
    pass(&mut a);
    assert!(a.read(|m| m.ws.show_hidden()), "顯示隱藏檔要跟上");

    // 沒改過的視窗關掉，不可以把別人的蓋回去。
    a.main.update_in(&mut a.cx, |m, w, cx| {
        m.request_close(w, cx);
    });
    assert_eq!(stored(&folder).pins.len(), 2);
}

#[gpui_kit::test]
fn the_other_window_follows_custom_commands_and_presets(cx: &mut TestAppContext) {
    use fm_core::custom::CustomCommand;
    use fm_core::settings::{RenamePreset, SavedRule};

    let folder = config("commands-presets");
    let mut a = window(cx, &folder);
    let mut b = window(cx, &folder);
    let command = CustomCommand {
        id: 1,
        name: "處理".into(),
        program: r"C:\Tools\tool.exe".into(),
        ..Default::default()
    };
    let preset = RenamePreset {
        name: "加前綴".into(),
        stem_only: true,
        rule: SavedRule::Affix {
            before: "a".into(),
            after: String::new(),
        },
    };
    a.main.update(&mut a.cx, |m, cx| {
        m.settings.custom_commands.push(command.clone());
        assert!(m.settings.save_preset(preset.clone()));
        m.save_now(None, cx);
    });
    pass(&mut a);
    pass(&mut b);
    assert_eq!(
        b.read(|m| m.settings.custom_commands.clone()),
        std::slice::from_ref(&command),
        "B 要看得到新指令"
    );
    assert_eq!(b.read(|m| m.settings.rename_presets.len()), 1);

    a.main.update(&mut a.cx, |m, cx| {
        m.settings.custom_commands.clear();
        m.settings.rename_presets.clear();
        m.save_now(None, cx);
    });
    pass(&mut a);
    pass(&mut b);
    assert!(
        b.read(|m| m.settings.custom_commands.is_empty()),
        "B 也要沒有"
    );
    // B 之後存別的東西，不可以把刪掉的寫回去。
    pin(&mut b, r"D:\相片");
    pass(&mut b);
    let now = stored(&folder);
    assert!(now.custom_commands.is_empty(), "刪掉的不可以回來");
    assert!(now.rename_presets.is_empty(), "刪掉的不可以回來");
}

#[gpui_kit::test]
fn a_damaged_file_is_not_written_over(cx: &mut TestAppContext) {
    let folder = config("damaged");
    let mut a = window(cx, &folder);
    let file = Store::new(&folder).file();
    std::fs::write(&file, b"{ half").unwrap();
    pin(&mut a, r"D:\相片");
    pass(&mut a);
    assert_eq!(std::fs::read(&file).unwrap(), b"{ half");
}

#[gpui_kit::test]
fn closing_waits_for_the_final_settings_write(cx: &mut TestAppContext) {
    let folder = config("final-save");
    let mut app = window(cx, &folder);
    let can_close = app.main.update_in(&mut app.cx, |main, window, cx| {
        main.settings.columns.size = 154.0;
        main.request_close(window, cx)
    });
    assert!(!can_close, "最後一次存檔還在背景執行");
    app.cx.run_until_parked();
    assert_eq!(stored(&folder).columns.size, 154.0);
}

#[gpui_kit::test]
fn two_windows_keep_each_others_folder_columns(cx: &mut TestAppContext) {
    use fm_core::columns::Column;
    use fm_core::settings::SavedLocation;

    let folder = config("columns");
    let mut a = window(cx, &folder);
    let mut b = window(cx, &folder);
    a.submit(r"D:\專案");
    b.submit(r"D:\相片");
    for (app, column) in [(&mut a, Column::Created), (&mut b, Column::Taken)] {
        let at = app.bounds_of(("sort", 0usize)).center();
        app.press(at, MouseButton::Right, 1);
        app.click(match column {
            Column::Created => "建立日期",
            _ => "拍攝日期",
        });
        pass(app);
    }
    pass(&mut a);
    pass(&mut b);
    let now = stored(&folder);
    for (path, column) in [(r"D:\專案", Column::Created), (r"D:\相片", Column::Taken)] {
        let at = SavedLocation::from(&Location::Folder(path.into()));
        let prefs = now.folder_view(&at).unwrap_or_else(|| panic!("缺 {path}"));
        assert!(prefs.columns.unwrap().is_shown(column), "{path}");
    }
}
