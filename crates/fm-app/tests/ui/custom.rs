//! 自訂右鍵指令：設定視窗、右鍵上的「自訂指令」、實際交給程式的參數。

use fm_app::demo::{DemoShell, ShellCall};
use fm_app::main_view::SubMenu;
use fm_core::custom::CustomCommand;

use super::menu::{DOWNLOADS, open_shell};
use super::*;

fn command(id: u64, name: &str, args: &[&str], extensions: &str) -> CustomCommand {
    CustomCommand {
        id,
        name: name.into(),
        program: r"C:\Tools\tool.exe".into(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        extensions: extensions.into(),
    }
}

fn give(app: &mut App, commands: Vec<CustomCommand>) {
    app.main
        .update(&mut app.cx, |m, _| m.settings.custom_commands = commands);
}

fn ran(shell: &DemoShell) -> Vec<Vec<String>> {
    shell
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ShellCall::Custom { args, .. } => Some(
                args.iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_menu_lists_only_what_fits_and_passes_each_file_separately(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, DOWNLOADS);
    give(
        &mut app,
        vec![
            command(1, "送去處理", &["-i", "{files}", "--to={folder}"], ""),
            command(2, "只給圖片", &["{files}"], "jpg png"),
        ],
    );
    app.right_click_item("setup.exe");
    let shown = app.menu();
    assert!(shown.contains(&"自訂指令 >".to_owned()), "{shown:?}");
    assert_eq!(app.submenu(SubMenu::Custom), ["送去處理"]);
    app.click("sub-自訂指令");
    app.click("custom-1");
    let file = Path::new(DOWNLOADS).join("setup.exe");
    assert_eq!(
        ran(&shell),
        [vec![
            "-i".to_owned(),
            file.to_string_lossy().into_owned(),
            format!("--to={DOWNLOADS}"),
        ]]
    );
}

#[gpui_kit::test]
fn without_commands_the_menu_is_as_before(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, DOWNLOADS);
    app.right_click_item("setup.exe");
    assert!(!app.menu().contains(&"自訂指令 >".to_owned()));
}

#[gpui_kit::test]
fn a_command_is_added_edited_and_removed_from_settings(cx: &mut TestAppContext) {
    let (mut app, _) = open_shell(cx, DOWNLOADS);
    app.click("help-button");
    app.click("設定（Language）");
    app.click("command-add");
    // 什麼都沒填：說明原因，視窗不關。
    app.click("command-save");
    assert!(app.has("command-save"));

    app.click("command-cancel");
    assert!(app.has("command-add"), "回到設定視窗");

    give(&mut app, vec![command(7, "舊的", &["{files}"], "")]);
    app.main.update(&mut app.cx, |_, cx| cx.notify());
    app.settle();
    app.cx
        .update(|window, cx| window.click(("command-edit", 0usize), cx));
    app.settle();
    app.click("command-save");
    assert!(app.has("command-add"));
    let kept = app.read(|m| m.settings.custom_commands.clone());
    assert_eq!(kept, [command(7, "舊的", &["{files}"], "")]);

    app.cx
        .update(|window, cx| window.click(("command-remove", 0usize), cx));
    app.settle();
    assert!(app.read(|m| m.settings.custom_commands.is_empty()));
}

#[gpui_kit::test]
fn the_function_search_lists_and_runs_custom_commands(cx: &mut TestAppContext) {
    let (mut app, shell) = open_shell(cx, DOWNLOADS);
    give(&mut app, vec![command(1, "送去處理", &["{files}"], "")]);
    app.click_item("setup.exe", ClickOptions::new());
    app.keys("ctrl-shift-p");
    app.type_text("送去處理");
    let main = app.main.clone();
    let found: Vec<String> = app.cx.update(|_, cx| {
        let items = main.read(cx).quick_items(cx);
        items.into_iter().map(|i| i.name).collect()
    });
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("自訂指令"), "{found:?}");
    app.keys("enter");
    let file = Path::new(DOWNLOADS).join("setup.exe");
    assert_eq!(ran(&shell), [vec![file.to_string_lossy().into_owned()]]);
}
