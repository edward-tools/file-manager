//! 轉圖片、轉編碼、分割、合併：實際的讀寫在 `fm-tools`，這裡接上進度、取消、紀錄與復原。

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Blocked, ItemOutcome, ItemResult, Outcome};
use fm_core::tools::{Make, ToolError};

use super::Shared;
use super::check::Cancelled;
use super::run::Live;
use super::shell::Control;
use super::step::{Draft, Known};
use super::undo::Undo;
use super::{identity, names};
use crate::error;

fn refused(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::Other, message)
}

pub(crate) fn prepare(what: &Make, cancelled: Cancelled) -> Result<Draft, FmError> {
    if let Make::Join { first } = what {
        let plan = fm_tools::split::plan(first).map_err(|e| refused(e.message()))?;
        if !plan.missing.is_empty() {
            return Err(refused(format!("缺少分割片：{}", plan.missing.join("、"))));
        }
        names::check(plan.name.as_ref())?;
    }
    let mut draft = Draft {
        label: fm_core::fileops::describe(&fm_core::ops::Request::Make(what.clone())),
        ..Draft::default()
    };
    let mut good = Vec::new();
    for source in what.sources() {
        if cancelled() {
            break;
        }
        match identity::stamp(&source) {
            Ok(stamp) if !stamp.folder => {
                draft.make_bytes += stamp.size;
                good.push(source);
            }
            Ok(_) => draft.blocked.push(Blocked {
                path: source,
                error: refused("資料夾不能這樣處理。"),
            }),
            Err(failure) => draft.blocked.push(Blocked {
                path: source,
                error: failure,
            }),
        }
    }
    if let Make::Join { first } = what {
        draft.make_bytes = fm_tools::split::plan(first).map_or(0, |p| p.bytes);
    }
    if !good.is_empty() {
        draft.make = Some(Box::new(match what {
            Make::Images { edit, .. } => Make::Images {
                items: good,
                edit: *edit,
            },
            other => other.clone(),
        }));
    }
    Ok(draft)
}

pub(crate) fn run(shared: &Shared, what: &Make, draft: &Draft, live: &Rc<Live>) -> Outcome {
    let sources = what.sources();
    let planned: Vec<(PathBuf, Option<PathBuf>)> =
        sources.iter().map(|s| (s.clone(), None)).collect();
    let journal = shared.journal.begin(&draft.label, &planned);
    let mut made = fm_tools::Made::default();
    let result = match &journal {
        Err(failure) => Err(ToolError::Failed(failure.message.clone())),
        Ok(_) => fm_tools::make(what, &mut made, &mut |progress| {
            live.current(progress.current.as_ref());
            live.amounts(
                progress.bytes_done,
                (progress.bytes_total > 0).then_some(progress.bytes_total),
                progress.done as usize,
            );
            !live.cancelled().load(Ordering::Acquire)
        }),
    };
    let cancelled = result == Err(ToolError::Cancelled);
    let done = |now: Option<&PathBuf>| ItemResult::Done { now: now.cloned() };
    // 圖片是一個來源一個結果（照順序）；其他是整件一個結果。
    let mut created = made.created.iter();
    let items: Vec<ItemOutcome> = sources
        .iter()
        .map(|source| {
            let result = match what {
                Make::Images { .. } => {
                    if let Some(failed) = made.failed.iter().find(|f| f.path == *source) {
                        ItemResult::Failed(refused(failed.why.clone()))
                    } else {
                        match (created.next(), &result) {
                            (Some(now), _) => done(Some(now)),
                            (None, Err(ToolError::Failed(why))) => {
                                ItemResult::Failed(refused(why.clone()))
                            }
                            (None, _) => ItemResult::Skipped,
                        }
                    }
                }
                _ => match &result {
                    Ok(()) => done(made.created.last()),
                    Err(ToolError::Cancelled) => ItemResult::Skipped,
                    Err(ToolError::Failed(why)) => ItemResult::Failed(refused(why.clone())),
                },
            };
            ItemOutcome {
                source: source.clone(),
                result,
            }
        })
        .collect();
    let undos: Vec<Undo> = made
        .created
        .iter()
        .filter_map(|path| {
            let stamp = identity::stamp(path).ok()?;
            Some(Undo::Copied {
                now: Known {
                    path: path.clone(),
                    stamp,
                },
                manifest: None,
            })
        })
        .collect();
    if let Ok(op) = journal {
        for (index, item) in items.iter().enumerate() {
            let text = match item.result {
                ItemResult::Done { .. } => "完成",
                _ => "沒有完成",
            };
            let _ = shared.journal.item(op, index, text);
        }
        let _ = shared.journal.end(op);
    }
    Outcome {
        items,
        cancelled,
        undo: shared.undo.add(draft.label.clone(), undos, draft.by_ai),
        notes: made
            .notes
            .iter()
            .map(|n| n.trim_end_matches('。').to_owned())
            .collect(),
    }
}
