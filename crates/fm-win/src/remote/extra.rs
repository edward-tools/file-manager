//! 第三批工具：找重複、比資料夾、Git 狀態、誰占用（只讀，走 [`Tools`]），
//! 以及圖片、編碼、分割、合併（交給畫面，走檔案總管自己的引擎）。

#![allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則

use fm_core::t;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, TryRecvError};
use fm_core::ai_job::{AiJob, AiTicket, JobProgress, StartupPlace};
use fm_core::remote::{
    AiWork, Answer, AppCall, DuplicateFile, DuplicateGroup, Duplicates, FolderCompared, FolderRow,
    GitEntry, GitInfo, GrownFolder, Holder, Holders, MOST_LARGEST, OVERVIEW_FILES, OVERVIEW_TYPES,
    Overview, Problem, Refusal, SinceLast, SizedFile, SizedFolder, SpaceInfo, TypeTotal,
};
use fm_core::space_history;
use fm_core::tools::{
    CompareKind, CompareReport, DupFile, DupReport, GitMark, GitStatus, ImageEdit, ImageKind, Make,
    Newline, Resize, Skipped, TextEncoding, ToolEvent, ToolProgress, Tools, Turn, parse_part,
};
use fm_tools::LocalTools;
use fm_tools::survey::{Survey, survey};

use super::answer::{Request, no_app, not_allowed, refuse, writable};
use super::guard::Allowed;
use super::tools::{PAGE_CHARS, PAGE_ITEMS, POLL, failed, name, pinned, shown};
use crate::keep_out::{KeepOut, Place};

/// 回覆裡最多列幾個略過的。
const SKIPPED: usize = 20;

/// 最後一次掃描的完整結果；翻頁不用重掃。只留一份，設定換版就不用。
pub(super) struct Scanned {
    generation: u64,
    key: String,
    result: Arc<Scan>,
}

pub(super) enum Scan {
    Duplicates(DupReport),
    Folders(CompareReport),
    Git(GitStatus),
}

/// `image` 的參數，照要求寫的樣子。
pub(super) struct ImageAsk<'a> {
    pub to: Option<&'a str>,
    pub percent: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub rotate: Option<u32>,
    pub flip: Option<&'a str>,
    pub quality: Option<u32>,
}

fn bad(message: impl Into<String>) -> Answer {
    refuse(Refusal::BadRequest, message)
}

/// 等工具做完。`None`：取消了（丟掉接收端，工具就停手）。
fn wait<T>(job: &AiJob, events: Receiver<ToolEvent<T>>) -> Option<Result<T, String>> {
    loop {
        if job.cancelled() {
            return None;
        }
        match events.try_recv() {
            Ok(ToolEvent::Progress(p)) => job.progress(JobProgress {
                items_done: p.done,
                items_total: p.total,
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
            }),
            Ok(ToolEvent::Done(done)) => return Some(Ok(done)),
            Ok(ToolEvent::Failed(why)) => return Some(Err(why)),
            Err(TryRecvError::Empty) => thread::sleep(POLL),
            Err(TryRecvError::Closed) => return Some(Err(t!(win_ai::interrupted).to_owned())),
        }
    }
}

/// 走一遍資料夾。`None`：取消了。
fn walk(
    job: &AiJob,
    folder: &Path,
    limit: usize,
    mut snapshot: impl FnMut(Survey),
) -> Option<Result<Survey, Answer>> {
    let _pin = match pinned(folder) {
        Ok(pin) => pin,
        Err(answer) => return Some(Err(answer)),
    };
    let mut tick = |p: &ToolProgress| {
        job.progress(JobProgress {
            items_done: p.done,
            items_total: 0,
            bytes_done: 0,
            bytes_total: 0,
        });
        !job.cancelled()
    };
    match survey(folder, limit, &mut tick, &mut snapshot) {
        Ok(found) => Some(Ok(found)),
        Err(_) if job.cancelled() => None,
        Err(error) => Some(Err(failed(error.message()))),
    }
}

/// 掃描途中有資料夾被換成連結的話，範圍外的不列出來。
fn sized(files: &[DupFile], allowed: &Allowed) -> Vec<SizedFile> {
    files
        .iter()
        .filter(|file| {
            file.path
                .to_str()
                .is_some_and(|path| allowed.check(path).is_some())
        })
        .map(|file| SizedFile {
            path: shown(&file.path),
            size: file.size,
            modified: file
                .modified
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok()),
        })
        .collect()
}

fn space_info(folder: &Path, found: &Survey, allowed: &Allowed) -> SpaceInfo {
    SpaceInfo {
        folder: shown(folder),
        files: found.files,
        size: found.bytes,
        folders: found
            .folders
            .iter()
            .filter_map(|one| {
                let path = folder.join(&one.name);
                allowed.folder(path.to_str()?)?;
                Some(SizedFolder {
                    path: shown(&path),
                    files: one.files,
                    size: one.bytes,
                })
            })
            .collect(),
        folders_total: found.folders_total,
        largest: sized(&found.largest, allowed),
        unreadable: found.unreadable,
        cloud_only: found.cloud_only,
        links: found.links,
        since_last: None,
    }
}

/// 跟上次比，再把這次記下來。紀錄寫不進去不影響這次的結果。
fn since_last(
    config: &Path,
    folder: &Path,
    found: &Survey,
    limit: usize,
    allowed: &Allowed,
) -> Option<SinceLast> {
    let now = space_history::Scan {
        folder: shown(folder),
        at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or_default(),
        files: found.files,
        size: found.bytes,
        folders: found
            .tree
            .iter()
            .map(|(path, files, size)| (path.to_string_lossy().into_owned(), *files, *size))
            .collect(),
    };
    let before = space_history::previous(config, &now.folder);
    let _ = space_history::keep(config, &now);
    let before = before?;
    let grown = space_history::grown(&before, &now);
    Some(SinceLast {
        at: before.at,
        files_before: before.files,
        size_before: before.size,
        grown_total: grown.len() as u64,
        grown: grown
            .into_iter()
            .take(limit)
            .filter_map(|one| {
                let path = folder.join(&one.folder);
                allowed.folder(path.to_str()?)?;
                Some(GrownFolder {
                    path: shown(&path),
                    size: one.size,
                    size_before: one.before,
                })
            })
            .collect(),
    })
}

fn overview_of(folder: &Path, found: &Survey, allowed: &Allowed) -> Overview {
    let listed = found.types.len().min(OVERVIEW_TYPES);
    let (types, rest) = found.types.split_at(listed);
    Overview {
        folder: shown(folder),
        files: found.files,
        size: found.bytes,
        types: types
            .iter()
            .map(|one| TypeTotal {
                extension: one.name.to_string_lossy().into_owned(),
                files: one.files,
                size: one.bytes,
            })
            .collect(),
        other_files: rest.iter().map(|one| one.files).sum(),
        other_size: rest.iter().map(|one| one.bytes).sum(),
        largest: sized(&found.largest, allowed),
        recent: sized(&found.recent, allowed),
        same_name_size_groups: found.same_name_size,
        unreadable: found.unreadable,
        cloud_only: found.cloud_only,
        links: found.links,
        complete: false,
        job: None,
    }
}

/// 一頁能放幾項：最多 200 項、路徑合計 2 萬字。`lengths` 從這一頁的第一項開始。
fn page_len(lengths: impl Iterator<Item = usize>) -> usize {
    let mut chars = 0;
    lengths
        .take(PAGE_ITEMS)
        .enumerate()
        .take_while(|(n, length)| {
            chars += length;
            *n == 0 || chars <= PAGE_CHARS
        })
        .count()
}

fn skipped(list: &[Skipped]) -> Vec<Problem> {
    list.iter()
        .take(SKIPPED)
        .map(|s| Problem {
            name: shown(&s.path),
            reason: s.why.clone(),
        })
        .collect()
}

fn duplicates_page(folder: &Path, report: &DupReport, offset: u64) -> Answer {
    let files: Vec<(usize, &Path)> = report
        .groups
        .iter()
        .enumerate()
        .flat_map(|(n, g)| g.files.iter().map(move |f| (n, f.path.as_path())))
        .collect();
    let from = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(files.len());
    let count = page_len(files[from..].iter().map(|(_, p)| p.as_os_str().len()));
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    let mut current = None;
    let all = report.groups.iter().enumerate();
    let flat = all.flat_map(|(n, g)| g.files.iter().map(move |f| (n, g, f)));
    for (n, group, file) in flat.skip(from).take(count) {
        if current != Some(n) {
            current = Some(n);
            groups.push(DuplicateGroup {
                size: group.size,
                count: group.files.len() as u64,
                files: Vec::new(),
            });
        }
        if let Some(out) = groups.last_mut() {
            out.files.push(DuplicateFile {
                path: shown(&file.path),
                modified: file
                    .modified
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| i64::try_from(d.as_secs()).ok()),
            });
        }
    }
    let next_offset = (from + count < files.len()).then_some((from + count) as u64);
    Answer::Duplicates(Duplicates {
        folder: shown(folder),
        groups,
        total_groups: report.groups.len() as u64,
        total_files: files.len() as u64,
        wasted: report.wasted(),
        scanned: report.scanned,
        offset: from as u64,
        next_offset,
        skipped: skipped(&report.skipped),
        skipped_total: report.skipped.len() as u64,
        partial: next_offset.is_some() || !report.skipped.is_empty(),
    })
}

fn folders_page(report: &CompareReport, offset: u64) -> Answer {
    let rows: Vec<_> = report
        .rows
        .iter()
        .filter(|r| r.kind != CompareKind::Same)
        .collect();
    let from = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(rows.len());
    let count = page_len(rows[from..].iter().map(|r| r.path.as_os_str().len()));
    let page = rows[from..from + count]
        .iter()
        .map(|row| {
            let size =
                |m: Option<fm_core::tools::CompareMeta>| m.filter(|m| !m.is_dir).map(|m| m.size);
            FolderRow {
                path: shown(&row.path),
                state: match row.kind {
                    CompareKind::LeftOnly => "only_first",
                    CompareKind::RightOnly => "only_second",
                    CompareKind::Different => "different",
                    CompareKind::Same => "same",
                }
                .to_owned(),
                folder: row.left.or(row.right).is_some_and(|m| m.is_dir),
                first_size: size(row.left),
                second_size: size(row.right),
            }
        })
        .collect();
    let next_offset = (from + count < rows.len()).then_some((from + count) as u64);
    Answer::Folders(FolderCompared {
        first: shown(&report.left),
        second: shown(&report.right),
        by_content: report.by_content,
        identical: rows.is_empty() && report.skipped.is_empty(),
        only_first: report.count(CompareKind::LeftOnly) as u64,
        only_second: report.count(CompareKind::RightOnly) as u64,
        different: report.count(CompareKind::Different) as u64,
        same: report.count(CompareKind::Same) as u64,
        rows: page,
        offset: from as u64,
        next_offset,
        skipped: skipped(&report.skipped),
        skipped_total: report.skipped.len() as u64,
        partial: next_offset.is_some() || !report.skipped.is_empty(),
    })
}

fn git_page(folder: &Path, status: &GitStatus, offset: u64) -> Answer {
    let marks: Vec<_> = status.marks.iter().collect();
    let from = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(marks.len());
    let count = page_len(marks[from..].iter().map(|(name, _)| name.len()));
    let next_offset = (from + count < marks.len()).then_some((from + count) as u64);
    Answer::Git(GitInfo {
        folder: shown(folder),
        repository: true,
        root: shown(&status.root),
        branch: status.branch.clone(),
        detached: status.detached,
        changed: status.changed,
        added: status.added,
        untracked: status.untracked,
        deleted: status.deleted,
        untracked_folder: status.untracked_folder,
        entries: marks[from..from + count]
            .iter()
            .map(|(name, mark)| GitEntry {
                name: (*name).clone(),
                state: match mark {
                    GitMark::Changed => "changed",
                    GitMark::Added => "added",
                    GitMark::Untracked => "untracked",
                    GitMark::Inside => "inside",
                }
                .to_owned(),
            })
            .collect(),
        total: marks.len() as u64,
        offset: from as u64,
        next_offset,
        partial: next_offset.is_some(),
    })
}

/// 不是儲存庫，或根目錄在範圍外：同一個回覆，不透露差別。
fn no_repository(folder: &Path) -> Answer {
    Answer::Git(GitInfo {
        folder: shown(folder),
        ..GitInfo::default()
    })
}

fn page(folder: &Path, scan: &Scan, offset: u64) -> Answer {
    match scan {
        Scan::Duplicates(report) => duplicates_page(folder, report, offset),
        Scan::Folders(report) => folders_page(report, offset),
        Scan::Git(status) => git_page(folder, status, offset),
    }
}

fn encoding(name: &str) -> Option<TextEncoding> {
    Some(match name.to_ascii_lowercase().as_str() {
        "utf-8" => TextEncoding::Utf8,
        "utf-8-bom" => TextEncoding::Utf8Bom,
        "utf-16le" => TextEncoding::Utf16Le,
        "utf-16be" => TextEncoding::Utf16Be,
        "big5" => TextEncoding::Big5,
        "gbk" => TextEncoding::Gbk,
        "shift-jis" => TextEncoding::ShiftJis,
        "windows-1252" => TextEncoding::Western,
        _ => return None,
    })
}

fn encodings() -> &'static str {
    t!(win_ai::bad_encoding)
}

fn image_edit(ask: &ImageAsk) -> Result<ImageEdit, &'static str> {
    let format = match ask.to {
        None => None,
        Some(to) => {
            let to = to.to_ascii_lowercase();
            let to = match to.as_str() {
                "jpeg" => "jpg",
                "tiff" => "tif",
                other => other,
            };
            Some(
                ImageKind::ALL
                    .into_iter()
                    .find(|k| k.extension() == to)
                    .ok_or_else(|| t!(win_ai::bad_image_format))?,
            )
        }
    };
    let resize = match (ask.percent, ask.width, ask.height) {
        (None, None, None) => Resize::Keep,
        (Some(0), ..) | (_, Some(0), _) | (.., Some(0)) => {
            return Err(t!(win_ai::bad_size));
        }
        (Some(percent), None, None) => Resize::Percent(percent),
        (None, width, height) => Resize::Fit { width, height },
        _ => return Err(t!(win_ai::percent_or_size)),
    };
    let turn = match ask.rotate {
        None | Some(0) => Turn::None,
        Some(90) => Turn::Right,
        Some(180) => Turn::Half,
        Some(270) => Turn::Left,
        Some(_) => return Err(t!(win_ai::bad_rotate)),
    };
    let (flip_horizontal, flip_vertical) = match ask.flip {
        None => (false, false),
        Some("horizontal") => (true, false),
        Some("vertical") => (false, true),
        Some("both") => (true, true),
        Some(_) => return Err(t!(win_ai::bad_flip)),
    };
    let quality = match ask.quality {
        None => 90,
        Some(q @ 1..=100) => q as u8,
        Some(_) => return Err(t!(win_ai::bad_quality)),
    };
    let edit = ImageEdit {
        format,
        quality,
        resize,
        turn,
        flip_horizontal,
        flip_vertical,
    };
    if format.is_none()
        && ask.quality.is_none()
        && resize == Resize::Keep
        && turn == Turn::None
        && !flip_horizontal
        && !flip_vertical
    {
        return Err(t!(win_ai::nothing_to_do));
    }
    Ok(edit)
}

impl Request<'_> {
    /// 這次設定版本掃過同一件事就直接翻頁。
    fn scanned(&self, key: &str) -> Option<Arc<Scan>> {
        let cache = self
            .shared
            .scanned
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        cache
            .as_ref()
            .filter(|c| c.generation == self.generation && c.key == key)
            .map(|c| c.result.clone())
    }

    /// 掃描做完：記下來、回這一頁。
    fn scan(
        &self,
        tool: &'static str,
        // 同一個工具、同樣的路徑但掃法不同時用來分開快取。
        mode: &str,
        title: String,
        paths: Vec<PathBuf>,
        offset: u64,
        work: impl FnOnce(&AiJob, &Allowed) -> Option<Result<Scan, Answer>> + Send + 'static,
    ) -> Answer {
        let key = format!("{tool}{mode}|{paths:?}");
        let folder = paths.first().cloned().unwrap_or_default();
        if offset > 0
            && let Some(scan) = self.scanned(&key)
        {
            return page(&folder, &scan, offset);
        }
        let job = match self.create(tool, title, paths) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let shared = self.shared.clone();
        let folders = self.folders.to_vec();
        let generation = self.generation;
        self.watch(job, move |job| {
            let scan = match work(job, &Allowed::new(&folders))? {
                Ok(scan) => Arc::new(scan),
                Err(answer) => return Some(answer),
            };
            let answer = page(&folder, &scan, offset);
            *shared
                .scanned
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(Scanned {
                generation,
                key,
                result: scan,
            });
            Some(answer)
        })
    }

    pub(super) fn duplicates(&self, allowed: &Allowed, folder: &str, offset: u64) -> Answer {
        let Some(folder) = allowed.folder(folder) else {
            return not_allowed();
        };
        let title = t!(win_ai::title_duplicates(&name(&folder)));
        self.scan(
            "duplicates",
            "",
            title,
            vec![folder.clone()],
            offset,
            move |job, allowed| {
                let _pin = match pinned(&folder) {
                    Ok(pin) => pin,
                    Err(answer) => return Some(Err(answer)),
                };
                let mut report = match wait(job, LocalTools.duplicates(vec![folder.clone()]))? {
                    Ok(report) => report,
                    Err(why) => return Some(Err(failed(why))),
                };
                // 掃描途中有資料夾被換成連結的話，範圍外的不列出來。
                for group in &mut report.groups {
                    group.files.retain(|file| {
                        file.path
                            .to_str()
                            .is_some_and(|path| allowed.check(path).is_some())
                    });
                }
                report.groups.retain(|group| group.files.len() > 1);
                Some(Ok(Scan::Duplicates(report)))
            },
        )
    }

    pub(super) fn compare_folders(
        &self,
        first: PathBuf,
        second: PathBuf,
        by_content: bool,
        offset: u64,
    ) -> Answer {
        let title = t!(win_ai::title_compare_folders(&name(&first), &name(&second)));
        // 比內容與不比內容是兩次不同的掃描。
        let mode = if by_content { "+content" } else { "" };
        self.scan(
            "compare",
            mode,
            title,
            vec![first.clone(), second.clone()],
            offset,
            move |job, allowed| {
                let _pins = match (pinned(&first), pinned(&second)) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(answer), _) | (_, Err(answer)) => return Some(Err(answer)),
                };
                let events = LocalTools.compare(first.clone(), second.clone(), by_content);
                let mut report = match wait(job, events)? {
                    Ok(report) => report,
                    Err(why) => return Some(Err(failed(why))),
                };
                // 每一列所在的資料夾現在仍要在範圍內。
                let mut seen: HashMap<PathBuf, bool> = HashMap::new();
                let mut inside = |root: &Path, relative: &Path| {
                    let path = root.join(relative);
                    let parent = path.parent().unwrap_or(root).to_path_buf();
                    *seen.entry(parent).or_insert_with_key(|parent| {
                        parent.to_str().is_some_and(|p| allowed.folder(p).is_some())
                    })
                };
                report.rows.retain(|row| {
                    (row.left.is_none() || inside(&first, &row.path))
                        && (row.right.is_none() || inside(&second, &row.path))
                });
                Some(Ok(Scan::Folders(report)))
            },
        )
    }

    pub(super) fn git_status(&self, allowed: &Allowed, folder: &str, offset: u64) -> Answer {
        let Some(folder) = allowed.folder(folder) else {
            return not_allowed();
        };
        // 只在允許的範圍裡往上找 `.git`；根目錄在範圍外就不讀。
        let inside = folder
            .ancestors()
            .take_while(|a| allowed.covers(a))
            .any(|a| a.join(".git").exists());
        if !inside {
            return no_repository(&folder);
        }
        let title = t!(win_ai::title_git(&name(&folder)));
        let folders = self.folders.to_vec();
        self.scan(
            "git_status",
            "",
            title,
            vec![folder.clone()],
            offset,
            move |job, allowed| {
                let _pin = match pinned(&folder) {
                    Ok(pin) => pin,
                    Err(answer) => return Some(Err(answer)),
                };
                // `.git` 可能指到別的地方：真正讀的每個資料夾都要在範圍內。
                let real = Allowed::new(&folders);
                let inside = move |path: &Path| path.to_str().and_then(|p| real.check(p)).is_some();
                match wait(job, LocalTools.git_status_within(folder.clone(), inside))? {
                    Ok(Some(status)) if allowed.covers(&status.root) => Some(Ok(Scan::Git(status))),
                    Ok(_) => Some(Err(no_repository(&folder))),
                    Err(why) => Some(Err(failed(why))),
                }
            },
        )
    }

    pub(super) fn space(&self, allowed: &Allowed, folder: &str, limit: Option<u32>) -> Answer {
        let Some(folder) = allowed.folder(folder) else {
            return not_allowed();
        };
        let limit = limit.unwrap_or(MOST_LARGEST);
        if !(1..=MOST_LARGEST).contains(&limit) {
            return bad(t!(win_ai::bad_limit));
        }
        let title = t!(win_ai::title_space(&name(&folder)));
        let job = match self.create("space", title, vec![folder.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let folders = self.folders.to_vec();
        let config = self.shared.follow.get().cloned();
        self.watch(job, move |job| {
            let found = match walk(job, &folder, limit as usize, |_| {})? {
                Ok(found) => found,
                Err(answer) => return Some(answer),
            };
            let allowed = Allowed::new(&folders);
            let mut info = space_info(&folder, &found, &allowed);
            info.since_last =
                config.and_then(|c| since_last(&c, &folder, &found, limit as usize, &allowed));
            Some(Answer::Space(info))
        })
    }

    pub(super) fn overview(&self, allowed: &Allowed, folder: &str) -> Answer {
        let Some(folder) = allowed.folder(folder) else {
            return not_allowed();
        };
        let title = t!(win_ai::title_overview(&name(&folder)));
        let job = match self.create("overview", title, vec![folder.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let folders = self.folders.to_vec();
        let partial = job.clone();
        let answer = self.watch(job, move |job| {
            let allowed = Allowed::new(&folders);
            let found = walk(job, &folder, OVERVIEW_FILES, |so_far| {
                let mut info = overview_of(&folder, &so_far, &allowed);
                info.job = Some(job.id);
                job.set_partial(Answer::Overview(info));
            })?;
            let found = match found {
                Ok(found) => found,
                Err(answer) => return Some(answer),
            };
            let mut info = overview_of(&folder, &found, &allowed);
            info.complete = true;
            Some(Answer::Overview(info))
        });
        // 時間到還沒算完：先回目前算到的。
        match (answer, partial.partial()) {
            (Answer::Job(_), Some(so_far)) => so_far,
            (answer, _) => answer,
        }
    }

    pub(super) fn who_locks(&self, allowed: &Allowed, file: &str) -> Answer {
        let path = match self.file(allowed, file) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_who(&name(&path)));
        let job = match self.create("who_locks", title, vec![path.clone()]) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let folders = self.folders.to_vec();
        self.watch(job, move |job| {
            // 這裡不能先把檔案開著：自己會出現在占用清單裡。查完再核對一次位置。
            let holders = match crate::holders::who(&path, || job.cancelled()) {
                Ok(holders) => holders,
                Err(failure) => return Some(failed(failure.message)),
            };
            let still = path
                .to_str()
                .and_then(|p| Allowed::new(&folders).check(p))
                .is_some_and(|real| real.path == path);
            if !still {
                return Some(not_allowed());
            }
            Some(Answer::Holders(Holders {
                file: shown(&path),
                processes: holders
                    .into_iter()
                    .map(|h| Holder {
                        pid: h.pid,
                        name: h.name,
                    })
                    .collect(),
            }))
        })
    }

    /// 交給畫面照引擎做，來源都已經過白名單。
    fn make(
        &self,
        tool: &'static str,
        title: String,
        what: Make,
        places: Vec<StartupPlace>,
    ) -> Answer {
        match self.create_asking(tool, title, what.sources(), places) {
            Ok(job) => self.run(job, AiWork::Make(what)),
            Err(refused) => refused,
        }
    }

    pub(super) fn image(&self, allowed: &Allowed, sources: &[String], ask: &ImageAsk) -> Answer {
        if sources.is_empty() {
            return bad(t!(win_ai::no_images));
        }
        let mut items = Vec::new();
        for source in sources {
            match self.file(allowed, source) {
                Ok(path) => items.push(path),
                Err(refused) => return refused,
            }
        }
        let edit = match image_edit(ask) {
            Ok(edit) => edit,
            Err(why) => return bad(why),
        };
        // 輸出放在原檔旁邊。
        let outputs = items.iter().filter_map(|item| {
            let mut output = PathBuf::from(item.file_name()?);
            if let Some(to) = edit.format {
                output.set_extension(to.extension());
            }
            Some(beside(item, output.to_string_lossy().into_owned()))
        });
        let places = match writable(outputs) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_images(items.len()));
        self.make("image", title, Make::Images { items, edit }, places)
    }

    pub(super) fn split(&self, allowed: &Allowed, file: &str, mb: u64) -> Answer {
        let item = match self.file(allowed, file) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let Some(part_size) = mb.checked_mul(1 << 20).filter(|&size| size > 0) else {
            return bad(t!(win_ai::bad_split_size));
        };
        // 放進「啟動」資料夾的話，視窗上要列得出每一個會多出來的檔案。
        let parent = item.parent().unwrap_or(&item);
        let outputs = match KeepOut::new().place(parent) {
            Place::Startup { .. } => match fm_tools::split::planned_names(&item, part_size) {
                Ok(names) => names.into_iter().map(|n| beside(&item, n)).collect(),
                Err(error) => return failed(error.message()),
            },
            _ => vec![(parent.to_path_buf(), None)],
        };
        let places = match writable(outputs) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_split(&name(&item)));
        self.make("split", title, Make::Split { item, part_size }, places)
    }

    pub(super) fn join(&self, allowed: &Allowed, file: &str) -> Answer {
        let first = match self.file(allowed, file) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let Some(whole) = parse_part(&name(&first)).map(|(whole, _)| whole.to_owned()) else {
            return bad(t!(win_ai::need_part));
        };
        let places = match writable([beside(&first, whole)]) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_join(&name(&first)));
        self.make("join", title, Make::Join { first }, places)
    }

    pub(super) fn encode(
        &self,
        allowed: &Allowed,
        file: &str,
        to: &str,
        from: Option<&str>,
        newline: Option<&str>,
    ) -> Answer {
        let item = match self.file(allowed, file) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        let places = match writable([beside(&item, name(&item))]) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let Some(to) = encoding(to) else {
            return bad(encodings());
        };
        let from = match from.map(|f| encoding(f).ok_or(())) {
            Some(Ok(from)) => Some(from),
            Some(Err(())) => return bad(encodings()),
            None => None,
        };
        let newline = match newline {
            None => Newline::Keep,
            Some("crlf") => Newline::CrLf,
            Some("lf") => Newline::Lf,
            Some("cr") => Newline::Cr,
            Some(_) => return bad(t!(win_ai::bad_newline)),
        };
        let title = t!(win_ai::title_encode(&name(&item)));
        let what = |from| Make::Text {
            item: item.clone(),
            from,
            to,
            newline,
        };
        if let Some(from) = from {
            return self.make("encode", title, what(from), places);
        }
        // 沒指定原編碼：先自動判斷（大檔要一點時間），再交給畫面。
        let job = match self.create_asking("encode", title, vec![item.clone()], places) {
            Ok(job) => job,
            Err(refused) => return refused,
        };
        let calls = self.shared.calls.clone();
        let ticket = AiTicket(job.clone());
        let spawned = thread::Builder::new()
            .name("fm-ai-job".into())
            .spawn(move || {
                let events = LocalTools.text_preview(item.clone(), None, to, Newline::Keep);
                let from = match wait(&ticket, events) {
                    Some(Ok(preview)) => preview.detected,
                    Some(Err(why)) => return ticket.finish(failed(why)),
                    None => return ticket.finish_cancelled(None),
                };
                let what = Make::Text {
                    item,
                    from,
                    to,
                    newline,
                };
                // 送不出去時票根跟著丟掉，工作就是取消。
                let _ = calls.try_send(AppCall::Run(ticket, AiWork::Make(what)));
            });
        if spawned.is_err() {
            job.finish(failed(no_app()));
        }
        self.outcome(&job)
    }
}

/// 放在 `item` 旁邊的 `name`。
fn beside(item: &Path, name: String) -> (PathBuf, Option<String>) {
    (item.parent().unwrap_or(item).to_path_buf(), Some(name))
}
