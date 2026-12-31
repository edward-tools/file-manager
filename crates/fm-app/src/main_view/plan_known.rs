//! 計畫用到的檔案長什麼樣子：開表時記一次，計畫自己做完每一步補上；做下一步之前
//! 拿來看有沒有被別人動過。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fm_core::ai_plan::PlanKind;
use fm_core::plan_sheet::Sheet;

use super::ai_propose::{Stamp, stamp};

/// 一個資料夾裡超過這麼多檔就不逐個記。
const MOST: usize = 20_000;

/// 計畫自己的一步動了什麼；都是完整路徑。
#[derive(Clone, Debug, Default)]
pub(super) struct Own {
    /// （原本、現在）。
    pub moved: Vec<(String, String)>,
    pub gone: Vec<String>,
    /// 新做出來的，連裡面的一起算。
    pub made: Vec<String>,
    /// 併進現有資料夾的每一個。
    pub filled: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Known {
    files: HashMap<String, Stamp>,
    /// 裡面每一個檔都記著的資料夾。
    whole: Vec<String>,
}

fn low(path: &str) -> String {
    path.to_lowercase().trim_end_matches('\\').to_owned()
}

fn under(path: &str, outer: &str) -> bool {
    path.strip_prefix(outer)
        .is_some_and(|left| left.is_empty() || left.starts_with('\\'))
}

/// 這種步驟讀的（或丟的）是資料夾裡的東西，裡面的檔被改過也算。
pub(super) fn reads_inside(kind: PlanKind) -> bool {
    matches!(
        kind,
        PlanKind::Compress | PlanKind::Upload | PlanKind::Trash
    )
}

/// 第 `from` 步起還用不用得到資料夾裡面的樣子。
pub(super) fn needs_inside(sheet: &Sheet, from: usize) -> bool {
    let steps = sheet.plan().steps.iter().skip(from);
    steps.into_iter().any(|step| reads_inside(step.kind))
}

/// `folder` 裡的每一個檔；太多就不列。捷徑不跟進去。
fn files_in(folder: &Path) -> Option<Vec<(String, Stamp)>> {
    let mut out = Vec::new();
    let mut folders: Vec<PathBuf> = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                folders.push(entry.path());
                continue;
            }
            if out.len() >= MOST {
                return None;
            }
            let now = Some((meta.len(), meta.modified().ok()));
            out.push((low(&entry.path().to_string_lossy()), now));
        }
    }
    Some(out)
}

impl Known {
    /// 開表時的樣子：計畫要用的、會被取代的。
    pub fn of(sheet: &Sheet) -> Self {
        let mut known = Self::default();
        for (at, step) in sheet.plan().steps.iter().enumerate() {
            for item in 0..step.items.len() {
                if let Some(path) = sheet.original(at, item) {
                    known.look(path, reads_inside(step.kind));
                }
            }
        }
        known.replaced(sheet);
        known
    }

    /// 表上寫著會被取代的檔，還沒記過的記下來。
    pub fn replaced(&mut self, sheet: &Sheet) {
        let paths = sheet.table().steps.iter().flat_map(|s| s.replaces());
        for path in paths {
            if !self.files.contains_key(&low(path)) {
                self.look(path, false);
            }
        }
    }

    /// 照現在的樣子記（已經記著的換掉）。
    pub fn look(&mut self, path: &str, inside: bool) {
        let now = stamp(Path::new(path));
        let at = low(path);
        let Some((_, modified)) = now else {
            self.forget(path);
            return;
        };
        self.files.insert(at.clone(), now);
        // 資料夾的樣子不含修改時間（見 `stamp`）。
        if !inside || modified.is_some() {
            return;
        }
        self.forget(path);
        if let Some(files) = files_in(Path::new(path)) {
            self.files.extend(files);
            self.whole.push(at.clone());
        }
        self.files.insert(at, now);
    }

    fn forget(&mut self, path: &str) {
        let at = low(path);
        self.files.retain(|file, _| !under(file, &at));
        self.whole.retain(|folder| !under(folder, &at));
    }

    /// 計畫自己做完一步：跟著改，之後不算別人動的。
    pub fn settle(&mut self, own: &Own, inside: bool) {
        for path in &own.gone {
            self.forget(path);
        }
        // 同一步可以互換名稱：全部拿起來再放。
        let mut held = Vec::new();
        for (from, to) in &own.moved {
            let (old, new) = (low(from), low(to));
            let renamed = |path: &String| format!("{new}{}", &path[old.len()..]);
            let files: Vec<String> = self
                .files
                .keys()
                .filter(|f| under(f, &old))
                .cloned()
                .collect();
            let files = files
                .into_iter()
                .filter_map(|file| Some((renamed(&file), self.files.remove(&file)?)));
            let files: Vec<_> = files.collect();
            let whole: Vec<String> = self
                .whole
                .iter()
                .filter(|f| under(f, &old))
                .cloned()
                .collect();
            self.whole.retain(|f| !under(f, &old));
            held.push((files, whole.iter().map(renamed).collect::<Vec<_>>()));
        }
        for (files, whole) in held {
            self.files.extend(files);
            self.whole.extend(whole);
        }
        // 原本沒記過（裡面）的：補上，之後連著目的資料夾一起看才對得起來。
        for (_, to) in &own.moved {
            let at = low(to);
            let folder = inside && !self.whole.contains(&at) && Path::new(to).is_dir();
            if folder || !self.files.contains_key(&at) {
                self.look(to, folder);
            }
        }
        for path in &own.made {
            self.look(path, inside);
        }
        for path in &own.filled {
            self.look(path, false);
        }
    }

    /// `path` 跟記著的不一樣了嗎；`inside` 是資料夾裡面的也看。沒記過的不算。
    pub fn changed(&self, path: &str, inside: bool) -> bool {
        let at = low(path);
        let now = stamp(Path::new(path));
        if self.files.get(&at).is_some_and(|old| *old != now) {
            return true;
        }
        let folder = inside && now.is_some_and(|(_, modified)| modified.is_none());
        if !folder || !self.whole.iter().any(|whole| under(&at, whole)) {
            return false;
        }
        let Some(files) = files_in(Path::new(path)) else {
            return true;
        };
        // 資料夾本身也記著，不是檔案的不比。
        let before = self
            .files
            .iter()
            .filter(|(file, seen)| {
                under(file, &at) && seen.is_some_and(|(_, modified)| modified.is_some())
            })
            .count();
        before != files.len()
            || files
                .iter()
                .any(|(file, now)| self.files.get(file) != Some(now))
    }
}
