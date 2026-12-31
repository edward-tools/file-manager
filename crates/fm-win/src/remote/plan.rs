//! `propose_plan`：整個計畫一次檢查完才交給畫面。路徑可能要等前面的步驟才會出現，
//! 這時看最近的、現在就在的上一層在不在允許範圍。

#![allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use fm_core::ai_plan::{AskStep, MOST_STEPS, Plan, PlanItem, PlanKind, PlanStep};
use fm_core::net::{RemotePath, windows_name};
use fm_core::plan_sheet::{Facts, Sheet};
use fm_core::remote::{AiWork, Answer, MOST_PROPOSED, PlanExtra, Refusal};
use fm_core::t;

use super::answer::{Request, destination, not_allowed, refuse, writable};
use super::guard::{self, Allowed};
use super::propose::bad;
use super::sites::{connection, remote_path};
use super::tools::pack_format;
use crate::keep_out::{KeepOut, Place};
use fm_core::ai_job::StartupPlace;

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 本機位置的真正寫法。還不存在的：最近的現有上一層在範圍內才算。
fn local(allowed: &Allowed, text: &str) -> Result<PathBuf, Answer> {
    let path = guard::acceptable(text).ok_or_else(not_allowed)?;
    if exists(&path) {
        if let Some(real) = allowed.folder(text) {
            return Ok(real);
        }
        allowed.check(text).ok_or_else(not_allowed)?;
    }
    above(&path, |folder| allowed.folder(folder))
}

/// 要寫東西進去的資料夾：跟單獨做一樣，「啟動」資料夾不必先加進允許清單（要在表上問）。
fn into_dir(allowed: &Allowed, text: &str) -> Result<PathBuf, Answer> {
    let path = guard::acceptable(text).ok_or_else(not_allowed)?;
    if exists(&path) {
        return destination(allowed, text).ok_or_else(not_allowed);
    }
    above(&path, |folder| destination(allowed, folder))
}

/// 要寫出去的檔案或資料夾：放它的那一層要過得了 [`into_dir`]。
fn made(allowed: &Allowed, text: &str) -> Result<PathBuf, Answer> {
    let path = guard::acceptable(text).ok_or_else(not_allowed)?;
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok(into_dir(allowed, &shown(parent))?.join(name)),
        _ => Err(not_allowed()),
    }
}

/// 找最近的現有上一層（`ok` 說行不行），接回後面的名稱。
fn above(path: &Path, ok: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf, Answer> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else {
            return Err(not_allowed());
        };
        rest.push(name);
        if exists(parent) {
            let real = parent.to_str().and_then(&ok);
            let mut real = real.ok_or_else(not_allowed)?;
            real.extend(rest.iter().rev());
            return Ok(real);
        }
        at = parent;
    }
}

/// 要讀或要動的來源：不能是或裝著 AI 不能碰的位置。
fn source(keep: &KeepOut, allowed: &Allowed, text: &str) -> Result<PathBuf, Answer> {
    let real = local(allowed, text)?;
    if keep.place(&real) == Place::Refused || keep.holds(&real) {
        return Err(refuse(Refusal::NotAllowed, t!(win_ai::keep_out)));
    }
    Ok(real)
}

/// 要搬走、丟掉的來源不能在「啟動」資料夾裡。
fn movable(keep: &KeepOut, path: &Path) -> Result<(), Answer> {
    match keep.place(path) {
        Place::Free => Ok(()),
        _ => Err(refuse(Refusal::NotAllowed, t!(win_ai::keep_out))),
    }
}

/// 要寫出去的位置：不能碰的拒絕；在「啟動」資料夾裡的記下來，勾選表上問。
fn target(asking: &mut Vec<(PathBuf, Option<String>)>, path: PathBuf) -> PathBuf {
    if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
        asking.push((
            folder.to_path_buf(),
            Some(name.to_string_lossy().into_owned()),
        ));
    }
    path
}

fn counted<T>(items: &[T]) -> Result<(), Answer> {
    if items.is_empty() {
        return Err(bad(t!(win_ai::nothing_to_handle)));
    }
    if items.len() > MOST_PROPOSED {
        return Err(bad(t!(win_ai::too_many_proposed(MOST_PROPOSED))));
    }
    Ok(())
}

fn item(from: Option<String>, to: Option<String>) -> PlanItem {
    PlanItem {
        from,
        to,
        checked: true,
    }
}

/// 放進 `folder` 之後的位置。
fn put(folder: &Path, from: &Path) -> Result<PathBuf, Answer> {
    from.file_name()
        .map(|name| folder.join(name))
        .ok_or_else(not_allowed)
}

fn step(
    keep: &KeepOut,
    allowed: &Allowed,
    wanted: &AskStep,
) -> Result<(PlanStep, PlanExtra), Answer> {
    let mut extra = PlanExtra::default();
    let mut out = PlanStep::default();
    let mut asking: Vec<(PathBuf, Option<String>)> = Vec::new();
    match wanted {
        AskStep::NewFolder { path } => {
            out.kind = PlanKind::NewFolder;
            let path = target(&mut asking, made(allowed, path)?);
            out.items.push(item(None, Some(shown(&path))));
        }
        AskStep::Rename { items } => {
            out.kind = PlanKind::Rename;
            counted(items)?;
            for one in items {
                let from = source(keep, allowed, &one.path)?;
                let name = OsStr::new(&one.name);
                let to = from.with_file_name(name);
                let plain = !one.name.contains(['\\', '/'])
                    && crate::ops::names::check(name).is_ok()
                    && to.file_name() == Some(name)
                    && to.parent() == from.parent();
                if !plain {
                    return Err(bad(t!(win_ai::propose_bad_name(&one.name))));
                }
                let to = target(&mut asking, to);
                out.items.push(item(Some(shown(&from)), Some(shown(&to))));
            }
            let first = Path::new(&items[0].path).parent();
            if items.iter().any(|i| Path::new(&i.path).parent() != first) {
                return Err(bad(t!(win::ops::batch_one_folder)));
            }
        }
        AskStep::Move {
            paths,
            into,
            replace,
        } => {
            out.kind = PlanKind::Move;
            counted(paths)?;
            let into = into_dir(allowed, into)?;
            out.replace = *replace;
            for path in paths {
                let from = source(keep, allowed, path)?;
                let to = target(&mut asking, put(&into, &from)?);
                movable(keep, &from)?;
                if from.parent() == Some(into.as_path()) {
                    return Err(bad(t!(app_ai::ask_already_there)));
                }
                out.items.push(item(Some(shown(&from)), Some(shown(&to))));
            }
            out.into = Some(shown(&into));
        }
        AskStep::Trash { paths } => {
            out.kind = PlanKind::Trash;
            counted(paths)?;
            for path in paths {
                let from = source(keep, allowed, path)?;
                movable(keep, &from)?;
                out.items.push(item(Some(shown(&from)), None));
            }
        }
        AskStep::Compress {
            output,
            sources,
            replace,
        } => {
            out.kind = PlanKind::Compress;
            counted(sources)?;
            let output = target(&mut asking, made(allowed, output)?);
            extra.format = output
                .file_name()
                .and_then(|n| pack_format(&n.to_string_lossy()));
            if extra.format.is_none() {
                return Err(bad(t!(win_ai::bad_output_name)));
            }
            out.replace = *replace;
            out.into = Some(shown(&output));
            for path in sources {
                let from = local(allowed, path)?;
                out.items
                    .push(item(Some(shown(&from)), Some(shown(&output))));
            }
        }
        AskStep::Extract {
            archive,
            into,
            replace,
        } => {
            out.kind = PlanKind::Extract;
            let archive = local(allowed, archive)?;
            let into = match into {
                Some(into) => into_dir(allowed, into)?,
                None => into_dir(allowed, &shown(archive.parent().ok_or_else(not_allowed)?))?,
            };
            // 裡面的名稱開勾選表前才列得出來。
            asking.push((into.clone(), None));
            out.replace = *replace;
            out.into = Some(shown(&into));
            out.items.push(item(Some(shown(&archive)), None));
        }
        AskStep::Upload {
            connection: to,
            sources,
            into,
        } => {
            out.kind = PlanKind::Upload;
            counted(sources)?;
            out.connection = Some(connection(to)?);
            let into = remote_path(into)?;
            for path in sources {
                let from = local(allowed, path)?;
                let name = from.file_name().ok_or_else(not_allowed)?;
                let to = into
                    .join(&name.to_string_lossy())
                    .ok_or_else(|| bad(t!(win_ai::bad_new_name)))?;
                out.items
                    .push(item(Some(shown(&from)), Some(to.to_string())));
            }
            out.into = Some(into.to_string());
        }
        AskStep::Download {
            connection: to,
            paths,
            into,
        } => {
            out.kind = PlanKind::Download;
            counted(paths)?;
            out.connection = Some(connection(to)?);
            let into = into_dir(allowed, into)?;
            for path in paths {
                let from: RemotePath = remote_path(path)?;
                let Some(name) = from.name() else {
                    return Err(bad(t!(win_ai::no_root_download)));
                };
                let to = target(&mut asking, into.join(windows_name(name)));
                out.items
                    .push(item(Some(from.to_string()), Some(shown(&to))));
            }
            out.into = Some(shown(&into));
        }
    }
    extra.startup = writable(asking)?;
    Ok((out, extra))
}

impl Request<'_> {
    pub(super) fn propose_plan(&self, allowed: &Allowed, wanted: &[AskStep]) -> Answer {
        match self.planned(allowed, wanted) {
            Ok(answer) | Err(answer) => answer,
        }
    }

    fn planned(&self, allowed: &Allowed, wanted: &[AskStep]) -> Result<Answer, Answer> {
        if wanted.is_empty() || wanted.len() > MOST_STEPS {
            return Err(bad(t!(win_ai::plan_step_count(MOST_STEPS))));
        }
        // 每一步自己的開關也要開著。
        let switches = self.shared.switches();
        let keep = KeepOut::new();
        let mut plan = Plan::default();
        let mut extra = Vec::new();
        for (at, one) in wanted.iter().enumerate() {
            let tool = match one {
                AskStep::Compress { .. } => "compress",
                AskStep::Extract { .. } => "extract",
                AskStep::Upload { .. } => "remote_upload",
                AskStep::Download { .. } => "remote_download",
                _ => "propose_plan",
            };
            let numbered = |why: String| t!(win_ai::plan_step_bad(at + 1, &why));
            if let Some(why) = switches.refusal(tool) {
                return Err(refuse(Refusal::NotAllowed, numbered(why)));
            }
            let (found, more) = step(&keep, allowed, one).map_err(|answer| match answer {
                Answer::Error { code, message } => Answer::error(code, numbered(message)),
                other => other,
            })?;
            plan.steps.push(found);
            extra.push(more);
        }
        // 壓縮檔的內容開表時才列；這裡先看路徑對不對得起來。
        let facts = Facts::new(plan.steps.len());
        Sheet::open(plan.clone(), facts).map_err(|error| bad(error.message()))?;

        // 之後查工作、收回權限看的本機資料夾。
        let mut paths: Vec<PathBuf> = Vec::new();
        for step in &plan.steps {
            for found in &step.items {
                let from = found.from.as_ref().filter(|_| !step.kind.remote_source());
                let to = found.to.as_ref().filter(|_| !step.kind.remote_target());
                for path in from.into_iter().chain(to) {
                    let mut at = Path::new(path).parent();
                    while let Some(folder) = at.filter(|f| !exists(f)) {
                        at = folder.parent();
                    }
                    paths.extend(at.map(Path::to_path_buf));
                }
            }
        }
        paths.sort();
        paths.dedup();
        paths.retain(|path| allowed.covers(path));

        let title = t!(win_ai::title_propose_plan(plan.steps.len()));
        let places: Vec<StartupPlace> = extra.iter().flat_map(|e| e.startup.clone()).collect();
        let job = self.create_asking("propose_plan", title, paths, places)?;
        let work = AiWork::Plan {
            plan: Box::new(plan),
            extra,
        };
        Ok(self.run(job, work))
    }
}
