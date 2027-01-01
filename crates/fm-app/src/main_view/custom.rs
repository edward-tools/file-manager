//! 自訂右鍵指令：設定視窗裡的清單與編輯視窗、右鍵上的項目、啟動。
//!
//! 只有使用者的操作走得到這裡；AI 介面沒有任何一項讀、寫或執行它。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::custom::{CustomCommand, Problem};
use fm_core::t;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::*;

use super::Main;
use super::menu::MenuRow;
use super::{Dialog, Menu, MenuCommand};

/// 「新增／編輯指令」視窗。
pub struct CommandForm {
    /// 0 是新的。
    pub id: u64,
    pub name: Entity<InputState>,
    pub program: Entity<InputState>,
    /// 一行一個參數。
    pub args: Entity<TextareaState>,
    pub extensions: Entity<InputState>,
    pub error: Option<SharedString>,
}

fn problem_text(problem: Problem) -> &'static str {
    match problem {
        Problem::NoName => t!(app_settings::command_no_name),
        Problem::Relative => t!(app_settings::command_relative),
        Problem::Cmd => t!(app_settings::command_cmd),
        Problem::NotProgram => t!(app_settings::command_not_program),
        Problem::PowerShell => t!(app_settings::command_powershell),
        Problem::FilesNotAlone => t!(app_settings::command_files_alone),
    }
}

/// 「複製為路徑」貼上來的帶引號。
fn unquoted(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
}

impl Main {
    /// 右鍵「自訂指令」裡的列。
    pub(super) fn custom_rows(&self, menu: &Menu) -> Vec<MenuRow> {
        if !menu.shell || menu.results || menu.remote.is_some() || self.in_bin(menu.pane) {
            return Vec::new();
        }
        let items: Vec<(PathBuf, bool)> = menu
            .items
            .iter()
            .map(|(path, kind)| (path.clone(), *kind != fm_core::api::EntryKind::File))
            .collect();
        self.settings
            .custom_commands
            .iter()
            .filter(|c| c.applies(&items, menu.folder.as_deref()))
            .map(|command| {
                let run = MenuCommand::Custom(command.id);
                let mut row = self.row(menu, run, &command.name, "");
                // 名稱可以一樣。
                row.id = format!("custom-{}", command.id).into();
                row.label = crate::ui::fit_middle(&command.name, 240.).into();
                row
            })
            .collect()
    }

    pub(super) fn run_custom(&mut self, id: u64, menu: &Menu, cx: &mut Context<Self>) {
        let found = self.settings.custom_commands.iter().find(|c| c.id == id);
        let (Some(command), Some(shell)) = (found, self.shell.clone()) else {
            return;
        };
        let files: Vec<PathBuf> = menu.items.iter().map(|(path, _)| path.clone()).collect();
        let args = command.arguments(&files, menu.folder.as_deref());
        let folder = menu
            .folder
            .as_deref()
            .or_else(|| files.first().and_then(|f| f.parent()));
        let reply = shell.run_custom(command.program.as_ref(), &args, folder);
        self.shell_reply(t!(app_tools::shell::not_run), reply, |()| None, cx);
    }

    /// 從設定視窗換到編輯視窗。`id` 是 0 就是新增。
    pub(crate) fn edit_command(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Settings)) {
            return;
        }
        let old = self.settings.custom_commands.iter().find(|c| c.id == id);
        let old = old.cloned().unwrap_or_default();
        let mut input = |value: &str, hint: &'static str| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(hint);
                input.set_value(value.to_owned(), window, cx);
                input
            })
        };
        let name = input(&old.name, "");
        let program = input(&old.program, r"C:\…\program.exe");
        let extensions = input(&old.extensions, t!(app_settings::command_any_type));
        let args = cx.new(|cx| {
            let mut args = TextareaState::new(window, cx);
            args.set_value(old.args.join("\n"), window, cx);
            args
        });
        name.update(cx, |input, cx| input.focus(window, cx));
        self.files.dialog = Some(Dialog::Command(Box::new(CommandForm {
            id: old.id,
            name,
            program,
            args,
            extensions,
            error: None,
        })));
        cx.notify();
    }

    /// 「瀏覽…」：選程式。
    pub(crate) fn pick_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Command(form)) = &self.files.dialog else {
            return;
        };
        let input = form.program.clone();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(found))) = picked.await
                && let Some(program) = found.first()
            {
                let text = program.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |input, window, cx| input.set_value(text, window, cx));
            }
        })
        .detach();
    }

    pub(crate) fn save_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Command(form)) = &mut self.files.dialog else {
            return;
        };
        let args = form.args.read(cx).value().to_string();
        let mut command = CustomCommand {
            id: form.id,
            name: form.name.read(cx).value().trim().to_owned(),
            program: unquoted(&form.program.read(cx).value()).to_owned(),
            // 空行不算一個參數。
            args: args
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            extensions: form.extensions.read(cx).value().trim().to_owned(),
        };
        if let Some(problem) = command.problem() {
            form.error = Some(problem_text(problem).into());
            cx.notify();
            return;
        }
        let list = &mut self.settings.custom_commands;
        match list.iter_mut().find(|c| c.id == command.id) {
            Some(old) => *old = command,
            None => {
                // 兩個視窗各自新增也不會撞號。
                let now = SystemTime::now().duration_since(UNIX_EPOCH);
                command.id = now.map_or(1, |d| d.as_nanos() as u64);
                list.push(command);
            }
        }
        self.save_soon(cx);
        self.back_to_settings(window, cx);
    }

    pub(crate) fn remove_command(&mut self, id: u64, cx: &mut Context<Self>) {
        self.settings.custom_commands.retain(|c| c.id != id);
        self.save_soon(cx);
        cx.notify();
    }

    pub(crate) fn back_to_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.files.dialog, Some(Dialog::Command(_))) {
            self.files.dialog = Some(Dialog::Settings);
            self.files.dialog_focus.focus(window, cx);
            cx.notify();
        }
    }
}
