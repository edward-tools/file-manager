//! 查空間與資料夾總覽：走一遍（跟「找最大的檔案」同一套掃描），順便把子資料夾與類型加總。

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fm_core::tools::{DupFile, ToolError};

use crate::dup::{Skip, collect};
use crate::util::{Meter, Tick};

/// 多久交一次「目前算到的」。
const SNAPSHOT: Duration = Duration::from_secs(1);

/// 一個子資料夾（直接在起點底下的）或一種副檔名的合計。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Total {
    pub name: OsString,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Survey {
    pub files: u64,
    pub bytes: u64,
    /// 讀不到的檔案與資料夾。
    pub unreadable: u64,
    pub cloud_only: u64,
    pub links: u64,
    /// 直接子資料夾，大的在前，最多 `limit` 個。
    pub folders: Vec<Total>,
    pub folders_total: u64,
    /// 依副檔名（小寫、不含點；沒有副檔名是空字串），大的在前，全部。
    pub types: Vec<Total>,
    /// 最大的 `limit` 個。
    pub largest: Vec<DupFile>,
    /// 最近改過的 `limit` 個。
    pub recent: Vec<DupFile>,
    /// 名稱與大小都一樣的組數（只是可能重複）。
    pub same_name_size: u64,
    /// 底下每個資料夾（相對路徑, 檔案數, 大小），都含子資料夾；掃完才有。
    pub tree: Vec<(PathBuf, u64, u64)>,
}

#[derive(Default)]
struct Sum {
    so_far: Survey,
    folders: HashMap<OsString, (u64, u64)>,
    /// 直接放在每個資料夾裡的。
    direct: HashMap<PathBuf, (u64, u64)>,
    types: HashMap<OsString, (u64, u64)>,
    names: HashMap<(OsString, u64), u32>,
    largest: Vec<DupFile>,
    recent: Vec<DupFile>,
}

fn by_size(a: &DupFile, b: &DupFile) -> std::cmp::Ordering {
    (b.size, &a.path).cmp(&(a.size, &b.path))
}

fn by_time(a: &DupFile, b: &DupFile) -> std::cmp::Ordering {
    (b.modified, &a.path).cmp(&(a.modified, &b.path))
}

/// 只留有機會上榜的：幾百萬個檔案也不會一直長。
fn keep(
    list: &mut Vec<DupFile>,
    file: DupFile,
    limit: usize,
    order: fn(&DupFile, &DupFile) -> std::cmp::Ordering,
) {
    list.push(file);
    if list.len() >= limit.saturating_mul(2).max(1) {
        list.sort_unstable_by(order);
        list.truncate(limit);
    }
}

fn totals(map: &HashMap<OsString, (u64, u64)>) -> Vec<Total> {
    let mut all: Vec<Total> = map
        .iter()
        .map(|(name, &(files, bytes))| Total {
            name: name.clone(),
            files,
            bytes,
        })
        .collect();
    all.sort_by(|a, b| (b.bytes, &a.name).cmp(&(a.bytes, &b.name)));
    all
}

impl Sum {
    fn add(&mut self, root: &Path, file: DupFile, limit: usize) {
        self.so_far.files += 1;
        self.so_far.bytes += file.size;
        if let Ok(inside) = file.path.strip_prefix(root) {
            if let Some(parent) = inside.parent().filter(|p| !p.as_os_str().is_empty()) {
                match self.direct.get_mut(parent) {
                    Some(sum) => {
                        sum.0 += 1;
                        sum.1 += file.size;
                    }
                    None => {
                        self.direct.insert(parent.to_path_buf(), (1, file.size));
                    }
                }
            }
            let mut parts = inside.components();
            if let (Some(first), Some(_)) = (parts.next(), parts.next()) {
                let sum = self
                    .folders
                    .entry(first.as_os_str().to_owned())
                    .or_default();
                sum.0 += 1;
                sum.1 += file.size;
            }
        }
        let kind = file.path.extension().unwrap_or_default();
        let sum = self.types.entry(kind.to_ascii_lowercase()).or_default();
        sum.0 += 1;
        sum.1 += file.size;
        if let Some(name) = file.path.file_name() {
            let seen = self
                .names
                .entry((name.to_ascii_lowercase(), file.size))
                .or_default();
            *seen += 1;
            self.so_far.same_name_size += u64::from(*seen == 2);
        }
        keep(&mut self.largest, file.clone(), limit, by_size);
        keep(&mut self.recent, file, limit, by_time);
    }

    /// 每個資料夾加上它子資料夾的。
    fn tree(&self) -> Vec<(PathBuf, u64, u64)> {
        let mut all: HashMap<&Path, (u64, u64)> = HashMap::new();
        for (folder, &(files, bytes)) in &self.direct {
            for one in folder.ancestors().filter(|p| !p.as_os_str().is_empty()) {
                let sum = all.entry(one).or_default();
                sum.0 += files;
                sum.1 += bytes;
            }
        }
        all.into_iter()
            .map(|(folder, (files, bytes))| (folder.to_path_buf(), files, bytes))
            .collect()
    }

    fn report(&self, limit: usize) -> Survey {
        let mut report = self.so_far.clone();
        report.folders = totals(&self.folders);
        report.folders_total = report.folders.len() as u64;
        report.folders.truncate(limit);
        report.types = totals(&self.types);
        report.largest = self.largest.clone();
        report.largest.sort_unstable_by(by_size);
        report.largest.truncate(limit);
        report.recent = self.recent.clone();
        report.recent.sort_unstable_by(by_time);
        report.recent.truncate(limit);
        report
    }
}

/// 掃 `root`。`snapshot` 隔一陣子拿到目前算到的；連結與只在雲端的檔案不算，另外計數。
pub fn survey(
    root: &Path,
    limit: usize,
    tick: &mut Tick,
    snapshot: &mut dyn FnMut(Survey),
) -> Result<Survey, ToolError> {
    survey_every(root, limit, tick, snapshot, SNAPSHOT)
}

fn survey_every(
    root: &Path,
    limit: usize,
    tick: &mut Tick,
    snapshot: &mut dyn FnMut(Survey),
    every: Duration,
) -> Result<Survey, ToolError> {
    let mut meter = Meter::new(tick);
    let mut sum = Sum::default();
    // 略過的幾個：掃描途中交出去的「目前算到的」也要帶。
    let (unreadable, cloud_only, links) = (Cell::new(0u64), Cell::new(0u64), Cell::new(0u64));
    let counted = |mut report: Survey| {
        (report.unreadable, report.cloud_only, report.links) =
            (unreadable.get(), cloud_only.get(), links.get());
        report
    };
    let mut last = Instant::now();
    let roots: [PathBuf; 1] = [root.to_path_buf()];
    collect(
        &roots,
        &mut |why, _| {
            let count = match why {
                Skip::Link => &links,
                Skip::Cloud => &cloud_only,
                Skip::Unreadable => &unreadable,
            };
            count.set(count.get() + 1);
        },
        &mut meter,
        &mut |file| {
            sum.add(root, file, limit);
            if last.elapsed() >= every {
                last = Instant::now();
                snapshot(counted(sum.report(limit)));
            }
        },
    )?;
    let mut done = sum.report(limit);
    done.tree = sum.tree();
    Ok(counted(done))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subfolders_types_and_probable_duplicates_add_up() {
        let dir = std::env::temp_dir().join(format!("fm-survey-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/deep")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        for (name, size) in [
            ("a/one.TXT", 10),
            ("a/deep/two.bin", 100),
            ("b/one.txt", 10),
            ("top.bin", 5),
        ] {
            std::fs::write(dir.join(name), vec![1u8; size]).unwrap();
        }
        let found = survey(&dir, 2, &mut |_| true, &mut |_| {}).unwrap();
        assert_eq!((found.files, found.bytes), (4, 125));
        let folders: Vec<_> = found
            .folders
            .iter()
            .map(|f| (f.name.to_string_lossy().into_owned(), f.files, f.bytes))
            .collect();
        assert_eq!(folders, [("a".to_owned(), 2, 110), ("b".to_owned(), 1, 10)]);
        assert_eq!(found.types[0].name, "bin");
        assert_eq!(found.types[1].files, 2, "副檔名不分大小寫");
        assert_eq!(found.same_name_size, 1);
        let mut tree = found.tree.clone();
        tree.sort();
        assert_eq!(
            tree,
            [
                (PathBuf::from("a"), 2, 110),
                (PathBuf::from("a").join("deep"), 1, 100),
                (PathBuf::from("b"), 1, 10),
            ]
        );
        assert_eq!(found.largest.len(), 2);
        assert_eq!(found.largest[0].size, 100);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_partial_total_carries_what_was_skipped_so_far() {
        let dir = std::env::temp_dir().join(format!("fm-survey-part-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("real")).unwrap();
        for name in ["a.bin", "real/b.bin", "real/c.bin"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dir.join("junction"))
            .arg(dir.join("real"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let mut seen = Vec::new();
        let found = survey_every(
            &dir,
            5,
            &mut |_| true,
            &mut |part| seen.push(part.links),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(found.links, 1);
        assert_eq!(seen.last(), Some(&1), "{seen:?}");
        std::fs::remove_dir(dir.join("junction")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
