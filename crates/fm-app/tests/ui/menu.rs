//! 右鍵選單：各種選取情況列出什麼、子選單怎麼操作、每一項叫了什麼。

use std::sync::atomic::Ordering::SeqCst;

use fm_app::demo::{DEMO_DIGEST, DemoShell, ShellCall};
use fm_app::main_view::{Dialog, SubMenu};
use fm_core::listing::SortColumn;
use fm_core::ops::Request;
use fm_core::shell::{HashEvent, Holder};
use gpui_kit::MouseButton;

use super::*;

const ACTIONS: &str = r"D:\動作測試";
pub(super) const DOWNLOADS: &str = r"C:\Users\demo\Downloads";

pub(super) fn open_shell(cx: &mut TestAppContext, start: &str) -> (App, Arc<DemoShell>) {
    open_shell_with(cx, fake(), start)
}

fn open_shell_with(cx: &mut TestAppContext, fake: Fake, start: &str) -> (App, Arc<DemoShell>) {
    let shell = Arc::new(DemoShell::default());
    let given = shell.clone();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    let app = open_tuned(
        cx,
        fake,
        ops,
        true,
        Some(start),
        None,
        move |demo, options| {
            options.shell = Some(given);
            options.sizes = Some(Arc::new(demo.demo.sizes()));
        },
    );
    (app, shell)
}

fn path(folder: &str, name: &str) -> PathBuf {
    Path::new(folder).join(name)
}

impl App {
    /// 第一層的字，組與組之間一個「-」。
    pub(super) fn menu(&mut self) -> Vec<String> {
        self.read(|m| {
            let menu = m.files.menu.as_ref().expect("沒有選單");
            flat(m.menu_groups(menu))
        })
    }

    pub(super) fn submenu(&mut self, sub: SubMenu) -> Vec<String> {
        self.read(|m| {
            let menu = m.files.menu.as_ref().expect("沒有選單");
            flat(m.submenu_groups(menu, sub))
        })
    }

    pub(super) fn open_sub(&mut self) -> Option<SubMenu> {
        self.read(|m| m.files.menu.as_ref().and_then(|m| m.nav.sub))
    }

    pub(super) fn cursor(&mut self) -> (Option<String>, Option<String>) {
        self.read(|m| {
            let nav = &m.files.menu.as_ref().expect("沒有選單").nav;
            (
                nav.cursor.as_ref().map(ToString::to_string),
                nav.sub_cursor.as_ref().map(ToString::to_string),
            )
        })
    }

    /// 點子選單裡的一項。
    pub(super) fn choose(&mut self, sub: &str, item: &str) {
        self.click(&format!("sub-{sub}"));
        self.click(item);
    }

    pub(super) fn hover_on(&mut self, id: &str) {
        let id = id.to_owned();
        let at = self
            .cx
            .update(|window, _| window.find(id).bounds().center());
        self.cx.simulate_mouse_move(at, None, Modifiers::default());
        self.settle();
    }

    pub(super) fn list_has_focus(&mut self) -> bool {
        let main = self.main.clone();
        self.cx.update(|window, cx| {
            let main = main.read(cx);
            main.panes[&main.active_id()].focus.is_focused(window)
        })
    }

    fn clipboard_text(&mut self) -> String {
        self.cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }
}

fn flat(groups: Vec<Vec<fm_app::main_view::MenuRow>>) -> Vec<String> {
    let mut out = Vec::new();
    for (index, group) in groups.into_iter().enumerate() {
        if index > 0 {
            out.push("-".to_owned());
        }
        for row in group {
            let mark = if row.sub.is_some() { " >" } else { "" };
            out.push(format!("{}{mark}", row.label));
        }
    }
    out
}

fn rows(list: &[String]) -> usize {
    list.iter().filter(|l| *l != "-").count()
}

#[gpui_kit::test]
fn a_file_lists_only_what_applies(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    assert_eq!(
        app.menu(),
        [
            "開啟",
            "用其他程式開啟",
            "-",
            "剪下",
            "複製",
            "加到暫存籃",
            "-",
            "改名",
            "丟到資源回收筒",
            "新增資料夾",
            "-",
            "壓縮成「main.zip」",
            "壓縮…",
            "-",
            "工具 >",
            "傳送到 >",
            "複製路徑 >",
            "內容",
        ]
    );
    assert_eq!(
        app.submenu(SubMenu::Tools),
        [
            "SHA-256",
            "誰占用這個檔案",
            "-",
            "建立捷徑",
            "-",
            "計算這裡所有資料夾的大小",
            "-",
            "反向選取",
            "選取同類型",
        ]
    );
    assert_eq!(
        app.submenu(SubMenu::CopyPath),
        ["完整路徑", "檔名", "不含副檔名"]
    );
}

#[gpui_kit::test]
fn a_folder_has_tab_window_terminal_and_pin(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, ACTIONS);
    app.right_click_item("子資料夾");
    let menu = app.menu();
    assert_eq!(
        menu,
        [
            "開啟",
            "在新分頁開啟",
            "在終端機開啟",
            "釘選到側欄",
            "-",
            "剪下",
            "複製",
            "加到暫存籃",
            "-",
            "改名",
            "丟到資源回收筒",
            "新增資料夾",
            "-",
            "壓縮 >",
            "-",
            "工具 >",
            "傳送到 >",
            "複製路徑 >",
            "內容",
        ]
    );
    assert!(rows(&menu) <= 15, "{menu:?}");
    assert_eq!(
        app.submenu(SubMenu::Tools),
        [
            "開新視窗",
            "-",
            "建立捷徑",
            "-",
            "計算大小",
            "計算這裡所有資料夾的大小",
            "-",
            "反向選取",
            "選取同類型"
        ]
    );
}

#[gpui_kit::test]
fn several_items_drop_the_single_item_actions(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.keys("ctrl-a");
    app.right_click_item("main.rs");
    let menu = app.menu();
    for gone in [
        "用其他程式開啟",
        "在新分頁開啟",
        "釘選到側欄",
        "在終端機開啟",
    ] {
        assert!(!menu.contains(&gone.to_owned()), "{gone}");
    }
    assert!(menu.contains(&"內容".to_owned()));
    assert!(rows(&menu) <= 15, "{menu:?}");
    let tools = app.submenu(SubMenu::Tools);
    assert!(!tools.contains(&"SHA-256".to_owned()));
    assert!(!tools.contains(&"誰占用這個檔案".to_owned()));
}

#[gpui_kit::test]
fn empty_space_offers_the_folder_itself(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    let view = app.cx.update(|window, _| window.viewport_size());
    let point = gpui_kit::point(view.width / 2., view.height - gpui_kit::px(80.));
    app.press(point, MouseButton::Right, 1);
    assert_eq!(app.selected(), 0, "要按在空白處");
    assert_eq!(
        app.menu(),
        [
            "排序方式 >",
            "分組方式 >",
            "所有資料夾都用這個顯示方式",
            "-",
            "新增 >",
            "在終端機開啟",
            "-",
            "工具 >",
            "複製路徑 >",
            "內容"
        ]
    );
    // 空白處開的選單，鍵盤也要在選單上。
    app.keys("down down down down down");
    assert_eq!(app.cursor().0.as_deref(), Some("在終端機開啟"));
    assert_eq!(app.selected(), 0);
    app.keys("escape");
    assert!(!app.has("context-menu"));
    app.press(point, MouseButton::Right, 1);
    app.click("在終端機開啟");
    assert_eq!(shell.calls(), [ShellCall::Terminal(PROJECT.into())]);
    app.press(point, MouseButton::Right, 1);
    app.click("內容");
    assert_eq!(
        shell.calls()[1],
        ShellCall::Properties(vec![PROJECT.into()])
    );
}

#[gpui_kit::test]
fn programs_and_pictures_get_their_extra_items(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, DOWNLOADS);
    app.right_click_item("setup.exe");
    assert!(app.menu().contains(&"以系統管理員身分執行".to_owned()));
    assert!(!app.submenu(SubMenu::Tools).contains(&"設成桌布".to_owned()));
    app.click("以系統管理員身分執行");
    app.right_click_item("setup.exe");
    app.click("用其他程式開啟");
    let exe = path(DOWNLOADS, "setup.exe");
    assert_eq!(
        shell.calls(),
        [ShellCall::Admin(exe.clone()), ShellCall::OpenWith(exe)]
    );

    app.submit(r"D:\相片");
    let picture = app
        .names()
        .into_iter()
        .find(|n| n.ends_with(".jpg") || n.ends_with(".png"))
        .expect("示範資料要有圖片");
    app.right_click_item(&picture);
    assert!(!app.menu().contains(&"以系統管理員身分執行".to_owned()));
    app.choose("工具", "設成桌布");
    assert_eq!(
        shell.calls()[2],
        ShellCall::Wallpaper(path(r"D:\相片", &picture))
    );
    assert_eq!(app.notice(), "已設成桌布");
}

#[gpui_kit::test]
fn archive_items_follow_the_selection(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, DOWNLOADS);
    app.right_click_item("旅遊照片.zip");
    let menu = app.menu();
    assert_eq!(menu[..2], ["解壓縮", "解壓縮到 >"]);
    assert!(rows(&menu) <= 15, "{menu:?}");
    assert_eq!(
        app.submenu(SubMenu::Extract),
        ["到這裡", "到「旅遊照片」資料夾", "選擇位置…", "看內容"]
    );
    assert_eq!(
        app.submenu(SubMenu::Compress),
        ["壓縮成「旅遊照片.zip」", "壓縮…"]
    );
    app.keys("escape");

    // 一般檔案只有壓縮。
    app.right_click_item("setup.exe");
    let menu = app.menu();
    assert!(!menu.contains(&"解壓縮".to_owned()));
    assert!(menu.contains(&"壓縮…".to_owned()) || menu.contains(&"壓縮 >".to_owned()));
    assert!(rows(&menu) <= 15, "{menu:?}");

    // 多個一起壓：用所在資料夾的名字。
    app.keys("escape ctrl-a");
    app.right_click_item("setup.exe");
    assert!(app.menu().contains(&"壓縮成「Downloads.zip」".to_owned()));
}

fn renamed_to(extension: &'static str) -> Fake {
    let fake = fake();
    *fake.tweak.lock().unwrap() = Some(Box::new(move |entry: &mut Entry| {
        if entry.display.starts_with("簡報 (1") {
            let name = entry.display.replace(".pdf", extension);
            entry.name = name.clone().into();
            entry.location.set_file_name(&name);
            entry.display = name.into();
        }
    }));
    fake
}

#[gpui_kit::test]
fn iso_files_offer_mount_and_unpack(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell_with(cx, renamed_to(".iso"), DOWNLOADS);
    app.right_click_item("簡報 (1).iso");
    let menu = app.menu();
    assert_eq!(menu[..2], ["掛載", "解開到「簡報 (1)」資料夾"]);
    assert!(rows(&menu) <= 15, "{menu:?}");
    app.main.update(&mut app.cx, |m, _| {
        m.files.menu.as_mut().unwrap().mounted = true;
    });
    let menu = app.menu();
    assert_eq!(menu[..2], ["開啟光碟", "退出"]);
    assert!(rows(&menu) <= 15, "{menu:?}");
}

#[gpui_kit::test]
fn several_archives_are_extracted_one_by_one(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell_with(cx, renamed_to(".7z"), DOWNLOADS);
    app.pick("旅遊照片.zip");
    app.click_item("簡報 (1).7z", ctrl());
    let at = app.center("簡報 (1).7z");
    app.press(at, MouseButton::Right, 1);
    assert_eq!(app.menu()[0], "各自解壓縮");
}

/// 雙欄、剪貼簿有東西：第一層不超過 14 列，原有的項目都留在第一層。
/// 壓縮類顯示與不顯示兩種都驗。
#[gpui_kit::test]
fn the_first_level_never_exceeds_fifteen_rows(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell_with(cx, renamed_to(".iso"), DOWNLOADS);
    app.pick("setup.exe");
    app.keys("ctrl-c f9");
    // 切回左欄。
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.tab_mut().active = 0;
        cx.notify();
    });
    app.settle();
    let originals = [
        "剪下",
        "複製",
        "貼上",
        "複製到另一欄",
        "搬移到另一欄",
        "改名",
        "丟到資源回收筒",
        "新增資料夾",
        "加到暫存籃",
    ];
    for archive in [false, true] {
        app.main
            .update(&mut app.cx, |m, _| m.archive_menu = archive);
        app.submit(DOWNLOADS);
        let files = ["setup.exe", "旅遊照片.zip", "簡報 (1).iso", "簡報 (2).pdf"];
        for name in files.into_iter().chain(["*folder"]) {
            if name == "*folder" {
                app.submit(ACTIONS);
                app.right_click_item("子資料夾");
            } else {
                app.right_click_item(name);
            }
            let menu = app.menu();
            assert!(rows(&menu) <= 15, "{archive} {name}: {menu:?}");
            for kept in originals {
                assert!(
                    menu.contains(&kept.to_owned()),
                    "{archive} {name} {kept}: {menu:?}"
                );
            }
            // 收起來的還找得到。
            let mut all = menu.clone();
            for sub in [SubMenu::Tools, SubMenu::Compress] {
                all.extend(app.submenu(sub));
            }
            let mut expected = vec!["內容"];
            if name == "*folder" {
                expected.extend(["在新分頁開啟", "開新視窗", "在終端機開啟", "釘選到側欄"]);
            } else {
                expected.push("用其他程式開啟");
            }
            if name == "setup.exe" {
                expected.push("以系統管理員身分執行");
            }
            if archive {
                expected.push("壓縮…");
            }
            for item in expected {
                assert!(
                    all.contains(&item.to_owned()),
                    "{archive} {name} {item}: {all:?}"
                );
            }
            app.keys("escape");
        }
    }
}

/// 開新視窗、釘選、在終端機開啟最先收進「工具」。
#[gpui_kit::test]
fn the_new_folder_items_fold_first(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, ACTIONS);
    app.keys("f9");
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.tab_mut().active = 0;
        cx.notify();
    });
    app.settle();
    app.right_click_item("子資料夾");
    let menu = app.menu();
    for stays in ["新增資料夾", "複製到另一欄", "搬移到另一欄", "加到暫存籃"]
    {
        assert!(menu.contains(&stays.to_owned()), "{stays}: {menu:?}");
    }
    assert_eq!(app.submenu(SubMenu::Tools)[..2], ["開新視窗", "釘選到側欄"]);
}

/// 「貼上」要在選單打開的那一刻就在位置上，之後不插進來。
#[gpui_kit::test]
fn rows_do_not_move_after_the_menu_opens(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.pick("main.rs");
    app.keys("ctrl-c");
    app.ops.hold_clipboard.store(true, SeqCst);
    app.right_click_item("Cargo.toml");
    assert!(app.menu().contains(&"貼上".to_owned()), "{:?}", app.menu());
}

#[gpui_kit::test]
fn send_to_opened_by_keyboard_lands_on_the_first_target(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    shell.hold_targets.store(true, SeqCst);
    app.right_click_item("main.rs");
    for _ in 0..30 {
        if app.cursor().0.as_deref() == Some("sub-傳送到") {
            break;
        }
        app.keys("down");
    }
    app.keys("right");
    assert_eq!(app.open_sub(), Some(SubMenu::SendTo));
    app.keys("down up");
    assert_eq!(app.open_sub(), Some(SubMenu::SendTo), "載入中不可以被收掉");
    let sender = shell.targets.lock().unwrap()[0].clone();
    sender
        .try_send(Ok(vec![fm_core::shell::SendTarget {
            name: "文件".into(),
            path: r"C:\demo\SendTo\文件".into(),
        }]))
        .unwrap();
    app.settle();
    assert_eq!(app.cursor().1.as_deref(), Some("send-0"));
    app.keys("enter");
    assert!(matches!(shell.calls().last(), Some(ShellCall::SendTo(..))));
}

#[gpui_kit::test]
fn hovering_still_opens_after_the_keyboard_was_there(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    // 鍵盤移到有子選單的列。
    for _ in 0..30 {
        if app.cursor().0.as_deref() == Some("sub-工具") {
            break;
        }
        app.keys("down");
    }
    app.hover_on("sub-工具");
    app.advance(400);
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    // Esc、← 收起後，滑鼠在那一列上還是打得開。
    for key in ["escape", "left"] {
        app.keys(key);
        assert_eq!(app.open_sub(), None);
        app.hover_on("sub-工具");
        app.advance(400);
        assert_eq!(app.open_sub(), Some(SubMenu::Tools), "{key}");
    }
}

#[gpui_kit::test]
fn window_shortcuts_close_the_menu_first(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    for key in ["ctrl-l", "ctrl-f", "ctrl-shift-f", "f9", "ctrl-h"] {
        app.right_click_item("main.rs");
        app.keys(key);
        assert!(app.read(|m| m.files.menu.is_none()), "{key}");
        assert!(!app.has("context-menu"), "{key}");
        let focused = app.cx.update(|window, cx| window.focused(cx).is_some());
        assert!(focused, "{key}");
        match key {
            "ctrl-l" => assert!(app.read(|m| m.address_editing)),
            "f9" => assert!(app.read(|m| m.ws.tab().dual) && app.list_has_focus()),
            "ctrl-h" => assert!(app.read(|m| m.ws.show_hidden()) && app.list_has_focus()),
            _ => {}
        }
        // 回到清單，下一輪用。
        app.main.update_in(&mut app.cx, |m, w, cx| {
            m.address_editing = false;
            if m.ws.tab().dual {
                m.toggle_dual(w, cx);
            }
            m.focus_pane(w, cx);
        });
        app.settle();
    }
}

/// 算完之後才打字：不靠整個畫面重畫，結果要自己出現。
#[gpui_kit::test]
fn the_hash_verdict_follows_typing(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    app.choose("工具", "SHA-256");
    for (typed, id) in [(DEMO_DIGEST, "verdict-same"), ("abc", "verdict-unreadable")] {
        app.cx.simulate_keystrokes("ctrl-a");
        app.cx.simulate_input(typed);
        app.cx.run_until_parked();
        let shown = app.cx.update(|window, _| window.try_find(id).is_some());
        assert!(shown, "{id}");
    }
}

#[gpui_kit::test]
fn folder_items_call_the_shell_with_the_whole_path(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, ACTIONS);
    let odd = "中文 a;b & c'd";
    app.outside(Request::CreateFolder {
        parent: ACTIONS.into(),
        name: odd.into(),
    });
    let folder = path(ACTIONS, odd);
    app.right_click_item(odd);
    app.click("在終端機開啟");
    // 有壓縮項目時放不下，「開新視窗」收進「工具」。
    app.right_click_item(odd);
    app.choose("工具", "開新視窗");
    app.right_click_item(odd);
    app.click("內容");
    app.right_click_item(odd);
    app.choose("工具", "建立捷徑");
    assert_eq!(app.notice(), "已建立 1 個捷徑");
    assert_eq!(
        shell.calls(),
        [
            ShellCall::Terminal(folder.clone()),
            ShellCall::Window(folder.clone()),
            ShellCall::Properties(vec![folder.clone()]),
            ShellCall::Shortcuts(vec![folder.clone()]),
        ]
    );
    app.right_click_item(odd);
    app.choose("複製路徑", "完整路徑");
    assert_eq!(app.clipboard_text(), folder.to_string_lossy());
    app.right_click_item(odd);
    app.choose("複製路徑", "檔名");
    assert_eq!(app.clipboard_text(), odd);
}

#[gpui_kit::test]
fn name_and_stem_can_be_copied(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.right_click_item("Cargo.toml");
    app.choose("複製路徑", "不含副檔名");
    assert_eq!(app.clipboard_text(), "Cargo");
    app.right_click_item("Cargo.toml");
    app.choose("複製路徑", "檔名");
    assert_eq!(app.clipboard_text(), "Cargo.toml");
    assert_eq!(app.notice(), "已複製 1 個檔名");
}

#[gpui_kit::test]
fn new_tab_and_pin_use_the_existing_features(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, ACTIONS);
    app.right_click_item("子資料夾");
    app.click("在新分頁開啟");
    assert_eq!(app.read(|m| m.ws.tabs().len()), 2);
    assert_eq!(app.read(|m| m.ws.active_index()), 0, "目前的分頁不動");
    app.right_click_item("子資料夾");
    app.click("釘選到側欄");
    assert_eq!(app.read(|m| m.settings.pins.len()), 1);
    app.right_click_item("子資料夾");
    app.click("從側欄取消釘選");
    assert_eq!(app.read(|m| m.settings.pins.len()), 0);
}

#[gpui_kit::test]
fn send_to_is_read_only_when_its_submenu_opens(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    assert!(shell.calls().is_empty(), "打開選單不讀任何東西");
    app.click("sub-傳送到");
    assert_eq!(shell.calls(), [ShellCall::Targets]);
    app.hover_on("sub-工具");
    app.advance(500);
    app.hover_on("sub-傳送到");
    app.advance(500);
    assert_eq!(shell.calls().len(), 1, "同一個選單只讀一次");
    app.click("send-1");
    assert_eq!(
        shell.calls()[1],
        ShellCall::SendTo("文件".into(), vec![path(PROJECT, "main.rs")])
    );
}

#[gpui_kit::test]
fn a_cancelled_system_window_says_nothing(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, DOWNLOADS);
    *shell.fail.lock().unwrap() = Some(FmError {
        kind: ErrorKind::Other,
        message: "使用者取消了".into(),
        code: Some(1223),
    });
    app.right_click_item("setup.exe");
    app.click("以系統管理員身分執行");
    assert_eq!(app.notice(), "");
    *shell.fail.lock().unwrap() = Some(FmError {
        kind: ErrorKind::AccessDenied,
        message: "沒有權限".into(),
        code: Some(5),
    });
    app.right_click_item("setup.exe");
    app.click("用其他程式開啟");
    assert!(app.notice().starts_with("開啟失敗"), "{}", app.notice());
}

#[gpui_kit::test]
fn submenus_open_on_hover_and_close_when_leaving(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    app.hover_on("sub-工具");
    assert_eq!(app.open_sub(), None, "停一下才展開");
    app.advance(300);
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    assert!(app.has("context-submenu"));
    // 移進子選單：不收。
    app.hover_on("建立捷徑");
    app.advance(600);
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    // 移到一般列：收掉。
    app.hover_on("複製");
    app.advance(600);
    assert_eq!(app.open_sub(), None);
    // 移到另一個子選單：換過去。
    app.hover_on("sub-複製路徑");
    app.advance(600);
    assert_eq!(app.open_sub(), Some(SubMenu::CopyPath));
}

#[gpui_kit::test]
fn the_keyboard_walks_both_levels(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    app.keys("down");
    assert_eq!(app.cursor().0.as_deref(), Some("開啟"));
    app.keys("up");
    assert_eq!(app.cursor().0.as_deref(), Some("內容"), "到頭了繞回去");
    app.keys("up up up");
    assert_eq!(app.cursor().0.as_deref(), Some("sub-工具"));
    app.keys("right");
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    assert_eq!(app.cursor().1.as_deref(), Some("SHA-256"));
    app.keys("down");
    assert_eq!(app.cursor().1.as_deref(), Some("誰占用這個檔案"));
    app.keys("left");
    assert_eq!(app.open_sub(), None);
    assert_eq!(app.cursor().0.as_deref(), Some("sub-工具"));
    app.keys("enter");
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    // Esc 一層一層關。
    app.keys("escape");
    assert_eq!(app.open_sub(), None);
    assert!(app.has("context-menu"));
    app.keys("escape");
    assert!(!app.has("context-menu"));
    assert!(app.list_has_focus());
    assert!(shell.calls().is_empty());

    app.right_click_item("main.rs");
    app.keys("down down enter");
    assert!(!app.has("context-menu"));
    assert_eq!(
        shell.calls(),
        [ShellCall::OpenWith(path(PROJECT, "main.rs"))]
    );
    assert!(app.list_has_focus());
}

#[gpui_kit::test]
fn menus_stay_inside_the_window(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    app.cx
        .simulate_resize(gpui_kit::size(gpui_kit::px(620.), gpui_kit::px(300.)));
    app.settle();
    let view = app.cx.update(|window, _| window.viewport_size());
    let row = "item-0-0".to_owned();
    let row = app.bounds_of(row);
    let at = gpui_kit::point(view.width - gpui_kit::px(40.), row.center().y);
    app.press(at, MouseButton::Right, 1);
    app.keys("up up up up right");
    assert_eq!(app.open_sub(), Some(SubMenu::Tools));
    let menu = app.bounds_of("context-menu");
    let sub = app.bounds_of("context-submenu");
    for area in [menu, sub] {
        assert!(
            area.left() >= gpui_kit::px(0.) && area.right() <= view.width,
            "{area:?} {view:?}"
        );
        assert!(
            area.top() >= gpui_kit::px(0.) && area.bottom() <= view.height,
            "{area:?} {view:?}"
        );
    }
    assert!(
        sub.right() <= menu.left() + gpui_kit::px(6.),
        "右邊放不下就往左開：{menu:?} {sub:?}"
    );
}

#[gpui_kit::test]
fn submenu_moves_the_main_menu_before_overlapping(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, PROJECT);
    for width in [510., 360., 260.] {
        app.cx
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(330.)));
        app.settle();
        let row = app.bounds_of("item-0-0");
        let at = gpui_kit::point(row.left() + gpui_kit::px(8.), row.center().y);
        app.press(at, MouseButton::Right, 1);
        app.keys("up up up up right");
        assert_eq!(app.open_sub(), Some(SubMenu::Tools));
        let menu = app.bounds_of("context-menu");
        let sub = app.bounds_of("context-submenu");
        assert!(menu.left() >= gpui_kit::px(0.) && sub.right() <= gpui_kit::px(width));
        if width >= 480. {
            assert!(sub.left() >= menu.right() || sub.right() <= menu.left());
        } else {
            assert!(sub.left() - menu.left() >= gpui_kit::px(48.));
        }
        app.keys("escape escape");
    }
}

#[gpui_kit::test]
fn the_hash_window_compares_copies_and_cancels(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    shell.hold_hash.store(true, SeqCst);
    app.right_click_item("main.rs");
    app.choose("工具", "SHA-256");
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Hash(_)))));
    assert!(app.has("hash-progress"));
    assert!(!app.has("hash-copy"));
    let sender = shell.hashes.lock().unwrap()[0].clone();
    sender
        .try_send(HashEvent::Progress {
            done: 50,
            total: 100,
        })
        .unwrap();
    app.settle();
    app.keys("escape");
    assert!(app.read(|m| m.files.dialog.is_none()));
    assert!(sender.is_closed(), "關掉就丟掉接收端，後端才會停");
    assert!(app.list_has_focus());

    shell.hold_hash.store(false, SeqCst);
    app.right_click_item("main.rs");
    app.choose("工具", "SHA-256");
    assert!(app.has("hash-value"));
    assert_eq!(app.verdict(), None);
    app.type_text(&DEMO_DIGEST.to_uppercase());
    assert_eq!(app.verdict(), Some(Compared::Same));
    app.keys("ctrl-a");
    app.type_text(&"0".repeat(64));
    assert_eq!(app.verdict(), Some(Compared::Different));
    app.keys("ctrl-a");
    app.type_text("abc");
    assert_eq!(app.verdict(), Some(Compared::Unreadable));
    app.click("hash-copy");
    assert_eq!(app.clipboard_text(), DEMO_DIGEST);
}

use fm_app::main_view::tools::{Compared, HolderState};

impl App {
    fn verdict(&mut self) -> Option<Compared> {
        self.main.read_with(&self.cx, |m, cx| {
            let Some(Dialog::Hash(form)) = &m.files.dialog else {
                panic!("沒有雜湊視窗");
            };
            form.compared(&form.expected.read(cx).value())
        })
    }

    fn holders(&mut self) -> String {
        self.read(|m| {
            let Some(Dialog::Holders(form)) = &m.files.dialog else {
                panic!("沒有視窗");
            };
            match &form.state {
                HolderState::Looking => "查詢中".into(),
                HolderState::Found(found) => format!("{}", found.len()),
                HolderState::Failed(why) => why.to_string(),
            }
        })
    }
}

#[gpui_kit::test]
fn holders_tells_nobody_apart_from_could_not_look(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    app.right_click_item("main.rs");
    app.choose("工具", "誰占用這個檔案");
    assert_eq!(app.holders(), "1");
    *shell.holders.lock().unwrap() = Ok(Vec::<Holder>::new());
    app.click("holders-again");
    assert_eq!(app.holders(), "0");
    *shell.holders.lock().unwrap() = Err(FmError {
        kind: ErrorKind::AccessDenied,
        message: "沒有權限存取".into(),
        code: Some(5),
    });
    app.click("holders-again");
    assert!(app.holders().contains("沒有權限"), "{}", app.holders());
    app.click("dialog-cancel");
    assert!(app.list_has_focus());
}

#[gpui_kit::test]
fn holders_ignores_repeated_queries_and_drops_a_cancelled_reply(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, PROJECT);
    let (old, pending) = async_channel::bounded(1);
    *shell.holder_reply.lock().unwrap() = Some(pending);
    app.right_click_item("main.rs");
    app.choose("工具", "誰占用這個檔案");
    assert_eq!(app.holders(), "查詢中");
    app.click("holders-again");
    assert_eq!(
        shell.calls(),
        [ShellCall::Holders(path(PROJECT, "main.rs"))]
    );

    app.click("dialog-cancel");
    let (fresh, pending) = async_channel::bounded(1);
    *shell.holder_reply.lock().unwrap() = Some(pending);
    app.right_click_item("main.rs");
    app.choose("工具", "誰占用這個檔案");
    assert!(old.try_send(Ok(Vec::new())).is_err());
    app.settle();
    assert_eq!(app.holders(), "查詢中");
    fresh.try_send(Ok(Vec::new())).unwrap();
    app.settle();
    assert_eq!(app.holders(), "0");
}

#[gpui_kit::test]
fn a_second_window_leaves_the_saved_tabs_alone(cx: &mut TestAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/testdata/menu")
        .join(format!("second-window-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    let store = Store::new(&folder);
    let mut first = fm_core::workspace::Workspace::new(&[], 0, false);
    first.pane_mut().location = Location::Folder(PROJECT.into());
    first.open_tab(Location::Folder(DOWNLOADS.into()), true);
    let settings = fm_core::settings::Settings {
        tabs: first.saved_tabs(),
        active_tab: 1,
        ..Default::default()
    };
    store.save(&settings).unwrap();

    let fake = fake();
    let ops = Arc::new(files::FakeOps::new(fake.demo.file_ops()));
    let mut app = open_tuned(
        cx,
        fake,
        ops,
        true,
        Some(ACTIONS),
        Some(folder.clone()),
        |_, options| options.secondary = true,
    );
    assert_eq!(app.read(|m| m.ws.tabs().len()), 1, "只開指定的資料夾");
    app.main.update_in(&mut app.cx, |m, w, cx| {
        m.request_close(w, cx);
    });
    assert_eq!(store.load().unwrap().0.tabs, settings.tabs);
}

#[gpui_kit::test]
fn the_built_in_keys_do_what_explorer_does(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, ACTIONS);
    let calls = || shell.calls.lock().unwrap().clone();
    app.keys("ctrl-n");
    assert_eq!(calls(), [ShellCall::Window(ACTIONS.into())]);
    // 沒選東西是目前資料夾的內容。
    app.keys("alt-enter");
    assert_eq!(calls()[1], ShellCall::Properties(vec![ACTIONS.into()]));
    let first = app.names()[0].clone();
    app.keys("down alt-enter");
    assert_eq!(
        calls()[2],
        ShellCall::Properties(vec![path(ACTIONS, &first)])
    );
    for key in ["menu", "shift-f10"] {
        app.keys(key);
        assert!(app.menu().contains(&"內容".to_owned()), "{key}");
        app.keys("escape");
    }
    for key in ["alt-d", "f4"] {
        app.keys(key);
        assert!(app.read(|m| m.address_editing), "{key}");
        app.keys("escape");
    }
    for key in ["f3", "ctrl-e"] {
        app.keys(key);
        app.type_text("a");
        assert_eq!(app.filter_text(), "a", "{key}");
        app.keys("escape");
    }
}

#[gpui_kit::test]
fn blank_space_sorts_and_makes_new_files(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, ACTIONS);
    let blank = |app: &mut App| {
        app.keys("escape");
        app.keys("menu");
    };
    let before = app.names();
    blank(&mut app);
    app.click("sub-排序方式");
    app.click("遞減");
    assert_ne!(app.names(), before);
    assert!(app.read(|m| m.ws.pane().listing.sort().descending));
    blank(&mut app);
    app.click("sub-排序方式");
    app.click("大小");
    assert!(app.read(|m| m.ws.pane().listing.sort().column == SortColumn::Size));

    blank(&mut app);
    app.click("sub-新增");
    assert_eq!(
        app.submenu(SubMenu::New)[..2],
        ["資料夾".to_owned(), "文字文件".to_owned()]
    );
    app.click("文字文件");
    assert!(app.names().contains(&"新增 文字文件.txt".to_owned()));
    // 建好直接改名，打字只換主檔名。
    app.type_text("筆記");
    app.keys("enter");
    assert!(app.names().contains(&"筆記.txt".to_owned()));
}
