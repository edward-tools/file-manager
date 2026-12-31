//! 資源回收筒：會不會真的進得去。這是「丟掉」的主要把關（實測 2：Windows 的旗標靠不住）。
//!
//! `judge` 是純邏輯；`facts` 只讀登錄檔與磁碟資訊，不改任何設定。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::PCWSTR;

use crate::error;
use crate::path::{from_wide, wide};

const DRIVE_FIXED: u32 = 3;
/// 進回收筒要保留原路徑，超過 Windows 傳統上限的進不去。
pub(crate) const LONGEST_PATH: usize = 259;
/// 讀不到上限時，超過這個大小就擋。
const UNKNOWN_LIMIT: u64 = 1 << 30;

#[derive(Clone, Debug, Default)]
pub(crate) struct BinFacts {
    pub network: bool,
    /// 固定式磁碟且找得到磁碟區。
    pub has_bin: bool,
    /// 設成不經回收筒直接刪除。
    pub deletes_directly: bool,
    /// 上限（位元組）；讀不到是 `None`。
    pub capacity: Option<u64>,
    /// 回收筒裡已經有的大小。
    pub used: u64,
}

fn no(message: impl Into<String>) -> FmError {
    error::new(ErrorKind::NotRecyclable, message)
}

/// `earlier`：同一次動作裡排在前面、也要丟的總大小。
/// `Ok(true)` 表示進得去，但 Windows 會清掉舊項目。
pub(crate) fn judge(
    facts: &BinFacts,
    size: u64,
    earlier: u64,
    longest: usize,
) -> Result<bool, FmError> {
    if facts.network {
        return Err(no(fm_core::t!(win::bin::network)));
    }
    if !facts.has_bin {
        return Err(no(fm_core::t!(win::bin::no_bin)));
    }
    if facts.deletes_directly {
        return Err(no(fm_core::t!(win::bin::set_to_delete)));
    }
    if longest > LONGEST_PATH {
        return Err(no(fm_core::t!(win::bin::path_too_long)));
    }
    let Some(capacity) = facts.capacity else {
        if earlier.saturating_add(size) > UNKNOWN_LIMIT {
            return Err(no(fm_core::t!(win::bin::unknown_limit)));
        }
        return Ok(false);
    };
    if size > capacity {
        return Err(no(fm_core::t!(win::bin::over_limit)));
    }
    if earlier.saturating_add(size) > capacity {
        return Err(no(fm_core::t!(win::bin::over_total)));
    }
    Ok(facts.used.saturating_add(earlier).saturating_add(size) > capacity)
}

fn registry_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (key, value) = (wide(key), wide(value));
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: 字串以 0 結尾；data 與 size 是對應的輸出緩衝區；只讀取。
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(data)
}

/// 群組原則停用回收筒。
fn policy_disables() -> bool {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .any(|root| registry_dword(root, key, "NoRecycleFiles") == Some(1))
}

/// 磁碟區根目錄（含掛接點）。
fn volume_root(path: &Path) -> Option<Vec<u16>> {
    let path = wide(path);
    let mut root = vec![0u16; 1024];
    // SAFETY: path 以 0 結尾；root 長度由切片帶入。
    unsafe { GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root) }.ok()?;
    Some(root)
}

/// `{磁碟區 GUID}`。
fn volume_guid(root: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    // SAFETY: root 以 0 結尾；name 長度由切片帶入。
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name) }.ok()?;
    let name = from_wide(&name).into_string().ok()?;
    let start = name.find('{')?;
    let end = name.find('}')?;
    Some(name[start..=end].to_string())
}

/// 測試注入的數值：（資料夾，上限，已用量）。
static PRETEND: Mutex<Vec<(PathBuf, u64, u64)>> = Mutex::new(Vec::new());

/// 測試用：讓某個資料夾底下的判斷以為回收筒比較滿，不必真的塞滿。
/// 只能往嚴格的方向改（上限取小、用量取大），不可能讓原本不能丟的變成能丟。
pub fn pretend_recycle_bin(folder: &Path, capacity: u64, used: u64) {
    let mut pretend = PRETEND.lock().unwrap_or_else(PoisonError::into_inner);
    pretend.push((folder.to_path_buf(), capacity, used));
}

/// 測試用的假回收筒：（資料夾，丟到哪裡）。
static STAND_IN: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

/// 測試用：`under` 底下的東西丟掉時搬進 `bin`（同一顆磁碟），不碰使用者的回收筒。
pub fn stand_in_bin(under: &Path, bin: &Path) {
    let mut all = STAND_IN.lock().unwrap_or_else(PoisonError::into_inner);
    all.push((under.to_path_buf(), bin.to_path_buf()));
}

/// `path` 用假回收筒的話，要搬到的位置。
pub(crate) fn stand_in(path: &Path) -> Option<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let all = STAND_IN.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, bin) = all
        .iter()
        .find(|(under, _)| fm_core::fileops::is_under(path, under))?;
    Some(bin.join(format!("$R{}", NEXT.fetch_add(1, Ordering::Relaxed))))
}

/// Windows 算回收筒用量要把裡面整個看一遍，項目越多越慢；每丟一個都問一次，
/// 幾千個就要好幾分鐘。這麼久之內沿用上次問到的，加上這之後自己丟進去的。
const USED_FOR: Duration = Duration::from_secs(1);

struct Used {
    at: Instant,
    used: u64,
    /// 問的時候這次動作已經丟進去多少。
    binned: u64,
}

thread_local! {
    static USED: RefCell<HashMap<String, Used>> = RefCell::default();
}

/// 忘掉問到的用量：一次動作的開始與結束，或丟進去多少算不準的時候。
pub(crate) fn forget_used() {
    USED.with_borrow_mut(HashMap::clear);
}

fn used_now(guid: &str, root: &[u16], binned: u64) -> u64 {
    USED.with_borrow_mut(|seen| {
        if let Some(last) = seen.get(guid)
            && last.at.elapsed() < USED_FOR
            && binned >= last.binned
        {
            return last.used.saturating_add(binned - last.binned);
        }
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: root 以 0 結尾；info 大小正確。只查詢，不清空。
        let asked = unsafe { SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info) };
        if asked.is_err() {
            return 0;
        }
        let size = info.i64Size;
        let used = size.max(0) as u64;
        let at = Instant::now();
        seen.insert(guid.to_string(), Used { at, used, binned });
        used
    })
}

/// `folder` 是要丟的項目所在的資料夾（一般寫法）。`network` 由呼叫端判斷。
/// `binned`：這次動作已經丟進這個磁碟區的大小。
pub(crate) fn facts(folder: &Path, network: bool, binned: u64) -> BinFacts {
    let mut facts = real_facts(folder, network, binned);
    let pretend = PRETEND.lock().unwrap_or_else(PoisonError::into_inner);
    for (under, capacity, used) in pretend.iter() {
        if fm_core::fileops::is_under(folder, under) {
            facts.capacity = facts.capacity.map(|real| real.min(*capacity));
            facts.used = facts.used.max(*used);
        }
    }
    facts
}

fn real_facts(folder: &Path, network: bool, binned: u64) -> BinFacts {
    let mut facts = BinFacts {
        network,
        ..BinFacts::default()
    };
    if network {
        return facts;
    }
    let Some(root) = volume_root(folder) else {
        return facts;
    };
    // SAFETY: root 以 0 結尾。
    let fixed = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_FIXED;
    let Some(guid) = volume_guid(&root).filter(|_| fixed) else {
        return facts;
    };
    facts.has_bin = true;
    let key =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}");
    facts.deletes_directly =
        policy_disables() || registry_dword(HKEY_CURRENT_USER, &key, "NukeOnDelete") == Some(1);
    facts.capacity = registry_dword(HKEY_CURRENT_USER, &key, "MaxCapacity")
        .map(|megabytes| u64::from(megabytes) << 20);
    facts.used = used_now(&guid, &root, binned);
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> BinFacts {
        BinFacts {
            has_bin: true,
            capacity: Some(100),
            used: 50,
            ..BinFacts::default()
        }
    }

    #[test]
    fn only_what_fits_goes_in() {
        assert!(!judge(&normal(), 10, 0, 10).unwrap());
        assert!(judge(&normal(), 60, 0, 10).unwrap(), "會清掉舊項目");
        let refused = |facts: &BinFacts, size, earlier, longest| {
            judge(facts, size, earlier, longest).is_err_and(|e| e.kind == ErrorKind::NotRecyclable)
        };
        assert!(refused(&normal(), 101, 0, 10));
        assert!(refused(&normal(), 60, 60, 10), "同一批不可以互相擠掉");
        assert!(refused(&normal(), 1, 0, LONGEST_PATH + 1));
        for facts in [
            BinFacts {
                network: true,
                ..normal()
            },
            BinFacts {
                has_bin: false,
                ..normal()
            },
            BinFacts {
                deletes_directly: true,
                ..normal()
            },
        ] {
            assert!(refused(&facts, 1, 0, 10));
        }
        let unknown = BinFacts {
            capacity: None,
            ..normal()
        };
        assert!(!judge(&unknown, UNKNOWN_LIMIT, 0, 10).unwrap());
        assert!(refused(&unknown, UNKNOWN_LIMIT + 1, 0, 10));
    }
}
