//! 一件工作的開始、第一次使用的確認、限制改變，與交給引擎的每一步。

use super::*;

impl Main {
    /// 列出、下載、上傳、改名、刪除、搬移。
    pub(crate) fn ai_remote(
        &mut self,
        ticket: AiTicket,
        want: AiWork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_remote_as(ticket, want, None, window, cx);
    }

    /// 同 [`Main::ai_remote`]；`exact` 是整個計畫的一步，照表上的名稱放。
    pub(crate) fn ai_remote_as(
        &mut self,
        ticket: AiTicket,
        mut want: AiWork,
        exact: Option<ExactNames>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection = match &want {
            AiWork::RemoteList { connection, .. }
            | AiWork::RemoteDownload { connection, .. }
            | AiWork::RemoteUpload { connection, .. }
            | AiWork::RemoteRename { connection, .. }
            | AiWork::RemoteDelete { connection, .. }
            | AiWork::RemoteMove { connection, .. } => connection.clone(),
            _ => return,
        };
        let found = match self.ai_find_site(&connection, cx) {
            Ok(found) => found,
            Err(refused) => return ticket.finish(refused),
        };
        if !self.define(&found.id) {
            return ticket.fail(t!(app_ai::site_gone));
        }
        let Some(site) = self.site(&found.id).cloned() else {
            return ticket.fail(t!(app_ai::site_gone));
        };
        // 有限定資料夾、又沒指定要看哪裡：看限定的那一個。
        if let AiWork::RemoteList { folder, .. } = &mut want
            && folder.is_none()
            && let Ok(Some(root)) = site.ai.folder()
        {
            *folder = Some(root);
        }
        if let Some(why) = self.ai_refusal(&site, &want) {
            return ticket.finish(Answer::error(Refusal::NotAllowed, why));
        }
        let Some((title, step)) = guarded_step(&want, &site) else {
            return;
        };
        let approval = match &want {
            AiWork::RemoteRename { .. }
            | AiWork::RemoteDelete { .. }
            | AiWork::RemoteMove { .. }
            | AiWork::RemoteUpload { replace: true, .. } => Approval::Needed,
            _ => Approval::NotNeeded,
        };
        let first_use = site.ai_added.then(|| Destination::of(&site));
        let step = if first_use.is_some() {
            if self.files.stopping || self.net.closing {
                return ticket.finish_cancelled(None);
            }
            Step::Confirm
        } else {
            step
        };
        let id = self.net.next_id();
        self.net.ai.push(AiTransfer {
            ticket,
            site: found.id.clone(),
            id,
            title,
            progress: WorkProgress::default(),
            since: Instant::now(),
            cancelling: false,
            out: Transferred {
                site: found,
                ..Default::default()
            },
            step,
            want,
            approval,
            first_use,
            limit: site.ai.root.clone(),
            exact,
        });
        self.ai_send(self.net.ai.len() - 1);
        self.close_stale_confirms(window, cx);
        cx.notify();
    }

    /// AI 新增的連線第一次使用：每一筆只開一個視窗。
    pub(super) fn ai_ask_first_use(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<u64> = self
            .files
            .dialog
            .iter()
            .chain(&self.files.waiting)
            .filter_map(|d| match d {
                Dialog::AiConfirm(card) => Some(card.job),
                _ => None,
            })
            .collect();
        let mut asked: std::collections::HashSet<String> = self
            .net
            .ai
            .iter()
            .filter(|j| open.contains(&j.ticket.id))
            .map(|j| j.site.clone())
            .collect();
        let mut cards = Vec::new();
        for job in &self.net.ai {
            let Some(to) = &job.first_use else {
                continue;
            };
            let Some(site) = self.site(&job.site) else {
                continue;
            };
            if !asked.insert(job.site.clone()) {
                continue;
            }
            job.ticket.set_status(JobStatus::WaitingUser);
            let line = t!(app_ai::card_connection(&site.name, &to.shown()));
            cards.push(AiConfirm {
                job: job.ticket.id,
                title: t!(app_ai::card_first_use).to_owned(),
                button: t!(app_ai::button_allow),
                lines: vec![visible(&line)],
                warnings: Vec::new(),
            });
        }
        for card in cards {
            self.show_dialog(Dialog::AiConfirm(Box::new(card)), window, cx);
        }
    }

    /// 這筆連線確認過了：等著的工作接著做。視窗開著時連線改指到別台、刪掉或限制收緊的不做。
    pub(super) fn ai_resume_first_use(&mut self, site: &str) {
        let mut at = 0;
        while at < self.net.ai.len() {
            let job = &self.net.ai[at];
            if job.site != site || job.first_use.is_none() {
                at += 1;
                continue;
            }
            if job.ticket.cancelled() {
                self.ai_drop(at, None);
                continue;
            }
            let found = self.define(site).then(|| self.site(site).cloned());
            let Some(now) = found.flatten() else {
                self.ai_drop(at, Some(t!(app_ai::site_gone).to_owned()));
                continue;
            };
            let job = &self.net.ai[at];
            if job.first_use.as_ref() != Some(&Destination::of(&now)) {
                self.ai_drop(at, Some(t!(app_ai::site_changed).to_owned()));
                continue;
            }
            if let Some(why) = self.ai_refusal(&now, &job.want) {
                self.ai_drop(at, Some(why));
                continue;
            }
            let next = self.net.next_id();
            let job = &mut self.net.ai[at];
            let Some((_, step)) = guarded_step(&job.want, &now) else {
                at += 1;
                continue;
            };
            job.first_use = None;
            job.step = step;
            job.id = next;
            job.limit = now.ai.root.clone();
            job.ticket.set_status(JobStatus::Running);
            // 送出前的核對沒過的話，這件會當場結束。
            let before = self.net.ai.len();
            self.ai_send(at);
            if self.net.ai.len() == before {
                at += 1;
            }
        }
    }

    /// 第一次使用的視窗按了「允許」或「取消」：同一筆連線上等著的一起處理。
    pub(super) fn answer_first_use(&mut self, at: usize, yes: bool, cx: &mut Context<Self>) {
        let site = self.net.ai[at].site.clone();
        if !yes {
            while let Some(at) = self
                .net
                .ai
                .iter()
                .position(|j| j.site == site && j.first_use.is_some())
            {
                self.net.ai[at].ticket.cancel();
                self.ai_drop(at, None);
            }
            return;
        }
        // 視窗上寫的那一台才算確認過。
        let shown = self.net.ai[at].first_use.clone();
        if self.site(&site).map(Destination::of) == shown {
            self.vouch_site(&site, cx);
        }
        self.ai_resume_first_use(&site);
    }

    /// 動手或交出結果前重讀別的視窗改過的開關與連線；讀不到就用手上的。
    pub(in crate::main_view) fn reload_ai(&mut self, cx: &mut Context<Self>) {
        self.reload_remote_settings(cx);
        self.reload_sites(cx);
    }

    /// 開關或連線的限制現在不准這件事的話，回原因。
    pub(super) fn ai_refusal(&self, site: &Site, want: &AiWork) -> Option<String> {
        if !self.settings.remote.enabled {
            return Some(t!(app_ai::ai_turned_off).to_owned());
        }
        let switched_off = self.settings.remote.allow.refusal(tool_of(want));
        switched_off.or_else(|| site_refusal(site, want))
    }

    /// 這個連線的 AI 限制改了：現在不准的，還沒動手的不做，做到一半的停下來。
    pub(crate) fn ai_permission_changed(&mut self, id: &str) {
        let Some(site) = self.site(id).cloned() else {
            return;
        };
        let mut at = 0;
        while at < self.net.ai.len() {
            let job = &self.net.ai[at];
            let why = (job.site == id)
                .then(|| self.ai_refusal(&site, &job.want))
                .flatten();
            match why {
                Some(_) if job.running() => {
                    job.ticket.cancel();
                    at += 1;
                }
                Some(why) => self.ai_drop(at, Some(why)),
                None => at += 1,
            }
        }
    }

    /// 列出途中限定的資料夾改了：照現在的限定重查一次。
    pub(super) fn ai_relimit(&mut self, at: usize, site: &Site) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        job.limit = site.ai.root.clone();
        if let AiWork::RemoteList { folder, .. } = &mut job.want
            && folder.is_none()
            && let Ok(Some(root)) = site.ai.folder()
        {
            *folder = Some(root);
        }
        if let Some(why) = self.ai_refusal(site, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let job = &mut self.net.ai[at];
        let Some((_, step)) = guarded_step(&job.want, site) else {
            return;
        };
        job.step = step;
        job.id = next;
        self.ai_send(at);
    }

    /// 走過的一層查完了：是真的資料夾才往下。
    pub(super) fn ai_guarded(&mut self, at: usize) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        let Step::Guard {
            need,
            entries,
            then,
        } = &mut job.step
        else {
            return;
        };
        let Some(folder) = need.pop_front() else {
            return;
        };
        let kind = entries
            .iter()
            .find(|e| e.path.as_ref() == Some(&folder))
            .map(|e| e.kind);
        entries.clear();
        let why = match kind {
            Some(RemoteKind::Folder) => None,
            Some(RemoteKind::Link) => Some(t!(app_ai::folder_is_link(&folder))),
            _ => Some(t!(app_ai::folder_not_listed(&folder))),
        };
        if let Some(why) = why {
            return self.ai_drop(at, Some(why));
        }
        job.id = next;
        if need.is_empty() {
            let then = std::mem::replace(then.as_mut(), Step::Confirm);
            job.step = then;
        }
        self.ai_send(at);
    }

    /// 把目前這一步交給引擎。
    pub(super) fn ai_send(&mut self, at: usize) {
        let job = &self.net.ai[at];
        let (id, site) = (job.id, job.site.clone());
        let command = match &job.step {
            Step::Guard { need, .. } => Command::List {
                id,
                site,
                path: need.front().and_then(RemotePath::parent),
            },
            Step::List { folder, .. } => Command::List {
                id,
                site,
                path: folder.clone(),
            },
            Step::Find { parents, .. } => Command::List {
                id,
                site,
                path: parents.front().cloned(),
            },
            Step::Check(work) => {
                // 開始傳之前再核對一次位置沒有被換成連結。
                if !local_in_place(work) {
                    return self.ai_drop(at, Some(moved().to_owned()));
                }
                Command::Prepare {
                    id,
                    site,
                    work: work.clone(),
                    by_ai: true,
                    grant: self.net.ai[at].ticket.grant(),
                    exact: job
                        .exact
                        .as_ref()
                        .map_or_else(Vec::new, |e| e.names.clone()),
                }
            }
            Step::Confirm | Step::Run(_) => return,
        };
        self.net.send(command);
    }

    /// 還沒動手就結束：`why` 是沒做成的原因，`None` 是取消。
    pub(super) fn ai_drop(&mut self, at: usize, why: Option<String>) {
        let job = self.net.ai.remove(at);
        self.net.send(Command::Cancel { id: job.id });
        match why {
            Some(why) => job.ticket.fail(why),
            None => job.ticket.finish_cancelled(None),
        }
    }

    /// 不用動手就有結果了（例如全部都不能做）。
    pub(super) fn ai_end_idle(&mut self, at: usize) {
        let job = self.net.ai.remove(at);
        self.net.send(Command::Cancel { id: job.id });
        finish(&job, false);
    }
}
