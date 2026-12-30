//! 批次改名視窗：打規則、看預覽、送出。

use std::ffi::OsString;

use fm_core::api::EntryKind;
use fm_core::ops::{Request, Target};
use fm_core::rename_many::{self, Item, Preview, Rename, Rule};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Replace,
    Affix,
    Number,
}

/// 七個輸入框在 `Batch::inputs` 裡的位置。
pub const FIND: usize = 0;
pub const WITH: usize = 1;
pub const PREFIX: usize = 2;
pub const SUFFIX: usize = 3;
pub const NAME: usize = 4;
pub const START: usize = 5;
pub const DIGITS: usize = 6;

pub struct Batch {
    pane: u64,
    targets: Vec<Target>,
    pub items: Vec<Item>,
    /// 資料夾裡全部的名稱，查同名用。
    folder_names: Vec<OsString>,
    pub mode: Mode,
    pub ignore_case: bool,
    pub stem_only: bool,
    pub inputs: Vec<Entity<InputState>>,
    pub preview: Preview,
    _subscriptions: Vec<Subscription>,
}

impl Batch {
    fn text(&self, index: usize, cx: &App) -> String {
        self.inputs[index].read(cx).value().to_string()
    }

    fn rules(&self, cx: &App) -> Rename {
        let rule = match self.mode {
            Mode::Replace => Rule::Replace {
                find: self.text(FIND, cx),
                with: self.text(WITH, cx),
                ignore_case: self.ignore_case,
            },
            Mode::Affix => Rule::Add {
                before: self.text(PREFIX, cx),
                after: self.text(SUFFIX, cx),
            },
            Mode::Number => Rule::Number {
                name: self.text(NAME, cx),
                start: self.text(START, cx).trim().parse().unwrap_or(1),
                digits: self
                    .text(DIGITS, cx)
                    .trim()
                    .parse()
                    .unwrap_or(1)
                    .clamp(1, 10),
            },
        };
        Rename {
            rule,
            stem_only: self.stem_only,
        }
    }
}

impl Main {
    /// 選兩個以上按 F2。
    pub(crate) fn open_batch(
        &mut self,
        pane: u64,
        targets: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() {
            return;
        }
        let Some(listing) = self.ws.pane_by_id(pane).map(|p| &p.listing) else {
            return;
        };
        let items: Vec<Item> = targets
            .iter()
            .filter_map(|t| {
                let entry = listing.entry(listing.row_of_path(&t.path)?)?;
                Some(Item {
                    name: entry.name.clone(),
                    folder: entry.kind == EntryKind::Folder,
                })
            })
            .collect();
        if items.len() != targets.len() || items.len() < 2 {
            return;
        }
        let folder_names = listing.all_names().map(OsString::from).collect();
        let hints = [
            fm_core::t!(app_tools::batch::find),
            fm_core::t!(app_tools::batch::replace_with),
            fm_core::t!(app_tools::batch::prefix),
            fm_core::t!(app_tools::batch::suffix),
            fm_core::t!(app_tools::batch::new_name),
            "1",
            "2",
        ];
        let inputs: Vec<Entity<InputState>> = hints
            .iter()
            .map(|hint| self.dialog_input(hint, "", window, cx))
            .collect();
        for (index, value) in [(START, "1"), (DIGITS, "2")] {
            inputs[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => this.refresh_batch(cx),
                    InputEvent::PressEnter { .. } => this.confirm_batch(window, cx),
                    _ => {}
                })
            })
            .collect();
        let first = inputs[FIND].clone();
        let batch = Batch {
            pane,
            targets,
            items,
            folder_names,
            mode: Mode::Replace,
            ignore_case: true,
            stem_only: true,
            inputs,
            preview: Preview {
                rows: Vec::new(),
                order: Vec::new(),
            },
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::RenameMany(Box::new(batch)), window, cx);
        self.refresh_batch(cx);
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    fn batch_mut(&mut self) -> Option<&mut Batch> {
        match &mut self.files.dialog {
            Some(Dialog::RenameMany(batch)) => Some(batch),
            _ => None,
        }
    }

    pub(crate) fn refresh_batch(&mut self, cx: &mut Context<Self>) {
        if let Some(batch) = self.batch_mut() {
            let rules = batch.rules(cx);
            batch.preview = rename_many::preview(&batch.items, &batch.folder_names, &rules);
            cx.notify();
        }
    }

    pub fn set_batch_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        batch.mode = mode;
        let first = batch.inputs[match mode {
            Mode::Replace => FIND,
            Mode::Affix => PREFIX,
            Mode::Number => NAME,
        }]
        .clone();
        first.update(cx, |input, cx| input.focus(window, cx));
        self.refresh_batch(cx);
    }

    pub fn toggle_batch_option(&mut self, stem_only: bool, cx: &mut Context<Self>) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        if stem_only {
            batch.stem_only = !batch.stem_only;
        } else {
            batch.ignore_case = !batch.ignore_case;
        }
        self.refresh_batch(cx);
    }

    /// 有問題或什麼都沒變就不送。
    pub fn confirm_batch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.batch_mut().is_some_and(|b| b.preview.ready()) {
            return;
        }
        let Some(Dialog::RenameMany(batch)) = self.end_dialog(window, cx) else {
            return;
        };
        let (items, names) = batch
            .targets
            .into_iter()
            .zip(batch.preview.rows)
            .filter(|(_, row)| row.changed)
            .map(|(target, row)| (target, row.new))
            .unzip();
        let op = self.new_op(batch.pane, Request::RenameMany { items, names });
        if self.closing_started() {
            return self.say(super::files::closing(), cx);
        }
        self.submit(op, window, cx);
    }
}
