//! 解壓與壓縮。內容由工作行程處理；這裡檢查、決定位置，把做好的東西改名到定位
//! （不取代；要取代的舊檔先進回收筒），並記下怎麼復原。
//!
//! 解壓遇到同名資料夾選「取代」是合併（跟 Windows、7-Zip 一樣）：只有同名的檔案
//! 換成新的，資料夾裡其他東西不動。

use fm_core::t;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::Duration;

use fm_archive::plan::{self, Layout, Planned};
use fm_archive::protocol::{
    CompressJob, ExtractJob, ExtractReport, FromWorker, ListJob, Listed, PackReport, Stop, ToWorker,
};
use fm_archive::{compress, format, names, staging, zone};
use fm_core::api::{ErrorKind, FmError};
use fm_core::archive::{ArchiveEntry, ArchiveStamp, Compress, Extract, PackFormat};
use fm_core::ops::{Blocked, Choice, Conflict, Exact, ItemOutcome, ItemResult, Outcome, Side};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
use windows::core::PCWSTR;

use super::act::{self, Context, Did};
use super::check::{self, Cancelled};
use super::identity;
use super::run::Live;
use super::shell::Control;
use super::step::{Draft, Known, PerVolume};
use super::undo::Undo;
use super::{Shared, Tools, prepare, tree};
use crate::archive_worker::{Next, Session};
use crate::keep_out::KeepOut;
use crate::{archives, error};

const POLL: Duration = Duration::from_millis(50);
fn network_no_replace() -> &'static str {
    t!(archive::network_no_replace)
}

#[derive(Debug)]
pub(crate) enum Task {
    Extract(Box<Extraction>),
    Compress(Box<Packing>),
    /// 要先回答問題，不能開始。
    Waiting,
}

#[derive(Debug)]
pub(crate) struct Extraction {
    archive: Known,
    stamp: ArchiveStamp,
    into: Known,
    listed_format: fm_core::archive::ArchiveFormat,
    pub(crate) password: Option<fm_core::archive::Secret>,
    packed: u64,
    allow_large: bool,
    /// 智慧解壓或「解到資料夾」要多包的那一層。
    folder: Option<String>,
    /// 選到的項目（還沒處理只差大小寫的同名）。
    items: Vec<Planned>,
    /// 只差大小寫的同名：（在 `Plan::conflicts` 的第幾個、項目編號）。
    clashes: Vec<(usize, u32)>,
    /// 目的地已經有同名的最上層名稱：（折疊後的名稱 → 衝突編號、當時那一個）。
    existing: HashMap<String, (usize, Known)>,
    /// 照表上寫的放，不另外取名。
    exact: Option<Arc<Exact>>,
}

impl Extraction {
    /// 最上層的 `name` 照表放到哪裡；表上沒有的是 `None`。
    fn exactly<'e>(&self, exact: &'e Exact, name: &str) -> Option<&'e Path> {
        exact.place(Path::new(match self.folder {
            Some(_) => "",
            None => name,
        }))
    }

    /// `parts` 這一項會放到哪裡。
    fn target(&self, parts: &[String]) -> PathBuf {
        let exact = self.exact.as_deref();
        let placed = exact.and_then(|exact| self.exactly(exact, &parts[0]));
        let mut target = match placed {
            Some(top) => top.to_path_buf(),
            None => self.into.path.join(&parts[0]),
        };
        target.extend(&parts[1..]);
        target
    }
}

#[derive(Debug)]
pub(crate) struct Packing {
    sources: Vec<Known>,
    into: Known,
    name: OsString,
    spec: Compress,
    rar: Option<PathBuf>,
    bytes: u64,
    /// 照表上寫的放，不另外取名。
    exact: Option<Arc<Exact>>,
}

impl Packing {
    pub(crate) fn set_password(&mut self, password: Option<fm_core::archive::Secret>) {
        self.spec.password = password;
    }
}

impl Task {
    pub(crate) fn follow(&mut self, exact: Arc<Exact>) {
        match self {
            Task::Extract(x) => x.exact = Some(exact),
            Task::Compress(c) => c.exact = Some(exact),
            Task::Waiting => {}
        }
    }

    /// 寫進哪一顆磁碟。
    pub(crate) fn disk(&self) -> u64 {
        match self {
            Task::Extract(x) => x.into.volume(),
            Task::Compress(c) => c.into.volume(),
            Task::Waiting => 0,
        }
    }

    pub(crate) fn ready(&self) -> usize {
        match self {
            Task::Extract(x) => x.items.iter().filter(|p| !p.folder).count(),
            Task::Compress(c) => c.sources.len(),
            Task::Waiting => 0,
        }
    }

    pub(crate) fn bytes(&self) -> u64 {
        match self {
            Task::Extract(x) => x
                .items
                .iter()
                .filter_map(|p| p.size)
                .fold(0, u64::saturating_add),
            Task::Compress(c) => c.bytes,
            Task::Waiting => 0,
        }
    }
}

fn tools(shared: &Shared) -> Tools {
    shared
        .tools
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn announce(tools: &Tools, pid: u32) {
    if let Some(started) = &tools.started {
        let _ = started.send(pid);
    }
}

fn refused(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::Other, message)
}

// ---- prepare ----

pub(crate) fn prepare_extract(
    shared: &Shared,
    request: &mut Extract,
    cancelled: Cancelled,
) -> Result<Draft, FmError> {
    let into = check::folder(&request.into)?;
    let (source, stamp) = archives::open_source(&request.archive, request.stamp)?;
    let archive = Known {
        path: request.archive.clone(),
        stamp: identity::stamp_handle(&source)?,
    };
    request.stamp = Some(stamp);
    let tools = tools(shared);
    let job = ListJob {
        archive: request.archive.clone(),
        passwords: request.passwords.clone(),
        encoding: request.encoding,
        allow_large: request.allow_large,
        verify: true,
    };
    let (entries, listed) = archives::list(tools.worker.clone(), job, cancelled, |pid| {
        announce(&tools, pid)
    })?;
    let label = t!(archive::extract_label(
        &request
            .archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    ));
    if let Some(need) = &listed.need {
        if matches!(need, fm_core::archive::Need::Password { .. }) {
            request.passwords.clear();
        }
        return Ok(Draft {
            label,
            need: Some(need.clone()),
            archive: Some(Box::new(Task::Waiting)),
            ..Draft::default()
        });
    }
    let password = listed
        .password
        .and_then(|index| request.passwords.get(index))
        .cloned();
    request.passwords.clear();
    request.passwords.extend(password);
    let stem = format::stem(&request.archive);
    let layout = plan::layout(
        &entries,
        request.mode,
        request.entries.as_deref(),
        &request.base,
        &stem,
    );
    let mut draft = Draft {
        label,
        ..Draft::default()
    };
    for (name, reason) in &layout.rejected {
        let kind = if fm_core::either!(archive::unsupported_method).contains(&reason.as_str()) {
            ErrorKind::Unsupported
        } else {
            ErrorKind::InvalidName
        };
        draft.blocked.push(Blocked {
            path: inside(&request.archive, name),
            error: error::new(kind, reason.clone()),
        });
    }
    if layout.items.is_empty() {
        return Ok(draft);
    }
    let task = arrange(
        request, archive, stamp, into, &listed, layout, &entries, &mut draft, cancelled,
    )?;
    draft.archive = Some(Box::new(Task::Extract(Box::new(task))));
    Ok(draft)
}

/// 顯示用：壓縮檔裡的某個項目。
fn inside(archive: &Path, name: &str) -> PathBuf {
    let mut text = archive.as_os_str().to_os_string();
    text.push("\\");
    text.push(name.replace('/', "\\"));
    PathBuf::from(text)
}

/// 衝突與空間。
#[allow(clippy::too_many_arguments)]
fn arrange(
    request: &Extract,
    archive: Known,
    stamp: ArchiveStamp,
    into: Known,
    listed: &Listed,
    layout: Layout,
    entries: &[ArchiveEntry],
    draft: &mut Draft,
    cancelled: Cancelled,
) -> Result<Extraction, FmError> {
    let Layout { folder, items, .. } = layout;
    let network = check::is_network(&into.path);
    let shown = |index: u32| {
        let entry = &entries[index as usize];
        Side {
            path: inside(&archive.path, &entry.path),
            folder: entry.folder,
            size: entry.size,
            modified: entry.modified,
        }
    };

    // 只差大小寫的同名：當成衝突，不能取代。
    let (_, found) = plan::resolve(&items, &HashSet::new());
    let mut clashes = Vec::new();
    for clash in found {
        clashes.push((draft.conflicts.len(), clash.index));
        draft.conflicts.push(Conflict {
            incoming: shown(clash.index),
            existing: shown(clash.first),
            cannot_replace: Some(t!(archive::case_clash).to_string()),
        });
    }

    // 目的地已經有的最上層名稱。
    let mut existing = HashMap::new();
    let tops: Vec<(String, bool, u64)> = match &folder {
        Some(name) => vec![(name.clone(), true, 0)],
        None => {
            let mut seen = HashMap::<String, usize>::new();
            let mut tops: Vec<(String, bool, u64)> = Vec::new();
            for item in &items {
                let name = &item.parts[0];
                let folder = item.folder || item.parts.len() > 1;
                let at = *seen.entry(names::fold(name)).or_insert_with(|| {
                    tops.push((name.clone(), folder, 0));
                    tops.len() - 1
                });
                tops[at].2 = tops[at].2.saturating_add(item.size.unwrap_or(0));
            }
            tops
        }
    };
    for (name, is_folder, size) in tops {
        let path = into.path.join(&name);
        if !identity::exists(&path)? {
            continue;
        }
        let stamp = identity::stamp(&path)?;
        let old = Known {
            path: path.clone(),
            stamp: stamp.clone(),
        };
        // 資料夾對資料夾是合併；檔案對檔案換掉舊的；其他不能取代。
        let reason = if stamp.folder && stamp.link && is_folder {
            Some(t!(archive::target_is_link).to_string())
        } else if stamp.folder != is_folder {
            Some(t!(archive::file_folder_clash).to_string())
        } else if is_folder {
            network.then(|| network_no_replace().to_string())
        } else {
            prepare::cannot_replace(&archive, &old, network, cancelled)
        };
        existing.insert(names::fold(&name), (draft.conflicts.len(), old));
        draft.conflicts.push(Conflict {
            incoming: Side {
                path: inside(&archive.path, &name),
                folder: is_folder,
                size: (!is_folder).then_some(size),
                modified: None,
            },
            existing: check::side(path, &stamp),
            cannot_replace: reason,
        });
    }

    let task = Extraction {
        listed_format: listed.format,
        password: None,
        packed: listed.packed,
        allow_large: request.allow_large,
        folder,
        items,
        clashes,
        existing,
        exact: None,
        archive,
        stamp,
        into,
    };
    let needed = task
        .items
        .iter()
        .filter_map(|p| p.size)
        .fold(0, u64::saturating_add);
    if let Some(free) = check::free_space(&task.into.path)
        && needed > free
    {
        return Err(error::new(
            ErrorKind::NoSpace,
            t!(archive::no_room(needed.div_ceil(1 << 20), free >> 20)),
        ));
    }
    if zone::read(&task.archive.path).is_some() && !check::keeps_streams(&task.into.path) {
        draft.warnings.push(t!(archive::zone_warning).to_string());
    }
    purge_warning(&task, draft, cancelled);
    Ok(task)
}

/// 選「取代」會讓回收筒清掉更舊的項目時，先說。
fn purge_warning(task: &Extraction, draft: &mut Draft, cancelled: Cancelled) {
    let mut totals = PerVolume::new();
    for (key, (index, old)) in &task.existing {
        if draft.conflicts[*index].cannot_replace.is_some() {
            continue;
        }
        // 合併只丟同名的那些檔。
        let replaced: Vec<Known> = if old.stamp.folder {
            merged_over(task, key)
        } else {
            vec![old.clone()]
        };
        for old in &replaced {
            let total = totals.entry(old.volume()).or_default();
            let purges = match check::recyclable(old, *total, cancelled) {
                Ok((size, purge)) => {
                    *total = total.saturating_add(size);
                    purge
                }
                Err(_) => true,
            };
            if purges {
                draft.warned.insert(old.volume());
            }
        }
    }
    if !draft.warned.is_empty() {
        draft
            .warnings
            .push(t!(archive::recycle_nearly_full).to_string());
    }
}

/// 併進最上層名稱 `key` 時，會被換掉的舊檔。
fn merged_over(task: &Extraction, key: &str) -> Vec<Known> {
    task.items
        .iter()
        .filter(|item| !item.folder)
        .filter(|item| {
            let top = task.folder.as_ref().unwrap_or(&item.parts[0]);
            names::fold(top) == key
        })
        .filter_map(|item| {
            let mut path = task.into.path.clone();
            path.extend(&task.folder);
            path.extend(&item.parts);
            let stamp = identity::stamp(&path).ok()?;
            (!stamp.folder).then_some(Known { path, stamp })
        })
        .collect()
}

pub(crate) fn prepare_compress(
    shared: &Shared,
    request: &Compress,
    cancelled: Cancelled,
) -> Result<Draft, FmError> {
    let into = check::folder(&request.into)?;
    super::names::check(&request.name)?;
    if request.password.is_some() && !request.format.takes_password() {
        return Err(refused(t!(archive::only_zip_7z_password)));
    }
    let rar = if request.format == PackFormat::Rar {
        let found = tools(shared).rar.or_else(archives::rar_exe);
        Some(found.ok_or_else(|| refused(t!(archive::no_winrar_for_rar)))?)
    } else {
        None
    };
    let mut draft = Draft {
        label: t!(archive::compress_label(&request.name.to_string_lossy())),
        ..Draft::default()
    };
    if request.replace {
        prepare::warn_purge(&mut draft, &into.path.join(&request.name), cancelled);
    }
    let mut sources = Vec::new();
    let mut bytes = 0u64;
    for item in &request.items {
        if cancelled() {
            break;
        }
        match check::target(item) {
            Ok(source) => {
                bytes = bytes.saturating_add(if source.stamp.folder && !source.stamp.link {
                    tree::scan(&source.path, cancelled).map_or(0, |t| t.bytes)
                } else {
                    source.stamp.size
                });
                sources.push(source);
            }
            Err(failure) => draft.blocked.push(Blocked {
                path: item.path.clone(),
                error: failure,
            }),
        }
    }
    if !sources.is_empty() {
        draft.archive = Some(Box::new(Task::Compress(Box::new(Packing {
            sources,
            into,
            name: request.name.clone(),
            // 密碼不留在檢查結果裡，開始時才從 `Plan` 的要求拿。
            spec: Compress {
                password: None,
                ..request.clone()
            },
            rar,
            bytes,
            exact: None,
        }))));
    }
    Ok(draft)
}

// ---- run ----

pub(crate) fn run(
    shared: &Shared,
    task: &Task,
    draft: &Draft,
    choices: &[Choice],
    live: &Rc<Live>,
    answers: &async_channel::Receiver<bool>,
) -> Outcome {
    let mut outcome = match task {
        Task::Extract(x) => extract(shared, x, draft, choices, live, answers),
        Task::Compress(c) => pack(shared, c, draft, live),
        Task::Waiting => Outcome {
            items: Vec::new(),
            cancelled: false,
            undo: None,
            notes: vec![t!(archive::unanswered).to_string()],
        },
    };
    outcome
        .items
        .extend(draft.blocked.iter().map(|blocked| ItemOutcome {
            source: blocked.path.clone(),
            result: ItemResult::Failed(blocked.error.clone()),
        }));
    outcome
}

fn failed_outcome(source: &Path, failure: FmError) -> Outcome {
    Outcome {
        items: vec![ItemOutcome {
            source: source.to_path_buf(),
            result: ItemResult::Failed(failure),
        }],
        cancelled: false,
        undo: None,
        notes: Vec::new(),
    }
}

/// 建暫存資料夾並設成隱藏。
fn make_staging(
    shared: &Shared,
    op: u64,
    into: &Known,
    token: &str,
) -> Result<(PathBuf, super::journal::Temp), FmError> {
    let path = into.path.join(staging::folder_name(token));
    let verbatim = identity::verbatim(&path)?;
    fs::create_dir(&verbatim).map_err(|e| error::from_io(&e))?;
    let record = shared.journal.temp(op, &path).inspect_err(|_| {
        let _ = fs::remove_dir(&verbatim);
    })?;
    let wide: Vec<u16> = verbatim.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: 以 0 結尾的路徑。設不了隱藏不影響解壓。
    let _ = unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN) };
    Ok((path, record))
}

fn clear_staging(
    shared: &Shared,
    op: u64,
    folder: &super::journal::Temp,
    file: Option<&super::journal::Temp>,
    outcome: &mut Outcome,
) {
    let clear = (|| {
        if let Some(file) = file {
            file.clear()?;
        }
        // 暫存夾是我們自己建、核對過代號的：裡面剩什麼（例如 WinRAR 的殘檔）都一起清。
        folder.clear()
    })();
    match clear {
        Ok(()) => {
            let _ = shared.journal.end(op);
        }
        Err(error) => outcome
            .notes
            .push(t!(archive::leftovers(&error.to_string()))),
    }
}

/// 照使用者的選擇排出工作行程要寫的東西。回傳（項目、因為略過而不解的最上層名稱）。
fn chosen_items(task: &Extraction, choices: &[Choice]) -> (Vec<Planned>, Vec<String>) {
    let choice = |index: usize| choices.get(index).copied().unwrap_or_default();
    let keep_both: HashSet<u32> = task
        .clashes
        .iter()
        .filter(|(conflict, _)| task.exact.is_some() || choice(*conflict) == Choice::KeepBoth)
        .map(|(_, entry)| *entry)
        .collect();
    let (mut items, _) = plan::resolve(&task.items, &keep_both);
    if let Some(folder) = &task.folder {
        for item in &mut items {
            item.parts.insert(0, folder.clone());
        }
    }
    let mut skipped = HashMap::new();
    items.retain(|item| {
        let top = &item.parts[0];
        match task.existing.get(&names::fold(top)) {
            Some((conflict, _)) if task.exact.is_none() && choice(*conflict) == Choice::Skip => {
                skipped.insert(names::fold(top), top.clone());
                false
            }
            _ => true,
        }
    });
    let mut skipped: Vec<String> = skipped.into_values().collect();
    skipped.sort();
    (items, skipped)
}

/// 工作行程回報的解壓結果；行程不見了是 `None`。
fn drive_extract(
    session: &mut Session,
    live: &Live,
    answers: &async_channel::Receiver<bool>,
    total: u64,
) -> Option<ExtractReport> {
    let mut asking = false;
    loop {
        if live.cancelled().load(Ordering::Acquire) {
            session.cancel();
        }
        if asking {
            // 等使用者的時候不算「沒有回應」。
            live.beat();
            if let Ok(go) = answers.try_recv() {
                asking = false;
                session.send(&ToWorker::Answer { go });
            }
        }
        match session.next(POLL) {
            Next::Message(FromWorker::Progress { bytes, count }) => {
                live.amounts(bytes, (total < bytes).then_some(0), count as usize);
            }
            Next::Message(FromWorker::Ask(need)) => {
                asking = true;
                live.ask(need);
            }
            Next::Message(FromWorker::Extracted(report)) => return Some(report),
            Next::Message(_) | Next::Nothing => {}
            Next::Gone => return None,
        }
    }
}

fn extract(
    shared: &Shared,
    task: &Extraction,
    draft: &Draft,
    choices: &[Choice],
    live: &Rc<Live>,
    answers: &async_channel::Receiver<bool>,
) -> Outcome {
    let archive = &task.archive.path;
    let (_source, _) = match archives::open_source(archive, Some(task.stamp)) {
        Ok(opened) => opened,
        Err(failure) => return failed_outcome(archive, failure),
    };
    let (mut items, skipped) = chosen_items(task, choices);
    let mut skipped: Vec<ItemOutcome> = skipped
        .iter()
        .map(|name| ItemOutcome {
            source: inside(archive, name),
            result: ItemResult::Skipped,
        })
        .collect();
    let all_skipped = !skipped.is_empty();
    // AI 的解壓：落在不能寫的位置的項目一個一個擋掉。
    if draft.by_ai {
        let keep = KeepOut::new().allowing(&draft.ai_grant);
        items.retain(|item| {
            let blocked = keep.blocks(&task.target(&item.parts));
            if blocked {
                skipped.push(ItemOutcome {
                    source: inside(archive, &item.parts.join("/")),
                    result: ItemResult::Failed(refused(t!(win_ai::keep_out))),
                });
            }
            !blocked
        });
    }
    if items.is_empty() {
        return Outcome {
            notes: all_skipped
                .then(|| t!(archive::all_skipped).into())
                .into_iter()
                .collect(),
            items: skipped,
            cancelled: false,
            undo: None,
        };
    }
    let op = match shared.journal.begin(
        &draft.label,
        &[(archive.clone(), Some(task.into.path.clone()))],
    ) {
        Ok(op) => op,
        Err(failure) => return failed_outcome(archive, failure),
    };
    // 早早失敗也要把紀錄收尾。
    let abort = |failure: FmError| {
        let _ = shared.journal.end(op);
        failed_outcome(archive, failure)
    };
    let token = staging::token();
    if let Err(failure) = identity::expect_folder(&task.into.path, &task.into.stamp) {
        return abort(failure);
    }
    let (work, temp) = match make_staging(shared, op, &task.into, &token) {
        Ok(work) => work,
        Err(failure) => return abort(failure),
    };
    let root = work.join("ready");
    let parts = work.join("parts");
    let failed = |failure| {
        let mut outcome = failed_outcome(archive, failure);
        clear_staging(shared, op, &temp, None, &mut outcome);
        outcome
    };
    for folder in [&root, &parts] {
        let made = identity::verbatim(folder)
            .and_then(|folder| fs::create_dir(folder).map_err(|e| error::from_io(&e)));
        if let Err(failure) = made {
            return failed(failure);
        }
    }
    let tools = tools(shared);
    let total = items
        .iter()
        .filter_map(|p| p.size)
        .fold(0, u64::saturating_add);
    // 最上層名稱，依解出的順序。
    let mut tops: Vec<(String, u32)> = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        if seen.insert(names::fold(&item.parts[0])) {
            tops.push((item.parts[0].clone(), item.index));
        }
    }
    let job = ExtractJob {
        archive: archive.clone(),
        format: task.listed_format,
        password: task.password.clone(),
        staging: root.clone(),
        parts,
        token: token.clone(),
        items,
        packed: task.packed,
        allow_large: task.allow_large,
        free: check::free_space(&task.into.path).unwrap_or(u64::MAX),
        zone: zone::read(archive),
        fail_after: tools.fail_after,
    };
    let report = match Session::start(tools.worker.clone(), &ToWorker::Extract(job)) {
        Ok(mut session) => {
            announce(&tools, session.pid());
            drive_extract(&mut session, live, answers, total)
        }
        Err(failure) => {
            return failed(error::from_io(&failure));
        }
    };
    let report = report.unwrap_or_else(|| ExtractReport {
        files: count_files(&root),
        stopped: Some(Stop::Failed(archives::crashed().message)),
        ..ExtractReport::default()
    });
    let mut outcome = settle(
        shared, task, draft, choices, live, op, &root, &tops, &report,
    );
    clear_staging(shared, op, &temp, None, &mut outcome);
    outcome.items.extend(skipped);
    outcome
}

fn count_files(root: &Path) -> u64 {
    tree::scan(root, &|| false).map_or(0, |t| t.files as u64)
}

/// 把暫存資料夾裡解好的東西搬到定位。
#[allow(clippy::too_many_arguments)]
fn settle(
    shared: &Shared,
    task: &Extraction,
    draft: &Draft,
    choices: &[Choice],
    live: &Rc<Live>,
    op: u64,
    root: &Path,
    tops: &[(String, u32)],
    report: &ExtractReport,
) -> Outcome {
    let archive = &task.archive.path;
    // 搬到定位不受取消影響：解好的要留下。取消只擋還沒開始的取代。
    let replacing = Replacing {
        live,
        pause: tools(shared).replacing,
        done: Cell::new(0),
        stopped: Cell::new(0),
    };
    let keep = Rc::new(Finishing::default());
    let binned = RefCell::default();
    let mut undos = Vec::new();
    let mut items = Vec::new();
    let mut not_replaced = false;
    let network = check::is_network(&task.into.path);
    for (position, (name, _)) in tops.iter().enumerate() {
        let staged = root.join(name);
        let Ok(stamp) = identity::stamp(&staged) else {
            continue;
        };
        // 停下來時，什麼檔都沒解到的空殼不留。
        if report.stopped.is_some() && stamp.folder && count_files(&staged) == 0 {
            continue;
        }
        // 沒解完整的不可以拿去取代舊的。
        let prefix = names::fold(&format!("{name}/"));
        let whole = report.stopped.is_none()
            && !report.failed.iter().any(|(failed, _)| {
                let failed = names::fold(failed);
                failed == names::fold(name) || failed.starts_with(&prefix)
            });
        let conflict = task.existing.get(&names::fold(name));
        let replace = conflict.filter(|(index, _)| {
            choices.get(*index).copied() == Some(Choice::Replace)
                && draft.conflicts[*index].cannot_replace.is_none()
        });
        let context = Context {
            control: keep.clone(),
            journal: &shared.journal,
            op,
            index: position,
            binned: &binned,
            warned: &draft.warned,
            keep_old: false,
        };
        let source = Known {
            path: staged,
            stamp,
        };
        // 照表做：那個位置沒有東西就放，有的話要是表上寫明的。
        let exact = task.exact.as_deref();
        let place = exact.map(|exact| {
            let target = task.exactly(exact, name).unwrap_or(&task.into.path);
            let leaf = super::names::exact(target, &task.into.path)?;
            let old = match identity::exists(target)? {
                false => None,
                true => match conflict {
                    Some((_, old))
                        if whole
                            && super::names::same(old.path.as_os_str(), target.as_os_str())
                            && (exact.replaces(target) && !old.stamp.folder
                                || exact.merges(target) && old.stamp.folder && !old.stamp.link) =>
                    {
                        Some(old)
                    }
                    _ => return Err(prepare::exists_error(leaf)),
                },
            };
            Ok((leaf.to_string_lossy().into_owned(), old))
        });
        let place = match place.transpose() {
            Ok(place) => place,
            Err(failure) => {
                items.push(ItemOutcome {
                    source: inside(archive, name),
                    result: ItemResult::Failed(failure),
                });
                continue;
            }
        };
        let (name, replace) = match &place {
            Some((leaf, old)) => (leaf, old.map(|old| (0, old))),
            None => (name, replace.map(|(index, old)| (*index, old))),
        };
        let did = match replace {
            Some((_, old)) if whole && old.stamp.folder => {
                let mut merge = Merge {
                    exact,
                    archive: &task.archive,
                    network,
                    context: &context,
                    replacing: &replacing,
                    undos: &mut undos,
                    problems: &mut items,
                };
                merge.run(&source.path, old, name)
            }
            Some((_, old)) if whole => {
                replacing.run(|| replace_with(&source, &task.into, old, &context))
            }
            _ => {
                not_replaced |= replace.is_some();
                move_in(&source, &task.into, name, exact.is_some())
            }
        };
        undos.extend(did.undo);
        items.push(ItemOutcome {
            source: inside(archive, name),
            result: did.result,
        });
    }
    for (name, reason) in &report.failed {
        items.push(ItemOutcome {
            source: inside(archive, name),
            result: ItemResult::Failed(refused(reason.clone())),
        });
    }
    let mut notes = vec![t!(archive::extracted(report.files))];
    match &report.stopped {
        Some(Stop::Cancelled) | None => {}
        Some(stop) => {
            let failure = archives::explain(stop.clone());
            notes.push(t!(archive::stopped_because(&failure.message)));
            items.push(ItemOutcome {
                source: archive.clone(),
                result: ItemResult::Failed(failure),
            });
        }
    }
    if report.zone_lost {
        notes.push(t!(archive::zone_lost).to_string());
    }
    if not_replaced {
        notes.push(t!(archive::not_replaced_partial).to_string());
    }
    if replacing.stopped.get() > 0 {
        notes.push(t!(archive::cancelled_replacing(
            replacing.done.get() as u64,
            replacing.stopped.get() as u64
        )));
    }
    let cancelled =
        live.cancelled().load(Ordering::Acquire) || report.stopped == Some(Stop::Cancelled);
    let label = t!(archive::extract_done_label(
        &archive.file_name().unwrap_or_default().to_string_lossy()
    ));
    Outcome {
        items,
        cancelled,
        undo: shared.undo.add(label, undos, draft.by_ai),
        notes,
    }
}

/// 取代舊檔的關卡：每一個開始前看有沒有取消，開始了就做完。
struct Replacing<'a> {
    live: &'a Live,
    /// 測試用，見 `Tools::replacing`。
    pause: Option<Sender<Sender<()>>>,
    done: Cell<usize>,
    stopped: Cell<usize>,
}

impl Replacing<'_> {
    fn run(&self, replace: impl FnOnce() -> Did) -> Did {
        self.live.beat();
        if self.live.cancelled().load(Ordering::Acquire) {
            self.stopped.set(self.stopped.get() + 1);
            return Did::of(ItemResult::Skipped);
        }
        if let Some(pause) = &self.pause {
            let (go, wait) = channel();
            if pause.send(go).is_ok() {
                let _ = wait.recv();
            }
        }
        let did = replace();
        if matches!(did.result, ItemResult::Done { .. }) {
            self.done.set(self.done.get() + 1);
        }
        did
    }
}

/// 收尾時的控制：不會被取消、不回報。
#[derive(Default)]
struct Finishing {
    never: std::sync::atomic::AtomicBool,
}

impl Control for Finishing {
    fn cancelled(&self) -> &std::sync::atomic::AtomicBool {
        &self.never
    }

    fn progress(&self, _: u64, _: u64) {}

    fn current(&self, _: &Path) {}
}

/// 防毒軟體掃剛寫好的檔時，改名資料夾會被擋一下。
fn rename_patiently(source: &Known, to: &Path) -> Result<Option<identity::Stamp>, FmError> {
    let mut tries = 0;
    loop {
        match act::rename_no_replace(source, to) {
            Err(failure) if tries < 100 && matches!(failure.code, Some(5 | 32)) => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// 改名到 `into\name`；被占用了就另取名稱（`exact` 時不做）。復原＝丟回收筒。
fn move_in(source: &Known, into: &Known, name: &str, exact: bool) -> Did {
    let folder = source.stamp.folder;
    let target = identity::expect_folder(&into.path, &into.stamp).and_then(|()| {
        if !identity::exists(&into.path.join(name))? {
            return Ok(into.path.join(name));
        }
        if exact {
            return Err(prepare::exists_error(OsStr::new(name)));
        }
        let free = act::free_name(&into.path, |n| names::numbered(name, folder, n).into(), 2)?;
        Ok(into.path.join(free))
    });
    let renamed =
        target.and_then(|target| rename_patiently(source, &target).map(|stamp| (target, stamp)));
    let (target, stamp) = match renamed {
        Ok(done) => done,
        Err(failure) => return Did::failed(failure),
    };
    let undo = stamp.map(|stamp| copied(target.clone(), stamp));
    Did {
        result: ItemResult::Done { now: Some(target) },
        undo,
    }
}

fn copied(path: PathBuf, stamp: identity::Stamp) -> Undo {
    let manifest = if stamp.folder {
        tree::scan(&path, &|| false).ok().map(|t| t.manifest)
    } else {
        None
    };
    Undo::Copied {
        now: Known { path, stamp },
        manifest,
    }
}

/// 舊資料夾留著，把解好的併進去。
struct Merge<'a, 'b> {
    /// 只能動這裡寫的。
    exact: Option<&'a Exact>,
    archive: &'a Known,
    network: bool,
    context: &'a Context<'b>,
    replacing: &'a Replacing<'a>,
    undos: &'a mut Vec<Undo>,
    /// 沒做好的項目。
    problems: &'a mut Vec<ItemOutcome>,
}

impl Merge<'_, '_> {
    fn run(&mut self, staged: &Path, target: &Known, shown: &str) -> Did {
        match self.folder(staged, target, shown) {
            Ok(()) => Did {
                result: ItemResult::Done {
                    now: Some(target.path.clone()),
                },
                undo: None,
            },
            Err(failure) => Did::failed(failure),
        }
    }

    fn folder(&mut self, staged: &Path, target: &Known, shown: &str) -> Result<(), FmError> {
        identity::expect_folder(&target.path, &target.stamp)?;
        // 目的地裡的名稱照它原本的大小寫。
        let existing: HashMap<String, OsString> = list_names(&target.path)?
            .into_iter()
            .map(|name| (names::fold(&name.to_string_lossy()), name))
            .collect();
        let mut children = list_names(staged)?;
        children.sort();
        for child in children {
            self.replacing.live.beat();
            let name = child.to_string_lossy().into_owned();
            let shown = format!("{shown}/{name}");
            if let Err(failure) = self.one(staged, target, &existing, &name, &shown) {
                self.problem(&shown, ItemResult::Failed(failure));
            }
        }
        Ok(())
    }

    fn one(
        &mut self,
        staged: &Path,
        target: &Known,
        existing: &HashMap<String, OsString>,
        name: &str,
        shown: &str,
    ) -> Result<(), FmError> {
        let path = staged.join(name);
        let source = Known {
            stamp: identity::stamp(&path)?,
            path,
        };
        let old = target.path.join(
            existing
                .get(&names::fold(name))
                .map_or(OsStr::new(name), |n| n),
        );
        if !identity::exists(&old)? {
            let did = move_in(&source, target, name, self.exact.is_some());
            self.take(did, shown);
            return Ok(());
        }
        let old = Known {
            stamp: identity::stamp(&old)?,
            path: old,
        };
        let why = if source.stamp.folder != old.stamp.folder {
            Some(t!(archive::one_file_one_folder).to_string())
        } else if old.stamp.folder && old.stamp.link {
            Some(t!(archive::target_link).to_string())
        } else if old.stamp.folder {
            return self.folder(&source.path, &old, shown);
        } else if self.exact.is_some_and(|exact| !exact.replaces(&old.path)) {
            return Err(prepare::exists_error(OsStr::new(name)));
        } else {
            prepare::cannot_replace(self.archive, &old, self.network, &|| false)
        };
        if let Some(why) = why.as_ref().filter(|_| self.exact.is_some()) {
            return Err(refused(why.clone()));
        }
        match why {
            None => {
                let did = self
                    .replacing
                    .run(|| replace_with(&source, target, &old, self.context));
                self.take(did, shown);
            }
            // 不能取代：兩個都留。
            Some(why) => {
                let mut did = move_in(&source, target, name, false);
                if let ItemResult::Done { now: Some(now) } = &did.result {
                    let other = now.file_name().unwrap_or_default().to_string_lossy();
                    did.result = ItemResult::Failed(refused(t!(archive::not_replaced_saved_as(
                        &why, &other
                    ))));
                }
                self.take(did, shown);
            }
        }
        Ok(())
    }

    fn take(&mut self, did: Did, shown: &str) {
        self.undos.extend(did.undo);
        if !matches!(did.result, ItemResult::Done { .. }) {
            self.problem(shown, did.result);
        }
    }

    fn problem(&mut self, shown: &str, result: ItemResult) {
        self.problems.push(ItemOutcome {
            source: inside(&self.archive.path, shown),
            result,
        });
    }
}

fn list_names(folder: &Path) -> Result<Vec<OsString>, FmError> {
    fs::read_dir(identity::verbatim(folder)?)
        .and_then(|listing| listing.map(|item| item.map(|i| i.file_name())).collect())
        .map_err(|e| error::from_io(&e))
}

/// 舊的先進回收筒，確認進去了才放新的。
fn replace_with(source: &Known, into: &Known, old: &Known, context: &Context) -> Did {
    if let Err(failure) = identity::expect(&old.path, &old.stamp)
        .and_then(|()| context.note(&t!(archive::replace_note(&old.path.display().to_string()))))
    {
        return Did::failed(failure);
    }
    let bin = match act::recycle(old, context) {
        Ok(bin) => bin,
        Err(result) => return Did::of(act::not_replaced(result)),
    };
    place_after_recycle(source, into, old, bin)
}

/// 新的放到舊的原本的名稱上。這一步不自動改名：那會變成「新的改名、舊的留在回收筒」。
fn place_after_recycle(source: &Known, into: &Known, old: &Known, bin: Known) -> Did {
    let name = old.path.file_name().unwrap_or_default().to_string_lossy();
    let target = into.path.join(&*name);
    let renamed = identity::expect_folder(&into.path, &into.stamp)
        .and_then(|()| rename_patiently(source, &target));
    let did = match renamed {
        Ok(stamp) => Did {
            undo: stamp.map(|stamp| copied(target.clone(), stamp)),
            result: ItemResult::Done { now: Some(target) },
        },
        // 回收之後同名的又冒出來了（別人建的，不動它）：舊的換個名稱放回來，新的也留下。
        Err(failure) if failure.kind == ErrorKind::Exists => {
            let aside = act::free_name(&into.path, |n| names::numbered(&name, false, n).into(), 2)
                .and_then(|aside| rename_patiently(&bin, &into.path.join(&aside)).map(|_| aside));
            match aside {
                Ok(aside) => {
                    let placed = move_in(source, into, &name, false);
                    let new = match &placed.result {
                        ItemResult::Done { now: Some(now) } => t!(archive::new_saved_as(
                            &now.file_name().unwrap_or_default().to_string_lossy()
                        )),
                        _ => t!(archive::new_not_placed).to_string(),
                    };
                    return Did {
                        result: ItemResult::Failed(refused(t!(archive::appeared_while_replacing(
                            &aside.to_string_lossy(),
                            &new
                        )))),
                        undo: placed.undo,
                    };
                }
                Err(_) => Did::failed(failure),
            }
        }
        Err(failure) => Did::failed(failure),
    };
    act::finish_replace(old, bin, into.clone(), did)
}

// ---- 壓縮 ----

/// 壓的途中改過的來源：每一個都列出來，不算完全成功。
fn changed_items(changed: &[OsString]) -> Vec<ItemOutcome> {
    changed
        .iter()
        .map(|path| ItemOutcome {
            source: PathBuf::from(path),
            result: ItemResult::Failed(refused(t!(archive::changed_while_packing))),
        })
        .collect()
}

/// 壓縮檔寫出來了就一定列出它，就算沒有一個來源是完整壓進去的。
fn list_output(items: &mut Vec<ItemOutcome>, target: &Path) {
    let listed = |item: &ItemOutcome| matches!(item.result, ItemResult::Done { now: Some(_) });
    if !items.iter().any(listed) {
        items.push(ItemOutcome {
            source: target.to_path_buf(),
            result: ItemResult::Done {
                now: Some(target.to_path_buf()),
            },
        });
    }
}

/// 「名稱 (2).zip」；`.tar.gz` 整個當副檔名。
fn numbered_pack(name: &str, n: u32) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.ends_with(".tar.gz") {
        true => {
            let (stem, extension) = name.split_at(name.len() - ".tar.gz".len());
            format!("{stem} ({n}){extension}")
        }
        false => names::numbered(name, false, n),
    }
}

fn drive_pack(session: &mut Session, live: &Live, format: PackFormat) -> Option<PackReport> {
    loop {
        if live.cancelled().load(Ordering::Acquire) {
            // 7z 的壓縮套件中途不看取消：直接結束工作行程，暫存檔由這邊刪。
            if format == PackFormat::SevenZ {
                session.stop_now();
                return Some(PackReport {
                    stopped: Some(Stop::Cancelled),
                    ..PackReport::default()
                });
            }
            session.cancel();
        }
        match session.next(POLL) {
            Next::Message(FromWorker::Progress { bytes, count }) => {
                live.amounts(bytes, Some(count), 0);
            }
            Next::Message(FromWorker::Packed(report)) => return Some(report),
            Next::Message(_) | Next::Nothing => {}
            Next::Gone => return None,
        }
    }
}

/// `--replace`：同名的舊檔進回收筒、新的用原本的名稱。不能取代（回傳原因）就另外編號。
fn replace_output(
    shared: &Shared,
    temp: &Path,
    task: &Packing,
    draft: &Draft,
    live: &Rc<Live>,
    op: u64,
) -> Result<Option<Did>, FmError> {
    let output = task.into.path.join(&task.name);
    identity::expect_folder(&task.into.path, &task.into.stamp)?;
    if !identity::exists(&output)? {
        return Ok(None);
    }
    let old = Known {
        stamp: identity::stamp(&output)?,
        path: output,
    };
    if old.stamp.folder || old.stamp.link {
        return Err(refused(t!(archive::same_name_folder)));
    }
    for source in &task.sources {
        if let Some(why) = prepare::cannot_replace(source, &old, false, &|| false) {
            return Err(refused(why));
        }
    }
    let binned = Default::default();
    let context = Context {
        control: live.clone(),
        journal: &shared.journal,
        op,
        index: 0,
        binned: &binned,
        warned: &draft.warned,
        keep_old: false,
    };
    let source = Known {
        stamp: identity::stamp(temp)?,
        path: temp.to_path_buf(),
    };
    Ok(Some(replace_with(&source, &task.into, &old, &context)))
}

/// 把驗過的暫存檔改成正式名（不取代）；被占用了就另取名稱（`exact` 時不做）。
fn name_output(
    temp: &Path,
    into: &Known,
    name: &OsStr,
    exact: bool,
) -> Result<(PathBuf, Option<Undo>), FmError> {
    identity::expect_folder(&into.path, &into.stamp)?;
    let source = Known {
        stamp: identity::stamp(temp)?,
        path: temp.to_path_buf(),
    };
    let name = name.to_string_lossy();
    for n in 1..10_000 {
        if exact && n > 1 {
            return Err(prepare::exists_error(OsStr::new(&*name)));
        }
        let candidate = if n == 1 {
            name.to_string()
        } else {
            numbered_pack(&name, n)
        };
        let target = into.path.join(candidate);
        if identity::exists(&target)? {
            continue;
        }
        match rename_patiently(&source, &target) {
            Ok(stamp) => {
                let undo = stamp.map(|stamp| copied(target.clone(), stamp));
                return Ok((target, undo));
            }
            Err(failure) if failure.kind == ErrorKind::Exists => {}
            Err(failure) => return Err(failure),
        }
    }
    Err(refused(t!(archive::no_free_name)))
}

fn pack(shared: &Shared, task: &Packing, draft: &Draft, live: &Rc<Live>) -> Outcome {
    let output = task.into.path.join(&task.name);
    if draft.by_ai && KeepOut::new().allowing(&draft.ai_grant).blocks(&output) {
        return failed_outcome(&output, refused(t!(win_ai::keep_out)));
    }
    let planned: Vec<_> = task
        .sources
        .iter()
        .map(|s| (s.path.clone(), Some(output.clone())))
        .collect();
    let op = match shared.journal.begin(&draft.label, &planned) {
        Ok(op) => op,
        Err(failure) => return failed_outcome(&output, failure),
    };
    let abort = |path: &Path, failure: FmError| {
        let _ = shared.journal.end(op);
        failed_outcome(path, failure)
    };
    for source in &task.sources {
        if let Err(failure) = identity::expect(&source.path, &source.stamp) {
            return abort(&source.path, failure);
        }
    }
    let (work, staging) = match make_staging(shared, op, &task.into, &staging::token()) {
        Ok(work) => work,
        Err(failure) => return abort(&output, failure),
    };
    let failed = |failure, file| {
        let mut outcome = failed_outcome(&output, failure);
        clear_staging(shared, op, &staging, file, &mut outcome);
        outcome
    };
    let temp = work.join(format!("{}output.tmp", compress::TEMP_PREFIX));
    let mut output_record = if task.spec.format != PackFormat::Rar {
        let made = identity::verbatim(&temp)
            .and_then(|temp| fs::File::create_new(temp).map_err(|e| error::from_io(&e)));
        if let Err(failure) = made {
            return failed(failure, None);
        }
        match shared.journal.temp(op, &temp) {
            Ok(record) => Some(record),
            Err(error) => return failed(error, None),
        }
    } else {
        None
    };
    let tools = tools(shared);
    let job = CompressJob {
        sources: task
            .sources
            .iter()
            .map(|s| s.path.clone().into_os_string())
            .collect(),
        temp: temp.clone(),
        format: task.spec.format,
        level: task.spec.level,
        password: task.spec.password.clone(),
        rar: task.rar.clone().map(PathBuf::into_os_string),
        fail_after: tools.fail_after,
    };
    let report = match Session::start(tools.worker.clone(), &ToWorker::Compress(job)) {
        Ok(mut session) => {
            announce(&tools, session.pid());
            drive_pack(&mut session, live, task.spec.format)
        }
        Err(failure) => return failed(error::from_io(&failure), output_record.as_ref()),
    };
    let mut report = report.unwrap_or_else(|| PackReport {
        stopped: Some(Stop::Failed(archives::crashed().message)),
        ..PackReport::default()
    });
    let mut named = None;
    if task.spec.format == PackFormat::Rar && identity::exists(&temp).unwrap_or(false) {
        match shared.journal.temp(op, &temp) {
            Ok(record) => output_record = Some(record),
            Err(error) => report.stopped = Some(Stop::Failed(error.message)),
        }
    }
    let mut kept = None;
    if report.stopped.is_none() && task.spec.replace {
        match replace_output(shared, &temp, task, draft, live, op) {
            Ok(Some(Did {
                result: ItemResult::Done { now: Some(now) },
                undo,
            })) => named = Some((now, undo)),
            Ok(Some(did)) => {
                kept = Some(match did.result {
                    ItemResult::Failed(failure) => failure.message,
                    ItemResult::Uncertain(text) => text,
                    _ => t!(archive::old_not_recycled).to_string(),
                });
            }
            Ok(None) => {}
            Err(failure) => kept = Some(failure.message),
        }
    }
    // 取代到一半舊檔已經進回收筒、新檔沒放成的情況，新檔照樣要留下來
    // （它已經被放成別的名字的話，暫存檔就不在了）。
    if report.stopped.is_none()
        && named.is_none()
        && (kept.is_none() || identity::exists(&temp).unwrap_or(false))
    {
        match name_output(&temp, &task.into, &task.name, task.exact.is_some()) {
            Ok(done) => named = Some(done),
            Err(failure) => report.stopped = Some(Stop::Failed(failure.message)),
        }
    }
    let mut outcome = packed(shared, task, draft, live, &output, &report, named);
    if let Some(why) = kept {
        // 要取代卻沒有取代：不算完全成功。
        outcome.items.push(ItemOutcome {
            source: output.clone(),
            result: ItemResult::Failed(refused(t!(archive::old_not_replaced(&why)))),
        });
        outcome.notes.push(t!(archive::old_not_replaced(&why)));
    }
    for (index, item) in outcome.items.iter().take(task.sources.len()).enumerate() {
        let text = match &item.result {
            ItemResult::Done { .. } => t!(archive::item_done),
            _ => t!(archive::item_not_done),
        };
        let _ = shared.journal.item(op, index, text);
    }
    clear_staging(shared, op, &staging, output_record.as_ref(), &mut outcome);
    outcome
}

fn packed(
    shared: &Shared,
    task: &Packing,
    draft: &Draft,
    live: &Live,
    output: &Path,
    report: &PackReport,
    named: Option<(PathBuf, Option<Undo>)>,
) -> Outcome {
    let cancelled =
        report.stopped == Some(Stop::Cancelled) || live.cancelled().load(Ordering::Acquire);
    let mut notes = Vec::new();
    let mut items = Vec::new();
    let skipped: HashMap<&OsStr, &str> = report
        .skipped
        .iter()
        .map(|(path, why)| (path.as_os_str(), why.as_str()))
        .collect();
    let mut undo = None;
    match named {
        Some((target, back)) => {
            for source in &task.sources {
                let path = source.path.as_os_str();
                if !skipped.contains_key(path) && !report.changed.iter().any(|c| c == path) {
                    items.push(ItemOutcome {
                        source: source.path.clone(),
                        result: ItemResult::Done {
                            now: Some(target.clone()),
                        },
                    });
                }
            }
            items.extend(changed_items(&report.changed));
            list_output(&mut items, &target);
            undo = back;
            notes.push(t!(archive::packed(
                &target.file_name().unwrap_or_default().to_string_lossy(),
                report.files
            )));
        }
        None => match &report.stopped {
            Some(Stop::Cancelled) | None => {
                items.extend(task.sources.iter().map(|s| ItemOutcome {
                    source: s.path.clone(),
                    result: ItemResult::Skipped,
                }));
            }
            Some(stop) => items.push(ItemOutcome {
                source: output.to_path_buf(),
                result: ItemResult::Failed(archives::explain(stop.clone())),
            }),
        },
    }
    for (path, why) in &report.skipped {
        items.push(ItemOutcome {
            source: PathBuf::from(path),
            result: ItemResult::Failed(refused(t!(archive::not_packed(&why.to_string())))),
        });
    }
    if !report.skipped.is_empty() {
        notes.push(t!(archive::skipped_count(report.skipped.len())));
    }
    if !report.changed.is_empty() {
        let first = Path::new(&report.changed[0]).display().to_string();
        notes.push(t!(archive::changed_count(report.changed.len(), &first)));
    }
    let label = t!(archive::compress_done_label(&task.name.to_string_lossy()));
    Outcome {
        items,
        cancelled,
        undo: shared
            .undo
            .add(label, undo.into_iter().collect(), draft.by_ai),
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(path: PathBuf) -> Known {
        Known {
            stamp: identity::stamp(&path).unwrap(),
            path,
        }
    }

    /// 舊檔丟進回收筒之後、新檔放上去之前，同名檔又冒出來：舊檔不可以留在回收筒。
    #[test]
    fn a_name_taken_during_a_replace_loses_nothing() {
        let dir = std::env::temp_dir().join(format!("fm-replace-{}", staging::token()));
        let (into, staged) = (dir.join("into"), dir.join("staged"));
        for folder in [&into, &staged] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(into.join("a.txt"), "old").unwrap();
        let old = known(into.join("a.txt"));
        // 假裝舊檔已經進了回收筒。
        fs::rename(into.join("a.txt"), dir.join("binned")).unwrap();
        fs::write(into.join("a.txt"), "someone else").unwrap();
        fs::write(staged.join("a.txt"), "new").unwrap();
        let did = place_after_recycle(
            &known(staged.join("a.txt")),
            &known(into.clone()),
            &old,
            known(dir.join("binned")),
        );
        assert!(
            matches!(did.result, ItemResult::Failed(_)),
            "{:?}",
            did.result
        );
        let read = |name: &str| fs::read_to_string(into.join(name)).unwrap();
        assert_eq!(read("a.txt"), "someone else");
        assert_eq!(read("a (2).txt"), "old");
        assert_eq!(read("a (3).txt"), "new");
        assert!(!dir.join("binned").exists());
        for name in ["a.txt", "a (2).txt", "a (3).txt"] {
            fs::remove_file(into.join(name)).unwrap();
        }
        for folder in [&into, &staged, &dir] {
            fs::remove_dir(folder).unwrap();
        }
    }

    /// 按了取消的壓縮：檢查結果還留在引擎裡，裡面不可以有密碼。
    #[test]
    fn a_checked_compression_keeps_no_password() {
        let dir = std::env::temp_dir().join(format!("fm-keep-{}", staging::token()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.txt"), "x").unwrap();
        let ops = crate::WindowsFileOps::new(dir.join(".config"));
        let request = fm_core::ops::Request::Compress(Compress {
            items: vec![fm_core::ops::Target {
                path: dir.join("a.txt"),
                id: None,
            }],
            into: dir.clone(),
            name: "a.zip".into(),
            format: PackFormat::Zip,
            level: fm_core::archive::Level::Fast,
            password: Some(fm_core::archive::Secret::new("hush")),
            replace: false,
        });
        let plan = fm_core::ops::FileOps::prepare(&ops, request)
            .recv_blocking()
            .unwrap()
            .unwrap();
        let plans = ops.shared.plans.lock().unwrap();
        let Some(Task::Compress(kept)) = plans[&plan.id].archive.as_deref() else {
            panic!("沒有壓縮工作");
        };
        assert!(kept.spec.password.is_none());
        drop(plans);
        fs::remove_file(dir.join("a.txt")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_written_archive_is_listed_even_if_its_only_source_changed() {
        let mut items = changed_items(&[OsString::from(r"C:\a")]);
        list_output(&mut items, Path::new(r"C:\out.zip"));
        assert_eq!(items.len(), 2);
        assert!(
            matches!(&items[1].result, ItemResult::Done { now: Some(now) } if now == Path::new(r"C:\out.zip"))
        );
        list_output(&mut items, Path::new(r"C:\out.zip"));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn every_changed_source_is_listed_as_not_fully_done() {
        let changed = [OsString::from(r"C:\a"), OsString::from(r"C:\b")];
        let items = changed_items(&changed);
        assert_eq!(items.len(), 2);
        for (item, path) in items.iter().zip(&changed) {
            assert_eq!(item.source.as_os_str(), path);
            assert!(matches!(item.result, ItemResult::Failed(_)));
        }
    }
}
