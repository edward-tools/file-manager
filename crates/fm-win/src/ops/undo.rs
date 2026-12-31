//! 復原：只限這次開啟期間、使用者與 AI 各自最近 20 件。每一步先確認還是原本那個、原位置是空的，不符合就不動。

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Blocked, ItemResult, UndoToken};

use super::act::{self, Context, Did};
use super::check::{self, Cancelled};
use super::identity;
use super::journal::Code;
use super::shell::{self, Verb};
use super::step::{Draft, Known, PerVolume, Step};
use super::{names, prepare, tree};
use crate::error;

const KEPT: usize = 20;
/// 復原會先把新的丟進回收筒；那會清掉舊項目時，要救回的舊檔可能就在裡面。

#[derive(Clone, Debug)]
pub(crate) enum Undo {
    CreatedFolder(Known),
    Renamed {
        from: PathBuf,
        now: Known,
    },
    Moved {
        from: PathBuf,
        /// 原本所在的資料夾。
        home: Known,
        now: Known,
    },
    Copied {
        now: Known,
        /// 資料夾複製完當下的清單。
        manifest: Option<tree::Manifest>,
    },
    Recycled {
        original: PathBuf,
        bin: Known,
        /// 原本所在的資料夾；還原時要還是同一個。
        home: Known,
    },
    /// 從暫存資料夾按 Shift 搬進來的。原資料夾還在就放回去；不在了照「複製」的復原。
    Arrived {
        from: PathBuf,
        home: Known,
        now: Known,
        manifest: Option<tree::Manifest>,
    },
    Replaced {
        new: Box<Undo>,
        old: Box<Undo>,
    },
    /// 跨磁碟搬資料夾做到一半。
    PartialMove {
        /// 來源最上層資料夾與它當時的身分。取消當下它還在（整個搬走的是 `Moved`）。
        top: Known,
        /// 來源最上層的上層。
        home: Known,
        made: PathBuf,
        /// （原路徑，現在的檔案）
        files: Vec<(PathBuf, Known)>,
        /// 這次搬移從來源帶走的子資料夾（相對路徑），含空的。
        folders: Vec<PathBuf>,
    },
}

fn refuse(kind: ErrorKind, message: &str) -> FmError {
    error::new(kind, message)
}

fn vacant(path: &Path) -> Result<(), FmError> {
    if identity::exists(path)? {
        return Err(refuse(ErrorKind::Exists, fm_core::t!(win::undo::occupied)));
    }
    Ok(())
}

fn same_volume(a: &Known, b: &Known) -> bool {
    matches!((a.stamp.id, b.stamp.id), (Some(x), Some(y)) if x.volume == y.volume)
}

/// 「是同一個檔」且內容沒有被改過。
fn untouched(
    now: &Known,
    manifest: Option<&tree::Manifest>,
    cancelled: Cancelled,
) -> Result<(), FmError> {
    identity::expect(&now.path, &now.stamp)?;
    let changed = || refuse(ErrorKind::Changed, fm_core::t!(win::undo::copy_changed));
    if now.stamp.folder {
        let current = tree::scan(&now.path, cancelled)?;
        if current.links > 0 || manifest != Some(&current.manifest) {
            return Err(changed());
        }
    } else {
        let current = identity::stamp(&now.path)?;
        if current.size != now.stamp.size || current.modified != now.stamp.modified {
            return Err(changed());
        }
    }
    Ok(())
}

fn gone() -> FmError {
    refuse(ErrorKind::NotFound, fm_core::t!(win::undo::folder_gone))
}

/// 可以搬回 `from`。
fn can_go_back(
    now: &Known,
    from: &Path,
    home: &Known,
    cancelled: Cancelled,
) -> Result<(), FmError> {
    identity::expect(&now.path, &now.stamp)?;
    let folder = check::parent(from)?;
    identity::stamp_folder(folder).map_err(|_| gone())?;
    identity::expect_folder(folder, &home.stamp)?;
    let crosses = !same_volume(now, home);
    if crosses && now.stamp.folder && !now.stamp.link {
        check::copyable(&now.path, cancelled)?;
    }
    vacant(from)
}

/// 原本在 `from` 的檔案放回 `top` 底下的哪裡。以核對過身分的 `top` 為準。
fn under(top: &Path, from: &Path) -> Result<PathBuf, FmError> {
    let rest: PathBuf = from.components().skip(top.components().count()).collect();
    if rest.as_os_str().is_empty() {
        return Err(identity::changed());
    }
    Ok(top.join(rest))
}

/// `top` 底下到 `folder` 為止的每一層，由上而下（含兩端）。
fn levels<'a>(top: &Path, folder: &'a Path) -> Vec<&'a Path> {
    let depth = top.components().count();
    let mut found: Vec<&Path> = folder
        .ancestors()
        .take_while(|level| level.components().count() >= depth)
        .collect();
    found.reverse();
    found
}

/// 在的話要是一般資料夾（不是檔案、不是連結）。回傳它在不在。
fn plain_folder(path: &Path) -> Result<Option<identity::Stamp>, FmError> {
    if !identity::exists(path)? {
        return Ok(None);
    }
    let stamp = identity::stamp(path)?;
    if !stamp.folder || stamp.link {
        return Err(identity::changed());
    }
    Ok(Some(stamp))
}

/// 來源最上層：上層與它自己都還是原本那一個。之後被改名、搬走的不重建，才不會拆成兩處。
fn top_in_place(top: &Known, home: &Known) -> Result<(), FmError> {
    let parent = check::parent(&top.path)?;
    identity::stamp_folder(parent).map_err(|_| gone())?;
    identity::expect_folder(parent, &home.stamp)?;
    match plain_folder(&top.path)? {
        Some(now) if now.id == top.stamp.id => Ok(()),
        Some(_) => Err(identity::changed()),
        None => Err(gone()),
    }
}

/// `folder` 與它到 `top` 的每一層：在的要是一般資料夾。回傳整條是不是都在。
fn path_there(top: &Path, folder: &Path) -> Result<bool, FmError> {
    for level in levels(top, folder) {
        if plain_folder(level)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 搬到一半的可以搬回去：缺的中間層放行，之後補建。
fn can_rebuild(
    top: &Known,
    home: &Known,
    files: &[(PathBuf, Known)],
    folders: &[PathBuf],
) -> Result<(), FmError> {
    top_in_place(top, home)?;
    for (from, now) in files {
        identity::expect(&now.path, &now.stamp)?;
        let target = under(&top.path, from)?;
        if path_there(&top.path, check::parent(&target)?)? {
            vacant(&target)?;
        }
    }
    for folder in folders {
        path_there(&top.path, &top.path.join(folder))?;
    }
    Ok(())
}

/// 逐層補建到 `folder`，不跟著連結走。
fn make_folders(top: &Known, home: &Known, folder: &Path) -> Result<(), FmError> {
    top_in_place(top, home)?;
    for level in levels(&top.path, folder) {
        if plain_folder(level)?.is_none() {
            std::fs::create_dir(identity::verbatim(level)?).map_err(|e| error::from_io(&e))?;
        }
    }
    Ok(())
}

/// Windows 回報的是磁碟上的大小寫，記下的可能是使用者打的：比法同檔名。
fn same_path(a: &Path, b: &Path) -> bool {
    names::same(a.as_os_str(), b.as_os_str())
}

/// `a`、`b` 是不是同一個項目。寫法不同（短檔名、經過連結）時比檔案 ID；
/// 有一邊拿不到 ID 就不算。
fn same_item_at(a: &Path, b: &Path) -> bool {
    same_path(a, b)
        || matches!(
            (identity::stamp(a), identity::stamp(b)),
            (Ok(x), Ok(y)) if x.id.is_some() && x.id == y.id
        )
}

/// 原本的資料夾還是當時那一個。
fn still_there(home: &Known) -> bool {
    identity::expect_folder(&home.path, &home.stamp).is_ok()
}

fn file_name(path: &Path) -> String {
    fm_core::fileops::file_name(path)
}

/// 把 `now` 搬回 `from`。同磁碟用不取代的改名，跨磁碟交給 Windows。
fn go_back(now: &Known, from: &Path, context: &Context) -> Result<(), FmError> {
    let folder = check::parent(from)?;
    let target = Known {
        path: folder.to_path_buf(),
        stamp: identity::stamp_folder(folder)?,
    };
    vacant(from)?;
    if same_volume(now, &target) {
        return act::rename_no_replace(now, from).map(drop);
    }
    if now.stamp.folder && !now.stamp.link {
        check::copyable(&now.path, &|| context.cancelled())?;
    }
    let name = from.file_name().unwrap_or_default();
    let verb = Verb::Move { into: folder, name };
    let verify = || identity::expect(&now.path, &now.stamp);
    let report = shell::perform(verb, &now.path, context.control.clone(), &verify)?;
    let arrived = report
        .new
        .as_deref()
        .is_some_and(|at| same_item_at(at, from));
    if arrived && report.failed == 0 && !identity::exists(&now.path)? {
        return Ok(());
    }
    let at = report.new.unwrap_or_else(|| now.path.clone());
    let reason = if report.cancelled {
        fm_core::t!(win::ops::cancelled).to_string()
    } else {
        shell::explain(report.error).message
    };
    Err(error::new(
        ErrorKind::Other,
        fm_core::t!(win::undo::not_all_back(
            &reason,
            &now.path.display(),
            &at.display()
        )),
    ))
}

impl Undo {
    pub(crate) fn planned(&self) -> (PathBuf, Option<PathBuf>) {
        match self {
            Undo::CreatedFolder(k) | Undo::Copied { now: k, .. } => (k.path.clone(), None),
            Undo::Renamed { from, now } | Undo::Moved { from, now, .. } => {
                (now.path.clone(), Some(from.clone()))
            }
            Undo::Recycled { original, bin, .. } => (bin.path.clone(), Some(original.clone())),
            Undo::Arrived {
                from, home, now, ..
            } => (now.path.clone(), still_there(home).then(|| from.clone())),
            Undo::Replaced { new, .. } => new.planned(),
            Undo::PartialMove { top, made, .. } => (made.clone(), Some(top.path.clone())),
        }
    }

    pub(crate) fn heavy(&self) -> bool {
        match self {
            Undo::Moved { home, now, .. } => !same_volume(now, home),
            Undo::Arrived { home, now, .. } => still_there(home) && !same_volume(now, home),
            Undo::Replaced { new, .. } => new.heavy(),
            Undo::PartialMove { .. } => true,
            _ => false,
        }
    }

    /// 復原時寫進哪一顆磁碟。
    pub(crate) fn disk(&self) -> u64 {
        match self {
            Undo::Moved { home, .. } | Undo::Arrived { home, .. } => home.volume(),
            Undo::Replaced { new, .. } => new.disk(),
            Undo::PartialMove { home, .. } => home.volume(),
            _ => 0,
        }
    }

    pub(crate) fn bytes(&self) -> u64 {
        match self {
            Undo::Moved { now, .. } | Undo::Arrived { now, .. } if self.heavy() => now.stamp.size,
            Undo::Replaced { new, .. } => new.bytes(),
            Undo::PartialMove { files, .. } => files.iter().map(|f| f.1.stamp.size).sum(),
            _ => 0,
        }
    }

    /// 復原時要丟進回收筒的那一個。
    fn discards(&self) -> Option<&Known> {
        match self {
            Undo::CreatedFolder(known) | Undo::Copied { now: known, .. } => Some(known),
            Undo::Arrived { home, now, .. } => (!still_there(home)).then_some(now),
            Undo::Replaced { new, .. } => new.discards(),
            _ => None,
        }
    }

    /// 復原做完要多說的話。
    pub(crate) fn remark(&self) -> Option<String> {
        match self {
            Undo::Arrived { home, now, .. } if !still_there(home) => Some(fm_core::t!(
                win::undo::to_bin_instead(&file_name(&now.path))
            )),
            Undo::Replaced { new, .. } => new.remark(),
            _ => None,
        }
    }

    /// `binned`：同一次復原裡已經丟進回收筒的大小。
    pub(crate) fn check(&self, cancelled: Cancelled, binned: &PerVolume) -> Result<(), FmError> {
        match self {
            Undo::CreatedFolder(made) => {
                identity::expect(&made.path, &made.stamp)?;
                if !tree::scan(&made.path, cancelled)?.manifest.is_empty()
                    || std::fs::read_dir(identity::verbatim(&made.path)?)
                        .map_err(|e| error::from_io(&e))?
                        .next()
                        .is_some()
                {
                    return Err(refuse(
                        ErrorKind::Changed,
                        fm_core::t!(win::undo::folder_not_empty),
                    ));
                }
                check::recyclable_after(made, binned, cancelled).map(|_| ())
            }
            Undo::Renamed { from, now } => {
                identity::expect(&now.path, &now.stamp)?;
                prepare::name_free(now, from.file_name().unwrap_or_default())
            }
            Undo::Moved { from, home, now } => can_go_back(now, from, home, cancelled),
            Undo::Copied { now, manifest } => {
                untouched(now, manifest.as_ref(), cancelled)?;
                check::recyclable_after(now, binned, cancelled).map(|_| ())
            }
            Undo::Recycled {
                original,
                bin,
                home,
            } => {
                in_bin(bin)?;
                can_go_back(bin, original, home, cancelled)
            }
            Undo::Arrived {
                from,
                home,
                now,
                manifest,
            } => {
                if still_there(home) {
                    can_go_back(now, from, home, cancelled)
                } else {
                    untouched(now, manifest.as_ref(), cancelled)?;
                    check::recyclable_after(now, binned, cancelled).map(|_| ())
                }
            }
            Undo::Replaced { new, old } => check_replaced(new, old, cancelled, binned),
            Undo::PartialMove {
                top,
                home,
                files,
                folders,
                ..
            } => can_rebuild(top, home, files, folders),
        }
    }

    /// 沒全部做完、但情況已經變了的，`Did::undo` 帶剩下還能復原的部分。
    pub(crate) fn run(&self, context: &Context) -> Did {
        let binned = context.binned.borrow().clone();
        if let Err(failure) = self.check(&|| context.cancelled(), &binned) {
            return Did::failed(failure);
        }
        match self {
            Undo::CreatedFolder(k) | Undo::Copied { now: k, .. } => {
                match act::recycle(k, context) {
                    Ok(_) => Did::of(ItemResult::Done { now: None }),
                    Err(result) => Did::of(result),
                }
            }
            Undo::Renamed { from, now } => {
                restored(act::rename_no_replace(now, from).map(drop), from)
            }
            Undo::Moved { from, now, .. } => restored(go_back(now, from, context), from),
            Undo::Arrived {
                from, home, now, ..
            } => {
                if still_there(home) {
                    restored(go_back(now, from, context), from)
                } else {
                    match act::recycle(now, context) {
                        Ok(_) => Did::of(ItemResult::Done { now: None }),
                        Err(result) => Did::of(result),
                    }
                }
            }
            Undo::Recycled { original, bin, .. } => {
                restored(act::rename_no_replace(bin, original).map(drop), original)
            }
            Undo::Replaced { new, old } => run_replaced(new, old, context),
            Undo::PartialMove {
                top,
                home,
                made,
                files,
                folders,
            } => move_rest_back(top, home, made, files, folders, context),
        }
    }
}

fn run_replaced(new: &Undo, old: &Undo, context: &Context) -> Did {
    if let Undo::Recycled { original, bin, .. } = old {
        let note = Code::UndoReplaceInBin {
            old: original.display().to_string(),
            bin: bin.path.display().to_string(),
        };
        if let Err(failure) = context.note(note) {
            return Did::failed(failure);
        }
    }
    let mut first = new.run(context);
    if !matches!(first.result, ItemResult::Done { .. }) {
        first.undo = first.undo.map(|rest| Undo::Replaced {
            new: Box::new(rest),
            old: Box::new(old.clone()),
        });
        return first;
    }
    let mut second = old.run(context);
    if let ItemResult::Failed(failure) = &mut second.result {
        failure
            .message
            .push_str(fm_core::t!(win::undo::new_removed));
        second.undo = Some(old.clone());
    }
    second
}

fn move_rest_back(
    top: &Known,
    home: &Known,
    made: &Path,
    files: &[(PathBuf, Known)],
    folders: &[PathBuf],
    context: &Context,
) -> Did {
    let mut back = 0;
    let moved = files
        .iter()
        .try_for_each(|(from, now)| {
            let target = under(&top.path, from)?;
            make_folders(top, home, check::parent(&target)?)?;
            go_back(now, &target, context)?;
            back += 1;
            Ok(())
        })
        // 空資料夾沒有檔案帶它回來，另外建；不動目的地。
        .and_then(|()| {
            folders
                .iter()
                .try_for_each(|folder| make_folders(top, home, &top.path.join(folder)))
        });
    if moved.is_ok() {
        discard_empty(made, context);
        return restored(moved, &top.path);
    }
    let mut did = restored(moved, &top.path);
    did.undo = Some(Undo::PartialMove {
        top: top.clone(),
        home: home.clone(),
        made: made.to_path_buf(),
        files: files[back..].to_vec(),
        folders: folders.to_vec(),
    });
    did
}

fn restored(result: Result<(), FmError>, at: &Path) -> Did {
    match result {
        Ok(()) => Did::of(ItemResult::Done {
            now: Some(at.to_path_buf()),
        }),
        Err(failure) => Did::failed(failure),
    }
}

fn in_bin(bin: &Known) -> Result<(), FmError> {
    identity::expect(&bin.path, &bin.stamp).map_err(|_| {
        refuse(
            ErrorKind::NotFound,
            fm_core::t!(win::undo::no_longer_binned),
        )
    })
}

/// 還是同一個，而且舊名稱是空的，或排在前面的步驟會讓出來。
fn can_rename_back(now: &Known, from: &Path, freed: &[PathBuf]) -> Result<(), FmError> {
    identity::expect(&now.path, &now.stamp)?;
    let will_be_free = freed
        .iter()
        .any(|path| names::same(path.as_os_str(), from.as_os_str()));
    if will_be_free {
        return Ok(());
    }
    prepare::name_free(now, from.file_name().unwrap_or_default())
}

/// 兩步都可行才做：新的可以撤掉，舊的還在回收筒，原位置是空的或就是新的那一個。
fn check_replaced(
    new: &Undo,
    old: &Undo,
    cancelled: Cancelled,
    binned: &PerVolume,
) -> Result<(), FmError> {
    new.check(cancelled, binned)?;
    if let Some(known) = new.discards()
        && check::recyclable_after(known, binned, cancelled)?.1
    {
        return Err(refuse(
            ErrorKind::NotRecyclable,
            fm_core::t!(win::undo::would_purge),
        ));
    }
    let Undo::Recycled {
        original,
        bin,
        home,
    } = old
    else {
        return old.check(cancelled, binned);
    };
    in_bin(bin)?;
    identity::expect_folder(check::parent(original)?, &home.stamp)?;
    let occupant = match new {
        Undo::Copied { now, .. } | Undo::Moved { now, .. } | Undo::Arrived { now, .. } => {
            Some(now.path.as_path())
        }
        Undo::PartialMove { made, .. } => Some(made.as_path()),
        _ => None,
    };
    if !occupant.is_some_and(|at| same_item_at(at, original)) {
        vacant(original)?;
    }
    Ok(())
}

/// 搬回去之後，目的地留下的空資料夾丟掉（裡面沒有任何檔案與連結才丟）。
fn discard_empty(made: &Path, context: &Context) {
    let empty = tree::scan(made, &|| false).is_ok_and(|t| t.files == 0 && t.links == 0);
    if let (true, Ok(stamp)) = (empty, identity::stamp(made)) {
        let _ = act::recycle(
            &Known {
                path: made.to_path_buf(),
                stamp,
            },
            context,
        );
    }
}

/// 這些步驟要丟的東西加起來，會讓 Windows 清掉舊項目的磁碟區。
fn purges(steps: &[Step], cancelled: Cancelled) -> BTreeSet<u64> {
    let mut totals = PerVolume::new();
    let mut full = BTreeSet::new();
    for step in steps {
        let Step::Undo { undo, .. } = step else {
            continue;
        };
        let Some(known) = undo.discards() else {
            continue;
        };
        let total = totals.entry(known.volume()).or_default();
        let purge = match check::recyclable(known, *total, cancelled) {
            Ok((size, purge)) => {
                *total = total.saturating_add(size);
                purge
            }
            Err(_) => true,
        };
        if purge {
            full.insert(known.volume());
        }
    }
    full
}

/// 會清掉舊項目時：裡面有「取代」就整件不動（舊檔在回收筒裡），否則先警告。
fn guard_bin(draft: &mut Draft, replaces: bool, cancelled: Cancelled) {
    let refused = draft
        .blocked
        .iter()
        .any(|b| fm_core::either!(win::undo::would_purge).contains(&b.error.message.as_str()));
    let full = purges(&draft.steps, cancelled);
    if !refused && full.is_empty() {
        return;
    }
    if !replaces {
        draft
            .warnings
            .push(fm_core::t!(win::undo::purge_warning).to_string());
        draft.warned = full;
        return;
    }
    for step in draft.steps.drain(..) {
        draft.blocked.push(Blocked {
            path: step.planned().0,
            error: refuse(
                ErrorKind::NotRecyclable,
                fm_core::t!(win::undo::would_purge),
            ),
        });
    }
}

struct Entry {
    token: UndoToken,
    by_ai: bool,
    /// （步驟編號，怎麼復原）
    steps: Vec<(u64, Undo)>,
}

#[derive(Default)]
pub(crate) struct Store {
    entries: Mutex<VecDeque<Entry>>,
    next: AtomicU64,
}

impl Store {
    pub(crate) fn add(&self, label: String, steps: Vec<Undo>, by_ai: bool) -> Option<UndoToken> {
        if steps.is_empty() {
            return None;
        }
        let token = UndoToken {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            label,
        };
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.push_back(Entry {
            token: token.clone(),
            by_ai,
            steps: (0..).zip(steps).collect(),
        });
        // 兩種各留各的，跟畫面的 `UndoStack` 一樣。
        if entries.iter().filter(|e| e.by_ai == by_ai).count() > KEPT
            && let Some(oldest) = entries.iter().position(|e| e.by_ai == by_ai)
        {
            entries.remove(oldest);
        }
        Some(token)
    }

    fn steps(&self, token: &UndoToken) -> Result<Vec<(u64, Undo)>, FmError> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .iter()
            .find(|e| e.token.id == token.id)
            .map(|e| e.steps.clone())
            .ok_or_else(|| refuse(ErrorKind::NotFound, fm_core::t!(win::undo::gone)))
    }

    /// 每一步要還原的東西（丟掉的、被取代的舊檔）都已經不在回收筒才是 `false`。
    pub(crate) fn still_undoable(&self, token: &UndoToken) -> bool {
        let gone = |undo: &Undo| matches!(undo, Undo::Recycled { bin, .. } if in_bin(bin).is_err());
        self.steps(token).is_ok_and(|steps| {
            !steps.iter().all(|(_, undo)| match undo {
                Undo::Replaced { old, .. } => gone(old),
                other => gone(other),
            })
        })
    }

    /// 復原做完：拿掉真的做成的步驟。還有剩就回傳標記（可以再復原一次）。
    pub(crate) fn settle(
        &self,
        token: &UndoToken,
        settled: Vec<(u64, Option<Undo>)>,
    ) -> Option<UndoToken> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let at = entries.iter().position(|e| e.token.id == token.id)?;
        let steps = &mut entries[at].steps;
        for (id, rest) in settled {
            match rest {
                None => steps.retain(|(other, _)| *other != id),
                Some(rest) => {
                    if let Some(step) = steps.iter_mut().find(|(other, _)| *other == id) {
                        step.1 = rest;
                    }
                }
            }
        }
        if steps.is_empty() {
            entries.remove(at);
            return None;
        }
        Some(entries[at].token.clone())
    }

    pub(crate) fn draft(&self, token: &UndoToken, cancelled: Cancelled) -> Result<Draft, FmError> {
        let mut draft = Draft {
            undoing: Some(token.clone()),
            ..Draft::named(Code::Undo {
                of: token.label.clone(),
            })
        };
        let steps = self.steps(token)?;
        let replaces = steps
            .iter()
            .any(|(_, undo)| matches!(undo, Undo::Replaced { .. }));
        // 取代做到一半的，剩下的部分是 `Recycled`，舊檔一樣還在回收筒裡。
        draft.olds = steps
            .iter()
            .filter(|(_, undo)| matches!(undo, Undo::Replaced { .. } | Undo::Recycled { .. }))
            .map(|(id, _)| *id)
            .collect();
        // 前面幾步做完會讓出來的名稱（批次改名倒著做回去時要用）。
        let mut freed: Vec<PathBuf> = Vec::new();
        for (id, undo) in steps.into_iter().rev() {
            let checked = match &undo {
                Undo::Renamed { from, now } => can_rename_back(now, from, &freed),
                _ => undo.check(cancelled, &PerVolume::new()),
            };
            if let (Ok(()), Undo::Renamed { now, .. }) = (&checked, &undo) {
                freed.push(now.path.clone());
            }
            match checked {
                Ok(()) => draft.steps.push(Step::Undo {
                    id,
                    undo: Box::new(undo),
                }),
                Err(error) => draft.blocked.push(Blocked {
                    path: undo.planned().0,
                    error,
                }),
            }
        }
        guard_bin(&mut draft, replaces, cancelled);
        Ok(draft)
    }
}
