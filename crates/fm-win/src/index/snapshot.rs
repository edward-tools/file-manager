//! 快照檔：設定資料夾的 `index\names.fmi`。整個 Windows 層只有這裡與 `ops` 可以寫檔。
//!
//! 先寫暫存檔再改名；多開時用獨占的鎖定檔決定誰寫。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use fm_index::Tree;

const NAME: &str = "names.fmi";
const TEMPORARY: &str = "names.tmp";
const LOCK: &str = "writer.lock";

/// 讀不到、壞掉、版本不同都當作沒有。
pub(super) fn load(folder: &Path) -> Vec<Tree> {
    fs::read(folder.join(NAME))
        .ok()
        .and_then(|data| fm_index::decode(&data))
        .unwrap_or_default()
}

/// 持有期間只有這個行程會寫。
pub(super) struct Writer {
    _lock: File,
}

impl Writer {
    /// 別人正在寫就回 `None`。
    pub(super) fn claim(folder: &Path) -> Option<Self> {
        fs::create_dir_all(folder).ok()?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(folder.join(LOCK))
            .ok()?;
        Some(Self { _lock: lock })
    }

    /// 暫存檔名固定：只有一個寫的人，上次失敗留下的會被蓋掉。
    pub(super) fn save(&self, folder: &Path, data: &[u8]) -> std::io::Result<()> {
        let temporary = folder.join(TEMPORARY);
        let mut file = File::create(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, folder.join(NAME))
    }
}
