//! 「查空間」上次的結果：只存資料夾的路徑與數字，放在設定資料夾的 `space\`，
//! 一次一個檔。下次查同一個資料夾時拿來比哪些變大。
//!
//! 每次都整個重算（資料夾的修改時間、變更日誌都看不出「一直開著、還在長大」的檔案，
//! 只補有變的會漏算），紀錄只用來比較。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 同一個資料夾最多留幾次。
const MOST: usize = 5;
/// 全部加起來最大。
const MOST_BYTES: u64 = 50 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scan {
    pub folder: String,
    /// 查的時間（Unix 秒）。
    pub at: i64,
    pub files: u64,
    pub size: u64,
    /// 底下每個資料夾：（相對路徑, 檔案數, 大小），都含子資料夾。
    pub folders: Vec<(String, u64, u64)>,
}

/// 新增或變大的資料夾。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grown {
    /// 相對路徑。
    pub folder: String,
    pub size: u64,
    /// `None`：上次沒有。
    pub before: Option<u64>,
}

fn home(config: &Path) -> PathBuf {
    config.join("space")
}

/// 紀錄檔名裡代表資料夾的那一段（FNV-1a，換版本也一樣）。
fn tag(folder: &str) -> String {
    let hash = folder
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

fn of_folder(file: &Path, tag: &str) -> bool {
    file.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.ends_with(tag))
}

/// 紀錄檔，舊的在前（檔名開頭是時間）。
fn records(config: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(home(config)) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, u64)> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.len())))
        .collect();
    found.sort();
    found
}

/// 同一個資料夾最近的那一次。
pub fn previous(config: &Path, folder: &str) -> Option<Scan> {
    let wanted = folder.to_lowercase();
    let tag = tag(folder);
    let mine = records(config)
        .into_iter()
        .filter(|(file, _)| of_folder(file, &tag));
    mine.rev().find_map(|(file, _)| {
        let scan: Scan = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        (scan.folder.to_lowercase() == wanted).then_some(scan)
    })
}

/// 記下這一次；同一個資料夾超過次數、或全部超過大小的舊紀錄刪掉。
pub fn keep(config: &Path, scan: &Scan) -> std::io::Result<()> {
    let folder = home(config);
    std::fs::create_dir_all(&folder)?;
    let data = serde_json::to_vec(scan)?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let tag = tag(&scan.folder);
    // 行程編號：兩個視窗同一毫秒存檔也不互蓋。
    let file = folder.join(format!("{millis:015}-{}-{tag}.json", std::process::id()));
    let part = file.with_extension("part");
    std::fs::write(&part, data)?;
    std::fs::rename(&part, &file)?;
    prune(config, &tag, MOST_BYTES);
    Ok(())
}

/// 刪不掉的留到下次，不讓這次存檔算失敗。
fn prune(config: &Path, tag: &str, most_bytes: u64) {
    let mut left = records(config);
    let mine = left.iter().filter(|(file, _)| of_folder(file, tag)).count();
    let mut extra = mine.saturating_sub(MOST);
    left.retain(|(file, _)| {
        let old = extra > 0 && of_folder(file, tag);
        if old {
            extra -= 1;
        }
        !(old && std::fs::remove_file(file).is_ok())
    });
    let mut total: u64 = left.iter().map(|(_, size)| size).sum();
    for (file, size) in left {
        if total <= most_bytes {
            break;
        }
        if std::fs::remove_file(file).is_ok() {
            total -= size;
        }
    }
}

/// （幾筆, 合計大小）。
pub fn summary(config: &Path) -> (usize, u64) {
    let found = records(config);
    (found.len(), found.iter().map(|(_, size)| size).sum())
}

/// 全部清掉。只刪自己寫的紀錄檔。
pub fn clear(config: &Path) {
    for (file, _) in records(config) {
        // 刪不掉的下次再清。
        let _ = std::fs::remove_file(file);
    }
}

/// 比上次多出來或變大的資料夾，多最多的在前。
pub fn grown(before: &Scan, now: &Scan) -> Vec<Grown> {
    let old: std::collections::HashMap<String, u64> = before
        .folders
        .iter()
        .map(|(folder, _, size)| (folder.to_lowercase(), *size))
        .collect();
    let mut found: Vec<Grown> = now
        .folders
        .iter()
        .filter_map(|(folder, _, size)| {
            let before = old.get(&folder.to_lowercase()).copied();
            before.is_none_or(|b| *size > b).then(|| Grown {
                folder: folder.clone(),
                size: *size,
                before,
            })
        })
        .collect();
    let more = |g: &Grown| g.size - g.before.unwrap_or(0);
    found.sort_by(|a, b| more(b).cmp(&more(a)).then_with(|| a.folder.cmp(&b.folder)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(folder: &str, at: i64, folders: &[(&str, u64)]) -> Scan {
        Scan {
            folder: folder.into(),
            at,
            files: folders.len() as u64,
            size: folders.iter().map(|f| f.1).sum(),
            folders: folders.iter().map(|&(n, s)| (n.into(), 1, s)).collect(),
        }
    }

    #[test]
    fn only_the_new_and_the_bigger_are_listed_biggest_change_first() {
        let before = scan(r"D:\a", 1, &[("照片", 100), ("docs", 50), ("same", 7)]);
        let now = scan(
            r"D:\a",
            2,
            &[("照片", 130), ("Docs", 20), ("same", 7), ("新的 new", 500)],
        );
        let found: Vec<_> = grown(&before, &now)
            .into_iter()
            .map(|g| (g.folder, g.size, g.before))
            .collect();
        assert_eq!(
            found,
            [
                ("新的 new".to_owned(), 500, None),
                ("照片".to_owned(), 130, Some(100))
            ]
        );
    }

    #[test]
    fn five_are_kept_for_each_folder() {
        let config = std::env::temp_dir().join(format!("fm-space-{}", std::process::id()));
        clear(&config);
        assert_eq!(previous(&config, r"D:\a"), None);
        let wait = || std::thread::sleep(std::time::Duration::from_millis(2));
        keep(&config, &scan(r"D:\", 100, &[])).unwrap();
        for n in 0..5 {
            wait();
            keep(&config, &scan(&format!(r"D:\子 {n}"), n, &[("x", 1)])).unwrap();
        }
        // 往下查了 5 個子資料夾，上層那一筆還在。
        assert_eq!(previous(&config, r"d:\").unwrap().at, 100);
        for at in 1..=6 {
            wait();
            keep(&config, &scan(r"D:\資料 Data", at, &[("x", 1)])).unwrap();
        }
        assert_eq!(summary(&config).0, 1 + 5 + 5);
        assert_eq!(previous(&config, r"d:\資料 data").unwrap().at, 6);
        // 合計太大時先刪最舊的。
        let all = summary(&config).1;
        prune(&config, "none", all - 1);
        assert_eq!(summary(&config).0, 10);
        assert_eq!(previous(&config, r"D:\"), None);
        clear(&config);
        assert_eq!(summary(&config), (0, 0));
        std::fs::remove_dir_all(&config).unwrap();
    }
}
