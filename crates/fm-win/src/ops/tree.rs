//! 掃資料夾：大小、連結、清單（用來確認複製完整、復原前有沒有被改過）。只讀。
//!
//! 不跟著連結走。任何一層讀不到就整個失敗，不拿殘缺的清單做決定。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA,
};
use windows::core::PCWSTR;

use super::identity;
use crate::error;
use crate::path::{from_wide, wide};

/// 清單裡的一筆。資料夾只記有沒有，不記時間。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub folder: bool,
    pub size: u64,
    pub modified: u64,
}

pub(crate) type Manifest = BTreeMap<PathBuf, Item>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Tree {
    pub files: usize,
    pub bytes: u64,
    pub links: usize,
    pub first_link: Option<PathBuf>,
    /// 名稱結尾有空白或點的項目數。
    pub odd_names: usize,
    /// 最長的完整路徑（UTF-16 單位）。
    pub longest: usize,
    pub manifest: Manifest,
}

fn length(path: &Path) -> usize {
    path.as_os_str().to_string_lossy().encode_utf16().count()
}

/// `root` 是一般寫法的資料夾。`cancelled` 回 true 就停手。
pub(crate) fn scan(root: &Path, cancelled: &dyn Fn() -> bool) -> Result<Tree, FmError> {
    let base = identity::verbatim(root)?;
    let mut tree = Tree {
        longest: length(root),
        ..Tree::default()
    };
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        if cancelled() {
            return Err(error::new(
                ErrorKind::Other,
                fm_core::t!(win::ops::check_cancelled),
            ));
        }
        let folder = if relative.as_os_str().is_empty() {
            base.clone()
        } else {
            base.join(&relative)
        };
        for entry in fs::read_dir(&folder).map_err(|e| error::from_io(&e))? {
            let entry = entry.map_err(|e| error::from_io(&e))?;
            let meta = entry.metadata().map_err(|e| error::from_io(&e))?;
            let name: OsString = entry.file_name();
            let child = relative.join(&name);
            tree.longest = tree.longest.max(length(root) + 1 + length(&child));
            if name.to_string_lossy().ends_with([' ', '.']) {
                tree.odd_names += 1;
            }
            if meta.file_type().is_symlink() {
                tree.links += 1;
                tree.first_link.get_or_insert_with(|| root.join(&child));
                continue;
            }
            let item = if meta.is_dir() {
                pending.push(child.clone());
                Item {
                    folder: true,
                    size: 0,
                    modified: 0,
                }
            } else {
                tree.files += 1;
                tree.bytes += meta.len();
                Item {
                    folder: false,
                    size: meta.len(),
                    modified: meta.last_write_time(),
                }
            };
            tree.manifest.insert(child, item);
        }
    }
    Ok(tree)
}

/// `source` 的每一筆在 `copy` 都有、大小相同。回傳缺了幾個檔案。
pub(crate) fn missing(source: &Manifest, copy: &Manifest) -> usize {
    source
        .iter()
        .filter(|(path, item)| {
            !copy
                .get(*path)
                .is_some_and(|c| c.folder == item.folder && c.size == item.size)
        })
        .count()
}

/// 除了主要內容與 `Zone.Identifier` 之外還有沒有別的資料流。
pub(crate) fn has_extra_streams(file: &Path) -> bool {
    let Ok(path) = identity::verbatim(file) else {
        return false;
    };
    let path = wide(path);
    let mut data = WIN32_FIND_STREAM_DATA::default();
    // SAFETY: path 以 0 結尾；data 是 FindStreamInfoStandard 要求的結構。
    let Ok(handle) = (unsafe {
        FindFirstStreamW(
            PCWSTR(path.as_ptr()),
            FindStreamInfoStandard,
            (&raw mut data).cast(),
            None,
        )
    }) else {
        return false;
    };
    let mut extra = false;
    loop {
        let name = from_wide(&data.cStreamName).to_string_lossy().into_owned();
        if name != "::$DATA" && !name.eq_ignore_ascii_case(":Zone.Identifier:$DATA") {
            extra = true;
            break;
        }
        // SAFETY: handle 有效；data 可寫。
        if unsafe { FindNextStreamW(handle, (&raw mut data).cast()) }.is_err() {
            break;
        }
    }
    // SAFETY: handle 來自成功的 FindFirstStreamW，只關這一次。
    let _ = unsafe { FindClose(handle) };
    extra
}
