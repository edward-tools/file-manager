//! `prepare` 記下、`start` 照做的內容。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use fm_core::ops::{Blocked, Conflict, Exact, UndoToken};

use super::identity::Stamp;
use super::journal::{Code, Said};
use super::undo::Undo;

/// 各磁碟區（`Known::volume`）的大小：回收筒一顆磁碟一個，分開算。
pub(crate) type PerVolume = BTreeMap<u64, u64>;

/// 一個看過、記下樣子的項目。
#[derive(Clone, Debug)]
pub(crate) struct Known {
    /// 一般寫法。
    pub path: PathBuf,
    pub stamp: Stamp,
}

impl Known {
    /// 所在的磁碟區；磁碟不提供時都算同一個（只會更嚴）。
    pub(crate) fn volume(&self) -> u64 {
        self.stamp.id.map_or(0, |id| id.volume)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Transfer {
    pub source: Known,
    /// 目的資料夾。
    pub into: Known,
    pub name: OsString,
    pub moving: bool,
    /// 跨磁碟（或磁碟不提供 ID，當成跨磁碟）。
    pub cross: bool,
    /// 複製到自己所在的資料夾：自動命名。
    pub duplicate: bool,
    /// 在 `Plan::conflicts` 的第幾個，以及當時目的地那一個。
    pub conflict: Option<(usize, Option<Known>)>,
    pub bytes: u64,
    /// `source` 是另存的一份時，原檔的紀錄：放好、確認完整後刪原檔。
    pub origin: Option<std::sync::Arc<super::origin::Origin>>,
    /// 照表上寫的放，不另外取名。
    pub exact: Option<Arc<Exact>>,
}

#[derive(Clone, Debug)]
pub(crate) enum Step {
    CreateFolder {
        parent: Known,
        name: OsString,
    },
    CreateFile {
        parent: Known,
        name: OsString,
        template: fm_core::ops::NewTemplate,
    },
    Rename {
        source: Known,
        name: OsString,
    },
    Transfer(Box<Transfer>),
    Recycle {
        source: Known,
    },
    /// 把回收筒裡的 `source` 放回 `original`。
    Restore {
        source: Known,
        original: PathBuf,
        /// 同 `Transfer::conflict`。
        conflict: Option<(usize, Option<Known>)>,
    },
    /// 永久刪除回收筒裡的 `source`。
    Purge {
        source: Known,
        original: PathBuf,
    },
    /// `id` 是復原紀錄裡的那一步，做成了才拿掉。
    Undo {
        id: u64,
        undo: Box<Undo>,
    },
}

impl Step {
    /// 結果清單與紀錄上的來源與預定目的地。
    pub(crate) fn planned(&self) -> (PathBuf, Option<PathBuf>) {
        match self {
            Step::CreateFolder { parent, name } | Step::CreateFile { parent, name, .. } => {
                (parent.path.join(name), None)
            }
            Step::Rename { source, name } => {
                (source.path.clone(), Some(source.path.with_file_name(name)))
            }
            Step::Transfer(t) => (t.source.path.clone(), Some(t.into.path.join(&t.name))),
            Step::Recycle { source } => (source.path.clone(), None),
            // 回收筒裡的檔名沒有意義：清單與紀錄上用原本的路徑。
            Step::Restore { original, .. } | Step::Purge { original, .. } => {
                (original.clone(), None)
            }
            Step::Undo { undo, .. } => undo.planned(),
        }
    }

    pub(crate) fn bytes(&self) -> u64 {
        match self {
            Step::Transfer(t) => t.bytes,
            Step::Undo { undo, .. } => undo.bytes(),
            _ => 0,
        }
    }

    /// 要搬資料的排隊做。
    pub(crate) fn heavy(&self) -> bool {
        match self {
            Step::Transfer(t) => !t.moving || t.cross,
            Step::Undo { undo, .. } => undo.heavy(),
            _ => false,
        }
    }

    /// 要搬資料的那幾步寫進哪一顆磁碟（排隊以它為準）。
    pub(crate) fn disk(&self) -> Option<u64> {
        if !self.heavy() {
            return None;
        }
        match self {
            Step::Transfer(t) => Some(t.into.volume()),
            Step::Undo { undo, .. } => Some(undo.disk()),
            _ => None,
        }
    }
}

/// 檢查的結果（`Plan` 對應的內部內容）。
#[derive(Debug, Default)]
pub(crate) struct Draft {
    pub label: String,
    /// 寫進操作紀錄的代號；沒有的照 `label` 存。
    pub code: Option<Code>,
    pub steps: Vec<Step>,
    pub blocked: Vec<Blocked>,
    pub conflicts: Vec<Conflict>,
    pub warnings: Vec<String>,
    /// 已經在 `warnings` 提醒過「回收筒會清掉舊項目」的磁碟區。
    pub warned: BTreeSet<u64>,
    /// 批次改名：有一項沒成功就停，後面的不動。
    pub stop_on_failure: bool,
    /// 這次是在復原哪一件。
    pub undoing: Option<UndoToken>,
    /// 復原時：舊檔還在回收筒裡等著救回的步驟編號（含這次被擋下的）。
    pub olds: Vec<u64>,
    /// 解壓、壓縮：不走 `steps`。
    pub archive: Option<Box<super::archive::Task>>,
    /// 做出新檔案（轉檔、分割…）：不走 `steps`。
    pub make: Option<Box<fm_core::tools::Make>>,
    /// `make` 要讀多少資料。
    pub make_bytes: u64,
    /// 要先問使用者的事。
    pub need: Option<fm_core::archive::Need>,
    /// AI 要求的（復原紀錄分開算）。
    pub by_ai: bool,
    /// AI 要求的：使用者允許這一次寫進「啟動」資料夾的地方。
    pub ai_grant: Vec<fm_core::ai_job::StartupPlace>,
}

impl Draft {
    pub(crate) fn name(&mut self, code: Code) {
        self.label = code.text();
        self.code = Some(code);
    }

    /// 照 `exact` 寫的做，不另外取名。
    pub(crate) fn follow(&mut self, exact: Arc<Exact>) {
        for step in &mut self.steps {
            if let Step::Transfer(t) = step {
                t.exact = Some(exact.clone());
            }
        }
        if let Some(task) = &mut self.archive {
            task.follow(exact);
        }
    }

    pub(crate) fn named(code: Code) -> Self {
        let mut draft = Self::default();
        draft.name(code);
        draft
    }

    /// 寫進操作紀錄的名稱。
    pub(crate) fn said(&self) -> Said {
        self.code
            .clone()
            .map_or_else(|| Said::from(&self.label), Said::from)
    }

    pub(crate) fn ready(&self) -> usize {
        if let Some(make) = &self.make {
            return make.sources().len();
        }
        self.archive
            .as_ref()
            .map_or(self.steps.len(), |task| task.ready())
    }

    pub(crate) fn bytes(&self) -> u64 {
        if self.make.is_some() {
            return self.make_bytes;
        }
        self.archive.as_ref().map_or_else(
            || self.steps.iter().map(Step::bytes).sum(),
            |task| task.bytes(),
        )
    }
}
