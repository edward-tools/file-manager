//! AI 要求的工作：管道伺服器與畫面共用的一份狀態。
//!
//! 伺服器建立、等結果、回答 `job` 查詢；畫面（或伺服器的背景執行緒）填進度與結果，
//! 使用者在工作列按取消、AI 用 `job --cancel` 取消，都只是舉起同一支旗子。

use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::remote::{Answer, Refusal};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// 排在別的檔案動作後面。
    Queued,
    #[default]
    Running,
    /// 檔案總管視窗正在問使用者（密碼，或要不要繼續）。
    WaitingUser,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobProgress {
    pub items_done: u64,
    pub items_total: u64,
    pub bytes_done: u64,
    /// 還不知道時是 0。
    pub bytes_total: u64,
}

/// `job` 的回答。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JobInfo {
    pub id: u64,
    /// 是哪個工具開的。
    pub tool: String,
    pub status: JobStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<JobProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// 做完（或取消時已經做掉的部分）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<Answer>>,
}

const WAITING: &str = "檔案總管視窗正在問使用者。請使用者到檔案總管回答，之後用 job 查結果。";
const CANCELLING: &str = "正在停止。";

#[derive(Default)]
struct Inner {
    status: JobStatus,
    progress: Option<JobProgress>,
    result: Option<Answer>,
}

#[derive(Debug)]
pub struct AiJob {
    pub id: u64,
    pub tool: &'static str,
    /// 工作列上的字（不含「AI 要求」）。
    pub title: String,
    /// 牽涉到的真正位置：回答前再核對一次它們還在允許範圍。
    pub paths: Vec<PathBuf>,
    cancel: AtomicBool,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.status)
    }
}

impl AiJob {
    pub fn new(id: u64, tool: &'static str, title: String, paths: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            id,
            tool,
            title,
            paths,
            cancel: AtomicBool::new(false),
            inner: Mutex::default(),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> JobStatus {
        self.inner().status
    }

    pub fn finished(&self) -> bool {
        self.status().finished()
    }

    /// 排隊、在做、等使用者；已經結束的不再改。
    pub fn set_status(&self, status: JobStatus) {
        let mut inner = self.inner();
        if !inner.status.finished() && !status.finished() {
            inner.status = status;
        }
    }

    pub fn progress(&self, progress: JobProgress) {
        self.inner().progress = Some(progress);
    }

    /// 有結果了。只算第一次。
    pub fn finish(&self, answer: Answer) {
        let status = match answer {
            Answer::Error { .. } => JobStatus::Failed,
            _ => JobStatus::Done,
        };
        self.end(status, Some(answer));
    }

    /// 被取消；`done` 是已經做掉的部分。
    pub fn finish_cancelled(&self, done: Option<Answer>) {
        self.end(JobStatus::Cancelled, done);
    }

    fn end(&self, status: JobStatus, result: Option<Answer>) {
        let mut inner = self.inner();
        if !inner.status.finished() {
            inner.status = status;
            inner.result = result;
        }
    }

    /// 做完的結果（不含取消的）。
    pub fn result(&self) -> Option<Answer> {
        let inner = self.inner();
        match inner.status {
            JobStatus::Done | JobStatus::Failed => inner.result.clone(),
            _ => None,
        }
    }

    pub fn info(&self) -> JobInfo {
        let inner = self.inner();
        let message = match inner.status {
            JobStatus::WaitingUser => Some(WAITING.to_owned()),
            status if !status.finished() && self.cancelled() => Some(CANCELLING.to_owned()),
            _ => None,
        };
        JobInfo {
            id: self.id,
            tool: self.tool.to_owned(),
            status: inner.status,
            progress: inner.progress.filter(|_| !inner.status.finished()),
            message,
            result: inner.result.clone().map(Box::new),
        }
    }
}

/// 做事的那一方拿的：沒交結果就丟掉（使用者在對話框按了取消、視窗關了……）算取消。
#[derive(Debug)]
pub struct AiTicket(pub Arc<AiJob>);

impl Deref for AiTicket {
    type Target = Arc<AiJob>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AiTicket {
    /// 做不成。
    pub fn fail(&self, message: impl Into<String>) {
        self.0.finish(Answer::error(Refusal::Failed, message));
    }
}

impl Drop for AiTicket {
    fn drop(&mut self) {
        self.0.finish_cancelled(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Arc<AiJob> {
        AiJob::new(1, "extract", "解壓縮".into(), Vec::new())
    }

    #[test]
    fn only_the_first_result_counts() {
        let job = job();
        job.set_status(JobStatus::WaitingUser);
        assert!(job.info().message.is_some());
        job.finish(Answer::error(Refusal::Failed, "x"));
        job.finish_cancelled(None);
        job.set_status(JobStatus::Running);
        assert_eq!(job.status(), JobStatus::Failed);
    }

    #[test]
    fn dropping_the_ticket_cancels() {
        let job = job();
        drop(AiTicket(job.clone()));
        assert_eq!(job.status(), JobStatus::Cancelled);
        assert!(job.result().is_none());
    }
}
