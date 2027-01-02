//! 右鍵選單的 Windows 功能：叫 `Shell` 做事、SHA-256 與「誰占用」兩個視窗。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use fm_core::api::{EntryKind, FmError, Reply};
use fm_core::format::error_text;
use fm_core::net::{Login, RemotePath, is_putty_key, ssh_arguments};
use fm_core::shell::{CANCELLED, HashEvent, Holder, SendTarget, sha256_in};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::menu::name_of;
use super::{Dialog, Main};

#[derive(Clone, Debug)]
pub enum HashState {
    Running { done: u64, total: u64 },
    Done(SharedString),
    Failed(SharedString),
}

pub struct HashForm {
    pub file: PathBuf,
    pub state: HashState,
    /// 貼上要比對的值。
    pub expected: Entity<InputState>,
    /// 丟掉就丟掉 `Receiver`，後端停止計算。
    pub(crate) _task: Task<()>,
    /// 比對值改了就重畫。
    pub(crate) _typed: Subscription,
}

/// 比對的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compared {
    Same,
    Different,
    /// 貼上的不是 SHA-256。
    Unreadable,
}

impl HashForm {
    /// 沒貼東西或還沒算完是 `None`。
    pub fn compared(&self, typed: &str) -> Option<Compared> {
        if typed.trim().is_empty() {
            return None;
        }
        let HashState::Done(digest) = &self.state else {
            return None;
        };
        Some(match sha256_in(typed) {
            None => Compared::Unreadable,
            Some(expected) if expected == digest.as_ref() => Compared::Same,
            Some(_) => Compared::Different,
        })
    }
}

#[derive(Clone, Debug)]
pub enum HolderState {
    Looking,
    /// 空的代表沒有程式占用。
    Found(Vec<Holder>),
    Failed(SharedString),
}

pub struct HoldersForm {
    pub file: PathBuf,
    pub state: HolderState,
    query: Rc<()>,
    pub(crate) _task: Task<()>,
}

impl Main {
    /// 等 `Shell` 做完：失敗才說（使用者自己取消的不說）。
    pub(crate) fn shell_reply<T: Send + 'static>(
        &mut self,
        what: &'static str,
        reply: Reply<T>,
        done: impl FnOnce(T) -> Option<String> + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let Ok(result) = reply.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| match result {
                Ok(value) => {
                    if let Some(text) = done(value) {
                        main.say(text, cx);
                    }
                }
                Err(FmError {
                    code: Some(CANCELLED),
                    ..
                }) => {}
                Err(error) => main.say(
                    fm_core::t!(app_tools::shell::failed(&what, &error_text(&error))),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(crate) fn open_terminal(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.clone() {
            let reply = shell.open_terminal(folder);
            self.shell_reply(
                fm_core::t!(app_tools::shell::terminal),
                reply,
                |()| None,
                cx,
            );
        }
    }

    /// 遠端分頁：用 `ssh` 連到那台主機，停在 `folder`。密碼在終端機裡自己打。
    pub(crate) fn open_ssh_terminal(
        &mut self,
        site: &str,
        folder: &RemotePath,
        cx: &mut Context<Self>,
    ) {
        let home = self.net.homes.get(site).cloned();
        let mut found = self.site(site).cloned();
        if let Some(site) = &mut found
            && matches!(&site.login, Login::Key(file) if is_putty_key(file))
        {
            site.login = Login::Agent;
            self.say(fm_core::t!(app_tools::shell::putty_key).to_owned(), cx);
        }
        let args = found.and_then(|site| ssh_arguments(&site, Some(folder), home.as_ref()));
        if let (Some(shell), Some(args)) = (self.shell.clone(), args) {
            let reply = shell.open_ssh(args);
            self.shell_reply(
                fm_core::t!(app_tools::shell::terminal),
                reply,
                |()| None,
                cx,
            );
        }
    }

    /// `beside`：這個視窗的左上角，新視窗要錯開一點。
    pub(crate) fn open_window(
        &mut self,
        folder: &Path,
        beside: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        if let Some(shell) = self.shell.clone() {
            let folder = folder.to_path_buf();
            let launch = move |main: &mut Self, cx: &mut Context<Self>| {
                let reply = shell.open_window(&folder, Some(beside));
                main.shell_reply(fm_core::t!(app_tools::shell::window), reply, |()| None, cx);
            };
            // 新視窗會讀設定：先把現在的寫進去。
            if let Some(saved) = self.flush_settings(None, cx) {
                cx.spawn(async move |this, cx| {
                    let _ = saved.recv().await;
                    let _ = this.update(cx, launch);
                })
                .detach();
            } else {
                launch(self, cx);
            }
        }
    }

    pub(crate) fn open_with(&mut self, file: &Path, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.clone() {
            let reply = shell.open_with(file);
            self.shell_reply(fm_core::t!(app_tools::shell::open), reply, |()| None, cx);
        }
    }

    pub(crate) fn run_as_admin(&mut self, file: &Path, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.clone() {
            let reply = shell.run_as_admin(file);
            self.shell_reply(fm_core::t!(app_tools::shell::not_run), reply, |()| None, cx);
        }
    }

    pub(crate) fn show_properties(&mut self, items: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.clone() {
            let reply = shell.properties(items);
            self.shell_reply(
                fm_core::t!(app_tools::shell::properties),
                reply,
                |()| None,
                cx,
            );
        }
    }

    pub(crate) fn create_shortcuts(&mut self, items: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.ready(cx).is_none() {
            return;
        }
        if let Some(shell) = self.shell.clone() {
            let reply = shell.create_shortcuts(items);
            let said = |made: Vec<PathBuf>| {
                Some(fm_core::t!(app_tools::shell::shortcuts_made(made.len())))
            };
            self.shell_reply(fm_core::t!(app_tools::shell::no_shortcuts), reply, said, cx);
        }
    }

    pub(crate) fn send_to(
        &mut self,
        target: SendTarget,
        items: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() {
            return;
        }
        if let Some(shell) = self.shell.clone() {
            let reply = shell.send_to(&target, items);
            let name = target.name;
            let said = move |()| Some(fm_core::t!(app_tools::shell::sent(&name)));
            self.shell_reply(fm_core::t!(app_tools::shell::not_sent), reply, said, cx);
        }
    }

    pub(crate) fn set_wallpaper(&mut self, image: &Path, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.clone() {
            let reply = shell.set_wallpaper(image);
            let said = |()| Some(fm_core::t!(app_tools::shell::wallpaper_set).to_owned());
            self.shell_reply(fm_core::t!(app_tools::shell::no_wallpaper), reply, said, cx);
        }
    }

    /// 只放文字進剪貼簿；剪下的檔案不會再貼得出來。
    pub(crate) fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.files.cut = None;
        self.net.clip = None;
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
    }

    pub(crate) fn copy_names(
        &mut self,
        items: Vec<(PathBuf, EntryKind)>,
        stem: bool,
        cx: &mut Context<Self>,
    ) {
        let names: Vec<String> = items
            .iter()
            .filter_map(|(path, kind)| name_of(path, *kind, stem))
            .collect();
        if names.is_empty() {
            return;
        }
        self.notice = Some(fm_core::t!(app_tools::shell::names_copied(names.len())).into());
        self.copy_text(names.join("\r\n"), cx);
    }

    pub(crate) fn show_hash(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.clone() else {
            return;
        };
        let receiver = shell.hash(&file);
        let expected = self.dialog_input(fm_core::t!(app_tools::hash::paste), "", window, cx);
        let of = file.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let last = !matches!(event, HashEvent::Progress { .. });
                let alive = this.update(cx, |main, cx| main.hash_event(&of, event, cx));
                if last || alive.is_err() {
                    break;
                }
            }
        });
        let typed = cx.subscribe(&expected, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let form = HashForm {
            _typed: typed,
            file,
            state: HashState::Running { done: 0, total: 0 },
            expected: expected.clone(),
            _task: task,
        };
        self.show_dialog(Dialog::Hash(Box::new(form)), window, cx);
        expected.update(cx, |input, cx| input.focus(window, cx));
    }

    fn hash_event(&mut self, file: &Path, event: HashEvent, cx: &mut Context<Self>) {
        let shown = self.files.dialog.iter_mut().chain(&mut self.files.waiting);
        for dialog in shown {
            if let Dialog::Hash(form) = dialog
                && form.file == file
            {
                form.state = match &event {
                    HashEvent::Progress { done, total } => HashState::Running {
                        done: *done,
                        total: *total,
                    },
                    HashEvent::Done(digest) => HashState::Done(digest.clone().into()),
                    HashEvent::Failed(error) => HashState::Failed(error_text(error).into()),
                };
            }
        }
        cx.notify();
    }

    pub fn copy_hash(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Hash(form)) = &self.files.dialog else {
            return;
        };
        if let HashState::Done(digest) = &form.state {
            let digest = digest.to_string();
            self.notice = Some(fm_core::t!(app_tools::hash::copied).into());
            self.copy_text(digest, cx);
        }
    }

    pub fn show_holders(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let query = Rc::new(());
        let Some(task) = self.look_for_holders(&file, &query, cx) else {
            return;
        };
        let form = HoldersForm {
            file,
            state: HolderState::Looking,
            query,
            _task: task,
        };
        self.show_dialog(Dialog::Holders(Box::new(form)), window, cx);
    }

    fn look_for_holders(
        &self,
        file: &Path,
        query: &Rc<()>,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let receiver = self.shell.as_ref()?.holders(file);
        let query = Rc::clone(query);
        Some(cx.spawn(async move |this, cx| {
            let state = match receiver.recv().await {
                Ok(Ok(found)) => HolderState::Found(found),
                Ok(Err(error)) => HolderState::Failed(error_text(&error).into()),
                Err(_) => HolderState::Failed(fm_core::t!(app_tools::holders::no_answer).into()),
            };
            let _ = this.update(cx, |main, cx| {
                let shown = main.files.dialog.iter_mut().chain(&mut main.files.waiting);
                for dialog in shown {
                    if let Dialog::Holders(form) = dialog
                        && Rc::ptr_eq(&form.query, &query)
                    {
                        form.state = state;
                        cx.notify();
                        break;
                    }
                }
            });
        }))
    }

    /// 「重新查詢」。
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Holders(form)) = &self.files.dialog else {
            return;
        };
        if matches!(form.state, HolderState::Looking) {
            return;
        }
        let query = Rc::new(());
        let Some(task) = self.look_for_holders(&form.file, &query, cx) else {
            return;
        };
        if let Some(Dialog::Holders(form)) = &mut self.files.dialog {
            form.state = HolderState::Looking;
            form.query = query;
            form._task = task;
        }
        cx.notify();
    }
}
