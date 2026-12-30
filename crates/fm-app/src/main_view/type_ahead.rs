//! 清單直接打字就跳到名稱開頭符合的項目。
//!
//! 清單有焦點時向系統登記成可打字的地方，所以注音等輸入法照常組字，
//! 組好的字才拿來找；組字中的字另外顯示在清單左下角。

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Main;

/// 停這麼久就重新算。
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct TypeAhead {
    /// 到目前為止打的字（小寫）。
    text: String,
    /// 輸入法還在組的字。
    pub(crate) composing: String,
    at: Option<Instant>,
    /// 打在哪一欄、第幾次導覽：換了就重新算。
    owner: (u64, u64),
    /// 清單還在載入、還沒找到：要找的字，與當時使用者動過幾次選取。
    pending: Option<(String, u64)>,
}

impl Main {
    /// 剛剛還在打字（或輸入法還在組字）：這時的空白鍵是檔名的一部分，不是預覽。
    pub(crate) fn typing(&self, cx: &App) -> bool {
        let pane = self.ws.pane();
        let now = cx.background_executor().now();
        self.type_ahead.owner == (pane.id, pane.navigation())
            && !self.type_ahead.text.is_empty()
            && (!self.type_ahead.composing.is_empty()
                || self
                    .type_ahead
                    .at
                    .is_some_and(|at| now.saturating_duration_since(at) < PAUSE))
    }

    /// 用方向鍵或滑鼠選了別的、按 Esc、點空白處：之後打的字重新算。
    pub(crate) fn stop_typing(&mut self) {
        self.type_ahead.text.clear();
        self.type_ahead.composing.clear();
        self.type_ahead.pending = None;
    }

    /// 焦點離開打字的那個清單，或它換了資料夾：組到一半的字和還在找的都不算了。
    pub(crate) fn forget_typing_elsewhere(&mut self, window: &Window) {
        let (id, navigation) = self.type_ahead.owner;
        let pane = self.ws.pane();
        let here = pane.id == id
            && pane.navigation() == navigation
            && self
                .panes
                .get(&id)
                .is_some_and(|ui| ui.focus.is_focused(window));
        if !here {
            self.stop_typing();
        }
    }

    /// 清單又到了一批（或列完了）：剛才打的字再找一次。
    pub(crate) fn find_again(&mut self, id: u64, finished: bool) {
        let pane = self.ws.pane();
        if pane.id != id || (id, pane.navigation()) != self.type_ahead.owner {
            return;
        }
        let Some((prefix, epoch)) = &self.type_ahead.pending else {
            return;
        };
        // 使用者這段時間自己選了別的。
        if pane.listing.epoch() != *epoch {
            self.type_ahead.pending = None;
            return;
        }
        let found = pane.listing.find_prefix(prefix, 0);
        if found.is_some() || finished {
            self.type_ahead.pending = None;
        }
        if let Some(row) = found {
            self.jump_to(id, row);
        }
    }

    fn jump_to(&mut self, id: u64, row: usize) {
        self.ws.pane_mut().listing.click(row);
        if let Some(ui) = self.panes.get(&id) {
            let view = self.ws.pane().view;
            super::actions::reveal(view, ui, row, ScrollStrategy::Nearest);
        }
    }

    pub(crate) fn type_to_find(&mut self, typed: &str, cx: &mut Context<Self>) {
        let chunk: String = typed
            .chars()
            .filter(|c| !c.is_control())
            .flat_map(char::to_lowercase)
            .collect();
        let going = self.typing(cx);
        // 剛開始打就是空白：不是在找檔名。
        if chunk.is_empty() || (!going && chunk.trim().is_empty()) {
            return;
        }
        let pane = self.ws.pane();
        let id = pane.id;
        let state = &mut self.type_ahead;
        if !going {
            state.text.clear();
        }
        state.owner = (id, pane.navigation());
        state.at = Some(cx.background_executor().now());
        // 連打同一個字母：跳到下一個開頭是它的。
        let mut letters = chunk.chars();
        let again = match (letters.next(), letters.next()) {
            (Some(one), None) => !state.text.is_empty() && state.text.chars().all(|c| c == one),
            _ => false,
        };
        state.text.push_str(&chunk);
        let listing = &pane.listing;
        let cursor = listing.cursor_row();
        let prefix = if again { &chunk } else { &state.text };
        // 重新開始或連打同一個字母：從目前這一項的下一個找起。
        let from = if again || !going {
            cursor.map_or(0, |row| row + 1)
        } else {
            cursor.unwrap_or(0)
        };
        let found = listing.find_prefix(prefix, from);
        state.pending =
            (found.is_none() && pane.is_loading()).then(|| (prefix.clone(), listing.epoch()));
        let Some(row) = found else {
            return;
        };
        self.jump_to(id, row);
        self.sync_preview(cx);
        cx.notify();
    }
}

impl EntityInputHandler for Main {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.type_ahead.composing.clone())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.type_ahead.composing.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let length = self.type_ahead.composing.encode_utf16().count();
        (length > 0).then_some(0..length)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.type_ahead.composing.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 倉頡、速成一個字打很久：組字的時間不算停頓。
        if !self.type_ahead.composing.is_empty() {
            self.type_ahead.at = Some(cx.background_executor().now());
            self.type_ahead.composing.clear();
        }
        self.type_to_find(text, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.ws.pane();
        let owner = (pane.id, pane.navigation());
        if self.type_ahead.composing.is_empty() && !new_text.is_empty() {
            // 停太久才又開始打的，前面的字不接。
            if !self.typing(cx) {
                self.type_ahead.text.clear();
            }
            self.type_ahead.owner = owner;
            // 前面還沒找到的不再找。
            self.type_ahead.pending = None;
        }
        if !self.type_ahead.composing.is_empty() || !new_text.is_empty() {
            self.type_ahead.at = Some(cx.background_executor().now());
        }
        self.type_ahead.composing = new_text.to_owned();
        cx.notify();
    }

    /// 輸入法的選字視窗跟著清單左下角那個小框。
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        area: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds {
            origin: point(area.left() + px(12.), area.bottom() - px(28.)),
            size: size(px(1.), px(20.)),
        })
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
