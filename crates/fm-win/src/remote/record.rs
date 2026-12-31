//! AI 動作紀錄（`ai-log.jsonl`，格式在 [`fm_core::ai_log`]）。
//!
//! 所有路（MCP、命令列）都經過這裡，所以只在這裡寫。開了工作的，工作結束時寫；
//! 沒開工作的（被拒絕、馬上做完）回答時寫。寫不進去不影響動作本身。

use std::sync::Arc;

use fm_core::ai_job::{AiJob, JobStatus};
use fm_core::ai_log::{self, Entry};
use fm_core::ai_plan::StepState;
use fm_core::net::{Protocol, Site};
use fm_core::remote::{Answer, Ask, Refusal};
use fm_core::settings::Store;
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::server::Shared;

/// 一筆紀錄的對象最多幾個字、清單最多寫幾個。
const TARGET: usize = 600;
const LISTED: usize = 10;

/// 寫紀錄要知道的兩件事；不用記的工具回 `None`。
pub(super) struct Record {
    tool: &'static str,
    target: String,
    task: Option<String>,
}

fn list(items: &[String]) -> String {
    let mut text = items
        .iter()
        .take(LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > LISTED {
        text.push_str(&format!(" (+{})", items.len() - LISTED));
    }
    text
}

fn account(user: &str, host: &str, port: u16) -> String {
    format!("{user}@{host}:{port}")
}

/// 連線名稱換成 `帳號@主機:埠`；找不到就寫名稱。
fn site(shared: &Shared, connection: &str) -> String {
    let wanted = connection.trim();
    let sites: Vec<Site> = shared
        .follow
        .get()
        .and_then(|dir| Store::new(dir).read().ok().flatten())
        .map(|settings| settings.sites)
        .unwrap_or_default();
    sites
        .iter()
        .find(|s| s.id == wanted || s.name.to_lowercase() == wanted.to_lowercase())
        .map_or_else(|| wanted.to_owned(), |s| account(&s.user, &s.host, s.port))
}

impl Record {
    pub(super) fn of(shared: &Shared, ask: &Ask, task: Option<&str>) -> Option<Self> {
        let target = match ask {
            Ask::Image { sources, .. } => list(sources),
            Ask::Encode { file, .. } | Ask::Split { file, .. } | Ask::Join { file } => file.clone(),
            Ask::Extract {
                archive,
                into: Some(into),
                ..
            } => format!("{archive} -> {into}"),
            Ask::Extract { archive, .. } => archive.clone(),
            Ask::Compress { output, .. } => output.clone(),
            Ask::RemoteAdd {
                host,
                user,
                port,
                protocol,
                ..
            } => {
                let default = match protocol.as_deref() {
                    Some("ftp") => Protocol::Ftp,
                    Some("ftps_explicit") => Protocol::FtpsExplicit,
                    Some("ftps_implicit") => Protocol::FtpsImplicit,
                    _ => Protocol::Sftp,
                };
                let port = port.unwrap_or(u32::from(default.default_port()));
                format!("{user}@{host}:{port}")
            }
            Ask::RemoteDownload { connection, .. }
            | Ask::RemoteUpload { connection, .. }
            | Ask::RemoteRename { connection, .. }
            | Ask::RemoteDelete { connection, .. }
            | Ask::RemoteMove { connection, .. } => site(shared, connection),
            Ask::Mount { iso } | Ask::Unmount { iso } => iso.clone(),
            Ask::ProposeRename { items } => list(
                &items
                    .iter()
                    .map(|i| format!("{} -> {}", i.path, i.name))
                    .collect::<Vec<_>>(),
            ),
            Ask::ProposeMove { paths, into, .. } => format!("{} -> {into}", list(paths)),
            Ask::ProposeTrash { paths } => list(paths),
            // 復原哪一件寫在工作的標題上。
            Ask::Undo { .. } => String::new(),
            Ask::ProposePlan { .. } => String::new(),
            // 只記主機與檔名，查詢字串裡常有權杖。
            Ask::DownloadUrl { url, into } => format!("{} -> {into}", ai_log::url_target(url)),
            _ => return None,
        };
        Some(Self {
            tool: ask.tool(),
            target: target.chars().take(TARGET).collect(),
            task: task.map(str::to_owned),
        })
    }

    /// 這次要求開的工作結束時寫。
    pub(super) fn follow(self, shared: &Arc<Shared>, job: &AiJob) {
        let shared = shared.clone();
        // 掛鉤握著工作會繞一圈放不掉，要用的值在掛上去之前拿。
        let startup = !job.startup().is_empty();
        let (logged, undoes) = (job.logged.clone(), job.undoes.clone());
        let part = job.undoes_step.clone();
        let mut this = self;
        if this.target.is_empty() {
            this.target = job.title.chars().take(TARGET).collect();
        }
        job.on_end(Box::new(move |status, answer, confirmed| {
            let result = outcome(status, answer);
            let undone = Undone {
                whole: undone_by(result, undoes.get().copied()),
                step: undone_by(result, part.get().copied()),
            };
            let at = this.write(&shared, result, confirmed, startup, undone);
            let _ = logged.set(at);
        }));
    }

    /// 沒開工作的：照回答寫。
    pub(super) fn answered(self, shared: &Shared, answer: &Answer) {
        let result = match answer {
            Answer::Error {
                code: Refusal::Failed | Refusal::Busy,
                ..
            } => "failed",
            Answer::Error { .. } => "refused",
            _ => "done",
        };
        self.write(shared, result, false, false, Undone::default());
    }

    /// 回傳這一行的 `at_ms`。
    fn write(
        self,
        shared: &Shared,
        result: &str,
        confirmed: bool,
        startup: bool,
        undone: Undone,
    ) -> u64 {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let Some(dir) = shared.follow.get() else {
            return at;
        };
        let entry = Entry {
            time: now(),
            tool: self.tool.to_owned(),
            target: self.target,
            result: result.to_owned(),
            confirmed,
            startup,
            at_ms: Some(at),
            task: self.task,
            undone: undone.whole,
            undone_plan: undone.step.map(|(plan, _)| plan),
            undone_step: undone.step.map(|(_, step)| step),
        };
        if let Ok(line) = serde_json::to_string(&entry) {
            let _ = ai_log::append(&dir.join(ai_log::FILE_NAME), &line);
        }
        at
    }
}

/// 這一筆復原掉的是哪一筆；整個計畫的一步另外寫第幾步。
#[derive(Default)]
struct Undone {
    whole: Option<u64>,
    step: Option<(u64, u32)>,
}

/// 復原一項都沒成功的，不可以把原本那一行標成已復原。
fn undone_by<T>(result: &str, undoes: Option<T>) -> Option<T> {
    undoes.filter(|_| matches!(result, "done" | "partial"))
}

/// 工作實際做到什麼：全部失敗是 `failed`、一項都沒做是 `cancelled`、只做了一部分
/// 是 `partial`。
fn outcome(status: JobStatus, answer: Option<&Answer>) -> &'static str {
    // （做了、失敗、沒做）幾項。
    let counts = answer.and_then(|answer| match answer {
        Answer::Proposed(p) => Some((p.done_total, p.failed_total, p.unchecked_total)),
        Answer::Made(m) => Some((m.outputs_total, m.failed_total, 0)),
        Answer::Undone(u) => Some((u.done_total, u.failed_total, 0)),
        // 停下的那一步沒有逐項的帳也算失敗；沒做的步驟、取消勾選的算沒做。
        Answer::Plan(p) => Some((
            p.steps.iter().map(|s| s.done.len() as u64).sum(),
            p.steps
                .iter()
                .map(|s| match s.state {
                    StepState::Failed => s.failed.len().max(1) as u64,
                    _ => s.failed.len() as u64,
                })
                .sum(),
            p.steps
                .iter()
                .map(|s| {
                    s.unchecked.len() as u64
                        + u64::from(matches!(s.state, StepState::NotRun | StepState::Skipped))
                })
                .sum(),
        )),
        Answer::Extracted(e) => Some((e.outputs_total, e.failed_total, 0)),
        Answer::Compressed(c) => Some((u64::from(!c.output.is_empty()), c.failed_total, 0)),
        Answer::Transferred(t) | Answer::Changed(t) => {
            Some((t.outputs_total, t.failed_total, t.skipped_total))
        }
        _ => None,
    });
    match (status, counts) {
        (_, Some((0, 1.., _))) => "failed",
        (_, Some((1.., 1.., _))) => "partial",
        (JobStatus::Cancelled, Some((1.., 0, _))) => "partial",
        (JobStatus::Cancelled, _) => "cancelled",
        (JobStatus::Failed, _) => "failed",
        (_, Some((0, 0, _))) => "cancelled",
        (_, Some((_, 0, 1..))) => "partial",
        _ => "done",
    }
}

fn now() -> String {
    // SAFETY: 沒有參數，回傳值就是結果。
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fm_core::remote::Made;

    #[test]
    fn the_log_says_how_much_was_really_done() {
        let made = |done: u64, failed: u64| {
            Answer::Made(Made {
                outputs_total: done,
                failed_total: failed,
                ..Made::default()
            })
        };
        for (status, done, failed, expected) in [
            (JobStatus::Done, 2, 0, "done"),
            (JobStatus::Done, 0, 2, "failed"),
            (JobStatus::Done, 1, 1, "partial"),
            (JobStatus::Done, 0, 0, "cancelled"),
            (JobStatus::Cancelled, 1, 0, "partial"),
            (JobStatus::Cancelled, 0, 0, "cancelled"),
        ] {
            assert_eq!(outcome(status, Some(&made(done, failed))), expected);
        }
        assert_eq!(outcome(JobStatus::Failed, None), "failed");
    }

    #[test]
    fn a_plan_that_stopped_is_not_logged_as_done() {
        use fm_core::ai_plan::{PlanReport, StepReport};
        let step = |state, done: usize| StepReport {
            state,
            done: vec![fm_core::remote::Changed::default(); done],
            ..StepReport::default()
        };
        for (steps, expected) in [
            (vec![step(StepState::Done, 1)], "done"),
            (
                vec![step(StepState::Done, 1), step(StepState::Failed, 0)],
                "partial",
            ),
            (
                vec![step(StepState::Done, 1), step(StepState::NotRun, 0)],
                "partial",
            ),
            (
                vec![step(StepState::Failed, 0), step(StepState::NotRun, 0)],
                "failed",
            ),
        ] {
            let answer = Answer::Plan(PlanReport::of(steps, Vec::new()));
            assert_eq!(
                outcome(JobStatus::Done, Some(&answer)),
                expected,
                "{answer:?}"
            );
        }
    }

    #[test]
    fn an_undo_that_did_nothing_does_not_mark_the_original() {
        assert_eq!(undone_by("failed", Some(1)), None);
        assert_eq!(undone_by("cancelled", Some(1)), None);
        assert_eq!(undone_by("partial", Some(1)), Some(1));
        assert_eq!(undone_by("done", Some(1)), Some(1));
    }
}
