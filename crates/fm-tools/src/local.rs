//! 真的讀硬碟的 [`Tools`]：每個要求一條背景執行緒，丟掉 `Receiver` 就停。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_channel::Sender;
use fm_core::api::Receiver;
use fm_core::tools::{
    CompareReport, Diff, DupFile, DupReport, GitStatus, JoinPlan, LargestReport, Newline,
    TextEncoding, TextPreview, ToolError, ToolEvent, ToolProgress, Tools,
};

use crate::util::Tick;

#[derive(Default)]
pub struct LocalTools;

fn run<T: Send + 'static>(
    work: impl FnOnce(&mut Tick) -> Result<T, ToolError> + Send + 'static,
) -> Receiver<ToolEvent<T>> {
    let (sender, receiver) = async_channel::unbounded();
    spawn(move || {
        let mut tick = |progress: &ToolProgress| {
            // 沒人在收就停手。
            sender
                .try_send(ToolEvent::Progress(progress.clone()))
                .is_ok()
        };
        let result = work(&mut tick);
        finish(&sender, result);
    });
    receiver
}

fn finish<T>(sender: &Sender<ToolEvent<T>>, result: Result<T, ToolError>) {
    let _ = sender.try_send(match result {
        Ok(value) => ToolEvent::Done(value),
        Err(e) => ToolEvent::Failed(e.message()),
    });
}

fn spawn(work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("fm-tool".into())
        .spawn(work);
}

impl Tools for LocalTools {
    fn duplicates(&self, roots: Vec<PathBuf>) -> Receiver<ToolEvent<DupReport>> {
        run(move |tick| crate::dup::find(&roots, tick))
    }

    fn largest(&self, roots: Vec<PathBuf>, limit: usize) -> Receiver<ToolEvent<LargestReport>> {
        run(move |tick| crate::dup::largest(&roots, limit, tick))
    }

    fn changed(&self, files: Vec<DupFile>) -> Receiver<ToolEvent<Vec<PathBuf>>> {
        run(move |_| Ok(crate::dup::changed(&files)))
    }

    fn compare(
        &self,
        left: PathBuf,
        right: PathBuf,
        by_content: bool,
    ) -> Receiver<ToolEvent<CompareReport>> {
        run(move |tick| crate::compare::folders(&left, &right, by_content, tick))
    }

    fn diff(&self, left: PathBuf, right: PathBuf) -> Receiver<ToolEvent<Diff>> {
        run(move |tick| crate::diff::files(&left, &right, tick))
    }

    fn text_preview(
        &self,
        path: PathBuf,
        from: Option<TextEncoding>,
        to: TextEncoding,
        newline: Newline,
    ) -> Receiver<ToolEvent<TextPreview>> {
        run(move |tick| crate::text::preview(&path, from, to, newline, tick))
    }

    fn join_plan(&self, first: PathBuf) -> Receiver<ToolEvent<JoinPlan>> {
        run(move |_| crate::split::plan(&first))
    }

    fn git_status(&self, folder: PathBuf) -> Receiver<ToolEvent<Option<GitStatus>>> {
        git(move |cancel| crate::git::status(&folder, cancel))
    }
}

impl LocalTools {
    /// 見 [`crate::git::status_within`]。
    pub fn git_status_within(
        &self,
        folder: PathBuf,
        inside: impl Fn(&std::path::Path) -> bool + Send + 'static,
    ) -> Receiver<ToolEvent<Option<GitStatus>>> {
        git(move |cancel| crate::git::status_within(&folder, cancel, &inside))
    }
}

fn git(
    work: impl FnOnce(Arc<AtomicBool>) -> Result<Option<GitStatus>, ToolError> + Send + 'static,
) -> Receiver<ToolEvent<Option<GitStatus>>> {
    let (sender, receiver) = async_channel::unbounded::<ToolEvent<Option<GitStatus>>>();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    // gix 只認旗標：另外看一下還有沒有人要結果。
    let (watched, flag, finished) = (sender.clone(), cancel.clone(), done.clone());
    spawn(move || {
        while !finished.load(Ordering::Relaxed) {
            if watched.is_closed() {
                flag.store(true, Ordering::Relaxed);
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    spawn(move || {
        let result = work(cancel);
        done.store(true, Ordering::Relaxed);
        finish(&sender, result);
    });
    receiver
}
