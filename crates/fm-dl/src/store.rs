//! 下載紀錄 `downloads.json`（在設定資料夾）。網址只在這裡；完成後拿掉。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fm_core::download::{Connections, Item, ItemState};
use serde::{Deserialize, Serialize};

use crate::disk::{self, FileId};

/// 目的資料夾裡這個下載自己建立的兩個檔。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// 暫存檔名；進度檔是它加 `.json`。
    pub temp: String,
    pub temp_id: FileId,
    pub progress_id: FileId,
    /// 完成時要用的檔名。
    pub name: String,
}

impl Files {
    pub fn progress_name(&self) -> String {
        format!("{}.json", self.temp)
    }

    /// 刪掉暫存檔與進度檔。只刪檔案 ID 對得上的；對不上的是別人的檔，不動。
    pub fn discard(&self, folder: &Path) {
        for (name, id) in [
            (self.temp.clone(), self.temp_id),
            (self.progress_name(), self.progress_id),
        ] {
            if let Ok(file) = disk::open_same(&folder.join(name), id) {
                let _ = disk::delete(file);
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub url: String,
    pub folder: PathBuf,
    pub connections: Connections,
    pub sha256: Option<String>,
    pub files: Option<Files>,
    pub name: String,
    pub host: String,
    pub file: Option<PathBuf>,
    pub state: ItemState,
    pub done: u64,
    pub total: Option<u64>,
    pub single: bool,
    pub plain: bool,
    pub note: Option<String>,
    /// 使用者答應過：拿到網頁也照樣存。
    #[serde(default)]
    pub web_ok: bool,
}

impl Record {
    pub fn item(&self, bytes_per_second: u64, connections: u8) -> Item {
        Item {
            id: self.id.clone(),
            name: self.name.clone(),
            host: self.host.clone(),
            folder: self.folder.clone(),
            file: self.file.clone(),
            state: self.state.clone(),
            done: self.done,
            total: self.total,
            bytes_per_second,
            connections,
            single: self.single,
            plain: self.plain,
            note: self.note.clone(),
            // 網址驗不過的紀錄不留網址。
            retryable: !self.url.is_empty(),
        }
    }
}

/// 讀紀錄。讀不懂就把舊檔另存起來（不覆蓋、不刪），回空清單與說明。
pub fn load(state_dir: &Path) -> (Vec<Record>, Option<String>) {
    let path = state_dir.join("downloads.json");
    let text = match fs::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(e) => return (Vec::new(), Some(format!("讀不到下載紀錄：{e}"))),
    };
    match serde_json::from_slice::<Vec<Record>>(&text) {
        Ok(mut records) => {
            records.iter_mut().for_each(settle);
            (records, None)
        }
        Err(_) => {
            let kept = keep_aside(state_dir, &text);
            let message = format!("下載紀錄壞了，舊的另存為 {kept}。");
            (Vec::new(), Some(message))
        }
    }
}

/// 上次沒做完的一律當成暫停，不自動繼續。
fn settle(record: &mut Record) {
    if matches!(
        record.state,
        ItemState::Queued
            | ItemState::Running
            | ItemState::Waiting { .. }
            | ItemState::Checking
            | ItemState::Unknown(_)
    ) {
        record.state = ItemState::Paused;
    }
}

fn keep_aside(state_dir: &Path, text: &[u8]) -> String {
    for n in 1..100 {
        let name = format!("downloads.bad{n}.json");
        let created = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(state_dir.join(&name));
        if let Ok(mut file) = created {
            let _ = io::Write::write_all(&mut file, text);
            return name;
        }
    }
    "（沒有存成）".into()
}

/// 先寫暫存檔再改名，中途中斷不會留下半份紀錄。
pub fn save(state_dir: &Path, records: &[Record]) -> io::Result<()> {
    let temp = state_dir.join("downloads.json.tmp");
    let mut file = fs::File::create(&temp)?;
    io::Write::write_all(&mut file, &serde_json::to_vec(records)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, state_dir.join("downloads.json"))
}
