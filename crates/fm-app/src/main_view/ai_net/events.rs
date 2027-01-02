//! 引擎回報的事件：檢查結果、開始動手、確認視窗的回答、做完的帳。

use super::*;
use std::sync::PoisonError;

impl Main {
    /// 引擎回給 AI 工作的事件在這裡處理掉；其他的原樣交回去。
    pub(crate) fn ai_server_event(
        &mut self,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Event> {
        let id = match &event {
            Event::Entries { id, .. }
            | Event::Listed { id, .. }
            | Event::Failed { id, .. }
            | Event::Prepared { id, .. }
            | Event::Progress { id, .. }
            | Event::Finished { id, .. } => *id,
            _ => return Some(event),
        };
        let Some(at) = self.net.ai.iter().position(|j| j.id == id) else {
            return Some(event);
        };
        match event {
            Event::Entries { entries, .. } => {
                if let Step::Guard { entries: all, .. }
                | Step::List { entries: all, .. }
                | Step::Find { entries: all, .. } = &mut self.net.ai[at].step
                {
                    all.extend(entries);
                }
            }
            Event::Listed { path, .. } => self.ai_listed(at, path, cx),
            Event::Failed { kind, message, .. } => {
                self.ai_failed(at, kind, message, window, cx);
            }
            Event::Prepared {
                ready,
                clashes,
                refused,
                warnings,
                inside,
                ..
            } => self.ai_prepared(at, (ready, clashes, refused, warnings, inside), window, cx),
            Event::Progress { progress, .. } => {
                let job = &mut self.net.ai[at];
                job.ticket.progress(JobProgress {
                    items_done: progress.items_done as u64,
                    items_total: progress.items_total as u64,
                    bytes_done: progress.bytes_done,
                    bytes_total: progress.bytes_total,
                });
                job.progress = progress;
            }
            Event::Finished {
                items,
                cancelled,
                resumable,
                left,
                from_start,
                ..
            } => self.ai_transferred(at, (items, left), cancelled, (resumable, from_start), cx),
            _ => {}
        }
        cx.notify();
        None
    }

    /// 檢查完了：直接做、先問使用者，或確認過的跟現在不一樣就不做。
    pub(super) fn ai_prepared(
        &mut self,
        at: usize,
        (ready, clashes, refused, warnings, inside): Checked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 重新核對的時候被取消（或「AI 連線」關掉）：不往下做。
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        // 別的視窗改了連線或開關的話，這件工作在重讀時就結束了。
        let id = self.net.ai[at].id;
        self.reload_ai(cx);
        let Some(at) = self.net.ai.iter().position(|j| j.id == id) else {
            return;
        };
        let found = self
            .settings
            .sites
            .iter()
            .find(|s| s.id == self.net.ai[at].site);
        let Some(site) = found.cloned() else {
            return self.ai_drop(at, Some(t!(app_ai::site_gone).to_owned()));
        };
        if let Some(why) = self.ai_refusal(&site, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let job = &mut self.net.ai[at];
        let Step::Check(work) = &job.step else {
            return;
        };
        let work = work.clone();
        job.out.notes.extend(warnings.clone());
        job.out.failed.extend(
            refused
                .iter()
                .map(|r| failed_path(r.path.clone(), ai_text(r.kind, &r.message))),
        );
        self.net.ai_live.insert(job.site.clone());
        let replace = matches!(
            job.want,
            AiWork::RemoteUpload { replace: true, .. } | AiWork::RemoteMove { replace: true, .. }
        );
        let seen = Seen {
            work: work.clone(),
            clashes,
            refused,
            warnings,
            inside,
            to: Destination::of(&site),
        };
        if let Approval::Given(before) = &job.approval {
            if before.to != seen.to {
                return self.ai_drop(at, Some(t!(app_ai::site_changed).to_owned()));
            }
            if **before != seen {
                return self.ai_drop(at, Some(t!(app_ai::changed_after).to_owned()));
            }
            return self.ai_start(at, seen, replace, window, cx);
        }
        // 改名的新名稱已經有人用：不做，也不用問。
        if let Work::Rename { item, .. } = &work
            && !seen.clashes.is_empty()
        {
            job.out.failed.push(failed_path(
                item.path.as_str(),
                t!(app_ai::same_name_exists),
            ));
            return self.ai_end_idle(at);
        }
        if ready == 0 && seen.clashes.is_empty() {
            return self.ai_end_idle(at);
        }
        // 整個計畫裡的：要用的名稱已經有人用就先不傳，讓計畫停下來問。
        if let Some(exact) = &job.exact
            && !seen.clashes.is_empty()
        {
            let taken = seen.clashes.iter().map(|c| c.existing.path.clone());
            exact
                .taken
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(taken);
            return self.ai_end_idle(at);
        }
        if job.exact.as_ref().is_some_and(|exact| exact.probe) {
            return self.ai_end_idle(at);
        }
        // 搬移或覆蓋，但每一項都不能做或只能略過：沒有可以問的。
        let none_to_do = |source: &str, replace: bool| {
            seen.refused.iter().any(|r| r.path == source)
                || skipping(&seen.clashes, source, replace)
        };
        // 併進去的資料夾裡沒有一個檔能傳：也沒有可以問的。
        let mut merged = false;
        let nothing = match &work {
            Work::Move { items, .. } => items.iter().all(|i| none_to_do(i.path.as_str(), replace)),
            Work::Upload { items, .. } if replace => items.iter().all(|p| {
                let source = p.to_string_lossy();
                if none_to_do(&source, replace) {
                    return true;
                }
                let empty = merged_with_nothing_new(&seen.clashes, &seen.inside, &source);
                // 裡面還有子資料夾：可能有遠端沒有的空資料夾要建。
                merged |= empty
                    && seen
                        .inside
                        .iter()
                        .any(|i| i.path == source && i.folders > 1);
                empty
            }),
            _ => false,
        };
        // 同名的全部略過，不蓋任何東西，不用問。
        if nothing && merged {
            return self.ai_start(at, seen, replace, window, cx);
        }
        if nothing {
            for clash in &seen.clashes {
                job.out.skipped.push(clash.incoming.path.clone());
                if replace {
                    note_why(&mut job.out, clash, matches!(work, Work::Move { .. }));
                }
            }
            return self.ai_end_idle(at);
        }
        if matches!(job.approval, Approval::NotNeeded) {
            return self.ai_start(at, seen, replace, window, cx);
        }
        // 正在停下來關閉：不再跳新的確認視窗。
        if self.files.stopping || self.net.closing {
            job.ticket.cancel();
            return self.ai_drop(at, None);
        }
        let card = confirm_card(job.ticket.id, &site, &seen, replace);
        job.step = Step::Confirm;
        job.approval = Approval::Waiting(Box::new(seen));
        job.ticket.set_status(JobStatus::WaitingUser);
        // 先放掉這次的檢查；確認之後重新查。
        let id = job.id;
        self.net.send(Command::Cancel { id });
        self.show_dialog(Dialog::AiConfirm(Box::new(card)), window, cx);
    }

    /// 開始做。同名的：覆蓋要使用者確認過；下載另外取名；其他略過。
    pub(super) fn ai_start(
        &mut self,
        at: usize,
        seen: Seen,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 取消之後不可以開始動手。
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        let job = &mut self.net.ai[at];
        if !local_in_place(&seen.work) {
            return self.ai_drop(at, Some(moved().to_owned()));
        }
        let download = matches!(seen.work, Work::Download { .. });
        let mut decisions = Vec::new();
        for clash in &seen.clashes {
            decisions.push(if download {
                Decision::KeepBoth
            } else if replace && clash.cannot_replace.is_none() {
                Decision::Replace
            } else {
                job.out.skipped.push(clash.incoming.path.clone());
                if replace {
                    let moving = matches!(seen.work, Work::Move { .. });
                    note_why(&mut job.out, clash, moving);
                }
                Decision::Skip
            });
        }
        let id = job.id;
        let site = job.site.clone();
        let files = match &seen.work {
            Work::Upload { .. } => {
                // 略過的同名檔不算；資料夾同名是併進去，裡面的照傳。
                let skipped = seen
                    .clashes
                    .iter()
                    .zip(&decisions)
                    .filter(|(clash, d)| **d == Decision::Skip && !clash.incoming.folder)
                    .count();
                let all: u64 = seen.inside.iter().map(|i| i.files).sum();
                all.saturating_sub(skipped as u64)
            }
            _ => 0,
        };
        job.step = Step::Run(seen.work);
        if download {
            self.share_changes();
        }
        self.net.send(Command::Start { id, decisions });
        if files > 0 {
            self.ai_uploading(site, files, window, cx);
        }
    }

    /// AI 開始傳檔案出去：第一次傳到這條連線、或短時間傳很多時提醒。只提醒，不擋。
    pub(super) fn ai_uploading(
        &mut self,
        id: String,
        files: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_sites(cx);
        let first = !self.site(&id).is_some_and(|s| s.ai_uploaded);
        if first {
            self.change_sites(
                |sites| {
                    if let Some(found) = sites.iter_mut().find(|s| s.id == id) {
                        found.ai_uploaded = true;
                    }
                },
                cx,
            );
        }
        let now = cx.background_executor().now();
        let Some((files, since)) = self.net.ai_uploads.upload(&id, files, first, now) else {
            return;
        };
        let clock = self.ai.backend.as_ref().map(|r| r.now());
        let clock = clock.unwrap_or_else(SystemTime::now);
        let since = clock
            .checked_sub(now.saturating_duration_since(since))
            .unwrap_or(clock);
        let since = local_time_text(since);
        let name = self.site_name(&id);
        if !window.is_window_active()
            && let Some(downloads) = &self.loads.backend
        {
            downloads.notify(
                t!(app_ai::notice_title),
                &t!(app_ai::uploading_notice(&since, files, &name)),
            );
        }
        self.net.ai_notices.retain(|n| n.site != id);
        self.net.ai_notices.push(AiNotice {
            site: id,
            name,
            files,
            since,
        });
    }

    /// 確認視窗按了「確定」或「取消」。只有畫面上的操作會走到這裡。
    pub(crate) fn confirm_ai(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::AiConfirm(_))) {
            return;
        }
        let Some(Dialog::AiConfirm(card)) = self.end_dialog(window, cx) else {
            return;
        };
        self.answer_ai_confirm(card.job, yes, cx);
        // 重讀時可能連排著的其他工作一起結束了。
        self.close_stale_confirms(window, cx);
    }

    pub(super) fn answer_ai_confirm(&mut self, ticket: u64, yes: bool, cx: &mut Context<Self>) {
        // 視窗開著（或排隊）的時候連線改指到別台、開關關掉或限制收緊：重讀後不做。
        if yes {
            self.reload_ai(cx);
        }
        let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.ticket.id == ticket && j.confirming())
        else {
            return;
        };
        if yes {
            self.net.ai[at].ticket.confirm();
        }
        if self.net.ai[at].first_use.is_some() {
            return self.answer_first_use(at, yes, cx);
        }
        if !yes {
            self.net.ai[at].ticket.cancel();
            return self.ai_drop(at, None);
        }
        let site = self.net.ai[at].site.clone();
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        if let Approval::Waiting(seen) = &self.net.ai[at].approval
            && let Some(now) = self.settings.sites.iter().find(|s| s.id == site)
            && Destination::of(now) != seen.to
        {
            return self.ai_drop(at, Some(t!(app_ai::site_changed).to_owned()));
        }
        if !self.define(&site) {
            return self.ai_drop(at, Some(t!(app_ai::site_gone).to_owned()));
        }
        let Some(now) = self.site(&site).cloned() else {
            return self.ai_drop(at, Some(t!(app_ai::site_gone).to_owned()));
        };
        if let Some(why) = self.ai_refusal(&now, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        let Some((_, step)) = guarded_step(&job.want, &now) else {
            return;
        };
        let Approval::Waiting(seen) = std::mem::replace(&mut job.approval, Approval::NotNeeded)
        else {
            return;
        };
        job.approval = Approval::Given(seen);
        job.out = Transferred {
            site: job.out.site.clone(),
            ..Default::default()
        };
        job.id = next;
        job.step = step;
        job.ticket.set_status(JobStatus::Running);
        self.ai_send(at);
    }

    pub(super) fn ai_listed(&mut self, at: usize, path: RemotePath, cx: &mut Context<Self>) {
        self.net.ai_live.insert(self.net.ai[at].site.clone());
        if matches!(self.net.ai[at].step, Step::Guard { .. }) {
            return self.ai_guarded(at);
        }
        let mut at = at;
        if matches!(self.net.ai[at].step, Step::List { .. }) {
            // 交出清單前看現在的開關與限制（可能是等密碼的時候改的）。
            let id = self.net.ai[at].id;
            self.reload_ai(cx);
            let Some(found) = self.net.ai.iter().position(|j| j.id == id) else {
                return;
            };
            at = found;
            let Some(site) = self.site(&self.net.ai[at].site).cloned() else {
                return self.ai_drop(at, Some(t!(app_ai::site_gone).to_owned()));
            };
            if site.ai.root != self.net.ai[at].limit {
                return self.ai_relimit(at, &site);
            }
            if let Some(why) = self.ai_refusal(&site, &self.net.ai[at].want) {
                return self.ai_drop(at, Some(why));
            }
        }
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        match &mut job.step {
            Step::List {
                offset, entries, ..
            } => {
                let found = page(
                    job.out.site.clone(),
                    path.to_string(),
                    std::mem::take(entries),
                    *offset,
                );
                self.net.ai.remove(at).ticket.finish(Answer::Remote(found));
            }
            Step::Find {
                paths,
                parents,
                entries,
                items,
                ..
            } => {
                let Some(parent) = parents.pop_front() else {
                    return;
                };
                for wanted in paths
                    .iter()
                    .filter(|p| p.parent().as_ref() == Some(&parent))
                {
                    let found = entries.iter().find(|e| e.path.as_ref() == Some(wanted));
                    match found {
                        Some(found) => items.push(RemoteTarget {
                            path: wanted.clone(),
                            kind: found.kind,
                            size: found.size,
                            modified: found.modified.filter(|_| !found.approximate_time),
                        }),
                        None => job
                            .out
                            .failed
                            .push(failed_path(wanted.as_str(), t!(app_ai::not_on_server))),
                    }
                }
                entries.clear();
                job.id = next;
                self.ai_found(at);
            }
            _ => {}
        }
    }

    /// 上一層列完一個：還有就列下一個，都列完就送去檢查。
    pub(super) fn ai_found(&mut self, at: usize) {
        let job = &mut self.net.ai[at];
        let Step::Find {
            then,
            parents,
            items,
            ..
        } = &mut job.step
        else {
            return;
        };
        if parents.is_empty() {
            if items.is_empty() {
                // 確認過的東西不見了。
                if matches!(job.approval, Approval::Given(_)) {
                    return self.ai_drop(at, Some(t!(app_ai::changed_after).to_owned()));
                }
                return self.ai_end_idle(at);
            }
            let mut items = std::mem::take(items);
            if matches!(then, Then::Delete) {
                items = without_nested(items, &mut job.out.notes);
            }
            let work = match then {
                Then::Download(into) => Work::Download {
                    items,
                    into: std::mem::take(into),
                },
                Then::Rename(name) => Work::Rename {
                    item: items.remove(0),
                    name: std::mem::take(name),
                },
                Then::Delete => Work::Delete { items },
                Then::Move(into) => Work::Move {
                    items,
                    into: into.clone(),
                },
            };
            job.step = Step::Check(work);
        }
        self.ai_send(at);
    }

    pub(super) fn ai_failed(
        &mut self,
        at: usize,
        kind: FailKind,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        // 找不到或沒權限的是那一個資料夾，其他要處理的照做。
        if let Step::Find {
            paths,
            parents,
            entries,
            ..
        } = &mut job.step
            && matches!(kind, FailKind::NotFound | FailKind::Denied)
            && let Some(parent) = parents.pop_front()
        {
            for wanted in paths
                .iter()
                .filter(|p| p.parent().as_ref() == Some(&parent))
            {
                job.out
                    .failed
                    .push(failed_path(wanted.as_str(), ai_text(kind, &message)));
            }
            entries.clear();
            job.id = next;
            return self.ai_found(at);
        }
        let job = self.net.ai.remove(at);
        self.ai_wrote_locally(&job, cx);
        if !matches!(
            kind,
            FailKind::NotFound | FailKind::Denied | FailKind::Unsupported | FailKind::Other
        ) {
            self.net.ai_live.remove(&job.site);
        }
        match kind {
            FailKind::Cancelled => job.ticket.finish_cancelled(None),
            FailKind::IdentityChanged => {
                let why = ai_text(kind, &message);
                job.ticket.fail(t!(app_ai::identity_not_accepted(&why)));
                self.identity_changed(job.site.clone(), message, window, cx);
            }
            _ => job.ticket.fail(ai_text(kind, &message)),
        }
    }

    /// AI 的下載做完（或停了）：跟使用者的下載一樣，算檔案總管自己改的。
    pub(super) fn ai_wrote_locally(&mut self, job: &AiTransfer, cx: &mut Context<Self>) {
        if let Some(Work::Download { into, .. }) = job.running_work() {
            self.own_changed(vec![into.clone()], cx);
        }
    }

    pub(super) fn ai_transferred(
        &mut self,
        at: usize,
        (items, left): (Vec<ItemReport>, Vec<String>),
        cancelled: bool,
        (resumable, from_start): (bool, bool),
        cx: &mut Context<Self>,
    ) {
        let mut job = self.net.ai.remove(at);
        self.ai_wrote_locally(&job, cx);
        self.say_left_behind(&job.title, &items, cx);
        let verb = job.verb();
        let deleting = matches!(job.want, AiWork::RemoteDelete { .. });
        let mut done = Vec::new();
        // 原樣的「來源 → 實際位置」：本機路徑也算（`done` 只認遠端的）。
        let mut placed = Vec::new();
        let mut unsure = false;
        // 關閉檔案總管時停下來的，或引擎不在了（沒有項目可指）。
        let mut lost_track = self.net.closing && cancelled;
        for item in items {
            unsure |= matches!(item.state, ItemState::Uncertain { .. });
            lost_track |= item.source.is_empty() && unsure;
            let failed = |reason: String| {
                (!job.out.failed.iter().any(|f| f.path == item.source))
                    .then(|| failed_path(item.source.clone(), reason))
            };
            match item.state {
                ItemState::Done { now } => {
                    placed.extend(now.clone().map(|now| (item.source.clone(), now)));
                    done.push((
                        RemotePath::parse(&item.source),
                        now.as_deref().and_then(RemotePath::parse),
                    ));
                    if deleting {
                        job.out.outputs.push(item.source);
                    } else {
                        job.out.outputs.extend(now);
                    }
                }
                // 取消時沒做到的也是 `Skipped`，那不是「已經有同名的」。
                ItemState::Skipped => {
                    if cancelled {
                        // 本來就列在略過的不再算一次沒做。
                        if verb.is_some() && !job.out.skipped.contains(&item.source) {
                            let found = failed(t!(app_ai::item_cancelled).to_owned());
                            job.out.failed.extend(found);
                        }
                    } else if !job.out.skipped.contains(&item.source) {
                        job.out.skipped.push(item.source.clone());
                    }
                }
                ItemState::Failed { message, kind } => {
                    // 留下東西的用固定的說法，不帶原因的原文。
                    let said = item.brief.unwrap_or_else(|| ai_text(kind, &message));
                    // 搬好、傳好了，只是舊檔備份或暫存檔刪不掉：不算失敗，AI 才不會再做一次。
                    // 整則都是這種時引擎才用這兩句開頭。
                    let whole = starts_moved_but(&message) || starts_uploaded_but(&message);
                    if whole
                        && let Step::Run(work) = &job.step
                        && let Some(new) = placed_at(work, job.exact.as_ref(), &item.source)
                    {
                        job.out.outputs.push(new.to_string());
                        placed.push((item.source.clone(), new.to_string()));
                        job.out.notes.push(t!(app_ai::new_location(&said, &new)));
                        done.push((RemotePath::parse(&item.source), Some(new)));
                        continue;
                    }
                    let found = failed(match verb {
                        Some(verb) if denied(&message) => t!(app_ai::account_cannot(verb, &said)),
                        _ => said,
                    });
                    job.out.failed.extend(found);
                }
                ItemState::Uncertain { message } => {
                    let said = item.brief.unwrap_or_else(|| plain(&message));
                    let found = failed(t!(app_ai::maybe_not_done(&said)));
                    job.out.failed.extend(found);
                }
            }
        }
        job.ticket.set_placed(placed);
        // 刪資料夾做到一半：還在的一項一項列出來（超過上限看 `failed_total`）。
        let why = if unsure {
            t!(app_ai::maybe_deleted)
        } else {
            t!(app_ai::still_there)
        };
        let listed: std::collections::HashSet<String> =
            job.out.failed.iter().map(|f| f.path.clone()).collect();
        job.out.failed.extend(
            left.into_iter()
                .filter(|path| !listed.contains(path))
                .map(|path| failed_path(path, why)),
        );
        if lost_track {
            job.out.notes.insert(0, t!(app_ai::unsure).to_owned());
        }
        if resumable {
            let mut note = t!(app_ai::resumable).to_owned();
            if from_start {
                note.push_str(t!(app_ai::from_start));
            }
            job.out.notes.insert(0, note);
        }
        finish(&job, cancelled);
        let Step::Run(work) = &job.step else {
            return;
        };
        // 改掉的東西：看著它的分頁跟過去。
        let followed = if matches!(
            work,
            Work::Rename { .. } | Work::Move { .. } | Work::Delete { .. }
        ) {
            self.follow_moved(&job.site, &done, cx)
        } else {
            Vec::new()
        };
        // 使用者正看著有變動的資料夾：重新整理那一欄（分頁與位置不變）。
        if !self.net.live.contains(&job.site) {
            return;
        }
        let folders: Vec<RemotePath> = match work {
            Work::Upload { into, .. } => vec![into.clone()],
            Work::Rename { item, .. } => item.path.parent().into_iter().collect(),
            Work::Delete { items } => items.iter().filter_map(|i| i.path.parent()).collect(),
            Work::Move { items, into } => items
                .iter()
                .filter_map(|i| i.path.parent())
                .chain([into.clone()])
                .collect(),
            _ => return,
        };
        self.remote_changed(&job.site, &folders);
        let looking: Vec<_> = folders
            .into_iter()
            .map(|folder| site::location(&job.site, Some(folder)))
            .collect();
        let panes: Vec<u64> = self
            .panes
            .keys()
            .copied()
            .filter(|&id| self.is_visible(id))
            // 跟著換位置的欄也要列（背景分頁切回來時會自己列）。
            .filter(|&id| {
                followed.contains(&id)
                    || self
                        .ws
                        .pane_by_id(id)
                        .is_some_and(|p| looking.contains(&p.location))
            })
            .collect();
        for id in panes {
            self.reload(id, cx);
        }
    }
}
