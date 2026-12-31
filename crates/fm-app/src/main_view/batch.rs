//! 批次改名視窗：打規則、看預覽、送出。

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{Datelike as _, Timelike as _};
use fm_core::api::EntryKind;
use fm_core::ops::{Request, Target};
use fm_core::rename_many::{self, DatePlace, Item, Preview, Rename, Rule, Stamp};
use fm_core::settings::{RenamePreset, SavedRule};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Replace,
    Affix,
    Number,
    Date,
    /// 整批名稱當文字編輯。
    Text,
}

/// 輸入框在 `Batch::inputs` 裡的位置。
pub const FIND: usize = 0;
pub const WITH: usize = 1;
pub const PREFIX: usize = 2;
pub const SUFFIX: usize = 3;
pub const NAME: usize = 4;
pub const START: usize = 5;
pub const DIGITS: usize = 6;
pub const FORMAT: usize = 7;
pub const SEPARATOR: usize = 8;
/// 要存的常用組合叫什麼。
pub const PRESET: usize = 9;

pub struct Batch {
    pane: u64,
    targets: Vec<Target>,
    pub items: Vec<Item>,
    /// 資料夾裡全部的名稱，查同名用。
    folder_names: Vec<OsString>,
    pub mode: Mode,
    pub ignore_case: bool,
    pub stem_only: bool,
    /// 「取代」照規則運算式。
    pub regex: bool,
    /// 日期用拍攝時間（否則修改時間）。
    pub date_taken: bool,
    pub date_place: DatePlace,
    modified: Vec<Option<Stamp>>,
    /// 照片的拍攝時間；選了才讀。
    taken: Option<Vec<Option<Stamp>>>,
    reading: Option<Task<()>>,
    pub inputs: Vec<Entity<InputState>>,
    /// 一行一個名稱。
    pub text: Entity<TextareaState>,
    /// 常用組合的清單開著。
    pub presets_open: bool,
    /// 已經有太多組合、存不下。
    pub presets_full: bool,
    pub preview: Preview,
    _subscriptions: Vec<Subscription>,
}

fn stamp(time: SystemTime) -> Stamp {
    let local: chrono::DateTime<chrono::Local> = time.into();
    Stamp {
        year: local.year(),
        month: local.month(),
        day: local.day(),
        hour: local.hour(),
        minute: local.minute(),
        second: local.second(),
    }
}

/// 「整批當文字」一行的內容：只改主檔名時不含副檔名。
fn shown(item: &Item, stem_only: bool) -> String {
    let name = item.name.to_string_lossy();
    let extension = extension(item);
    match stem_only {
        true => name[..name.len() - extension.len()].to_owned(),
        false => name.into_owned(),
    }
}

/// 含點的副檔名；資料夾與點開頭的名稱沒有。
fn extension(item: &Item) -> String {
    let name = item.name.to_string_lossy();
    match name.rfind('.') {
        Some(at) if at > 0 && !item.folder => name[at..].to_owned(),
        _ => String::new(),
    }
}

impl Batch {
    fn text(&self, index: usize, cx: &App) -> String {
        self.inputs[index].read(cx).value().to_string()
    }

    /// 打進去的每一行。從 Excel 貼上的最後那個換行不算一行；比項目多出來的空行也不算。
    fn lines(&self, cx: &App) -> Vec<String> {
        let value = self.text.read(cx).value();
        let value = value.strip_suffix('\n').unwrap_or(&value);
        let mut lines: Vec<String> = value
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_owned())
            .collect();
        while lines.len() > self.items.len() && lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    /// 換「只改主檔名」；「整批當文字」打好的那些行跟著拿掉或加上原本的副檔名。
    fn set_stem_only(&mut self, on: bool, window: &mut Window, cx: &mut App) {
        if self.stem_only == on {
            return;
        }
        self.stem_only = on;
        let value = self.text.read(cx).value().to_string();
        let lines: Vec<String> = value
            .split('\n')
            .enumerate()
            .map(|(index, line)| {
                let line = line.trim_end_matches('\r');
                let ext = self.items.get(index).map(extension).unwrap_or_default();
                match on {
                    true => line.strip_suffix(&ext).unwrap_or(line).to_owned(),
                    false if line.is_empty() => String::new(),
                    false => format!("{line}{ext}"),
                }
            })
            .collect();
        self.text
            .update(cx, |text, cx| text.set_value(lines.join("\n"), window, cx));
    }

    fn rules(&self, cx: &App) -> Rename {
        let rule = match self.mode {
            Mode::Replace if self.regex => Rule::Pattern {
                pattern: self.text(FIND, cx),
                with: self.text(WITH, cx),
                ignore_case: self.ignore_case,
            },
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
            Mode::Date => Rule::Date {
                stamps: match self.date_taken {
                    true => self.taken.clone().unwrap_or_default(),
                    false => self.modified.clone(),
                },
                format: self.text(FORMAT, cx),
                place: self.date_place,
                separator: self.text(SEPARATOR, cx),
                taken: self.date_taken,
            },
            Mode::Text => Rule::Lines(self.lines(cx)),
        };
        Rename {
            rule,
            stem_only: self.stem_only,
        }
    }

    /// 正在讀拍攝時間。
    pub fn reading(&self) -> bool {
        self.mode == Mode::Date && self.date_taken && self.taken.is_none()
    }

    /// 現在的設定存成常用組合時長什麼樣；「整批當文字」不能存。
    pub fn saved_rule(&self, cx: &App) -> Option<SavedRule> {
        Some(match self.mode {
            Mode::Replace => SavedRule::Replace {
                find: self.text(FIND, cx),
                with: self.text(WITH, cx),
                ignore_case: self.ignore_case,
                regex: self.regex,
            },
            Mode::Affix => SavedRule::Affix {
                before: self.text(PREFIX, cx),
                after: self.text(SUFFIX, cx),
            },
            Mode::Number => SavedRule::Number {
                name: self.text(NAME, cx),
                start: self.text(START, cx),
                digits: self.text(DIGITS, cx),
            },
            Mode::Date => SavedRule::Date {
                taken: self.date_taken,
                place: self.date_place,
                format: self.text(FORMAT, cx),
                separator: self.text(SEPARATOR, cx),
            },
            Mode::Text => return None,
        })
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
        // 先建對照表：幾千個一個一個從頭找，視窗會卡半秒。
        let here: HashMap<&Path, _> = listing
            .matched_entries()
            .map(|entry| (entry.location.as_path(), entry))
            .collect();
        let found: Vec<(Item, Option<Stamp>)> = targets
            .iter()
            .filter_map(|t| {
                let entry = here.get(t.path.as_path())?;
                let item = Item {
                    name: entry.name.clone(),
                    folder: entry.kind == EntryKind::Folder,
                };
                Some((item, entry.modified.map(stamp)))
            })
            .collect();
        if found.len() != targets.len() || found.len() < 2 {
            return;
        }
        let (items, modified): (Vec<Item>, Vec<Option<Stamp>>) = found.into_iter().unzip();
        let folder_names = listing.all_names().map(OsString::from).collect();
        let hints = [
            fm_core::t!(app_tools::batch::find),
            fm_core::t!(app_tools::batch::replace_with),
            fm_core::t!(app_tools::batch::prefix),
            fm_core::t!(app_tools::batch::suffix),
            fm_core::t!(app_tools::batch::new_name),
            "1",
            "2",
            "YYYY-MM-DD",
            "_",
            fm_core::t!(app_tools::batch::preset_name),
        ];
        let inputs: Vec<Entity<InputState>> = hints
            .iter()
            .map(|hint| self.dialog_input(hint, "", window, cx))
            .collect();
        for (index, value) in [
            (START, "1"),
            (DIGITS, "2"),
            (FORMAT, "YYYY-MM-DD"),
            (SEPARATOR, "_"),
        ] {
            inputs[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let mut subscriptions: Vec<Subscription> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.subscribe_in(
                    input,
                    window,
                    move |this, _, event, window, cx| match event {
                        InputEvent::Change => this.refresh_batch(cx),
                        InputEvent::PressEnter { .. } if index == PRESET => this.save_preset(cx),
                        InputEvent::PressEnter { .. } => this.confirm_batch(window, cx),
                        _ => {}
                    },
                )
            })
            .collect();
        let names: Vec<String> = items.iter().map(|item| shown(item, true)).collect();
        let text = cx.new(|cx| TextareaState::new(window, cx));
        text.update(cx, |text, cx| {
            text.set_value(names.join("\n"), window, cx);
        });
        subscriptions.push(cx.subscribe_in(&text, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_batch(cx);
            }
        }));
        let first = inputs[FIND].clone();
        let batch = Batch {
            pane,
            targets,
            items,
            folder_names,
            mode: Mode::Replace,
            ignore_case: true,
            stem_only: true,
            regex: false,
            date_taken: false,
            date_place: DatePlace::Before,
            modified,
            taken: None,
            reading: None,
            inputs,
            text,
            presets_open: false,
            presets_full: false,
            preview: Preview::default(),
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
            if batch.reading() {
                // 還沒讀到：不可以先說「沒有拍攝時間」，也不能按確定。
                for row in &mut batch.preview.rows {
                    row.note = None;
                }
                batch.preview.error = Some(fm_core::t!(app_tools::batch::reading_taken).to_owned());
            }
            cx.notify();
        }
    }

    pub fn set_batch_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        batch.mode = mode;
        batch.presets_open = false;
        let index = match mode {
            Mode::Replace => Some(FIND),
            Mode::Affix => Some(PREFIX),
            Mode::Number => Some(NAME),
            Mode::Date => Some(FORMAT),
            Mode::Text => None,
        };
        match index {
            Some(index) => {
                let first = batch.inputs[index].clone();
                first.update(cx, |input, cx| input.focus(window, cx));
            }
            None => {
                let text = batch.text.clone();
                text.update(cx, |text, cx| text.focus(window, cx));
            }
        }
        self.read_taken(cx);
        self.refresh_batch(cx);
    }

    pub fn toggle_batch_option(
        &mut self,
        stem_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        if stem_only {
            batch.set_stem_only(!batch.stem_only, window, cx);
        } else {
            batch.ignore_case = !batch.ignore_case;
        }
        self.refresh_batch(cx);
    }

    pub fn toggle_batch_regex(&mut self, cx: &mut Context<Self>) {
        if let Some(batch) = self.batch_mut() {
            batch.regex = !batch.regex;
            self.refresh_batch(cx);
        }
    }

    pub fn set_batch_date(&mut self, taken: bool, place: DatePlace, cx: &mut Context<Self>) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        (batch.date_taken, batch.date_place) = (taken, place);
        self.read_taken(cx);
        self.refresh_batch(cx);
    }

    /// 要用拍攝時間、還沒讀過就在背景讀。關掉視窗就不讀了。
    fn read_taken(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let Some(batch) = self.batch_mut() else {
            return;
        };
        if !batch.reading() || batch.reading.is_some() {
            return;
        }
        let files: Vec<PathBuf> = batch.targets.iter().map(|t| t.path.clone()).collect();
        let count = files.len();
        let receiver = backend.taken_times(files);
        batch.reading = Some(cx.spawn(async move |this, cx| {
            let answer = receiver.recv().await;
            let _ = this.update(cx, |main, cx| {
                if let Some(batch) = main.batch_mut() {
                    let mut taken: Vec<Option<Stamp>> = match answer {
                        Ok(Ok(list)) => list
                            .iter()
                            .map(|t| t.as_deref().and_then(Stamp::from_exif))
                            .collect(),
                        _ => Vec::new(),
                    };
                    taken.resize(count, None);
                    batch.taken = Some(taken);
                    main.refresh_batch(cx);
                }
            });
        }));
    }

    pub fn toggle_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.batch_mut() else {
            return;
        };
        batch.presets_open = !batch.presets_open;
        batch.presets_full = false;
        if batch.presets_open {
            let name = batch.inputs[PRESET].clone();
            name.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// 把現在的設定存成打好的名稱。
    pub fn save_preset(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::RenameMany(batch)) = &self.files.dialog else {
            return;
        };
        let name = batch.text(PRESET, cx).trim().to_owned();
        let Some(rule) = batch.saved_rule(cx).filter(|_| !name.is_empty()) else {
            return;
        };
        let preset = RenamePreset {
            name,
            stem_only: batch.stem_only,
            rule,
        };
        let saved = self.settings.save_preset(preset);
        if let Some(batch) = self.batch_mut() {
            batch.presets_full = !saved;
        }
        if saved {
            self.save_soon(cx);
        }
        cx.notify();
    }

    pub fn remove_preset(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.settings.rename_presets.len() {
            self.settings.rename_presets.remove(index);
            if let Some(batch) = self.batch_mut() {
                batch.presets_full = false;
            }
            self.save_soon(cx);
            cx.notify();
        }
    }

    pub fn apply_preset(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = self.settings.rename_presets.get(index).cloned() else {
            return;
        };
        let Some(batch) = self.batch_mut() else {
            return;
        };
        batch.set_stem_only(preset.stem_only, window, cx);
        let (mode, values) = match preset.rule {
            SavedRule::Replace {
                find,
                with,
                ignore_case,
                regex,
            } => {
                (batch.ignore_case, batch.regex) = (ignore_case, regex);
                (Mode::Replace, vec![(FIND, find), (WITH, with)])
            }
            SavedRule::Affix { before, after } => {
                (Mode::Affix, vec![(PREFIX, before), (SUFFIX, after)])
            }
            SavedRule::Number {
                name,
                start,
                digits,
            } => (
                Mode::Number,
                vec![(NAME, name), (START, start), (DIGITS, digits)],
            ),
            SavedRule::Date {
                taken,
                place,
                format,
                separator,
            } => {
                (batch.date_taken, batch.date_place) = (taken, place);
                (Mode::Date, vec![(FORMAT, format), (SEPARATOR, separator)])
            }
        };
        let inputs = batch.inputs.clone();
        for (at, value) in values {
            inputs[at].update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.set_batch_mode(mode, window, cx);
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
