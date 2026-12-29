//! 進度檔 `檔名.fmdl.json`：兩個固定位置輪流寫，各帶檢查碼。
//! 寫到一半被中斷，另一份仍然完整；不需要改名或覆蓋別的檔。

use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::disk::{Disk, FileId};
use crate::headers::Validator;
use crate::plan::Range;

const SLOT: usize = 32 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub seq: u64,
    /// 暫存檔的檔案 ID；續傳前要對得上。
    pub temp: Option<FileId>,
    pub total: Option<u64>,
    pub validator: Option<Validator>,
    /// 已經寫進磁碟的區間。
    pub done: Vec<Range>,
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn encode(progress: &Progress) -> io::Result<Vec<u8>> {
    let mut progress = progress.clone();
    loop {
        let json = serde_json::to_string(&progress)?;
        let text = format!("{}\n{json}\n", digest(&json));
        if text.len() <= SLOT {
            return Ok(text.into_bytes());
        }
        // 碎片多到放不下時丟掉後面的（只是多下載一次）。
        progress.done.truncate(progress.done.len() / 2);
    }
}

/// 建立進度檔時先佔好空間，磁碟滿了也還能更新。
pub fn prepare(file: &File) -> io::Result<()> {
    file.set_len(2 * SLOT as u64)
}

/// 呼叫前資料必須已經刷到磁碟。
pub fn save(disk: &dyn Disk, file: &File, progress: &Progress) -> io::Result<()> {
    let bytes = encode(progress)?;
    let offset = (progress.seq % 2) * SLOT as u64;
    disk.write_at(file, offset, &bytes)?;
    file.sync_data()
}

fn read_slot(file: &File, index: u64) -> Option<Progress> {
    let mut buffer = vec![0u8; SLOT];
    let mut filled = 0;
    while filled < SLOT {
        let read = file
            .seek_read(&mut buffer[filled..], index * SLOT as u64 + filled as u64)
            .ok()?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    let mut lines = buffer[..filled].split(|&b| b == b'\n');
    let sum = std::str::from_utf8(lines.next()?).ok()?;
    let json = std::str::from_utf8(lines.next()?).ok()?;
    (digest(json) == sum)
        .then(|| serde_json::from_str(json).ok())
        .flatten()
}

/// 兩份裡比較新且完好的那一份。
pub fn load(file: &File) -> Option<Progress> {
    [read_slot(file, 0), read_slot(file, 1)]
        .into_iter()
        .flatten()
        .max_by_key(|p| p.seq)
}
