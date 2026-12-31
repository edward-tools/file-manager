//! 下載紀錄 `downloads.json`（在設定資料夾）。網址只在這裡；完成後拿掉。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fm_core::download::{Connections, Item, ItemExtra, ItemState, SortFolders};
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
    /// 解壓、定時、要不要登入（登入資料本身只在記憶體）。
    #[serde(default)]
    pub extra: ItemExtra,
    /// 依類型分資料夾；決定好資料夾之前才用得到。
    #[serde(default)]
    pub sort: Option<SortFolders>,
    /// 剛換過網址，接下去之前要核對。
    #[serde(default)]
    pub retarget: bool,
    /// 使用者決定照樣接。
    #[serde(default)]
    pub accept: bool,
    /// AI 要求的下載（見 `NewDownload::ai`）。
    #[serde(default)]
    pub ai: Option<fm_core::download::AiTarget>,
}

impl Record {
    /// 給畫面的一項：說明照目前語言。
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
            extra: self.extra,
        }
        .render()
    }
}

/// 讀紀錄。讀不懂就把舊檔另存起來（不覆蓋、不刪），回空清單與說明。
pub fn load(state_dir: &Path) -> (Vec<Record>, Option<String>) {
    let path = state_dir.join("downloads.json");
    let text = match fs::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(e) => return (Vec::new(), Some(fm_core::t!(dl::cant_read_records(e)))),
    };
    let parsed = serde_json::from_slice::<Vec<serde_json::Value>>(&text).and_then(|all| {
        all.into_iter()
            .map(|mut value| {
                fm_core::download::coded(&mut value);
                serde_json::from_value::<Record>(value)
            })
            .collect::<Result<Vec<_>, _>>()
    });
    match parsed {
        Ok(mut records) => {
            records.iter_mut().for_each(settle);
            (records, None)
        }
        Err(_) => {
            let kept = keep_aside(state_dir, &text);
            let message = fm_core::t!(dl::records_broken(kept));
            (Vec::new(), Some(message))
        }
    }
}

/// 上次沒做完的一律當成暫停，不自動繼續；定時的保留排程（引擎再看時間）。
fn settle(record: &mut Record) {
    let scheduled = record.extra.when.is_some() && !(record.single && record.done > 0);
    if scheduled
        && matches!(
            record.state,
            ItemState::Queued
                | ItemState::Running
                | ItemState::Waiting { .. }
                | ItemState::Checking
        )
    {
        record.state = ItemState::Queued;
    } else if matches!(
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
    fm_core::t!(dl::not_kept).into()
}

/// 先寫暫存檔再改名，中途中斷不會留下半份紀錄。
pub fn save(state_dir: &Path, records: &[Record]) -> io::Result<()> {
    let mut stored = Vec::with_capacity(records.len());
    for record in records {
        let mut value = serde_json::to_value(record)?;
        fm_core::download::readable(&mut value);
        stored.push(value);
    }
    let temp = state_dir.join("downloads.json.tmp");
    let mut file = fs::File::create(&temp)?;
    io::Write::write_all(&mut file, &serde_json::to_vec(&stored)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, state_dir.join("downloads.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fm_core::download::Note;
    use fm_core::i18n::{Lang, pin};

    /// 舊版看得到的是寫下時的字；新版照代號用目前語言。
    #[test]
    fn saved_records_keep_readable_text_beside_the_codes() {
        let dir = std::env::temp_dir().join(format!("fm-dl-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let record: Record = serde_json::from_value(serde_json::json!({
            "id": "a", "url": "http://127.0.0.1/f", "folder": "C:\\x", "connections": "auto",
            "sha256": null, "files": null, "name": "f", "host": "127.0.0.1", "file": null,
            "state": {"failed": {"message": Note::BadSha.code()}}, "done": 0, "total": null,
            "single": false, "plain": true, "note": Note::DiskFull.code(),
        }))
        .unwrap();
        save(&dir, std::slice::from_ref(&record)).unwrap();
        let text = fs::read(dir.join("downloads.json")).unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&text).unwrap();
        let words = fm_core::download::render(&Note::DiskFull.code());
        assert_eq!(stored[0]["note"], words.as_str());
        let words = fm_core::download::render(&Note::BadSha.code());
        assert_eq!(stored[0]["state"]["failed"]["message"], words.as_str());

        let (loaded, trouble) = load(&dir);
        assert_eq!(trouble, None);
        assert_eq!(loaded[0].note, record.note);
        assert_eq!(loaded[0].state, record.state);
        let _en = pin(Lang::En);
        assert_eq!(
            loaded[0].item(0, 0).note.unwrap(),
            fm_core::download::render(&Note::DiskFull.code())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
