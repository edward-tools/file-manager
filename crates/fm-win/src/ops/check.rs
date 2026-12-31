//! 準備與動手前共用的檢查。只讀。

use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError};
use fm_core::ops::{Side, Target};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW};
use windows::core::PCWSTR;

use super::bin::{self, BinFacts};
use super::identity::{self, Stamp};
use super::step::{Known, PerVolume};
use super::tree;
use crate::error;
use crate::path::{self, wide};

pub(crate) type Cancelled<'a> = &'a dyn Fn() -> bool;

fn unsupported(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::Unsupported, message)
}

/// 路徑所在的資料夾；磁碟根目錄沒有。
pub(crate) fn parent(path: &Path) -> Result<&Path, FmError> {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty() && path.file_name().is_some())
        .ok_or_else(|| unsupported(fm_core::t!(win::ops::not_the_root)))
}

/// 畫面上那一列現在還是同一個。
pub(crate) fn target(target: &Target) -> Result<Known, FmError> {
    let path = identity::shell_safe(&target.path)?;
    parent(&path)?;
    let stamp = identity::stamp(&path)?;
    if target.id.is_some() && target.id != stamp.id {
        return Err(identity::changed());
    }
    Ok(Known { path, stamp })
}

/// 目的資料夾。
pub(crate) fn folder(path: &Path) -> Result<Known, FmError> {
    let path = identity::shell_safe(path)?;
    let stamp = identity::stamp_folder(&path)?;
    Ok(Known { path, stamp })
}

/// 網路位置（含對應磁碟、指到網路的連結）。
pub(crate) fn is_network(folder: &Path) -> bool {
    let real = identity::final_path(folder).unwrap_or_else(|_| folder.to_path_buf());
    path::server_key(&real).is_network() || path::server_key(folder).is_network()
}

/// 能進資源回收筒的話，回傳大小與「會不會清掉舊的」。
/// `earlier` 是同一磁碟區排在前面、還沒丟的。
pub(crate) fn recyclable(
    item: &Known,
    earlier: u64,
    cancelled: Cancelled,
) -> Result<(u64, bool), FmError> {
    inspect(item, earlier, 0, false, cancelled)
}

/// 動手時用：`binned` 是這次動作已經丟進去的，回收筒的用量裡已經有了。
pub(crate) fn recyclable_after(
    item: &Known,
    binned: &PerVolume,
    cancelled: Cancelled,
) -> Result<(u64, bool), FmError> {
    recyclable_behind(item, binned, &PerVolume::new(), cancelled)
}

/// 整批丟時用：`pending` 是同一批排在前面、還沒丟的，回收筒的用量裡還沒有。
pub(crate) fn recyclable_behind(
    item: &Known,
    binned: &PerVolume,
    pending: &PerVolume,
    cancelled: Cancelled,
) -> Result<(u64, bool), FmError> {
    let of = |sizes: &PerVolume| sizes.get(&item.volume()).copied().unwrap_or(0);
    inspect(item, of(binned), of(pending), true, cancelled)
}

/// `item` 所在回收筒現在的狀況；`binned` 是這次動作已經丟進去的。
pub(crate) fn bin_facts(item: &Known, binned: u64) -> Result<BinFacts, FmError> {
    let folder = parent(&item.path)?;
    let real = identity::final_path(folder).and_then(|p| identity::plain(&p))?;
    Ok(bin::facts(&real, is_network(folder), binned))
}

/// 這個資料夾裡的東西一律進不了回收筒的原因。
pub(crate) fn no_bin_in(folder: &Path) -> Result<(), FmError> {
    let real = identity::final_path(folder).and_then(|p| identity::plain(&p))?;
    bin::judge(&bin::facts(&real, false, 0), 0, 0, 0).map(|_| ())
}

fn inspect(
    item: &Known,
    earlier: u64,
    pending: u64,
    in_used: bool,
    cancelled: Cancelled,
) -> Result<(u64, bool), FmError> {
    let folder = parent(&item.path)?;
    let network = is_network(folder);
    let real = identity::final_path(folder).and_then(|p| identity::plain(&p))?;
    let facts = bin::facts(&real, network, if in_used { earlier } else { 0 });
    // 網路、沒有回收筒的先擋掉，不必掃整個資料夾。
    bin::judge(&facts, 0, 0, 0)?;
    // 一定看現在的大小：準備之後變大的檔案，用舊的大小會判錯而永久刪除。
    let mut size = identity::stamp(&item.path)?.size;
    let mut longest = length(&item.path);
    if item.stamp.folder && !item.stamp.link {
        let tree = tree::scan(&item.path, cancelled)?;
        size = tree.bytes;
        longest = tree.longest;
    }
    if item.stamp.link {
        size = 0;
    }
    let mut purges = bin::judge(&facts, size, earlier.saturating_add(pending), longest)?;
    if in_used {
        // 這批加起來仍不可超過上限（上面擋過）；清不清舊的看現在的用量加還沒丟的，
        // 已經丟進去的在用量裡了，不重複加。
        purges = bin::judge(&facts, size, pending, longest)?;
    }
    Ok((size, purges))
}

/// 複製與跨磁碟搬移前掃一次：裡面有連結或處理不了的名稱就不做。
pub(crate) fn copyable(folder: &Path, cancelled: Cancelled) -> Result<tree::Tree, FmError> {
    let tree = tree::scan(folder, cancelled)?;
    if let Some(first) = &tree.first_link {
        return Err(unsupported(fm_core::t!(win::ops::has_links(
            tree.links,
            &first.display()
        ))));
    }
    if tree.odd_names > 0 {
        return Err(unsupported(fm_core::t!(win::ops::has_bad_names(
            tree.odd_names
        ))));
    }
    Ok(tree)
}

/// 資料夾不能放進自己或自己底下。
pub(crate) fn not_into_itself(source: &Known, into: &Path) -> Result<(), FmError> {
    if !source.stamp.folder || source.stamp.link {
        return Ok(());
    }
    let inside = match source.stamp.id {
        Some(id) => identity::lineage(into).contains(&id),
        None => {
            let real = identity::final_path(into)?;
            let source = identity::final_path(&source.path)?;
            real.to_string_lossy()
                .to_lowercase()
                .starts_with(&format!("{}\\", source.to_string_lossy().to_lowercase()))
                || real == source
        }
    };
    if inside {
        return Err(unsupported(fm_core::t!(win::ops::into_itself)));
    }
    Ok(())
}

/// Windows 傳統的路徑上限（不含結尾 0）。
pub(crate) const LONGEST_PATH: usize = 259;

pub(crate) fn length(path: &Path) -> usize {
    path.as_os_str().to_string_lossy().encode_utf16().count()
}

/// 複製引擎做不了超過上限的路徑（實測 6），做到一半才失敗不如一開始就不做。
/// `longest` 是來源裡最長的完整路徑。
pub(crate) fn engine_can_copy(source: &Path, longest: usize, into: &Path) -> Result<(), FmError> {
    let name = source.file_name().map_or(0, |n| length(Path::new(n)));
    let inside = longest.saturating_sub(length(source));
    let arriving = length(into) + 1 + name + inside;
    if longest > LONGEST_PATH || arriving > LONGEST_PATH {
        return Err(unsupported(fm_core::t!(win::ops::long_path)));
    }
    Ok(())
}

pub(crate) fn side(path: PathBuf, stamp: &Stamp) -> Side {
    Side {
        path,
        folder: stamp.folder,
        size: (!stamp.folder).then_some(stamp.size),
        modified: stamp.modified_time(),
    }
}

/// 可用空間；讀不到是 `None`。
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    let folder = wide(format!("{}\\", identity::verbatim(folder).ok()?.display()));
    let mut free = 0u64;
    // SAFETY: folder 以 0 結尾；free 是有效的輸出位置。
    unsafe { GetDiskFreeSpaceExW(PCWSTR(folder.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// 目的磁碟支不支援附加資料流。讀不到當成支援（不虛報警告）。
pub(crate) fn keeps_streams(folder: &Path) -> bool {
    const FILE_NAMED_STREAMS: u32 = 0x0004_0000;
    let Ok(real) = identity::final_path(folder) else {
        return true;
    };
    let Some(root) = real.ancestors().last() else {
        return true;
    };
    let root = wide(format!(
        "{}\\",
        root.display().to_string().trim_end_matches('\\')
    ));
    let mut flags = 0u32;
    // SAFETY: root 以 0 結尾；flags 是有效的輸出位置。
    let read = unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            None,
            None,
            Some(&mut flags),
            None,
        )
    };
    read.is_err() || flags & FILE_NAMED_STREAMS != 0
}
