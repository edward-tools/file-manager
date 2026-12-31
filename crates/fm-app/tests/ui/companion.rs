//! 跟工作管理員互通與 `--select` 開到指定檔案。工作管理員是示範的 `Shell` 假裝的。

use fm_app::demo::{DemoShell, ShellCall};
use fm_app::main_view::Dialog;
use fm_core::shell::Holder;

use super::*;

const ACTIONS: &str = r"D:\動作測試";
const TM: &str = r"C:\demo\tm.exe";
const CREATED: u64 = 133_800_000_000_000_000;

fn open_tm(cx: &mut TestAppContext, start: &str, installed: bool) -> (App, Arc<DemoShell>) {
    let shell = Arc::new(DemoShell::default());
    if installed {
        *shell.task_manager.lock().unwrap() = Some(TM.into());
    }
    let given = shell.clone();
    let app = open_extra(cx, start, None, move |_, options| {
        options.shell = Some(given)
    });
    (app, shell)
}

fn launched(shell: &DemoShell) -> Vec<ShellCall> {
    shell
        .calls()
        .into_iter()
        .filter(|c| matches!(c, ShellCall::TaskManager(..)))
        .collect()
}

fn selected_item() -> ShellCall {
    ShellCall::TaskManager(TM.into(), 4321, CREATED)
}

fn two_holders() -> Vec<Holder> {
    [(4321, "甲"), (99, "乙")]
        .map(|(pid, name)| Holder {
            pid,
            name: name.into(),
            created: CREATED + u64::from(pid),
        })
        .into()
}

impl App {
    fn holders_of(&mut self, name: &str) {
        self.right_click_item(name);
        self.choose("工具", "誰占用這個檔案");
    }

    fn delete_busy_file(&mut self) {
        self.pick("使用中.docx");
        self.keys("delete");
        self.settle();
    }

    fn has_nth(&mut self, id: &'static str, index: usize) -> bool {
        self.cx
            .update(|window, _| window.try_find((id, index)).is_some())
    }

    fn click_nth(&mut self, id: &'static str, index: usize) {
        self.cx.update(|window, cx| window.click((id, index), cx));
        self.settle();
    }

    fn select_from_outside(&mut self, item: &str) {
        let main = self.main.clone();
        let item = PathBuf::from(item);
        self.cx.update(|window, cx| {
            main.update(cx, |main, cx| main.open_and_select(item, window, cx));
        });
        self.settle();
    }

    fn tab_count(&mut self) -> usize {
        self.read(|m| m.ws.tabs().len())
    }
}

#[gpui_kit::test]
fn nothing_about_the_task_manager_shows_without_one(cx: &mut TestAppContext) {
    let (mut app, _) = open_tm(cx, ACTIONS, false);
    app.holders_of("使用中.docx");
    assert!(!app.has_nth("holder-task-manager", 0));
    app.click("dialog-cancel");
    app.delete_busy_file();
    assert!(app.has_nth("report-close", 0));
    assert!(!app.has_nth("report-who", 0));
}

#[gpui_kit::test]
fn each_holder_row_opens_the_task_manager_on_that_program(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, ACTIONS, true);
    *shell.holders.lock().unwrap() = Ok(two_holders());
    app.holders_of("使用中.docx");
    app.click_nth("holder-task-manager", 1);
    assert_eq!(
        launched(&shell),
        [ShellCall::TaskManager(TM.into(), 99, CREATED + 99)]
    );
}

#[gpui_kit::test]
fn the_button_beside_a_busy_report_goes_straight_to_the_only_holder(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, ACTIONS, true);
    app.delete_busy_file();
    app.click_nth("report-who", 0);
    assert_eq!(launched(&shell), [selected_item()]);
    assert!(app.read(|m| m.files.dialog.is_none()));
    // 不自動重試。
    assert_eq!(app.ops.started_count(), 1);
}

#[gpui_kit::test]
fn several_holders_are_listed_instead(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, ACTIONS, true);
    *shell.holders.lock().unwrap() = Ok(two_holders());
    app.delete_busy_file();
    app.click_nth("report-who", 0);
    assert!(launched(&shell).is_empty());
    assert!(app.read(|m| matches!(m.files.dialog, Some(Dialog::Holders(_)))));
    assert!(app.has_nth("holder-task-manager", 1));
}

#[gpui_kit::test]
fn a_busy_rename_offers_the_button_beside_the_box(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, ACTIONS, true);
    app.pick("使用中.docx");
    app.keys("f2 ctrl-a");
    app.type_text("新名字.docx");
    app.keys("enter");
    app.settle();
    assert!(app.has("rename-note"));
    app.click("rename-who");
    assert_eq!(launched(&shell), [selected_item()]);
    // 框與打的字還在，可以再按 Enter 重試。
    assert!(app.has("rename-note"));
}

#[gpui_kit::test]
fn the_task_manager_is_looked_for_again_at_most_every_half_minute(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, ACTIONS, false);
    let come_back = |app: &mut App| {
        app.cx.deactivate_window();
        app.settle();
        app.cx.update(|window, _| window.activate_window());
        app.settle();
    };
    *shell.task_manager.lock().unwrap() = Some(TM.into());
    come_back(&mut app);
    assert!(!app.read(|m| m.has_task_manager()));
    app.advance(31_000);
    come_back(&mut app);
    assert!(app.read(|m| m.has_task_manager()));
}

#[gpui_kit::test]
fn selecting_from_outside_reuses_the_open_tab_or_adds_one(cx: &mut TestAppContext) {
    let (mut app, shell) = open_tm(cx, PROJECT, false);
    let tabs = app.tab_count();
    app.select_from_outside(r"D:\動作測試\使用中.DOCX");
    assert_eq!(app.tab_count(), tabs + 1);
    assert_eq!(app.location(), ACTIONS);
    assert_eq!(app.selected_names(), ["使用中.docx"]);
    // 原本那一頁的資料夾：切回去，不再開。資料夾就是選好那個資料夾。
    app.select_from_outside(r"D:\專案\網站\tools");
    assert_eq!(app.tab_count(), tabs + 1);
    assert_eq!(app.location(), PROJECT);
    assert_eq!(app.selected_names(), ["tools"]);
    // 只選取：沒有開啟、沒有做任何動作。
    assert!(shell.calls().is_empty());
    assert_eq!(app.ops.started_count(), 0);
}
