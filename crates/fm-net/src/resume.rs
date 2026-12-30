//! 接著傳需要記得的事：半檔對應的來源大小與時間、資料夾或「保留兩者」實際用的名稱
//! （頂層的項目，以及併資料夾時裡面的）。
//! 存在狀態資料夾的 `net-resume.json`，只有名稱、路徑與大小，沒有任何帳密。
//!
//! 好幾個視窗（各自的 `fm-net.exe`）共用這個檔：改的時候「鎖住 → 重讀 → 改一筆 → 換檔」。
//! 同一個目的地同時只准一個傳輸寫（[`Resume::claim`]），跨視窗也一樣。

use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pool::lock;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// 來源的大小與修改時間（半檔）。
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub modified: i64,
    /// 半檔的檔名；頂層項目則是實際用的目的地名稱。
    #[serde(default)]
    pub name: String,
}

const MOST: usize = 5000;
/// 關掉最後一個控制代碼時自動刪檔。
const DELETE_ON_CLOSE: u32 = 0x0400_0000;

type Stamp = Option<(SystemTime, u64)>;

#[derive(Default)]
struct Cache {
    records: BTreeMap<String, Record>,
    stamp: Stamp,
}

pub struct Resume {
    file: Option<PathBuf>,
    cache: Mutex<Cache>,
}

/// 「這個目的地正在寫」。丟掉就放開。
pub struct Claim(#[allow(dead_code)] fs::File);

pub fn key(parts: &[&str]) -> String {
    parts.join("\u{1}")
}

/// 頂層一項裡「兩個都留」寫出的名稱，都放在這個開頭底下。
pub fn copies_of(site: &str, direction: &str, into: &str, top: &str) -> String {
    key(&["copy", site, direction, into, top, ""])
}

/// `source` 傳進 `folder` 時實際用的名稱。
pub fn copy_key(copies: &str, source: &str, folder: &str) -> String {
    format!("{copies}{}", key(&[source, folder]))
}

/// 短雜湊：放進半檔名，來源換版本、連到別台主機、換目的地都會是不同的名稱。
pub fn tag(parts: &[&str]) -> String {
    Sha256::digest(key(parts))
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn stamp(file: &Path) -> Stamp {
    let meta = fs::metadata(file).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn read(file: &Path) -> BTreeMap<String, Record> {
    fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Resume {
    /// `None` 只記在記憶體。
    pub fn open(state_dir: Option<PathBuf>) -> Self {
        Self {
            file: state_dir.map(|d| d.join("net-resume.json")),
            cache: Mutex::default(),
        }
    }

    pub fn get(&self, key: &str) -> Option<Record> {
        let mut cache = lock(&self.cache);
        if let Some(file) = &self.file {
            let now = stamp(file);
            if now != cache.stamp {
                cache.records = read(file);
                cache.stamp = now;
            }
        }
        cache.records.get(key).cloned()
    }

    pub fn put(&self, key: String, record: Record) {
        self.put_all(vec![(key, record)]);
    }

    /// 一次寫好幾筆：只換一次檔。
    pub fn put_all(&self, new: Vec<(String, Record)>) {
        if new.is_empty() {
            return;
        }
        self.change(|records| {
            records.extend(new);
            while records.len() > MOST {
                records.pop_first();
            }
            true
        });
    }

    pub fn remove(&self, key: &str) {
        if self.get(key).is_some() {
            self.change(|records| records.remove(key).is_some());
        }
    }

    pub fn remove_prefix(&self, prefix: &str) {
        self.change(|records| {
            let before = records.len();
            records.retain(|key, _| !key.starts_with(prefix));
            records.len() != before
        });
    }

    /// 寫不進去只是下次不能接著傳，不算錯。
    fn change(&self, edit: impl FnOnce(&mut BTreeMap<String, Record>) -> bool) {
        let mut cache = lock(&self.cache);
        let Some(file) = &self.file else {
            edit(&mut cache.records);
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        // 別的視窗可能正在改：鎖住之後才重讀。
        let held = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(file.with_extension("lock"))
            .and_then(|f| f.lock().map(|()| f));
        cache.records = read(file);
        if edit(&mut cache.records)
            && held.is_ok()
            && let Ok(text) = serde_json::to_vec(&cache.records)
        {
            let fresh = file.with_extension(format!("{}.new", std::process::id()));
            if fs::write(&fresh, text).is_ok() {
                let _ = fs::rename(&fresh, file);
            }
        }
        cache.stamp = stamp(file);
    }

    /// 佔住一個目的地；別的傳輸（同一個或另一個視窗）正在寫就回 `None`。
    /// 用「不分享、關掉就刪」的小檔當旗子，行程當掉也不會卡住。
    pub fn claim(&self, parts: &[&str]) -> Option<Claim> {
        let folder = self
            .file
            .as_ref()
            .and_then(|f| f.parent())
            .map_or_else(
                || std::env::temp_dir().join(format!("fm-net-{}", std::process::id())),
                Path::to_path_buf,
            )
            .join("net-busy");
        fs::create_dir_all(&folder).ok()?;
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .custom_flags(DELETE_ON_CLOSE)
            .open(folder.join(tag(parts)))
            .ok()
            .map(Claim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("fmnet-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn two_windows_do_not_overwrite_each_other() {
        let folder = folder("resume");
        let (a, b) = (
            Resume::open(Some(folder.clone())),
            Resume::open(Some(folder.clone())),
        );
        let record = |name: &str| Record {
            name: name.into(),
            ..Record::default()
        };
        a.put("a".into(), record("1"));
        b.put("b".into(), record("2"));
        a.put("c".into(), record("3"));
        b.remove("a");
        for view in [&a, &b, &Resume::open(Some(folder.clone()))] {
            assert_eq!(view.get("a"), None);
            assert_eq!(view.get("b"), Some(record("2")));
            assert_eq!(view.get("c"), Some(record("3")));
        }
        let held = a.claim(&["x"]).unwrap();
        assert!(b.claim(&["x"]).is_none() && a.claim(&["x"]).is_none());
        assert!(b.claim(&["y"]).is_some());
        drop(held);
        assert!(b.claim(&["x"]).is_some());
        fs::remove_dir_all(&folder).unwrap();
    }
}
