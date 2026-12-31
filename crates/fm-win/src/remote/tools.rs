//! 第二批工具：看壓縮檔、雜湊、比對、解壓、壓縮、掛載、退出、查工作。
//!
//! 路徑全部在這裡過白名單。只讀的三件在這裡的背景執行緒做；會改東西的交給畫面，
//! 走檔案總管自己的引擎與工作列。二十秒內做完就直接回結果，不然回工作編號。

#![allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則

use fm_core::t;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_channel::TryRecvError;
use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus, StartupPlace};
use fm_core::archive::{ArchiveFormat, Listing, NameEncoding, Need, PackFormat, Secret};
use fm_core::remote::{
    AiWork, Answer, AppCall, ArchiveItem, ArchivePage, Compared, Hashed, Refusal, UndoEntry,
    UndoItem, Undos,
};
use fm_core::shell::HashEvent;

use super::answer::{Request, destination, no_app, not_allowed, refuse, writable};
use super::guard::{self, Allowed};
use super::server::Shared;

/// 清單一頁最多幾項、名稱合計最多幾個字。
pub(super) const PAGE_ITEMS: usize = 200;
/// `undo_list` 每一件最多列幾個位置。
const UNDO_PATHS: usize = 10;
pub(super) const PAGE_CHARS: usize = 20_000;
/// 超過這麼大的檔案不做文字差異。
const DIFF_FILE: u64 = 2 << 20;
/// 文字差異最多回幾個字、最多算多久。
const DIFF_CHARS: usize = 20_000;
const DIFF_TIME: Duration = Duration::from_secs(5);
pub(super) const POLL: Duration = Duration::from_millis(10);
/// 叫工作停下來之後，回覆前最多等它這麼久。
const CANCEL_WAIT: Duration = Duration::from_secs(5);

/// 最後一次看過的清單：翻頁不用重讀，有密碼的也不用再問一次。只留一份。
pub(super) struct Listed {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    listing: Arc<Listing>,
}

pub(super) fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(super) fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| shown(path), |n| n.to_string_lossy().into_owned())
}

pub(super) fn failed(message: impl Into<String>) -> Answer {
    refuse(Refusal::Failed, message)
}

/// 開著檔案直到做完，確認它還是核對過的那一個。
pub(super) fn pinned(path: &Path) -> Result<File, Answer> {
    match guard::pin(path) {
        Ok(Some(file)) => Ok(file),
        Ok(None) => Err(not_allowed()),
        Err(failure) => Err(failed(crate::error::from_io(&failure).message)),
    }
}

/// 壓縮檔的格式看輸出檔名。
pub(super) fn pack_format(name: &str) -> Option<PackFormat> {
    let name = name.to_lowercase();
    [
        (".zip", PackFormat::Zip),
        (".7z", PackFormat::SevenZ),
        (".tar.gz", PackFormat::TarGz),
        (".tgz", PackFormat::TarGz),
        (".rar", PackFormat::Rar),
    ]
    .into_iter()
    .find(|(end, _)| name.len() > end.len() && name.ends_with(end))
    .map(|(_, format)| format)
}

impl Request<'_> {
    pub(super) fn file(&self, allowed: &Allowed, text: &str) -> Result<PathBuf, Answer> {
        let real = allowed.check(text).ok_or_else(not_allowed)?;
        if real.folder {
            return Err(refuse(Refusal::BadRequest, t!(win_ai::need_file)));
        }
        Ok(real.path)
    }

    pub(super) fn create(
        &self,
        tool: &'static str,
        title: String,
        paths: Vec<PathBuf>,
    ) -> Result<Arc<AiJob>, Answer> {
        // 中途設定改了就不開新工作。
        if !self.shared.current(self.generation) {
            return Err(not_allowed());
        }
        let job = self
            .shared
            .jobs
            .create(tool, title, paths)
            .ok_or_else(|| refuse(Refusal::Busy, t!(win_ai::too_many_jobs)))?;
        // 設定先換版、再掃工作清單：掃的時候還沒在清單裡的，這裡看得到換版。
        if !self.shared.current(self.generation) {
            job.cancel();
            job.finish_cancelled(None);
            return Err(not_allowed());
        }
        if let Some(task) = self.task {
            let _ = job.task.set(task.to_owned());
        }
        self.created.set(Some(job.id));
        Ok(job)
    }

    /// 開一件要寫進「啟動」資料夾時得先問使用者的工作。
    pub(super) fn create_asking(
        &self,
        tool: &'static str,
        title: String,
        paths: Vec<PathBuf>,
        places: Vec<StartupPlace>,
    ) -> Result<Arc<AiJob>, Answer> {
        let job = self.create(tool, title, paths)?;
        job.ask_startup(places);
        Ok(job)
    }

    /// 等結果。做完回結果；在問使用者、超過時間或被取消，回工作的狀況。
    pub(super) fn outcome(&self, job: &AiJob) -> Answer {
        loop {
            if let Some(result) = job.result() {
                return result;
            }
            let status = job.status();
            if status.finished()
                || status == JobStatus::WaitingUser
                || Instant::now() >= self.deadline
                || self.shared.stopping()
            {
                // 剛好在這之間做完：還是給結果。
                return job.result().unwrap_or_else(|| Answer::Job(job.info()));
            }
            thread::sleep(POLL);
        }
    }

    /// 在背景做一件只讀的事，畫面的工作列看得到、可以取消。
    pub(super) fn watch(
        &self,
        job: Arc<AiJob>,
        work: impl FnOnce(&AiJob) -> Option<Answer> + Send + 'static,
    ) -> Answer {
        if self
            .shared
            .calls
            .try_send(AppCall::Watch(job.clone()))
            .is_err()
        {
            job.finish(failed(no_app()));
            return failed(no_app());
        }
        let ticket = AiTicket(job.clone());
        let spawned = thread::Builder::new()
            .name("fm-ai-job".into())
            .spawn(move || match work(&ticket) {
                Some(answer) if !ticket.cancelled() => ticket.finish(answer),
                _ => ticket.finish_cancelled(None),
            });
        if spawned.is_err() {
            job.finish(failed(t!(win_ai::no_thread)));
        }
        self.outcome(&job)
    }

    /// 交給畫面做。
    pub(super) fn run(&self, job: Arc<AiJob>, work: AiWork) -> Answer {
        let call = AppCall::Run(AiTicket(job.clone()), work);
        if let Err(back) = self.shared.calls.try_send(call) {
            if let AppCall::Run(ticket, _) = back.into_inner() {
                ticket.finish(failed(no_app()));
            }
            return failed(no_app());
        }
        self.outcome(&job)
    }

    pub(super) fn archive_list(&self, allowed: &Allowed, archive: &str, offset: u64) -> Answer {
        let path = match self.file(allowed, archive) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let stamp = fs::metadata(&path)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        let cached = {
            let cache = self
                .shared
                .listed
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            cache
                .as_ref()
                .filter(|c| c.path == path && stamp == Some((c.size, c.modified)))
                .map(|c| c.listing.clone())
        };
        if let Some(listing) = cached {
            return page(&path, &listing, offset);
        }
        let title = t!(win_ai::title_archive_list(&name(&path)));
        let job = match self.create("archive_list", title, vec![path.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let shared = self.shared.clone();
        self.watch(job, move |job| {
            let _pin = match pinned(&path) {
                Ok(pin) => pin,
                Err(answer) => return Some(answer),
            };
            let listing = Arc::new(match list(&shared, job, &path)? {
                Ok(listing) => listing,
                Err(answer) => return Some(answer),
            });
            if let Some((size, modified)) = stamp {
                *shared.listed.lock().unwrap_or_else(PoisonError::into_inner) = Some(Listed {
                    path: path.clone(),
                    size,
                    modified,
                    listing: listing.clone(),
                });
            }
            Some(page(&path, &listing, offset))
        })
    }

    pub(super) fn hash(&self, allowed: &Allowed, path: &str) -> Answer {
        let path = match self.file(allowed, path) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_hash(&name(&path)));
        let job = match self.create("hash", title, vec![path.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        self.watch(job, move |job| {
            let _pin = match pinned(&path) {
                Ok(pin) => pin,
                Err(answer) => return Some(answer),
            };
            let events = crate::hash::start(path.clone());
            let size = fs::metadata(&path).map_or(0, |m| m.len());
            loop {
                if job.cancelled() {
                    return None;
                }
                match events.try_recv() {
                    Ok(HashEvent::Progress { done, total }) => job.progress(JobProgress {
                        items_done: 0,
                        items_total: 1,
                        bytes_done: done,
                        bytes_total: total,
                    }),
                    Ok(HashEvent::Done(sha256)) => {
                        return Some(Answer::Hash(Hashed {
                            path: shown(&path),
                            sha256,
                            size,
                        }));
                    }
                    Ok(HashEvent::Failed(failure)) => return Some(failed(failure.message)),
                    Err(TryRecvError::Empty) => thread::sleep(POLL),
                    Err(TryRecvError::Closed) => return Some(failed(t!(win_ai::hash_interrupted))),
                }
            }
        })
    }

    pub(super) fn compare(
        &self,
        allowed: &Allowed,
        first: &str,
        second: &str,
        by_content: bool,
        offset: u64,
    ) -> Answer {
        let (Some(first), Some(second)) = (allowed.check(first), allowed.check(second)) else {
            return not_allowed();
        };
        if first.folder != second.folder {
            return refuse(Refusal::BadRequest, t!(win_ai::same_kind));
        }
        if first.folder {
            return self.compare_folders(first.path, second.path, by_content, offset);
        }
        let (first, second) = (first.path, second.path);
        let title = t!(win_ai::title_compare(&name(&first), &name(&second)));
        let job = match self.create("compare", title, vec![first.clone(), second.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        self.watch(job, move |job| {
            // 比對與看內容都讀這兩個開好的檔。
            let (a, b) = match (pinned(&first), pinned(&second)) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(answer), _) | (_, Err(answer)) => return Some(answer),
            };
            match compare(job, [&first, &second], [a, b]) {
                Ok(done) => done.map(Answer::Compare),
                Err(failure) => Some(failed(crate::error::from_io(&failure).message)),
            }
        })
    }

    pub(super) fn extract(
        &self,
        allowed: &Allowed,
        archive: &str,
        into: Option<&str>,
        replace: bool,
    ) -> Answer {
        let archive = match self.file(allowed, archive) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let into = match into {
            Some(into) => destination(allowed, into),
            None => archive
                .parent()
                .and_then(|p| p.to_str())
                .and_then(|p| destination(allowed, p)),
        };
        let Some(into) = into else {
            return not_allowed();
        };
        // 壓縮檔裡每個項目的落點，解壓時再一個一個查。
        let places = match writable([(into.clone(), None)]) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_extract(&name(&archive)));
        let mut paths = vec![archive.clone(), into.clone()];
        paths.retain(|path| allowed.covers(path));
        match self.create_asking("extract", title, paths, places) {
            Ok(job) => self.run(
                job,
                AiWork::Extract {
                    archive,
                    into,
                    replace,
                },
            ),
            Err(refused) => refused,
        }
    }

    pub(super) fn compress(
        &self,
        allowed: &Allowed,
        output: &str,
        sources: &[String],
        replace: bool,
    ) -> Answer {
        // 輸出檔不一定存在：所在資料夾要在範圍內，名稱照同一套文字規則。
        let target = guard::acceptable(output).and_then(|path| {
            let folder = destination(allowed, path.parent()?.to_str()?)?;
            Some((folder, OsString::from(path.file_name()?)))
        });
        let Some((into, file)) = target else {
            return not_allowed();
        };
        let Some(format) = pack_format(&file.to_string_lossy()) else {
            return refuse(Refusal::BadRequest, t!(win_ai::bad_output_name));
        };
        let output = file.to_string_lossy().into_owned();
        let places = match writable([(into.clone(), Some(output))]) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        if sources.is_empty() {
            return refuse(Refusal::BadRequest, t!(win_ai::nothing_to_compress));
        }
        let mut real = Vec::new();
        for source in sources {
            let Some(found) = allowed.check(source) else {
                return not_allowed();
            };
            real.push(found.path);
        }
        let title = t!(win_ai::title_compress(&file.to_string_lossy()));
        let mut paths = real.clone();
        paths.push(into.clone());
        paths.retain(|path| allowed.covers(path));
        match self.create_asking("compress", title, paths, places) {
            Ok(job) => self.run(
                job,
                AiWork::Compress {
                    sources: real,
                    into,
                    name: file,
                    format,
                    replace,
                },
            ),
            Err(refused) => refused,
        }
    }

    pub(super) fn disc(&self, allowed: &Allowed, iso: &str, eject: bool) -> Answer {
        // AI 自己掛的：資料夾移掉之後不能再讀，但一直退得掉。
        let own = guard::acceptable(iso)
            .filter(|_| eject)
            .and_then(|path| self.shared.jobs.mounted_by_ai(&path));
        let (iso, paths) = match own {
            Some(path) => (path, Vec::new()),
            None => match self.file(allowed, iso) {
                Ok(path) => (path.clone(), vec![path]),
                Err(refused) => return refused,
            },
        };
        let tool = if eject { "unmount" } else { "mount" };
        let title = t!(win_ai::title_disc(eject, &name(&iso)));
        let job = match self.create(tool, title, paths) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let work = if eject {
            AiWork::Unmount { iso }
        } else {
            AiWork::Mount { iso }
        };
        self.run(job, work)
    }

    /// 畫面記著的、AI 做的可復原動作；只留位置全部還在允許範圍的。
    fn undoable(&self, allowed: &Allowed) -> Result<Vec<UndoEntry>, Answer> {
        let (reply, entries) = async_channel::bounded(1);
        if self
            .shared
            .calls
            .try_send(AppCall::UndoList(reply))
            .is_err()
        {
            return Err(failed(no_app()));
        }
        let Some(mut entries) = self.receive(&entries) else {
            return Err(failed(no_app()));
        };
        entries.retain(|entry| {
            !entry.paths.is_empty()
                && entry
                    .paths
                    .iter()
                    .all(|path| allowed.covers(path.parent().unwrap_or(path)))
        });
        Ok(entries)
    }

    pub(super) fn undo_list(&self, allowed: &Allowed) -> Answer {
        let entries = match self.undoable(allowed) {
            Ok(entries) => entries,
            Err(refused) => return refused,
        };
        Answer::Undos(Undos {
            items: entries
                .into_iter()
                .map(|entry| UndoItem {
                    paths: entry
                        .paths
                        .iter()
                        .take(UNDO_PATHS)
                        .map(|p| shown(p))
                        .collect(),
                    paths_total: entry.paths.len() as u64,
                    ..entry.item
                })
                .collect(),
            note: t!(win_ai::undo_note).to_owned(),
        })
    }

    pub(super) fn undo(&self, allowed: &Allowed, id: u64) -> Answer {
        let entries = match self.undoable(allowed) {
            Ok(entries) => entries,
            Err(refused) => return refused,
        };
        let Some(entry) = entries.into_iter().find(|e| e.item.id == id) else {
            return refuse(Refusal::BadRequest, t!(win_ai::no_such_undo));
        };
        let mut folders: Vec<PathBuf> = entry
            .paths
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        folders.sort();
        folders.dedup();
        let title = t!(win_ai::title_undo(&entry.item.what, &name(&entry.paths[0])));
        match self.create("undo", title, folders) {
            Ok(job) => self.run(job, AiWork::Undo { id }),
            Err(refused) => refused,
        }
    }

    pub(super) fn job(&self, allowed: &Allowed, id: u64, cancel: bool, wait: bool) -> Answer {
        let Some(job) = self.shared.jobs.get(id) else {
            return refuse(Refusal::BadRequest, t!(win_ai::no_such_job));
        };
        // 開這件工作的工具現在關掉了：不給結果；要取消還是照做。
        if let Some(why) = self.allow.refusal(job.tool) {
            if cancel {
                job.cancel();
            }
            return refuse(Refusal::NotAllowed, why);
        }
        // 工作碰過的地方現在仍要在範圍內。掛載、退出看的是 ISO 本身。
        if !job.paths.iter().all(|path| allowed.covers(path)) {
            return not_allowed();
        }
        if cancel && !job.finished() {
            job.cancel();
            let until = Instant::now() + CANCEL_WAIT;
            while !job.finished() && Instant::now() < until && !self.shared.stopping() {
                thread::sleep(POLL);
            }
        }
        if wait {
            // 做完、失敗、要使用者回答就立刻回；時間到回目前進度。
            while !job.finished()
                && job.status() != JobStatus::WaitingUser
                && Instant::now() < self.deadline
                && !self.shared.stopping()
            {
                thread::sleep(POLL);
            }
            // 等的途中把這一類關掉了。
            if let Some(why) = self.shared.switches().refusal(job.tool) {
                return refuse(Refusal::NotAllowed, why);
            }
        }
        Answer::Job(job.info())
    }
}

/// 列清單；要密碼就在檔案總管視窗問。`None`：取消了。
fn list(shared: &Shared, job: &AiJob, path: &Path) -> Option<Result<Listing, Answer>> {
    let mut passwords: Vec<Secret> = Vec::new();
    loop {
        let reply = shared
            .archives()
            .list(path, passwords.clone(), NameEncoding::Auto, false);
        let listing = loop {
            if job.cancelled() {
                return None;
            }
            match reply.try_recv() {
                Ok(Ok(listing)) => break listing,
                Ok(Err(failure)) => return Some(Err(failed(failure.message))),
                Err(TryRecvError::Empty) => thread::sleep(POLL),
                Err(TryRecvError::Closed) => {
                    return Some(Err(failed(t!(win_ai::listing_interrupted))));
                }
            }
        };
        let Some(Need::Password { wrong }) = listing.need else {
            return Some(Ok(listing));
        };
        let (answer, secret) = async_channel::bounded(1);
        job.set_status(JobStatus::WaitingUser);
        let call = AppCall::Password {
            job: shared.jobs.get(job.id)?,
            name: name(path),
            wrong,
            reply: answer,
        };
        if shared.calls.try_send(call).is_err() {
            return Some(Err(failed(no_app())));
        }
        loop {
            if job.cancelled() {
                return None;
            }
            match secret.try_recv() {
                Ok(secret) => {
                    passwords = vec![secret];
                    break;
                }
                Err(TryRecvError::Empty) => thread::sleep(POLL),
                // 使用者按了取消。
                Err(TryRecvError::Closed) => return None,
            }
        }
        job.set_status(JobStatus::Running);
    }
}

fn page(path: &Path, listing: &Listing, offset: u64) -> Answer {
    let from = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(listing.entries.len());
    let mut chars = 0;
    let mut entries = Vec::new();
    for entry in listing.entries[from..].iter().take(PAGE_ITEMS) {
        chars += entry.path.chars().count();
        if chars > PAGE_CHARS && !entries.is_empty() {
            break;
        }
        entries.push(ArchiveItem {
            path: entry.path.clone(),
            folder: entry.folder,
            size: entry.size.filter(|_| !entry.folder),
            modified: entry
                .modified
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok()),
            encrypted: entry.encrypted,
            problem: entry.problem.clone(),
        });
    }
    let end = from + entries.len();
    let next_offset = (end < listing.entries.len()).then_some(end as u64);
    // 項目太多的整份清單不送回來；解開太大的列得出一部分或全部。
    let note = match listing.need {
        Some(Need::TooMany { .. }) => Some(t!(win_ai::too_many_items)),
        Some(Need::HighRatio { .. }) => Some(t!(win_ai::very_large)),
        _ => None,
    };
    Answer::Archive(ArchivePage {
        archive: shown(path),
        format: format_name(listing.format).to_owned(),
        entries,
        total: listing.entries.len() as u64,
        offset: from as u64,
        next_offset,
        partial: next_offset.is_some() || note.is_some(),
        note: note.map(str::to_owned),
    })
}

fn format_name(format: ArchiveFormat) -> &'static str {
    match format {
        ArchiveFormat::Zip => "zip",
        ArchiveFormat::SevenZ => "7z",
        ArchiveFormat::Tar => "tar",
        ArchiveFormat::TarGz => "tar.gz",
        ArchiveFormat::TarBz2 => "tar.bz2",
        ArchiveFormat::TarXz => "tar.xz",
        ArchiveFormat::TarZst => "tar.zst",
        ArchiveFormat::Gz => "gz",
        ArchiveFormat::Bz2 => "bz2",
        ArchiveFormat::Xz => "xz",
        ArchiveFormat::Zst => "zst",
        ArchiveFormat::Rar => "rar",
        ArchiveFormat::Iso => "iso",
    }
}

/// `None`：取消了。
fn compare(
    job: &AiJob,
    [first, second]: [&Path; 2],
    [mut a, mut b]: [File; 2],
) -> io::Result<Option<Compared>> {
    let (first_size, second_size) = (a.metadata()?.len(), b.metadata()?.len());
    let mut identical = first_size == second_size;
    if identical {
        let mut left = vec![0u8; 1 << 20];
        let mut right = vec![0u8; 1 << 20];
        let mut done = 0u64;
        loop {
            if job.cancelled() {
                return Ok(None);
            }
            let read = fill(&mut a, &mut left)?;
            if fill(&mut b, &mut right)? != read || left[..read] != right[..read] {
                identical = false;
                break;
            }
            if read == 0 {
                break;
            }
            done += read as u64;
            job.progress(JobProgress {
                items_done: 0,
                items_total: 1,
                bytes_done: done,
                bytes_total: first_size,
            });
        }
    }
    let mut done = Compared {
        first: shown(first),
        second: shown(second),
        identical,
        first_size,
        second_size,
        diff: None,
        note: None,
    };
    if !identical {
        if first_size.max(second_size) > DIFF_FILE {
            done.note = Some(t!(win_ai::diff_too_big).to_owned());
        } else {
            a.rewind()?;
            b.rewind()?;
            match (text_of(a)?, text_of(b)?) {
                (Some(a), Some(b)) => difference(&mut done, &a, &b),
                _ => done.note = Some(t!(win_ai::diff_not_text).to_owned()),
            }
        }
    }
    Ok(Some(done))
}

fn fill(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// UTF-8、有 BOM 的 UTF-16，或 Big5；看起來不是文字就是 `None`。
fn text_of(file: File) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    file.take(DIFF_FILE).read_to_end(&mut bytes)?;
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(&bytes) {
        return Ok(Some(encoding.decode(&bytes).0.into_owned()));
    }
    if bytes.contains(&0) {
        return Ok(None);
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(not) => {
            let (text, broken) = encoding_rs::BIG5.decode_without_bom_handling(not.as_bytes());
            (!broken).then(|| text.into_owned())
        }
    })
}

fn difference(done: &mut Compared, a: &str, b: &str) {
    let diff = similar::TextDiff::configure()
        .timeout(DIFF_TIME)
        .diff_lines(a, b);
    let text = diff
        .unified_diff()
        .context_radius(2)
        .header("first", "second")
        .to_string();
    if text.is_empty() {
        done.note = Some(t!(win_ai::diff_same_text).to_owned());
        return;
    }
    let cut: String = text.chars().take(DIFF_CHARS).collect();
    if cut.len() < text.len() {
        done.note = Some(t!(win_ai::diff_too_long).to_owned());
    }
    done.diff = Some(cut);
}

#[cfg(test)]
#[test]
fn folders_in_an_archive_have_no_size() {
    let entry = |path: &str, folder, size| fm_core::archive::ArchiveEntry {
        index: 0,
        path: path.to_owned(),
        folder,
        size: Some(size),
        modified: None,
        encrypted: false,
        problem: None,
    };
    let listing = Listing {
        format: ArchiveFormat::Zip,
        entries: vec![entry("trip", true, 0), entry("trip/empty.txt", false, 0)],
        stamp: None,
        password: None,
        encoding: NameEncoding::Auto,
        legacy_names: false,
        total: 0,
        need: None,
    };
    let Answer::Archive(page) = page(Path::new("a.zip"), &listing, 0) else {
        panic!("應該是清單");
    };
    assert_eq!(page.entries[0].size, None);
    assert_eq!(page.entries[1].size, Some(0));
}
