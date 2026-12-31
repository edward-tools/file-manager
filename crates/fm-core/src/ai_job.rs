//! AI 要求的工作：管道伺服器與畫面共用的一份狀態。
//!
//! 伺服器建立、等結果、回答 `job` 查詢；畫面（或伺服器的背景執行緒）填進度與結果，
//! 使用者在工作列按取消、AI 用 `job --cancel` 取消，都只是舉起同一支旗子。

use crate::t;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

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
    /// 使用者在檔案總管按了暫停。
    Paused,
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

/// 這件工作要寫進「啟動」資料夾的地方；使用者按了允許才算數，只對這件工作、這些名稱有效。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupPlace {
    /// 真正的位置。
    pub folder: PathBuf,
    /// 要放進去的檔案或資料夾名稱（資料夾連同裡面的）。
    pub names: Vec<String>,
    /// 所有使用者的啟動資料夾。
    pub all_users: bool,
}

/// 工作結束時叫一次（寫動作紀錄用）：狀況、結果、使用者有沒有按過確定。
pub type OnEnd = Box<dyn FnOnce(JobStatus, Option<&Answer>, bool) + Send>;

#[derive(Default)]
struct Inner {
    status: JobStatus,
    progress: Option<JobProgress>,
    result: Option<Answer>,
    confirmed: bool,
    startup: Vec<StartupPlace>,
    startup_allowed: bool,
    note: Option<String>,
    partial: Option<Answer>,
    on_end: Option<OnEnd>,
}

#[derive(Debug)]
pub struct AiJob {
    pub id: u64,
    pub tool: &'static str,
    /// 工作列上的字（不含「AI 要求」）。
    pub title: String,
    /// 牽涉到的真正位置：回答前再核對一次它們還在允許範圍。
    pub paths: Vec<PathBuf>,
    /// AI 給的共用編號。
    pub task: OnceLock<String>,
    /// 紀錄檔寫了這件工作的那一行的 `at_ms`（復原時記是復原哪一筆）。
    pub logged: Arc<OnceLock<u64>>,
    /// 這件工作是復原：復原掉那一筆的 `at_ms`。
    pub undoes: Arc<OnceLock<u64>>,
    /// 整個計畫的一步：第幾步，從 1 起算。
    pub step: Option<u32>,
    /// 這件工作是復原整個計畫的一步：（計畫那一筆的 `at_ms`、第幾步）。
    pub undoes_step: Arc<OnceLock<(u64, u32)>>,
    cancel: AtomicBool,
    inner: Mutex<Inner>,
    /// 引擎回報的每一項「來源 → 實際位置」。整個計畫的步驟照它接，不回給 AI。
    placed: Mutex<Vec<(String, String)>>,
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
            task: OnceLock::new(),
            logged: Arc::default(),
            undoes: Arc::default(),
            step: None,
            undoes_step: Arc::default(),
            cancel: AtomicBool::new(false),
            inner: Mutex::default(),
            placed: Mutex::default(),
        })
    }

    /// 要在結束（`finish`）之前記。
    pub fn set_placed(&self, placed: Vec<(String, String)>) {
        *self.placed.lock().unwrap_or_else(PoisonError::into_inner) = placed;
    }

    pub fn placed(&self) -> Vec<(String, String)> {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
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
        if inner.status.finished() {
            return;
        }
        inner.status = status;
        inner.result = result;
        let Some(then) = inner.on_end.take() else {
            return;
        };
        let (result, confirmed) = (inner.result.clone(), inner.confirmed);
        drop(inner);
        then(status, result.as_ref(), confirmed);
    }

    /// 開工作的那一方在交出去之前設。
    pub fn ask_startup(&self, places: Vec<StartupPlace>) {
        self.inner().startup = places;
    }

    /// 這件工作要不要問啟動資料夾、問哪些。
    pub fn startup(&self) -> Vec<StartupPlace> {
        self.inner().startup.clone()
    }

    /// 使用者按了允許。`names` 是視窗上列出來、開工作時還不知道的名稱（解壓縮）。
    pub fn allow_startup(&self, names: Option<Vec<String>>) {
        let mut inner = self.inner();
        inner.startup_allowed = true;
        if let Some(names) = names {
            inner
                .startup
                .iter_mut()
                .for_each(|place| place.names = names.clone());
        }
    }

    pub fn startup_allowed(&self) -> bool {
        self.inner().startup_allowed
    }

    /// 交給動手那一層的許可；沒按允許就是空的。
    pub fn grant(&self) -> Vec<StartupPlace> {
        let inner = self.inner();
        match inner.startup_allowed {
            true => inner.startup.clone(),
            false => Vec::new(),
        }
    }

    /// 還沒做完時 `job` 多說的一句（例如下載被暫停）。
    pub fn set_note(&self, note: Option<String>) {
        self.inner().note = note;
    }

    /// 還沒做完時已經算好的部分；`job` 查得到。
    pub fn set_partial(&self, answer: Answer) {
        self.inner().partial = Some(answer);
    }

    pub fn partial(&self) -> Option<Answer> {
        self.inner().partial.clone()
    }

    /// 使用者在確認視窗按了確定。
    pub fn confirm(&self) {
        self.inner().confirmed = true;
    }

    /// 開工作的那一方在交出去之前設。
    pub fn on_end(&self, then: OnEnd) {
        let mut inner = self.inner();
        if !inner.status.finished() {
            inner.on_end = Some(then);
            return;
        }
        let (status, result, confirmed) = (inner.status, inner.result.clone(), inner.confirmed);
        drop(inner);
        then(status, result.as_ref(), confirmed);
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
            status if !status.finished() && inner.note.is_some() => inner.note.clone(),
            JobStatus::WaitingUser => Some(t!(core_ai::waiting).to_owned()),
            status if !status.finished() && self.cancelled() => {
                Some(t!(core_ai::cancelling).to_owned())
            }
            _ => None,
        };
        JobInfo {
            id: self.id,
            tool: self.tool.to_owned(),
            status: inner.status,
            progress: inner.progress.filter(|_| !inner.status.finished()),
            message,
            result: inner
                .result
                .clone()
                .or_else(|| inner.partial.clone().filter(|_| !inner.status.finished()))
                .map(Box::new),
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
