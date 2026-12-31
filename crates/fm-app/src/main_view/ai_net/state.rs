//! 斷線、改指別台、關閉、定時更新狀態與收掉過期的視窗。

use super::*;

impl Main {
    /// 斷線了：還沒動手的不會再有回覆。傳輸中的引擎會回報結果；
    /// 等使用者確認的不受影響，按了確定會重新連線。
    pub(crate) fn ai_site_lost(&mut self, site: &str, kind: FailKind) {
        self.net.ai_live.remove(site);
        while let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.site == site && !j.running() && !j.confirming())
        {
            self.ai_drop(at, Some(lost_text(kind)));
        }
    }

    /// 連線改指到別台了：還沒動手的（含等確認的）不做；做到一半的引擎會停，結果裡講清楚。
    pub(crate) fn ai_site_changed(&mut self, site: &str) {
        self.net.ai_live.remove(site);
        while let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.site == site && !j.running())
        {
            self.ai_drop(at, Some(t!(app_ai::site_changed).to_owned()));
        }
        for job in self.net.ai.iter_mut().filter(|j| j.site == site) {
            job.out.notes.push(t!(app_ai::stopped_by_change).to_owned());
        }
    }

    /// 要停下來關閉了：等確認的（開著的或排隊的）一起取消。
    pub(crate) fn cancel_ai_confirms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(at) = self.net.ai.iter().position(AiTransfer::confirming) {
            self.net.ai[at].ticket.cancel();
            self.ai_drop(at, None);
        }
        self.close_stale_confirms(window, cx);
    }

    /// 引擎已經關了，還沒回報的不會再有結果。
    pub(crate) fn ai_close_unfinished(&mut self) {
        for job in std::mem::take(&mut self.net.ai) {
            if job.running() {
                job.ticket
                    .fail(t!(app_ai::closed_unfinished(t!(app_ai::unsure))));
            } else {
                job.ticket.finish_cancelled(None);
            }
        }
    }

    /// 有沒有 AI 工作正在用這個連線。
    pub(crate) fn ai_waits_for(&self, site: &str) -> bool {
        self.net
            .ai
            .iter()
            .any(|j| j.site == site && !j.ticket.cancelled())
    }

    /// 要使用者回答：這條連線上的 AI 工作都在等。
    pub(crate) fn ai_asking(&self, site: &str) {
        for job in self.net.ai.iter().filter(|j| j.site == site) {
            job.ticket.set_status(JobStatus::WaitingUser);
        }
    }

    pub(super) fn asks_for(&self, site: &str) -> Vec<u64> {
        self.files
            .dialog
            .iter()
            .chain(&self.files.waiting)
            .filter_map(|d| match d {
                Dialog::Ask(form) if form.site == site => Some(form.ask),
                _ => None,
            })
            .collect()
    }

    /// 處理取消、更新狀態。回傳還有沒有 AI 的遠端工作。
    pub(crate) fn ai_net_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut stopped = Vec::new();
        let mut at = 0;
        while at < self.net.ai.len() {
            let job = &self.net.ai[at];
            if !job.ticket.cancelled() || job.cancelling {
                at += 1;
                continue;
            }
            stopped.push(job.site.clone());
            if job.running() {
                self.net.send(Command::Cancel { id: job.id });
                self.net.ai[at].cancelling = true;
                at += 1;
            } else {
                self.ai_drop(at, None);
            }
        }
        self.close_stale_confirms(window, cx);
        // 沒有人在等回答了：詢問視窗一起收掉。
        for site in stopped {
            if self.ai_waits_for(&site) || self.net.user_wants(&site) {
                continue;
            }
            let asks = self.asks_for(&site);
            if !asks.is_empty() {
                for ask in asks {
                    self.net.send(Command::Answer {
                        ask,
                        answer: Reply::Cancel,
                    });
                }
                self.close_remote_dialogs(&site, window, cx);
            }
        }
        for job in &self.net.ai {
            job.ticket.set_status(
                if job.confirming() || !self.asks_for(&job.site).is_empty() {
                    JobStatus::WaitingUser
                } else {
                    JobStatus::Running
                },
            );
        }
        if !self.net.ai.is_empty() {
            cx.notify();
        }
        !self.net.ai.is_empty()
    }

    /// 工作已經沒了（AI 取消、「AI 連線」關掉）：它的確認視窗一起收掉。
    pub(crate) fn close_stale_confirms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 使用者自己或別的視窗已經確認過（或刪掉了）：等第一次使用的接著做。
        let settled: Vec<String> = self
            .net
            .ai
            .iter()
            .filter(|j| j.first_use.is_some() && !self.site(&j.site).is_some_and(|s| s.ai_added))
            .map(|j| j.site.clone())
            .collect();
        for site in settled {
            self.ai_resume_first_use(&site);
        }
        let waiting: Vec<u64> = self
            .net
            .ai
            .iter()
            .filter(|j| j.confirming())
            .map(|j| j.ticket.id)
            .collect();
        let stale = |d: &Dialog| matches!(d, Dialog::AiConfirm(c) if !waiting.contains(&c.job));
        self.files.waiting.retain(|d| !stale(d));
        if self.files.dialog.as_ref().is_some_and(stale) {
            self.end_dialog(window, cx);
        }
        // 同一筆連線原本開著視窗的那件工作沒了，還有別件在等的話再問。
        self.ai_ask_first_use(window, cx);
    }

    /// 傳輸清單上的「取消」。
    pub(crate) fn cancel_ai_transfer(&mut self, id: u64) {
        if let Some(job) = self.net.ai.iter().find(|j| j.ticket.id == id) {
            job.ticket.cancel();
        }
    }

    /// 開著與排隊的確認視窗有幾個（測試用）。
    #[doc(hidden)]
    pub fn ai_confirms(&self) -> usize {
        let all = self.files.dialog.iter().chain(&self.files.waiting);
        all.filter(|d| matches!(d, Dialog::AiConfirm(_))).count()
    }

    /// 讓測試看得到 AI 的遠端工作。
    #[doc(hidden)]
    pub fn ai_remote_jobs(&self) -> Vec<std::sync::Arc<AiJob>> {
        self.net.ai.iter().map(|j| j.ticket.0.clone()).collect()
    }
}
