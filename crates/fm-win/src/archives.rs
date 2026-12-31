//! 看壓縮檔內容（`fm_core::archive::Archives`），以及找電腦上的 WinRAR。

use fm_core::t;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use fm_archive::protocol::{FromWorker, ListJob, Listed, Stop, ToWorker};
use fm_archive::{MANY_ITEMS, names};
use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::archive::{
    ArchiveEntry, ArchiveStamp, Archives, Listing, NameEncoding, Secret, archive_changed,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::w;

use crate::archive_worker::{Next, Session};
use crate::ops::identity;
use crate::{error, reply};

const POLL: Duration = Duration::from_millis(50);
/// 使用者同意大清單之後最多收這麼多項。
const MOST_ITEMS: usize = 4_000_000;

pub(crate) fn open_source(
    path: &Path,
    expected: Option<ArchiveStamp>,
) -> Result<(File, ArchiveStamp), FmError> {
    let changed = || error::new(ErrorKind::Changed, archive_changed());
    let opened = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x0200_0000)
        .open(identity::verbatim(path)?);
    let file = opened.map_err(|e| {
        if expected.is_some() && e.kind() == std::io::ErrorKind::NotFound {
            changed()
        } else {
            error::from_io(&e)
        }
    })?;
    let now = identity::stamp_handle(&file)?;
    if now.folder {
        return Err(if expected.is_some() {
            changed()
        } else {
            error::new(ErrorKind::Unsupported, t!(archive::is_folder))
        });
    }
    let stamp = ArchiveStamp {
        id: now.id.or_else(|| identity::archive_id(&file)),
        size: now.size,
        modified: now.modified,
    };
    if expected.is_some_and(|old| old != stamp) {
        return Err(changed());
    }
    Ok((file, stamp))
}

fn summary_matches(entries: &[ArchiveEntry], count: usize, total: u64) -> bool {
    entries.len() == count
        && entries
            .iter()
            .filter_map(|entry| entry.size)
            .try_fold(0u64, u64::checked_add)
            == Some(total)
}

/// 工作行程會碰惡意檔案，送來的清單再驗一次：編號要照順序、要能解的名稱要過同一套檢查、
/// 總數要有上限。
fn accept(entries: &mut Vec<ArchiveEntry>, batch: Vec<ArchiveEntry>, most: usize) -> bool {
    for entry in batch {
        let in_order = entry.index as usize == entries.len() && entries.len() < most;
        let safe = entry.problem.is_some()
            || names::segments(&entry.path).is_ok_and(|parts| parts.join("/") == entry.path);
        if !in_order || !safe {
            return false;
        }
        entries.push(entry);
    }
    true
}

/// 解開之後會有什麼（計畫的勾選表用）：不能解的不算；只差大小寫的同名照解壓時的方式另取名稱。
pub fn unpacked(entries: &[ArchiveEntry]) -> fm_core::plan_sheet::Contents {
    use fm_archive::plan;
    let layout = plan::layout(entries, fm_core::archive::ExtractMode::Here, None, "", "");
    let (_, clashes) = plan::resolve(&layout.items, &Default::default());
    let both = clashes.iter().map(|clash| clash.index).collect();
    let (items, _) = plan::resolve(&layout.items, &both);
    fm_core::plan_sheet::Contents::new(items.iter().map(|i| (i.parts.join("\\"), i.folder)))
}

/// 列清單。`cancelled` 回 `true` 就停。
pub(crate) fn list(
    worker: Option<PathBuf>,
    job: ListJob,
    cancelled: &dyn Fn() -> bool,
    started: impl FnOnce(u32),
) -> Result<(Vec<ArchiveEntry>, Listed), FmError> {
    let most = if job.allow_large {
        MOST_ITEMS
    } else {
        MANY_ITEMS
    };
    let passwords = job.passwords.len();
    let mut session =
        Session::start(worker, &ToWorker::List(job)).map_err(|e| error::from_io(&e))?;
    started(session.pid());
    let mut entries = Vec::new();
    loop {
        if cancelled() {
            session.cancel();
        }
        match session.next(POLL) {
            Next::Message(FromWorker::Entries(batch)) => {
                if !accept(&mut entries, batch, most) {
                    return Err(error::new(ErrorKind::Other, t!(archive::bad_list)));
                }
            }
            Next::Message(FromWorker::Listed(listed)) => {
                if !summary_matches(&entries, listed.items, listed.total)
                    || listed.password.is_some_and(|index| index >= passwords)
                {
                    return Err(error::new(ErrorKind::Other, t!(archive::bad_summary)));
                }
                return Ok((entries, listed));
            }
            Next::Message(FromWorker::Error(stop)) => return Err(explain(stop)),
            Next::Message(_) | Next::Nothing => {}
            Next::Gone => return Err(crashed()),
        }
    }
}

pub(crate) fn crashed() -> FmError {
    error::new(ErrorKind::Other, t!(archive::crashed))
}

pub(crate) fn explain(stop: Stop) -> FmError {
    match stop {
        Stop::Cancelled => error::new(ErrorKind::Other, t!(archive::cancelled)),
        Stop::Password { wrong: true } => error::new(ErrorKind::Other, t!(archive::wrong_password)),
        Stop::Password { wrong: false } => error::new(ErrorKind::Other, t!(archive::need_password)),
        Stop::Failed(reason) => error::new(ErrorKind::Other, reason),
    }
}

/// 電腦上裝的 `Rar.exe`。
pub(crate) fn rar_exe() -> Option<PathBuf> {
    let registered = || {
        let mut buffer = [0u16; 1024];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: 緩衝區與大小相符；只讀取。
        let read = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\WinRAR"),
                w!("exe64"),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        read.is_ok().then(|| {
            let length = buffer.iter().position(|&c| c == 0).unwrap_or(0);
            PathBuf::from(String::from_utf16_lossy(&buffer[..length]))
        })
    };
    let usual = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(|p| PathBuf::from(p).join(r"WinRAR\WinRAR.exe"));
    [registered(), usual]
        .into_iter()
        .flatten()
        .map(|winrar| winrar.with_file_name("Rar.exe"))
        .find(|rar| rar.is_file())
}

/// 看內容。
#[derive(Default)]
pub struct WindowsArchives {
    worker: Option<PathBuf>,
}

impl WindowsArchives {
    pub fn new() -> Self {
        Self::default()
    }

    /// 測試用：換掉工作行程。
    #[doc(hidden)]
    pub fn with_worker(worker: PathBuf) -> Self {
        Self {
            worker: Some(worker),
        }
    }
}

impl Archives for WindowsArchives {
    fn list(
        &self,
        archive: &Path,
        passwords: Vec<Secret>,
        encoding: NameEncoding,
        allow_large: bool,
    ) -> Reply<Listing> {
        let (once, receiver) = reply::channel();
        let passwords_given = !passwords.is_empty();
        let job = ListJob {
            archive: archive.to_path_buf(),
            passwords,
            encoding,
            allow_large,
            // 沒給密碼時只列清單（檔名沒加密就看得到）；給了才驗對不對。
            verify: passwords_given,
        };
        let worker = self.worker.clone();
        let sender = once.clone();
        let spawned = thread::Builder::new()
            .name("fm-archive-list".into())
            .spawn(move || {
                sender.send((|| {
                    let (_source, stamp) = open_source(&job.archive, None)?;
                    let (entries, listed) = list(worker, job, &|| sender.finished(), |_| {})?;
                    Ok(Listing {
                        stamp: Some(stamp),
                        password: listed.password,
                        format: listed.format,
                        encoding: listed.encoding,
                        legacy_names: listed.legacy_names,
                        entries,
                        total: listed.total,
                        need: listed.need,
                    })
                })());
            });
        if let Err(failure) = spawned {
            once.send(Err(error::from_io(&failure)));
        }
        receiver
    }

    fn rar_available(&self) -> bool {
        rar_exe().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_must_match_the_entries() {
        let mut one = entry(0, "a", None);
        one.size = Some(5);
        let entries = [one];
        assert!(summary_matches(&entries, 1, 5));
        assert!(!summary_matches(&entries, 2, 5));
        assert!(!summary_matches(&entries, 1, 6));
    }

    fn entry(index: u32, path: &str, problem: Option<&str>) -> ArchiveEntry {
        ArchiveEntry {
            index,
            path: path.into(),
            folder: false,
            size: None,
            modified: None,
            encrypted: false,
            problem: problem.map(str::to_string),
        }
    }

    #[test]
    fn what_the_worker_sends_is_checked_again() {
        let ok = |batch| accept(&mut Vec::new(), batch, 2);
        assert!(ok(vec![
            entry(0, "a/b", None),
            entry(1, "../x", Some("擋下"))
        ]));
        for path in ["../x", "a/../../x", "C:/x", "/x", "a:b", "a//b", "a\\b", ""] {
            assert!(!ok(vec![entry(0, path, None)]), "{path:?}");
        }
        // 編號不照順序、超過上限。
        assert!(!ok(vec![entry(5, "a", None)]));
        assert!(!ok(vec![
            entry(0, "a", None),
            entry(1, "b", None),
            entry(2, "c", None)
        ]));
    }
}
