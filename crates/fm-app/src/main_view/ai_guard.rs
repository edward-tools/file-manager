//! AI 的確認視窗防誤按：剛跳出來的那一下按什麼都不算，關掉一個後停一下才跳下一個。
//! 使用者自己操作的對話框不受影響。

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Main;
use super::files::Dialog;

/// 使用者剛看到確認視窗的這段時間按什麼都不算：他可能正要按別的東西。
const ARM: Duration = Duration::from_millis(800);
/// 一個 AI 視窗關掉之後，隔這麼久才跳下一個。
const GAP: Duration = Duration::from_millis(1000);

#[derive(Default)]
pub(crate) struct AiGuard {
    /// 目前這個 AI 視窗從什麼時候開始在前景給使用者看；不在前景是 `None`。
    seen_at: Option<Instant>,
    quiet_until: Option<Instant>,
}

impl Main {
    /// 這個對話框是不是為了 AI 的要求問的。
    pub(crate) fn by_ai(&self, dialog: &Dialog) -> bool {
        match dialog {
            Dialog::AiConfirm(_) => true,
            Dialog::Ask(form) => form.ai,
            Dialog::JobAsk(ask) => self
                .files
                .running
                .iter()
                .any(|r| r.key == ask.key && r.op.ai.is_some()),
            other => other.ai_job().is_some(),
        }
    }

    /// AI 視窗開著、但使用者還沒看夠久：按鍵與點擊都不收。
    #[doc(hidden)]
    pub fn ai_unarmed(&self, cx: &App) -> bool {
        let asking = self.files.dialog.as_ref().is_some_and(|d| self.by_ai(d));
        let now = cx.background_executor().now();
        asking
            && self
                .files
                .ai_guard
                .seen_at
                .is_none_or(|at| now.duration_since(at) < ARM)
    }

    /// 有 AI 視窗在等停頓過了才跳出來（測試用）。
    #[doc(hidden)]
    pub fn ai_window_held(&self) -> bool {
        self.files.dialog.is_none() && self.files.waiting.iter().any(|d| self.by_ai(d))
    }

    /// 視窗跳出來、或視窗剛回到前景：重新起算。
    pub(crate) fn restart_arming(&mut self, window: &Window, cx: &App) {
        self.files.ai_guard.seen_at = window
            .is_window_active()
            .then(|| cx.background_executor().now());
    }

    /// 剛關掉一個 AI 視窗。
    pub(crate) fn quiet_after_ai(&mut self, cx: &App) {
        self.files.ai_guard.quiet_until = Some(cx.background_executor().now() + GAP);
    }

    /// 還要等多久才能跳下一個 AI 視窗。
    pub(crate) fn ai_quiet(&self, cx: &App) -> Option<Duration> {
        let left = self
            .files
            .ai_guard
            .quiet_until?
            .checked_duration_since(cx.background_executor().now())?;
        (!left.is_zero()).then_some(left)
    }

    /// 排著的 AI 視窗等停頓過了再跳出來。
    pub(crate) fn show_held_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(left) = self.ai_quiet(cx) else {
            return;
        };
        if self.files.waiting.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(left).await;
            let _ = this.update_in(cx, |main, window, cx| {
                // 這中間開了別的對話框：收掉它的時候會接著換下一個。
                if main.files.dialog.is_none() {
                    main.next_dialog(window, cx);
                }
            });
        })
        .detach();
    }
}
