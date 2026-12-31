//! `prepare`：只檢查、不動任何檔案。

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Blocked, Conflict, NewTemplate, Request, Target};
use fm_core::rename_many::{self, Problem, ProblemKind};

use super::check::{self, Cancelled};
use super::identity;
use super::journal::Code;
use super::names;
use super::step::{Draft, Known, PerVolume, Step, Transfer};
use super::undo::Store;
use crate::{error, recycled};

pub(crate) fn draft(
    request: &Request,
    undo: &Store,
    cancelled: Cancelled,
) -> Result<Draft, FmError> {
    match request {
        Request::CreateFolder { parent, name } => create_folder(parent, name),
        Request::CreateFile {
            parent,
            name,
            template,
        } => create_file(parent, name, template),
        Request::Rename { item, name } => rename(item, name),
        Request::RenameMany { items, names } => rename_many(items, names),
        Request::Copy { items, into } => transfer(items, into, false, cancelled),
        Request::Move { items, into } => transfer(items, into, true, cancelled),
        Request::Recycle { items } => Ok(recycle(items, cancelled)),
        Request::Restore { items } => Ok(restore(items, cancelled)),
        Request::Purge { items } => Ok(purge(items, cancelled)),
        Request::Undo(token) => undo.draft(token, cancelled),
        // 在 `archive` 與 `make` 模組。
        Request::Extract(_) | Request::Compress(_) | Request::Make(_) => Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::ops::not_handled_here),
        )),
    }
}

pub(crate) fn exists_error(name: &OsStr) -> FmError {
    error::new(
        ErrorKind::Exists,
        fm_core::t!(win::ops::name_taken(&name.to_string_lossy())),
    )
}

fn create_folder(parent: &Path, name: &OsStr) -> Result<Draft, FmError> {
    names::check(name)?;
    let parent = check::folder(parent)?;
    if identity::exists(&parent.path.join(name))? {
        return Err(exists_error(name));
    }
    Ok(Draft {
        steps: vec![Step::CreateFolder {
            parent,
            name: name.to_os_string(),
        }],
        ..Draft::named(Code::NewFolder {
            name: name.to_string_lossy().into_owned(),
        })
    })
}

fn create_file(parent: &Path, name: &OsStr, template: &NewTemplate) -> Result<Draft, FmError> {
    names::check(name)?;
    let parent = check::folder(parent)?;
    if identity::exists(&parent.path.join(name))? {
        return Err(exists_error(name));
    }
    Ok(Draft {
        steps: vec![Step::CreateFile {
            parent,
            name: name.to_os_string(),
            template: template.clone(),
        }],
        ..Draft::named(Code::NewFile {
            name: name.to_string_lossy().into_owned(),
        })
    })
}

/// 新名稱沒被別人用（只改大小寫時指到的就是自己）。
pub(crate) fn name_free(source: &Known, name: &OsStr) -> Result<(), FmError> {
    let target = source.path.with_file_name(name);
    if !identity::exists(&target)? {
        return Ok(());
    }
    let own = source
        .path
        .file_name()
        .is_some_and(|old| names::same(old, name));
    if own && source.stamp.same_item(&identity::stamp(&target)?) {
        return Ok(());
    }
    Err(exists_error(name))
}

fn rename(item: &Target, name: &OsStr) -> Result<Draft, FmError> {
    names::check(name)?;
    let source = check::target(item)?;
    name_free(&source, name)?;
    Ok(Draft {
        steps: vec![Step::Rename {
            source,
            name: name.to_os_string(),
        }],
        ..Draft::named(Code::Rename {
            name: name.to_string_lossy().into_owned(),
        })
    })
}

/// 整批一起檢查：任何一個不能改，整批都不做。
fn rename_many(items: &[Target], names: &[OsString]) -> Result<Draft, FmError> {
    if items.len() != names.len() {
        return Err(error::new(
            ErrorKind::Other,
            fm_core::t!(win::ops::count_mismatch),
        ));
    }
    let checked: Vec<Result<Known, FmError>> = items.iter().map(check::target).collect();
    let problems = match checked.iter().cloned().collect::<Result<Vec<_>, _>>() {
        Ok(sources) => match arrange(&sources, names)? {
            Ok(order) => return Ok(batch(&sources, names, &order)),
            Err(problems) => problems,
        },
        Err(_) => checked.into_iter().map(Result::err).collect(),
    };
    let mut draft = Draft::default();
    for (item, problem) in items.iter().zip(problems) {
        let error = problem
            .unwrap_or_else(|| error::new(ErrorKind::Other, fm_core::t!(win::ops::batch_blocked)));
        block(&mut draft, &item.path, error);
    }
    Ok(draft)
}

type Order = Result<Vec<usize>, Vec<Option<FmError>>>;

/// 照磁碟現況核對名稱，排出順序。
fn arrange(sources: &[Known], names: &[OsString]) -> Result<Order, FmError> {
    let folder = check::parent(&sources.first().ok_or_else(nothing)?.path)?;
    if sources.iter().any(|s| s.path.parent() != Some(folder)) {
        return Err(error::new(
            ErrorKind::Unsupported,
            fm_core::t!(win::ops::batch_one_folder),
        ));
    }
    let pairs: Vec<(OsString, OsString)> = sources
        .iter()
        .zip(names)
        .map(|(s, new)| (s.path.file_name().unwrap_or_default().into(), new.clone()))
        .collect();
    // 只查會用到的新名稱：被選到、這次會讓出來的不算占用。
    let mut existing = Vec::new();
    for (old, new) in &pairs {
        let freed = || {
            pairs
                .iter()
                .any(|(from, to)| from != to && names::same(from, new))
        };
        // 不合法的名稱（例如含 `\`）不可以拿去組路徑。
        if old != new
            && names::check(new).is_ok()
            && identity::exists(&folder.join(new))?
            && !freed()
        {
            existing.push(new.clone());
        }
    }
    let arranged = rename_many::arrange(&pairs, &existing);
    if arranged.problems.iter().all(Option::is_none) {
        return Ok(Ok(arranged.order));
    }
    let errors = arranged.problems.into_iter().map(|p| p.map(as_error));
    Ok(Err(errors.collect()))
}

fn nothing() -> FmError {
    error::new(ErrorKind::Other, fm_core::t!(win::ops::nothing_to_rename))
}

fn as_error(problem: Problem) -> FmError {
    let kind = match problem.kind {
        ProblemKind::Invalid => ErrorKind::InvalidName,
        ProblemKind::Taken => ErrorKind::Exists,
        ProblemKind::Cycle => ErrorKind::Unsupported,
    };
    error::new(kind, problem.message)
}

fn batch(sources: &[Known], names: &[OsString], order: &[usize]) -> Draft {
    Draft {
        steps: order
            .iter()
            .map(|&i| Step::Rename {
                source: sources[i].clone(),
                name: names[i].clone(),
            })
            .collect(),
        stop_on_failure: true,
        ..Draft::named(Code::RenameMany { count: order.len() })
    }
}

fn block(draft: &mut Draft, path: &Path, error: FmError) {
    draft.blocked.push(Blocked {
        path: path.to_path_buf(),
        error,
    });
}

/// 回收筒裡的一個項目與它原本的路徑。
fn binned(item: &Target) -> Result<(Known, PathBuf), FmError> {
    let source = check::target(item)?;
    let original = recycled::locate(&source.path)?.original;
    Ok((source, original))
}

fn restore(items: &[Target], cancelled: Cancelled) -> Draft {
    let mut draft = Draft::default();
    for item in items {
        if cancelled() {
            break;
        }
        let planned = binned(item).and_then(|(source, original)| {
            let original = identity::shell_safe(&original)?;
            restore_one(&mut draft, source, original, cancelled)
        });
        if let Err(failure) = planned {
            block(&mut draft, &item.path, failure);
        }
    }
    draft.name(Code::Restore {
        count: draft.steps.len(),
    });
    draft
}

fn restore_one(
    draft: &mut Draft,
    source: Known,
    original: PathBuf,
    cancelled: Cancelled,
) -> Result<(), FmError> {
    // 這一批裡排在前面、要放回同一個地方的。
    let earlier = draft.steps.iter().find_map(|step| match step {
        Step::Restore {
            source,
            original: other,
            ..
        } if names::same(other.as_os_str(), original.as_os_str()) => Some(source.clone()),
        _ => None,
    });
    let found = if identity::exists(&original)? {
        let stamp = identity::stamp(&original)?;
        let existing = Known {
            path: original.clone(),
            stamp: stamp.clone(),
        };
        let network = check::is_network(check::parent(&original)?);
        let reason = cannot_replace(&source, &existing, network, cancelled);
        Some((
            Some(existing),
            check::side(original.clone(), &stamp),
            reason,
        ))
    } else {
        earlier.map(|other| {
            let reason = Some(fm_core::t!(win::ops::cannot_replace_each_other).to_string());
            let side = check::side(original.clone(), &other.stamp);
            (None, side, reason)
        })
    };
    let conflict = found.map(|(existing, side, reason)| {
        draft.conflicts.push(Conflict {
            incoming: check::side(original.clone(), &source.stamp),
            existing: side,
            cannot_replace: reason,
        });
        (draft.conflicts.len() - 1, existing)
    });
    draft.steps.push(Step::Restore {
        source,
        original,
        conflict,
    });
    Ok(())
}

fn purge(items: &[Target], cancelled: Cancelled) -> Draft {
    let mut draft = Draft::default();
    for item in items {
        if cancelled() {
            break;
        }
        match binned(item) {
            Ok((source, original)) => draft.steps.push(Step::Purge { source, original }),
            Err(failure) => block(&mut draft, &item.path, failure),
        }
    }
    draft.name(Code::Purge {
        count: draft.steps.len(),
    });
    draft
}

fn recycle(items: &[Target], cancelled: Cancelled) -> Draft {
    let mut draft = Draft::default();
    let mut totals = PerVolume::new();
    for item in items {
        if cancelled() {
            break;
        }
        let checked = check::target(item).and_then(|source| {
            let earlier = totals.get(&source.volume()).copied().unwrap_or(0);
            let (size, purge) = check::recyclable(&source, earlier, cancelled)?;
            Ok((source, size, purge))
        });
        match checked {
            Ok((source, size, purge)) => {
                *totals.entry(source.volume()).or_default() += size;
                if purge {
                    draft.warned.insert(source.volume());
                }
                draft.steps.push(Step::Recycle { source });
            }
            Err(failure) => block(&mut draft, &item.path, failure),
        }
    }
    if !draft.warned.is_empty() {
        draft
            .warnings
            .push(fm_core::t!(win::ops::bin_nearly_full).to_string());
    }
    draft.name(Code::Recycle {
        count: draft.steps.len(),
    });
    draft
}

/// 目的資料夾的已知狀況。
struct Destination {
    folder: Known,
    network: bool,
}

fn transfer(
    items: &[Target],
    into: &Path,
    moving: bool,
    cancelled: Cancelled,
) -> Result<Draft, FmError> {
    let folder = check::folder(into)?;
    let into = Destination {
        network: check::is_network(&folder.path),
        folder,
    };
    let mut draft = Draft::default();
    for item in items {
        if cancelled() {
            break;
        }
        match one(item, &into, moving, cancelled) {
            Ok(mut planned) => {
                conflict(&mut draft, &mut planned, &into, cancelled)?;
                draft.steps.push(Step::Transfer(Box::new(planned)));
            }
            Err(failure) => block(&mut draft, &item.path, failure),
        }
    }
    space(&draft, &into.folder.path)?;
    stream_warning(&mut draft, &into.folder.path, cancelled);
    purge_warning(&mut draft, cancelled);
    draft.name(Code::Transfer {
        moving,
        count: draft.steps.len(),
        into: into.folder.path.display().to_string(),
    });
    Ok(draft)
}

fn same_folder(folder: &Path, into: &Known) -> Result<bool, FmError> {
    let stamp = identity::stamp_folder(folder)?;
    Ok(match (stamp.id, into.stamp.id) {
        (Some(a), Some(b)) => a == b,
        _ => identity::final_path(folder)? == identity::final_path(&into.path)?,
    })
}

fn one(
    item: &Target,
    into: &Destination,
    moving: bool,
    cancelled: Cancelled,
) -> Result<Transfer, FmError> {
    let source = check::target(item)?;
    let parent = check::parent(&source.path)?;
    let here = same_folder(parent, &into.folder)?;
    let unsupported = |text: &str| error::new(ErrorKind::Unsupported, text);
    if moving && here {
        return Err(unsupported(fm_core::t!(win::ops::already_here)));
    }
    check::not_into_itself(&source, &into.folder.path)?;
    if moving && (into.network || check::is_network(parent)) {
        return Err(unsupported(fm_core::t!(win::ops::no_network_move)));
    }
    let cross = match (source.stamp.id, into.folder.stamp.id) {
        (Some(a), Some(b)) => a.volume != b.volume,
        _ => true,
    };
    let copies = !moving || cross;
    if source.stamp.link && copies {
        return Err(unsupported(fm_core::t!(win::ops::no_link_across_disks)));
    }
    let mut bytes = source.stamp.size;
    let mut longest = check::length(&source.path);
    if source.stamp.folder && copies && !source.stamp.link {
        let tree = check::copyable(&source.path, cancelled)?;
        (bytes, longest) = (tree.bytes, tree.longest);
    }
    if copies {
        check::engine_can_copy(&source.path, longest, &into.folder.path)?;
    }
    Ok(Transfer {
        name: source.path.file_name().unwrap_or_default().to_os_string(),
        into: into.folder.clone(),
        moving,
        cross,
        duplicate: !moving && here,
        conflict: None,
        bytes: if copies { bytes } else { 0 },
        origin: None,
        exact: None,
        source,
    })
}

/// 同一批裡排在前面、會用到同一個名稱的來源。
fn earlier<'a>(draft: &'a Draft, name: &OsString) -> Option<&'a Transfer> {
    draft.steps.iter().find_map(|step| match step {
        Step::Transfer(t) if names::same(&t.name, name) => Some(t.as_ref()),
        _ => None,
    })
}

fn conflict(
    draft: &mut Draft,
    planned: &mut Transfer,
    into: &Destination,
    cancelled: Cancelled,
) -> Result<(), FmError> {
    if planned.duplicate {
        return Ok(());
    }
    let path = into.folder.path.join(&planned.name);
    let (existing, side, reason) = if identity::exists(&path)? {
        let stamp = identity::stamp(&path)?;
        let existing = Known {
            path: path.clone(),
            stamp: stamp.clone(),
        };
        let reason = cannot_replace(&planned.source, &existing, into.network, cancelled);
        (Some(existing), check::side(path, &stamp), reason)
    } else if let Some(other) = earlier(draft, &planned.name) {
        let side = check::side(other.source.path.clone(), &other.source.stamp);
        let reason = Some(fm_core::t!(win::ops::cannot_replace_each_other).to_string());
        (None, side, reason)
    } else {
        return Ok(());
    };
    planned.conflict = Some((draft.conflicts.len(), existing));
    draft.conflicts.push(Conflict {
        incoming: check::side(planned.source.path.clone(), &planned.source.stamp),
        existing: side,
        cannot_replace: reason,
    });
    Ok(())
}

/// 整個 `folder` 裡都不能「取代」的原因（網路位置、沒有資源回收筒），跟同名視窗說的一樣。
/// 還不存在的看最近的上一層。
pub fn no_replace_in(folder: &Path) -> Option<String> {
    let folder = folder.ancestors().find(|at| at.exists())?;
    if check::is_network(folder) {
        return Some(fm_core::t!(win::ops::no_network_replace).to_string());
    }
    check::no_bin_in(folder).err().map(|e| e.message)
}

/// 不能取代的原因。取代＝舊的先進資源回收筒，進不去就不取代。
pub(crate) fn cannot_replace(
    source: &Known,
    existing: &Known,
    network: bool,
    cancelled: Cancelled,
) -> Option<String> {
    if network {
        return Some(fm_core::t!(win::ops::no_network_replace).to_string());
    }
    let holds_source = existing.stamp.id.is_some_and(|id| {
        source.stamp.id == Some(id)
            || check::parent(&source.path).is_ok_and(|p| identity::lineage(p).contains(&id))
    });
    if holds_source {
        return Some(fm_core::t!(win::ops::replace_source).to_string());
    }
    check::recyclable(existing, 0, cancelled)
        .err()
        .map(|e| e.message)
}

fn space(draft: &Draft, into: &Path) -> Result<(), FmError> {
    let needed: u64 = draft.steps.iter().map(Step::bytes).sum();
    match check::free_space(into) {
        Some(free) if needed > free => Err(error::new(
            ErrorKind::NoSpace,
            fm_core::t!(win::ops::no_space(&needed.div_ceil(1 << 20), &free >> 20)),
        )),
        _ => Ok(()),
    }
}

/// 有可以「取代」的項目、而丟掉舊的會讓回收筒清掉更舊的項目時，先說。
fn purge_warning(draft: &mut Draft, cancelled: Cancelled) {
    let mut totals = PerVolume::new();
    for step in &draft.steps {
        let Step::Transfer(t) = step else {
            continue;
        };
        let Some((index, Some(existing))) = &t.conflict else {
            continue;
        };
        if draft.conflicts[*index].cannot_replace.is_some() {
            continue;
        }
        let total = totals.entry(existing.volume()).or_default();
        // 單獨丟得進去的才會走到這裡：失敗＝全部加起來超過上限。
        let purges = match check::recyclable(existing, *total, cancelled) {
            Ok((size, purge)) => {
                *total = total.saturating_add(size);
                purge
            }
            Err(_) => true,
        };
        if purges {
            draft.warned.insert(existing.volume());
        }
    }
    if !draft.warned.is_empty() {
        draft
            .warnings
            .push(fm_core::t!(win::ops::replace_purges).to_string());
    }
}

/// 壓縮要取代的那一個檔丟進回收筒會清掉舊的：先說。丟不進去的到時候另外取名。
pub(super) fn warn_purge(draft: &mut Draft, old: &Path, cancelled: Cancelled) {
    let Ok(stamp) = identity::stamp(old) else {
        return;
    };
    if stamp.folder || stamp.link {
        return;
    }
    let old = Known {
        path: old.to_path_buf(),
        stamp,
    };
    if matches!(check::recyclable(&old, 0, cancelled), Ok((_, true))) {
        draft.warned.insert(old.volume());
        draft
            .warnings
            .push(fm_core::t!(win::ops::replace_purges).to_string());
    }
}

/// 目的磁碟放不下附加資料流時，先說會少掉什麼。
fn stream_warning(draft: &mut Draft, into: &Path, cancelled: Cancelled) {
    if check::keeps_streams(into) {
        return;
    }
    let mut count = 0;
    for step in &draft.steps {
        let Step::Transfer(t) = step else { continue };
        if !t.source.stamp.folder {
            count += usize::from(super::tree::has_extra_streams(&t.source.path));
        } else if let Ok(tree) = super::tree::scan(&t.source.path, cancelled) {
            count += tree
                .manifest
                .iter()
                .filter(|(path, item)| {
                    !item.folder && super::tree::has_extra_streams(&t.source.path.join(path))
                })
                .count();
        }
    }
    if count > 0 {
        draft
            .warnings
            .push(fm_core::t!(win::ops::no_streams(count)));
    }
}
