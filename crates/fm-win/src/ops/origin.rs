//! 從暫存資料夾按 Shift 搬移：放下當時先另存一份（`arrive.rs`），放到目的地、
//! 確認完整後才拿掉原檔。這裡記下原檔放下當時的樣子，並負責拿掉。
//!
//! 一律丟資源回收筒：程式不永久刪檔（`no_write_calls` 守著）。丟不進去的就留著、照實講。
//!
//! 只刪「還是當時那一個」的：換過、改過、後來多出來的都留著。原檔已經被來源程式
//! 清掉的當成完成。

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use fm_core::api::FileId;
use fm_core::ops::ItemResult;

use super::{
    Shared,
    act::{self, Context},
    identity,
    step::Known,
};

#[derive(Debug)]
struct Recorded {
    at: PathBuf,
    id: Option<FileId>,
    size: u64,
    modified: u64,
}

#[derive(Debug)]
pub(crate) struct Origin {
    pub path: PathBuf,
    /// 原本所在的資料夾；復原時要還是同一個才放得回去。
    pub home: Known,
    files: Vec<Recorded>,
    folders: Vec<PathBuf>,
}

impl Origin {
    pub(super) fn at(path: &Path) -> Self {
        let folder = path.parent().unwrap_or(path).to_path_buf();
        let stamp = identity::stamp_folder(&folder).unwrap_or(identity::Stamp {
            id: None,
            folder: true,
            link: false,
            size: 0,
            modified: 0,
        });
        Self {
            path: path.to_path_buf(),
            home: Known {
                path: folder,
                stamp,
            },
            files: Vec::new(),
            folders: Vec::new(),
        }
    }

    pub(super) fn folder(&mut self, at: &Path) {
        self.folders.push(at.to_path_buf());
    }

    pub(super) fn file(&mut self, at: &Path, id: Option<FileId>, size: u64, modified: u64) {
        self.files.push(Recorded {
            at: at.to_path_buf(),
            id,
            size,
            modified,
        });
    }

    /// 原檔丟回收筒；`made` 是放好的那一份。沒能全部拿掉時，回傳丟了哪些、留下哪些。
    pub(super) fn clear(&self, made: &Path, context: &Context) -> Result<(), Left> {
        // 整個資料夾跟放下當時一模一樣：整個丟，回收筒裡也是一個資料夾。
        if !self.folders.is_empty()
            && self.untouched(made)
            && let Ok(stamp) = identity::stamp(&self.path)
        {
            return recycle(&self.path, stamp, context).map_err(|why| {
                // 整個丟失敗：已經不在原位的照「丟掉了」講。
                let (gone, kept): (Vec<_>, Vec<_>) = self
                    .files
                    .iter()
                    .map(|f| f.at.clone())
                    .partition(|at| matches!(identity::exists(at), Ok(false)));
                Left {
                    why,
                    binned: gone,
                    kept,
                }
            });
        }
        let mut left = None;
        let (mut binned, mut kept) = (Vec::new(), Vec::new());
        for file in &self.files {
            let checked = unchanged(file, &self.placed(made, &file.at));
            let gone = checked.and_then(|now| match now {
                Some(stamp) => {
                    recycle(&file.at, stamp, context).map(|()| binned.push(file.at.clone()))
                }
                None => Ok(()),
            });
            if let Err(why) = gone {
                kept.push(file.at.clone());
                left.get_or_insert(why);
            }
        }
        // 由裡往外；裡面還有東西的資料夾刪不掉，就留著。
        for folder in self.folders.iter().rev() {
            let removed = identity::verbatim(folder)
                .map_err(|e| e.message)
                .and_then(|path| match fs::remove_dir(path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => {
                        Err(fm_core::t!(win::error::at_path(&folder.display(), &e)))
                    }
                    _ => Ok(()),
                });
            if let Err(why) = removed {
                // 裡面的檔案已經列了就不重複列它外面的資料夾。
                if !kept.iter().any(|k| k.starts_with(folder)) {
                    kept.push(folder.clone());
                }
                left.get_or_insert(why);
            }
        }
        match left {
            None => Ok(()),
            Some(why) => Err(Left { why, binned, kept }),
        }
    }

    /// `at` 那個原檔放好後在哪裡。
    fn placed(&self, made: &Path, at: &Path) -> PathBuf {
        match at.strip_prefix(&self.path) {
            Ok(rest) if !rest.as_os_str().is_empty() => made.join(rest),
            _ => made.to_path_buf(),
        }
    }

    /// 每個檔都沒變、也沒有後來多出來的。
    fn untouched(&self, made: &Path) -> bool {
        let files: HashSet<&Path> = self.files.iter().map(|f| f.at.as_path()).collect();
        let folders: HashSet<&Path> = self.folders.iter().map(PathBuf::as_path).collect();
        let known_only = |folder: &PathBuf| {
            let Ok(path) = identity::verbatim(folder) else {
                return false;
            };
            let Ok(entries) = fs::read_dir(path) else {
                return false;
            };
            entries.into_iter().all(|entry| {
                entry.is_ok_and(|entry| {
                    let at = folder.join(entry.file_name());
                    files.contains(at.as_path()) || folders.contains(at.as_path())
                })
            })
        };
        self.folders.iter().all(known_only)
            && self
                .files
                .iter()
                .all(|f| matches!(unchanged(f, &self.placed(made, &f.at)), Ok(Some(_))))
    }
}

/// 原檔沒能全部拿掉。
pub(super) struct Left {
    /// 第一個原因。
    pub(super) why: String,
    /// 已經丟進資源回收筒的原檔。
    pub(super) binned: Vec<PathBuf>,
    /// 還在原位的。
    pub(super) kept: Vec<PathBuf>,
}

/// `Some`：還是放下當時那一個，可以拿掉。`None`：已經不在，或就是放好的那一份。
fn unchanged(file: &Recorded, made: &Path) -> Result<Option<identity::Stamp>, String> {
    let path = identity::verbatim(&file.at).map_err(|e| e.message)?;
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fm_core::t!(win::error::at_path(file.at.display(), e))),
    }
    let now = identity::stamp(&file.at).map_err(|e| e.message)?;
    // 原位置指到的就是放好的那一份（同一個地方的另一種寫法）：不可以動。
    if identity::stamp(made).is_ok_and(|placed| now.id.is_some() && placed.id == now.id) {
        return Ok(None);
    }
    let same = !now.folder
        && !now.link
        && (file.id.is_none() || now.id == file.id)
        && now.size == file.size
        && now.modified == file.modified;
    if !same {
        return Err(fm_core::t!(win::drop::changed_after(&file.at.display())));
    }
    Ok(Some(now))
}

fn recycle(path: &Path, stamp: identity::Stamp, context: &Context) -> Result<(), String> {
    let item = Known {
        path: path.to_path_buf(),
        stamp,
    };
    match act::recycle(&item, context) {
        Ok(_) => Ok(()),
        Err(ItemResult::Failed(failure)) => Err(fm_core::t!(win::error::at_path(
            path.display(),
            failure.message
        ))),
        Err(ItemResult::Uncertain(why)) => Err(why),
        Err(_) => Err(fm_core::t!(win::drop::not_binned(&path.display()))),
    }
}

fn key(path: &Path) -> PathBuf {
    identity::plain(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 記住暫存資料夾裡的每一份是從哪裡來的。
pub(super) fn remember(shared: &Shared, origins: Vec<(PathBuf, Origin)>) {
    let mut kept = shared
        .origins
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for (staged, origin) in origins {
        kept.insert(key(&staged), Arc::new(origin));
    }
}

pub(super) fn find(shared: &Shared, staged: &Path) -> Option<Arc<Origin>> {
    shared
        .origins
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key(staged))
        .cloned()
}

pub(super) fn forget(shared: &Shared, staging: &Path) {
    let staging = key(staging);
    shared
        .origins
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|staged, _| !staged.starts_with(&staging));
}
