//! 動手：新增、改名、複製、搬移、丟回收筒、取代。每一步做完都用磁碟上的實況判斷結果。

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Read as _;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Choice, Exact, ItemResult, NewTemplate};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
};

use super::identity::{self, Stamp};
use super::journal::{Code, Journal, Said};
use super::origin::Origin;
use super::shell::{self, Control, Report, Verb};
use super::step::{Known, PerVolume, Transfer};
use super::undo::Undo;
use super::{bin, check, names, prepare, quick, tree};
use crate::error;
use crate::recycled;
use crate::shell_new::LARGEST_FILE;

/// 一個項目做完的結果，以及怎麼復原。
pub(crate) struct Did {
    pub result: ItemResult,
    pub undo: Option<Undo>,
}

impl Did {
    pub(crate) fn failed(error: FmError) -> Self {
        Self::of(ItemResult::Failed(error))
    }

    pub(crate) fn of(result: ItemResult) -> Self {
        Self { result, undo: None }
    }

    fn done(now: Option<PathBuf>, undo: Option<Undo>) -> Self {
        Self {
            result: ItemResult::Done { now },
            undo,
        }
    }
}

/// 做某一個項目時需要的東西。
pub(crate) struct Context<'a> {
    pub control: Rc<dyn Control>,
    pub journal: &'a Journal,
    pub op: u64,
    pub index: usize,
    /// 這次動作已經丟進回收筒的大小：加起來超過上限，先丟的（含被取代的舊檔）會被清掉。
    pub binned: &'a RefCell<PerVolume>,
    /// 使用者按確定前已經看過「回收筒會清掉舊項目」的磁碟區。
    pub warned: &'a BTreeSet<u64>,
    /// 回收筒裡還有這一批等著救回的舊檔：丟了會清掉舊項目的就不丟。
    pub keep_old: bool,
}

impl Context<'_> {
    pub(crate) fn cancelled(&self) -> bool {
        self.control.cancelled().load(Ordering::Acquire)
    }

    pub(crate) fn note(&self, text: impl Into<Said>) -> Result<(), FmError> {
        self.journal.note(self.op, self.index, text)
    }
}

fn other(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::Other, message)
}

pub(crate) fn create_folder(parent: &Known, name: &OsStr) -> Did {
    let path = parent.path.join(name);
    let made = identity::expect_folder(&parent.path, &parent.stamp)
        .and_then(|()| identity::verbatim(&path))
        .and_then(|verbatim| {
            fs::create_dir(verbatim).map_err(|e| match e.raw_os_error() {
                Some(80 | 183) => prepare::exists_error(name),
                _ => error::from_io(&e),
            })
        });
    if let Err(failure) = made {
        return Did::failed(failure);
    }
    let undo = identity::stamp(&path).ok().map(|stamp| {
        Undo::CreatedFolder(Known {
            path: path.clone(),
            stamp,
        })
    });
    Did::done(Some(path), undo)
}

/// 讀範本。大小看開起來的那一個檔，讀到上限就停，不整份吞進來。
fn read_template(source: &Path) -> Result<Vec<u8>, FmError> {
    let too_large = || error::new(ErrorKind::Other, fm_core::t!(win::ops::template_too_large));
    let file = fs::File::open(source).map_err(|e| error::from_io(&e))?;
    let size = file.metadata().map_err(|e| error::from_io(&e))?.len();
    if size > LARGEST_FILE {
        return Err(too_large());
    }
    let mut content = Vec::new();
    file.take(LARGEST_FILE + 1)
        .read_to_end(&mut content)
        .map_err(|e| error::from_io(&e))?;
    if content.len() as u64 > LARGEST_FILE {
        return Err(too_large());
    }
    Ok(content)
}

/// 建新檔案；已經有同名的就不做，絕不蓋掉。
pub(crate) fn create_file(parent: &Known, name: &OsStr, template: &NewTemplate) -> Did {
    let path = parent.path.join(name);
    let made = identity::expect_folder(&parent.path, &parent.stamp)
        .and_then(|()| identity::verbatim(&path))
        .and_then(|verbatim| {
            let content = match template {
                NewTemplate::Empty => Vec::new(),
                NewTemplate::Bytes(bytes) => bytes.clone(),
                NewTemplate::File(source) => read_template(source)?,
            };
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(verbatim)
                .and_then(|mut file| std::io::Write::write_all(&mut file, &content))
                .map_err(|e| match e.raw_os_error() {
                    Some(80 | 183) => prepare::exists_error(name),
                    _ => error::from_io(&e),
                })
        });
    if let Err(failure) = made {
        return Did::failed(failure);
    }
    // 復原：檔案沒被改過才丟回收筒。
    let undo = identity::stamp(&path).ok().map(|stamp| Undo::Copied {
        now: Known {
            path: path.clone(),
            stamp,
        },
        manifest: None,
    });
    Did::done(Some(path), undo)
}

const DELETE: u32 = 0x0001_0000;
const READ_ATTRIBUTES: u32 = 0x80;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// 用核對過 ID 的 handle 改名／同磁碟搬移，絕不取代既有的（實測 5）。
/// 回傳改名後的樣子，從同一個 handle 取：用新路徑重開的話可能已經換成別的檔。
/// `None` 是改好了但取不到。
pub(crate) fn rename_no_replace(from: &Known, to: &Path) -> Result<Option<Stamp>, FmError> {
    let file = OpenOptions::new()
        .access_mode(DELETE | READ_ATTRIBUTES)
        .share_mode(identity::SHARE_ALL)
        .custom_flags(BACKUP_SEMANTICS | identity::OPEN_REPARSE_POINT)
        .open(identity::verbatim(&from.path)?)
        .map_err(|e| in_use(error::from_io(&e)))?;
    if !from.stamp.same_item(&identity::stamp_handle(&file)?) {
        return Err(identity::changed());
    }
    let name: Vec<u16> = identity::verbatim(to)?.as_os_str().encode_wide().collect();
    let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2 + 2;
    // u64 保證對齊；多出的部分是 0，名稱因此有結尾。
    let mut buffer = vec![0u64; size.max(size_of::<FILE_RENAME_INFO>()).div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: buffer 夠大且對齊；全 0 是合法的 FILE_RENAME_INFO（不取代、沒有根目錄）。
    let renamed = unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
    };
    renamed.map_err(|e| in_use(error::from_windows(&e)))?;
    Ok(identity::stamp_handle(&file).ok())
}

fn in_use(mut failure: FmError) -> FmError {
    match failure.code {
        Some(32 | 33) => failure.kind = ErrorKind::InUse,
        Some(80 | 183) => {
            failure.kind = ErrorKind::Exists;
            failure.message = fm_core::t!(win::ops::destination_exists).to_string();
        }
        _ => {}
    }
    failure
}

pub(crate) fn rename(source: &Known, name: &OsStr) -> Did {
    let target = source.path.with_file_name(name);
    let renamed =
        prepare::name_free(source, name).and_then(|()| rename_no_replace(source, &target));
    // FAT 改名後 ID 會變，所以要的是改名之後取的。
    let stamp = match renamed {
        Ok(stamp) => stamp,
        Err(failure) => return Did::failed(failure),
    };
    let undo = stamp.map(|stamp| Undo::Renamed {
        from: source.path.clone(),
        now: Known {
            path: target.clone(),
            stamp,
        },
    });
    Did::done(Some(target), undo)
}

/// 丟到資源回收筒，回傳它在回收筒裡的位置。沒丟成回傳該項目的結果。
pub(crate) fn recycle(item: &Known, context: &Context) -> Result<Known, ItemResult> {
    let failed = ItemResult::Failed;
    identity::expect(&item.path, &item.stamp).map_err(failed)?;
    if let Some(path) = bin::stand_in(&item.path) {
        rename_no_replace(item, &path).map_err(failed)?;
        let stamp = identity::stamp(&path).map_err(failed)?;
        return Ok(Known { path, stamp });
    }
    let cancelled = || context.cancelled();
    let (size, purges) =
        check::recyclable_after(item, &context.binned.borrow(), &cancelled).map_err(failed)?;
    if purges {
        let refusal = if context.keep_old {
            Some(fm_core::t!(win::undo::would_purge))
        } else {
            (!context.warned.contains(&item.volume())).then(|| fm_core::t!(win::ops::not_told))
        };
        if let Some(why) = refusal {
            return Err(failed(error::new(ErrorKind::NotRecyclable, why)));
        }
    }
    // 動手前最後一刻：還是同一個，檔案大小也沒在檢查之後改變。
    let verify = || {
        let now = identity::stamp(&item.path)?;
        let grown = !now.folder && !now.link && now.size != size;
        if grown || !item.stamp.same_item(&now) {
            return Err(identity::changed());
        }
        Ok(())
    };
    let report = shell::perform(Verb::Recycle, &item.path, context.control.clone(), &verify)
        .map_err(failed)?;
    if report.refused {
        return Err(failed(error::new(
            ErrorKind::NotRecyclable,
            fm_core::t!(win::ops::would_delete),
        )));
    }
    if identity::exists(&item.path).map_err(failed)? {
        return Err(if report.cancelled {
            ItemResult::Skipped
        } else {
            failed(shell::explain(report.error))
        });
    }
    let found = report.new.and_then(|path| {
        let stamp = identity::stamp(&path).ok()?;
        item.stamp
            .same_item(&stamp)
            .then_some(Known { path, stamp })
    });
    let mut binned = context.binned.borrow_mut();
    let total = binned.entry(item.volume()).or_default();
    *total = total.saturating_add(size);
    drop(binned);
    found.ok_or_else(unconfirmed)
}

/// 好幾項一起丟。回傳與 `items` 對齊；`None` 是這一項沒動到，呼叫端照 `recycle_item` 做
/// （檢查不過、會清掉舊項目、整批中途停下的都是，訊息與結果跟逐項做一樣）。
pub(crate) fn recycle_many(
    items: &[&Known],
    control: Rc<dyn Control>,
    binned: &RefCell<PerVolume>,
) -> Vec<Option<Did>> {
    let mut results: Vec<Option<Did>> = items.iter().map(|_| None).collect();
    let cancelled = || control.cancelled().load(Ordering::Acquire);
    // 已經丟進去的（`binned`）和這批待丟的分開算：重問到的用量不含後者。
    let mut pending = PerVolume::new();
    // （在 `items` 裡的位置、大小）。
    let mut ready: Vec<(usize, u64)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if cancelled() {
            return results;
        }
        // 測試的假回收筒逐項做。
        let stand_in = bin::stand_in(&item.path).is_some();
        if stand_in || identity::expect(&item.path, &item.stamp).is_err() {
            continue;
        }
        let checked = check::recyclable_behind(item, &binned.borrow(), &pending, &cancelled);
        let Ok((size, false)) = checked else {
            continue;
        };
        let total = pending.entry(item.volume()).or_default();
        *total = total.saturating_add(size);
        ready.push((index, size));
    }
    drop_overflowing(items, &mut ready, &binned.borrow(), &pending);
    // 動手前最後一刻：還是同一個，檔案大小也沒在檢查之後改變。
    let expected: HashMap<PathBuf, (Stamp, u64)> = ready
        .iter()
        .map(|&(index, size)| {
            (
                items[index].path.clone(),
                (items[index].stamp.clone(), size),
            )
        })
        .collect();
    let verify = Box::new(move |path: &Path| {
        expected.get(path).is_some_and(|(stamp, size)| {
            identity::stamp(path).is_ok_and(|now| {
                let grown = !now.folder && !now.link && now.size != *size;
                !grown && stamp.same_item(&now)
            })
        })
    });
    let sources: Vec<&Path> = ready
        .iter()
        .map(|&(i, _)| items[i].path.as_path())
        .collect();
    let Ok(done) = shell::recycle_all(&sources, control.clone(), verify) else {
        bin::forget_used();
        return results;
    };
    let mut bins: HashMap<PathBuf, Option<PathBuf>> =
        done.into_iter().map(|b| (b.source, b.new)).collect();
    for (index, size) in ready {
        let item = items[index];
        let Some(found) = settled(item, bins.remove(&item.path).flatten()) else {
            continue;
        };
        let mut binned = binned.borrow_mut();
        let total = binned.entry(item.volume()).or_default();
        *total = total.saturating_add(size);
        results[index] = Some(recycled(item, found));
    }
    results
}

/// 這一項丟掉了沒；`reported` 是 Windows 回報它在回收筒裡的位置。
/// 回報的位置上是同一個項目就算完成（原處可能馬上又被別的程式建了同名的）；
/// 沒有回報的看原處：還在（或查不到）就是 `None`，留給逐項那條路。
fn settled(item: &Known, reported: Option<PathBuf>) -> Option<Option<Known>> {
    let found = reported.and_then(|path| {
        let stamp = identity::stamp(&path).ok()?;
        item.stamp
            .same_item(&stamp)
            .then_some(Known { path, stamp })
    });
    let gone = found.is_some() || matches!(identity::exists(&item.path), Ok(false));
    gone.then_some(found)
}

/// 整批送出前再問一次用量（檢查大資料夾可能花很久）：加起來會清掉舊項目的磁碟區，
/// 整批留給逐項那條路，照原本的方式判斷、詢問。
fn drop_overflowing(
    items: &[&Known],
    ready: &mut Vec<(usize, u64)>,
    binned: &PerVolume,
    pending: &PerVolume,
) {
    bin::forget_used();
    ready.retain(|&(index, _)| {
        let item = items[index];
        let of = |sizes: &PerVolume| sizes.get(&item.volume()).copied().unwrap_or(0);
        check::bin_facts(item, of(binned)).is_ok_and(|facts| {
            facts
                .capacity
                .is_none_or(|most| facts.used.saturating_add(of(pending)) <= most)
        })
    });
}

fn unconfirmed() -> ItemResult {
    ItemResult::Uncertain(fm_core::t!(win::ops::bin_unconfirmed).to_string())
}

fn recycled(item: &Known, bin: Option<Known>) -> Did {
    match bin {
        Some(bin) => Did::done(
            None,
            Some(Undo::Recycled {
                original: item.path.clone(),
                bin,
                home: home(&item.path),
            }),
        ),
        None => Did::of(unconfirmed()),
    }
}

pub(crate) fn recycle_item(item: &Known, context: &Context) -> Did {
    let home = home(&item.path);
    match recycle(item, context) {
        Ok(bin) => Did::done(
            None,
            Some(Undo::Recycled {
                original: item.path.clone(),
                bin,
                home,
            }),
        ),
        Err(result) => Did::of(result),
    }
}

/// 第一個沒人用的名稱。
pub(crate) fn free_name(
    folder: &Path,
    make: impl Fn(u32) -> OsString,
    first: u32,
) -> Result<OsString, FmError> {
    for n in first..first + 10_000 {
        let name = make(n);
        if !identity::exists(&folder.join(&name))? {
            return Ok(name);
        }
    }
    Err(other(fm_core::t!(win::ops::no_free_name)))
}

pub(crate) fn transfer(item: &Transfer, choice: Choice, context: &Context) -> Did {
    if item.conflict.is_some() && choice == Choice::Skip && item.exact.is_none() {
        return Did::of(ItemResult::Skipped);
    }
    try_transfer(item, choice, context).unwrap_or_else(Did::failed)
}

fn try_transfer(item: &Transfer, choice: Choice, context: &Context) -> Result<Did, FmError> {
    identity::expect(&item.source.path, &item.source.stamp)?;
    identity::expect_folder(&item.into.path, &item.into.stamp)?;
    let (into, folder) = (&item.into.path, item.source.stamp.folder);
    if let Some(exact) = &item.exact {
        return transfer_exactly(item, exact, context);
    }
    if item.duplicate {
        let name = free_name(into, |n| names::duplicate(&item.name, folder, n), 1)?;
        return place(item, &name, context);
    }
    // 準備之後才冒出來的同名項目也走這裡：兩個都留。
    if !identity::exists(&into.join(&item.name))? {
        return place(item, &item.name, context);
    }
    if choice == Choice::Replace
        && let Some((_, existing)) = &item.conflict
    {
        let old = existing
            .as_ref()
            .ok_or_else(|| other(fm_core::t!(win::ops::cannot_replace_each_other)))?;
        return replace(item, old, &item.name, context);
    }
    let name = free_name(into, |n| names::numbered(&item.name, folder, n), 2)?;
    place(item, &name, context)
}

/// 放到表上寫的那個位置；有沒寫在表上的同名就不做。
fn transfer_exactly(item: &Transfer, exact: &Exact, context: &Context) -> Result<Did, FmError> {
    let target = exact.place(&item.source.path).unwrap_or(&item.into.path);
    let name = names::exact(target, &item.into.path)?;
    if !identity::exists(target)? {
        return place(item, name, context);
    }
    match &item.conflict {
        Some((_, Some(old)))
            if exact.replaces(target) && names::same(name, &item.name) && !old.stamp.folder =>
        {
            replace(item, old, name, context)
        }
        _ => Err(prepare::exists_error(name)),
    }
}

/// 複製或搬到 `into\name`。
fn place(item: &Transfer, name: &OsStr, context: &Context) -> Result<Did, FmError> {
    let stamp = &item.source.stamp;
    let whole_folder = stamp.folder && !stamp.link && (!item.moving || item.cross);
    let cancelled = || context.cancelled();
    let before = if whole_folder {
        Some(check::copyable(&item.source.path, &cancelled)?)
    } else {
        None
    };
    if context.cancelled() {
        return Ok(Did::of(ItemResult::Skipped));
    }
    let into = item.into.path.as_path();
    // Shell 開不了超過上限的路徑；同磁碟搬移就是改名，改用 handle（一樣不取代）。
    let target = into.join(name);
    let too_long =
        check::length(&item.source.path).max(check::length(&target)) > check::LONGEST_PATH;
    if item.moving && !item.cross && too_long {
        identity::expect_folder(into, &item.into.stamp)?;
        let did = moved_by_rename(item, target);
        return Ok(match &item.origin {
            Some(origin) => from_origin(origin, stamp.folder, did, context),
            None => did,
        });
    }
    // 同磁碟搬到沒有同名的地方：直接改名。改不成（使用中、沒有權限…）照舊。
    let rename = item.moving
        && !item.cross
        && item.conflict.is_none()
        && item.origin.is_none()
        && name == item.name
        && !stamp.link
        && quick::renamable(&item.source.path, into);
    if rename {
        context.control.current(&item.source.path);
        // 暫停中會停在 `current`；按取消解除等待後，這一項不可以照做。
        if context.cancelled() {
            return Ok(Did::of(ItemResult::Skipped));
        }
        identity::expect(&item.source.path, stamp)?;
        identity::expect_folder(into, &item.into.stamp)?;
        let did = moved_by_rename(item, target.clone());
        if !matches!(did.result, ItemResult::Failed(_)) {
            return Ok(did);
        }
    }
    let verb = if item.moving {
        Verb::Move { into, name }
    } else {
        Verb::Copy { into, name }
    };
    let verify = || {
        identity::expect(&item.source.path, &item.source.stamp)?;
        identity::expect_folder(into, &item.into.stamp)
    };
    // 一般檔案複製到沒有同名的地方，走比較快的那條路（`quick`）；做不成照舊。
    let plain = !item.moving
        && item.conflict.is_none()
        && item.origin.is_none()
        && name == item.name
        && !too_long
        && !stamp.folder
        && !stamp.link
        && quick::eligible(&item.source.path);
    let fast = if plain {
        verify()?;
        quick::copy(&item.source.path, &target, context.control.as_ref())
    } else {
        None
    };
    let report = match fast {
        Some(report) => report,
        None => shell::perform(verb, &item.source.path, context.control.clone(), &verify)?,
    };
    let did = judge(item, before.as_ref(), report);
    Ok(match &item.origin {
        Some(origin) => from_origin(origin, stamp.folder, did, context),
        None => did,
    })
}

/// 原本的資料夾不在了就一層一層建回來。跟 Windows 一樣，路上的連結照著走。
fn make_parents(folder: &Path) -> Result<(), FmError> {
    let levels: Vec<&Path> = folder.ancestors().collect();
    for level in levels.into_iter().rev() {
        if level.parent().is_none() {
            continue;
        }
        let real = identity::verbatim(level)?;
        match std::fs::metadata(&real) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(other(fm_core::t!(win::ops::parent_is_file))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&real).map_err(|e| error::from_io(&e))?;
            }
            Err(e) => return Err(error::from_io(&e)),
        }
    }
    Ok(())
}

pub(crate) fn restore(
    source: &Known,
    original: &Path,
    conflict: Option<&(usize, Option<Known>)>,
    choice: Choice,
    context: &Context,
) -> Did {
    if conflict.is_some() && choice == Choice::Skip {
        return Did::of(ItemResult::Skipped);
    }
    try_restore(source, original, conflict, choice, context).unwrap_or_else(Did::failed)
}

/// 還原時取代同名的那一個。`stamp` 與 `discard` 平時是 [`identity::stamp`]、[`recycle`]。
///
/// 父資料夾的身分要在丟掉舊檔之前取得：丟掉之後就不能再半路回錯，
/// 否則舊檔留在回收筒沒有人放回去。
fn replace_restore(
    source: &Known,
    original: &Path,
    old: &Known,
    context: &Context,
    stamp: impl FnOnce(&Path) -> Result<Stamp, FmError>,
    discard: impl FnOnce(&Known, &Context) -> Result<Known, ItemResult>,
) -> Result<Did, FmError> {
    identity::expect(&old.path, &old.stamp)?;
    let parent = check::parent(original)?;
    let into = Known {
        path: parent.to_path_buf(),
        stamp: stamp(parent)?,
    };
    context.note(Code::ReplacePrepare {
        old: old.path.display().to_string(),
    })?;
    let bin = match discard(old, context) {
        Ok(bin) => bin,
        Err(result) => return Ok(Did::of(not_replaced(result))),
    };
    // 取消了：舊的照同一套流程放回去。
    let did = put_back_unless_cancelled(source, original.to_path_buf(), context);
    Ok(finish_replace(old, bin, into, did))
}

/// 放回去＝把 `$R…` 改名回原本的路徑（不取代）。`$I…` 留著：清單只認兩個都在的，
/// 按 Ctrl+Z 改回去時它就又出現在回收筒裡。
fn try_restore(
    source: &Known,
    original: &Path,
    conflict: Option<&(usize, Option<Known>)>,
    choice: Choice,
    context: &Context,
) -> Result<Did, FmError> {
    identity::expect(&source.path, &source.stamp)?;
    recycled::locate(&source.path)?;
    let parent = check::parent(original)?;
    make_parents(parent)?;
    let name = original
        .file_name()
        .ok_or_else(|| other(fm_core::t!(win::ops::unknown_origin)))?;
    if !identity::exists(original)? {
        return Ok(put_back_unless_cancelled(
            source,
            original.to_path_buf(),
            context,
        ));
    }
    if choice == Choice::Replace
        && let Some((_, existing)) = conflict
    {
        let old = existing
            .as_ref()
            .ok_or_else(|| other(fm_core::t!(win::ops::cannot_replace_each_other)))?;
        return replace_restore(source, original, old, context, identity::stamp, recycle);
    }
    let folder = source.stamp.folder;
    let name = free_name(parent, |n| names::numbered(name, folder, n), 2)?;
    Ok(put_back_unless_cancelled(
        source,
        parent.join(name),
        context,
    ))
}

/// 建回上層、丟舊檔都可能花時間：搬回之前再看一次有沒有取消。
fn put_back_unless_cancelled(source: &Known, target: PathBuf, context: &Context) -> Did {
    if context.cancelled() {
        return Did::of(ItemResult::Skipped);
    }
    put_back(source, target)
}

fn put_back(source: &Known, target: PathBuf) -> Did {
    let stamp = match rename_no_replace(source, &target) {
        Ok(stamp) => stamp,
        Err(failure) => return Did::failed(failure),
    };
    let undo = stamp.map(|stamp| Undo::Moved {
        from: source.path.clone(),
        home: home(&source.path),
        now: Known {
            path: target.clone(),
            stamp,
        },
    });
    Did::done(Some(target), undo)
}

/// 永久刪除回收筒裡的一個項目，連同它的紀錄檔。只動 `recycled::locate` 認得的。
pub(crate) fn purge(source: &Known, context: &Context) -> Did {
    try_purge(source, context).unwrap_or_else(Did::failed)
}

fn try_purge(source: &Known, context: &Context) -> Result<Did, FmError> {
    let verify = || {
        identity::expect(&source.path, &source.stamp)?;
        recycled::locate(&source.path).map(drop)
    };
    verify()?;
    let record = recycled::info_path(&source.path);
    let report = shell::perform(Verb::Purge, &source.path, context.control.clone(), &verify)?;
    if identity::exists(&source.path)? {
        return Ok(Did::of(if report.cancelled {
            ItemResult::Skipped
        } else {
            ItemResult::Failed(shell::explain(report.error))
        }));
    }
    // 紀錄檔清不掉只是留下一個指不到東西的小檔，清單本來就不認。
    if let Some(record) = record
        && let Ok(stamp) = identity::stamp(&record)
    {
        let same = || identity::expect(&record, &stamp);
        let _ = shell::perform(Verb::Purge, &record, context.control.clone(), &same);
    }
    Ok(Did::done(None, None))
}

/// 訊息裡列檔名；太多就只講前幾個與總數。
fn names(paths: &[PathBuf], under: &Path) -> String {
    const SHOWN: usize = 5;
    let mut out = paths
        .iter()
        .take(SHOWN)
        .map(|p| p.strip_prefix(under).unwrap_or(p).display().to_string())
        .collect::<Vec<_>>()
        .join(fm_core::t!(core_tools::list_sep));
    if paths.len() > SHOWN {
        out.push_str(&fm_core::t!(win::ops::and_more(paths.len())));
    }
    out
}

/// 搬的是另存的那一份：確認放好了才刪原檔；復原照原檔的位置算。
fn from_origin(origin: &Arc<Origin>, folder: bool, did: Did, context: &Context) -> Did {
    // `judge` 的復原記的是暫存資料夾裡的位置，那裡用完就清掉了。
    let made = match &did.undo {
        Some(Undo::Moved { now, .. }) => Some(now.clone()),
        Some(Undo::Copied { now, .. }) => Some(now.clone()),
        Some(Undo::PartialMove { made, .. }) => identity::stamp(made).ok().map(|stamp| Known {
            path: made.clone(),
            stamp,
        }),
        _ => None,
    };
    let Some(made) = made else {
        return Did {
            undo: None,
            result: did.result,
        };
    };
    let manifest = folder
        .then(|| tree::scan(&made.path, &|| false).ok().map(|t| t.manifest))
        .flatten();
    let copied = Undo::Copied {
        now: made.clone(),
        manifest: manifest.clone(),
    };
    if !matches!(did.result, ItemResult::Done { .. }) {
        let result = match did.result {
            ItemResult::Failed(mut failure) => {
                failure.message = fm_core::t!(win::ops::partly_placed(&made.path.display()));
                ItemResult::Failed(failure)
            }
            other => other,
        };
        return Did {
            result,
            undo: Some(copied),
        };
    }
    match origin.clear(&made.path, context) {
        Ok(()) => Did {
            result: did.result,
            undo: Some(Undo::Arrived {
                from: origin.path.clone(),
                home: origin.home.clone(),
                now: made,
                manifest,
            }),
        },
        // 一個原檔都沒丟掉：復原照舊（拿掉放好的那一份）。
        Err(left) if left.binned.is_empty() => Did {
            result: ItemResult::Failed(other(fm_core::t!(win::ops::originals_left(
                &made.path.display(),
                &left.why
            )))),
            undo: Some(copied),
        },
        // 丟了一部分：復原只會拿掉放好的那一份、回收筒裡的不會回來，所以不給復原。
        Err(left) => Did {
            result: ItemResult::Failed(other(fm_core::t!(win::ops::originals_split(
                &made.path.display(),
                &names(&left.binned, &origin.home.path),
                &names(&left.kept, &origin.home.path),
                &left.why
            )))),
            undo: None,
        },
    }
}

fn moved_by_rename(item: &Transfer, target: PathBuf) -> Did {
    let stamp = match rename_no_replace(&item.source, &target) {
        Ok(stamp) => stamp,
        Err(failure) => return Did::failed(failure),
    };
    let undo = stamp.map(|stamp| Undo::Moved {
        from: item.source.path.clone(),
        home: home(&item.source.path),
        now: Known {
            path: target.clone(),
            stamp,
        },
    });
    Did::done(Some(target), undo)
}

/// 目的地那一份是不是完整的；回傳 (完整, 目的地清單, 缺的檔案數)。
fn complete(
    item: &Transfer,
    before: Option<&tree::Tree>,
    new: &Known,
    report: &Report,
) -> Result<(bool, Option<tree::Manifest>, usize), FmError> {
    Ok(if let Some(before) = before {
        let after = tree::scan(&new.path, &|| false)?;
        let missing = tree::missing(&before.manifest, &after.manifest);
        (
            missing == 0 && report.failed == 0,
            Some(after.manifest),
            missing,
        )
    } else if item.moving && !item.cross {
        (item.source.stamp.same_item(&new.stamp), None, 0)
    } else {
        let same = new.stamp.size == item.source.stamp.size && report.failed == 0;
        (same, None, usize::from(!same))
    })
}

fn judge(item: &Transfer, before: Option<&tree::Tree>, report: Report) -> Did {
    let source = &item.source.path;
    let left = match identity::exists(source) {
        Ok(left) => left,
        Err(failure) => return Did::of(ItemResult::Uncertain(failure.message)),
    };
    // Windows 說放好了、我們卻核對不到（例如 NAS 這時斷線）：不知道，不說成失敗。
    let unverified = |path: &Path, failure: FmError| {
        Did::of(ItemResult::Uncertain(fm_core::t!(win::ops::unverified(
            &path.display(),
            &failure.message
        ))))
    };
    let new = match report.new.clone() {
        None => None,
        Some(path) => match identity::stamp(&path) {
            Ok(stamp) => Some(Known { path, stamp }),
            Err(failure) => return unverified(&path, failure),
        },
    };
    let Some(new) = new else {
        return if !left {
            Did::of(ItemResult::Uncertain(
                fm_core::t!(win::ops::lost_source).to_string(),
            ))
        } else if report.cancelled {
            Did::of(ItemResult::Skipped)
        } else {
            Did::failed(shell::explain(report.error))
        };
    };
    let (whole, manifest, missing) = match complete(item, before, &new, &report) {
        Ok(found) => found,
        Err(failure) => return unverified(&new.path, failure),
    };
    let undo = if item.moving && !left {
        Some(Undo::Moved {
            from: source.clone(),
            home: home(source),
            now: new.clone(),
        })
    } else if !item.moving {
        Some(Undo::Copied {
            now: new.clone(),
            manifest,
        })
    } else if !report.moved.is_empty() {
        Some(partial_move(&item.source, &new.path, &report.moved))
    } else if whole {
        Some(Undo::Copied {
            now: new.clone(),
            manifest,
        })
    } else {
        None
    };
    if whole && !(item.moving && left) {
        return Did::done(Some(new.path), undo);
    }
    let failure = partly(item, before, &new.path, missing, left, &report);
    Did {
        result: ItemResult::Failed(failure),
        undo,
    }
}

/// 只做了一部分時，說清楚做了多少、檔案現在在哪。
fn partly(
    item: &Transfer,
    before: Option<&tree::Tree>,
    new: &Path,
    missing: usize,
    left: bool,
    report: &Report,
) -> FmError {
    let reason = if report.cancelled {
        fm_core::t!(win::ops::cancelled).to_string()
    } else {
        shell::explain(report.error).message
    };
    let mut text = match before {
        Some(tree) => fm_core::t!(win::ops::partly_done(
            &reason,
            &tree.files,
            &tree.files.saturating_sub(missing),
            &new.display()
        )),
        None => fm_core::t!(win::ops::maybe_incomplete(&reason, &new.display())),
    };
    if item.moving && left {
        text.push_str(&fm_core::t!(win::ops::rest_stays(
            &item.source.path.display()
        )));
    }
    other(text)
}

/// 原本所在的資料夾，復原時要確認還是它。
fn home(source: &Path) -> Known {
    let path = source.parent().unwrap_or(source).to_path_buf();
    let stamp = identity::stamp_folder(&path).unwrap_or(Stamp {
        id: None,
        folder: true,
        link: false,
        size: 0,
        modified: 0,
    });
    Known { path, stamp }
}

fn partial_move(source: &Known, made: &Path, moved: &[(PathBuf, PathBuf)]) -> Undo {
    let files = moved
        .iter()
        .filter_map(|(from, to)| {
            let stamp = identity::stamp(to).ok()?;
            Some((
                from.clone(),
                Known {
                    path: to.clone(),
                    stamp,
                },
            ))
        })
        .collect();
    // 此刻目的地只有這次搬過去的：來源已經沒有的子資料夾就是被帶走的。
    let folders = tree::scan(made, &|| false)
        .map(|found| found.manifest)
        .unwrap_or_default()
        .into_iter()
        .filter(|(relative, item)| {
            item.folder && identity::exists(&source.path.join(relative)).is_ok_and(|there| !there)
        })
        .map(|(relative, _)| relative)
        .collect();
    Undo::PartialMove {
        folders,
        top: source.clone(),
        home: home(&source.path),
        made: made.to_path_buf(),
        files,
    }
}

/// 舊的先進回收筒，確認進去了才放新的；新的沒放成功就把舊的放回去。
fn replace(item: &Transfer, old: &Known, name: &OsStr, context: &Context) -> Result<Did, FmError> {
    let network = check::is_network(&item.into.path);
    let cancelled = || context.cancelled();
    if let Some(reason) = prepare::cannot_replace(&item.source, old, network, &cancelled) {
        return Err(error::new(ErrorKind::NotRecyclable, reason));
    }
    identity::expect(&old.path, &old.stamp)?;
    context.note(Code::ReplacePrepare {
        old: old.path.display().to_string(),
    })?;
    let bin = match recycle(old, context) {
        Ok(bin) => bin,
        Err(result) => return Ok(Did::of(not_replaced(result))),
    };
    let note = Code::ReplaceInBin {
        old: old.path.display().to_string(),
        bin: bin.path.display().to_string(),
    };
    let did = match context.note(note) {
        Ok(()) => place(item, name, context).unwrap_or_else(Did::failed),
        Err(failure) => Did::failed(failure),
    };
    Ok(finish_replace(old, bin, item.into.clone(), did))
}

pub(crate) fn not_replaced(result: ItemResult) -> ItemResult {
    match result {
        ItemResult::Failed(mut failure) => {
            failure.message = fm_core::t!(win::ops::not_replaced(&failure.message));
            ItemResult::Failed(failure)
        }
        other => other,
    }
}

pub(crate) fn finish_replace(old: &Known, bin: Known, home: Known, did: Did) -> Did {
    let recycled = Undo::Recycled {
        original: old.path.clone(),
        bin: bin.clone(),
        home,
    };
    let replaced = |new: Undo| Undo::Replaced {
        new: Box::new(new),
        old: Box::new(recycled.clone()),
    };
    if matches!(did.result, ItemResult::Done { .. }) {
        return Did {
            undo: did.undo.map(replaced),
            result: did.result,
        };
    }
    let empty = identity::exists(&old.path).is_ok_and(|there| !there);
    let restored = empty && rename_no_replace(&bin, &old.path).is_ok();
    let tail = if restored {
        fm_core::t!(win::ops::old_restored).to_string()
    } else {
        fm_core::t!(win::ops::old_in_bin(&old.path.display()))
    };
    let result = match did.result {
        ItemResult::Failed(mut failure) => {
            failure.message.push_str(&tail);
            ItemResult::Failed(failure)
        }
        ItemResult::Uncertain(text) => ItemResult::Uncertain(format!("{text}{tail}")),
        ItemResult::Skipped if restored => ItemResult::Skipped,
        _ => ItemResult::Failed(other(tail)),
    };
    let undo = match (restored, did.undo) {
        (true, undo) => undo,
        (false, Some(new)) => Some(replaced(new)),
        (false, None) => Some(recycled),
    };
    Did { result, undo }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Known {
        Known {
            path: path.into(),
            stamp: Stamp {
                id: None,
                folder: false,
                link: false,
                size: 1,
                modified: 1,
            },
        }
    }

    #[test]
    fn a_rename_reports_the_item_it_renamed() {
        let folder = std::env::temp_dir().join(format!("fm-act-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let [before, after, aside] = ["a.txt", "b.txt", "c.txt"].map(|n| folder.join(n));
        std::fs::write(&before, "mine").unwrap();
        let known = Known {
            path: before.clone(),
            stamp: identity::stamp(&before).unwrap(),
        };
        let stamp = rename_no_replace(&known, &after).unwrap().unwrap();
        // 改名之後別的程式把那個路徑換掉：記下的仍是改名的那一個。
        std::fs::rename(&after, &aside).unwrap();
        std::fs::write(&after, "someone else").unwrap();
        assert!(stamp.same_item(&identity::stamp(&aside).unwrap()));
        assert!(!stamp.same_item(&identity::stamp(&after).unwrap()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    struct Stopped(std::sync::atomic::AtomicBool);

    impl Control for Stopped {
        fn cancelled(&self) -> &std::sync::atomic::AtomicBool {
            &self.0
        }
        fn progress(&self, _: u64, _: u64) {}
        fn current(&self, _: &Path) {}
    }

    /// 取消之後不搬回；取代時已經拿開的舊檔放回原處。用假的回收筒資料夾。
    #[test]
    fn a_cancelled_restore_moves_nothing_and_puts_the_old_one_back() {
        let root = tempfile::tempdir().unwrap();
        let [bin, home_folder] = ["bin", "home"].map(|n| root.path().join(n));
        std::fs::create_dir(&bin).unwrap();
        std::fs::create_dir(&home_folder).unwrap();
        let known = |path: &Path| Known {
            path: path.to_path_buf(),
            stamp: identity::stamp(path).unwrap(),
        };
        let item = bin.join("$R1.txt");
        std::fs::write(&item, "new").unwrap();
        let original = home_folder.join("a.txt");
        let journal = Journal::new(root.path().join("journal"));
        let (binned, warned) = (RefCell::default(), BTreeSet::new());
        let context = Context {
            control: Rc::new(Stopped(true.into())),
            journal: &journal,
            op: 1,
            index: 0,
            binned: &binned,
            warned: &warned,
            keep_old: false,
        };
        let did = put_back_unless_cancelled(&known(&item), original.clone(), &context);
        assert!(
            matches!(did.result, ItemResult::Skipped),
            "{:?}",
            did.result
        );
        assert!(item.exists() && !original.exists());

        // 取代：舊的已經進了（假的）回收筒。
        std::fs::write(&original, "old").unwrap();
        let old = known(&original);
        let aside = bin.join("$R2.txt");
        std::fs::rename(&original, &aside).unwrap();
        let did = put_back_unless_cancelled(&known(&item), original.clone(), &context);
        let did = finish_replace(&old, known(&aside), known(&home_folder), did);
        assert!(
            matches!(did.result, ItemResult::Skipped),
            "{:?}",
            did.result
        );
        assert!(did.undo.is_none());
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "old");
        assert!(item.exists() && !aside.exists());
    }

    /// 整批丟：排在前面、還沒丟的不在 Windows 回的用量裡，重問之後也要算進去。
    /// 只做判斷，不丟任何東西。
    #[test]
    fn pending_items_count_even_after_asking_windows_again() {
        const MIB: u64 = 1 << 20;
        let root = tempfile::tempdir().unwrap();
        let folder = identity::plain(&identity::final_path(root.path()).unwrap()).unwrap();
        let items: Vec<Known> = ["a", "b"]
            .into_iter()
            .map(|name| {
                let path = folder.join(name);
                let file = std::fs::File::create(&path).unwrap();
                file.set_len(8 * MIB).unwrap();
                let stamp = identity::stamp(&path).unwrap();
                Known { path, stamp }
            })
            .collect();
        // 讓回收筒看起來只剩 12 MiB：一個放得下，兩個會清掉舊的。
        let now = check::bin_facts(&items[0], 0).unwrap();
        let capacity = (now.used + 76 * MIB).max(84 * MIB);
        if now.capacity.is_none_or(|real| real < capacity) {
            return;
        }
        bin::pretend_recycle_bin(&folder, capacity, capacity - 12 * MIB);
        let none = PerVolume::new();
        let pending = PerVolume::from([(items[0].volume(), 8 * MIB)]);
        let never = || false;
        bin::forget_used();
        let alone = check::recyclable_behind(&items[1], &none, &none, &never).unwrap();
        assert!(!alone.1);
        bin::forget_used();
        let behind = check::recyclable_behind(&items[1], &none, &pending, &never).unwrap();
        assert!(behind.1, "加上前一個就會清掉舊的");
        // 送出前的最後一問。
        let both: Vec<&Known> = items.iter().collect();
        let mut ready = vec![(0, 8 * MIB), (1, 8 * MIB)];
        let total = PerVolume::from([(items[0].volume(), 16 * MIB)]);
        drop_overflowing(&both, &mut ready, &none, &total);
        assert!(ready.is_empty());
        let mut ready = vec![(0, 8 * MIB)];
        drop_overflowing(&both, &mut ready, &none, &pending);
        assert_eq!(ready.len(), 1);
    }

    /// 丟掉後原處馬上又出現同名檔：Windows 回報的位置上是原來那一個，就算丟掉了。
    #[test]
    fn a_new_file_of_the_same_name_does_not_undo_a_recycle() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("a.txt");
        let away = root.path().join("$R1.txt");
        std::fs::write(&original, "old").unwrap();
        let item = Known {
            path: original.clone(),
            stamp: identity::stamp(&original).unwrap(),
        };
        // 還沒丟：沒有回報就留給逐項。
        assert!(settled(&item, None).is_none());
        std::fs::rename(&original, &away).unwrap();
        assert!(matches!(settled(&item, None), Some(None)));
        std::fs::write(&original, "again").unwrap();
        let found = settled(&item, Some(away.clone())).unwrap().unwrap();
        assert_eq!(found.path, away);
        // 回報的位置上不是同一個，照舊看原處。
        assert!(settled(&item, Some(original.clone())).is_none() || item.stamp.id.is_none());
        assert!(settled(&item, None).is_none());
    }

    /// 父資料夾的身分取不到時，要在丟掉舊檔之前就停下來。
    #[test]
    fn a_replace_that_cannot_identify_the_folder_leaves_the_old_one_in_place() {
        let root = tempfile::tempdir().unwrap();
        let known = |path: &Path| Known {
            path: path.to_path_buf(),
            stamp: identity::stamp(path).unwrap(),
        };
        let original = root.path().join("a.txt");
        std::fs::write(&original, "old").unwrap();
        let item = root.path().join("$R1.txt");
        std::fs::write(&item, "new").unwrap();
        let journal = Journal::new(root.path().join("journal"));
        let (binned, warned) = (RefCell::default(), BTreeSet::new());
        let context = Context {
            control: Rc::new(Stopped(false.into())),
            journal: &journal,
            op: 1,
            index: 0,
            binned: &binned,
            warned: &warned,
            keep_old: false,
        };
        let discarded = std::cell::Cell::new(false);
        let result = replace_restore(
            &known(&item),
            &original,
            &known(&original),
            &context,
            |_| Err(error::new(ErrorKind::Other, "取不到")),
            |_, _| {
                discarded.set(true);
                Err(ItemResult::Skipped)
            },
        );
        assert!(result.is_err());
        assert!(!discarded.get(), "舊的不該進回收筒");
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "old");
        assert!(item.exists());
    }

    /// 複製到網路位置後斷線：Windows 說好了，核對不到。
    #[test]
    fn a_copy_that_cannot_be_checked_is_uncertain_not_failed() {
        let source = std::env::current_exe().unwrap();
        let item = Transfer {
            source: file(&source.to_string_lossy()),
            into: file(r"\\localhost\fm-no-such-share"),
            name: "x".into(),
            moving: false,
            cross: true,
            duplicate: false,
            conflict: None,
            bytes: 1,
            origin: None,
            exact: None,
        };
        let report = Report {
            new: Some(r"\\localhost\fm-no-such-share\x".into()),
            ..Report::default()
        };
        let did = judge(&item, None, report);
        assert!(
            matches!(did.result, ItemResult::Uncertain(_)),
            "{:?}",
            did.result
        );
    }
}
