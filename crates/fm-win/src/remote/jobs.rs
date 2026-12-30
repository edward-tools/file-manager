//! AI 開的工作與 AI 掛載的光碟。都只在記憶體裡、都有上限：連開好幾天不會一直長。

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fm_core::ai_job::AiJob;
use fm_core::remote::Answer;

use super::guard;

/// 做完的工作保留幾個。
const KEPT: usize = 50;
/// 同時最多幾個還沒做完的。
const RUNNING: usize = 32;

/// AI 掛載、還沒退出的光碟。
struct Disc {
    iso: PathBuf,
    root: PathBuf,
    /// 「AI 連線」關過：不能再讀，但 AI 仍可以退出它。
    revoked: bool,
}

#[derive(Default)]
struct Inner {
    made: u64,
    list: VecDeque<Arc<AiJob>>,
    discs: Vec<Disc>,
    /// 這個編號以前開的工作，是關掉「AI 連線」之前的。
    revoked_before: u64,
    /// 掛載結果已經記過的工作：退出之後不會再從舊工作加回來。
    seen: HashSet<u64>,
}

impl Inner {
    fn harvest(&mut self) {
        for job in &self.list {
            if let Some(Answer::Mounted(disc)) = job.result()
                && self.seen.insert(job.id)
            {
                let iso = PathBuf::from(disc.iso);
                self.discs.retain(|old| old.iso != iso);
                self.discs.push(Disc {
                    iso,
                    root: PathBuf::from(disc.drive),
                    revoked: job.id - first_id() <= self.revoked_before,
                });
            }
        }
    }
}

/// 這個行程的工作編號從哪裡起算。
fn first_id() -> u64 {
    u64::from(std::process::id()) * 1000
}

#[derive(Default)]
pub(super) struct Jobs {
    inner: Mutex<Inner>,
}

impl Jobs {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 開一個新工作。還沒做完的太多時回 `None`。
    pub(super) fn create(
        &self,
        tool: &'static str,
        title: String,
        paths: Vec<PathBuf>,
    ) -> Option<Arc<AiJob>> {
        let mut inner = self.inner();
        inner.harvest();
        let mut finished = inner.list.iter().filter(|j| j.finished()).count();
        inner.list.retain(|job| {
            let drop = finished > KEPT && job.finished();
            finished -= usize::from(drop);
            !drop
        });
        if inner.list.len() - finished >= RUNNING {
            return None;
        }
        let kept: HashSet<u64> = inner.list.iter().map(|j| j.id).collect();
        inner.seen.retain(|id| kept.contains(id));
        inner.made += 1;
        // 另一個視窗接手之後，舊的編號不會剛好指到別的工作。
        let id = first_id() + inner.made;
        let job = AiJob::new(id, tool, title, paths);
        inner.list.push_back(job.clone());
        Some(job)
    }

    pub(super) fn get(&self, id: u64) -> Option<Arc<AiJob>> {
        self.inner().list.iter().find(|j| j.id == id).cloned()
    }

    /// AI 掛載、現在可以讓它讀的光碟根目錄：ISO 仍在允許範圍（`covers`），掛了之後
    /// 「AI 連線」沒關過。退出了（不管誰退的）就拿掉：代號可能被別的光碟用走。
    pub(super) fn discs(&self, covers: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let mut inner = self.inner();
        inner.harvest();
        inner.discs.retain(|disc| {
            crate::disc::mounted(&disc.iso).is_ok_and(|now| now.as_ref() == Some(&disc.root))
        });
        inner
            .discs
            .iter()
            .filter(|disc| !disc.revoked && covers(&disc.iso))
            .map(|disc| disc.root.clone())
            .collect()
    }

    /// AI 自己掛的那個 ISO（只比文字，不開檔）。
    pub(super) fn mounted_by_ai(&self, iso: &Path) -> Option<PathBuf> {
        let mut inner = self.inner();
        inner.harvest();
        let same = |known: &Path| {
            let lower = |p: &Path| p.to_string_lossy().to_lowercase();
            guard::within(known, iso) && guard::within(iso, known) || lower(known) == lower(iso)
        };
        inner
            .discs
            .iter()
            .find(|disc| same(&disc.iso))
            .map(|disc| disc.iso.clone())
    }

    /// 還有沒做完的工作或讀得到的光碟：收回權限時有東西要停。
    pub(super) fn busy(&self) -> bool {
        let mut inner = self.inner();
        inner.harvest();
        inner.list.iter().any(|j| !j.finished()) || inner.discs.iter().any(|d| !d.revoked)
    }

    /// 停掉碰到範圍外的工作。
    pub(super) fn cancel_outside(&self, covers: impl Fn(&Path) -> bool) {
        for job in &self.inner().list {
            if !job.finished() && !job.paths.iter().all(|path| covers(path)) {
                job.cancel();
            }
        }
    }

    /// 停掉這幾種工具開的、還沒做完的工作。
    pub(super) fn cancel_tools(&self, off: impl Fn(&str) -> bool) {
        for job in &self.inner().list {
            if !job.finished() && off(job.tool) {
                job.cancel();
            }
        }
    }

    /// 「AI 連線」關掉：工作全停，掛過的光碟都不能再讀。
    pub(super) fn revoke_all(&self) {
        let mut inner = self.inner();
        inner.harvest();
        inner.revoked_before = inner.made;
        inner.discs.iter_mut().for_each(|disc| disc.revoked = true);
        inner
            .list
            .iter()
            .filter(|job| !job.finished())
            .for_each(|job| job.cancel());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(jobs: &Jobs) -> Option<Arc<AiJob>> {
        jobs.create("hash", "雜湊".to_string(), Vec::new())
    }

    #[test]
    fn neither_finished_nor_unfinished_jobs_pile_up() {
        let jobs = Jobs::default();
        let first = make(&jobs).unwrap();
        first.finish_cancelled(None);
        for _ in 0..500 {
            make(&jobs).unwrap().finish_cancelled(None);
        }
        assert!(jobs.inner().list.len() <= KEPT + 1);
        assert!(jobs.get(first.id).is_none(), "舊的丟掉");
        let held: Vec<_> = (0..RUNNING).map(|_| make(&jobs).unwrap()).collect();
        assert!(make(&jobs).is_none(), "沒做完的太多就不收");
        held[0].finish_cancelled(None);
        assert!(make(&jobs).is_some());
    }
}
