//! 「整個計畫一次同意」（`propose_plan`）的型別：AI 送來的步驟、畫面列出的計畫、
//! 每一步的狀態與做完回給 AI 的結果。每一項確切做到哪裡在 [`crate::plan_sheet`]。

use serde::{Deserialize, Serialize};

use crate::remote::{Changed, Problem, RenameItem};

/// 一個計畫最多幾步。
pub const MOST_STEPS: usize = 20;

/// AI 送來的一步。欄位多的、少的都不收。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum AskStep {
    /// 建一個資料夾（完整路徑）。
    NewFolder { path: String },
    /// 改名；一步裡的項目要在同一個資料夾。
    Rename { items: Vec<RenameItem> },
    Move {
        paths: Vec<String>,
        into: String,
        #[serde(default)]
        replace: bool,
    },
    /// 丟資源回收筒。
    Trash { paths: Vec<String> },
    Compress {
        output: String,
        sources: Vec<String>,
        #[serde(default)]
        replace: bool,
    },
    Extract {
        archive: String,
        #[serde(default)]
        into: Option<String>,
        #[serde(default)]
        replace: bool,
    },
    /// 上傳到遠端連線；不覆蓋。
    Upload {
        connection: String,
        sources: Vec<String>,
        into: String,
    },
    Download {
        connection: String,
        paths: Vec<String>,
        into: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    #[default]
    NewFolder,
    Rename,
    Move,
    Trash,
    Compress,
    Extract,
    Upload,
    Download,
}

impl PlanKind {
    /// 來源在遠端。
    pub fn remote_source(self) -> bool {
        self == Self::Download
    }

    /// 目的地在遠端。
    pub fn remote_target(self) -> bool {
        self == Self::Upload
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// 還沒輪到。
    #[default]
    Waiting,
    Running,
    /// 停下來問使用者（目的地多了同名、來源被改過）。
    Asking,
    Done,
    Failed,
    /// 使用者取消勾選（含連帶取消）。
    Skipped,
    /// 前面的步驟沒做成，或整個計畫沒有開始。
    NotRun,
}

/// 一步裡的一項（一個檔案或資料夾），照 AI 寫的。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanItem {
    /// 從哪裡；建資料夾沒有。
    pub from: Option<String>,
    /// 做完在哪裡；丟回收筒沒有，解壓縮事先不知道。
    pub to: Option<String>,
    pub checked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanStep {
    pub kind: PlanKind,
    pub items: Vec<PlanItem>,
    /// 目的資料夾（本機或遠端）；壓縮是輸出檔。改名、丟回收筒、建資料夾沒有。
    pub into: Option<String>,
    /// 上傳、下載的連線（名稱或 `id`）。
    pub connection: Option<String>,
    pub replace: bool,
    pub state: StepState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<PlanStep>,
}

impl Plan {
    pub fn set_item(&mut self, step: usize, item: usize, checked: bool) {
        if let Some(found) = self.steps.get_mut(step).and_then(|s| s.items.get_mut(item)) {
            found.checked = checked;
        }
    }
}

/// 一步的結果。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StepReport {
    /// 第幾步，從 1 起算。
    pub step: u32,
    pub action: PlanKind,
    pub state: StepState,
    /// 做了的。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<Changed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<Problem>,
    /// 使用者取消勾選（含連帶取消）的項目。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `propose_plan` 做完（或停下來）回給 AI 的。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanReport {
    pub steps: Vec<StepReport>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// 每一步的每一項都做了。
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl PlanReport {
    /// 依各步的狀態算合計。
    pub fn of(steps: Vec<StepReport>, notes: Vec<String>) -> Self {
        let done = steps.iter().filter(|s| s.state == StepState::Done).count();
        let complete = done == steps.len()
            && steps
                .iter()
                .all(|s| s.unchecked.is_empty() && s.failed.is_empty());
        Self {
            steps_done: done as u32,
            steps_total: steps.len() as u32,
            complete,
            notes,
            steps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_counts_what_was_really_done() {
        let one = |state| StepReport {
            state,
            ..StepReport::default()
        };
        let report = PlanReport::of(
            vec![
                one(StepState::Done),
                one(StepState::Failed),
                one(StepState::NotRun),
            ],
            Vec::new(),
        );
        assert_eq!((report.steps_done, report.steps_total), (1, 3));
        assert!(!report.complete);
        assert!(PlanReport::of(vec![one(StepState::Done)], Vec::new()).complete);
    }
}
