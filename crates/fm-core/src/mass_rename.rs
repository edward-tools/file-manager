//! 開著的資料夾短時間被大量改成同一種沒見過的副檔名（像勒索軟體）。
//! 只比前後兩次列出來的檔名，不碰硬碟。

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::risky::is_familiar_extension;

/// 看多久以內的變化。
pub const WINDOW: Duration = Duration::from_secs(60);
/// 幾個以上才提示。
pub const THRESHOLD: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Burst {
    /// 小寫、不含點。
    pub extension: String,
    pub count: usize,
}

/// 一個資料夾的觀察紀錄。檔名一律轉小寫（Windows 不分大小寫）。
#[derive(Default)]
pub struct RenameWatch {
    last: Option<HashSet<String>>,
    /// `WINDOW` 之內不見的、多出來的檔名與看到的時間。
    gone: HashMap<String, Instant>,
    new: HashMap<String, Instant>,
    /// 這段時間多出來的副檔名：開始前資料夾裡有沒有。
    had: HashMap<String, bool>,
}

fn split(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            (stem, Some(extension))
        }
        _ => (name, None),
    }
}

impl RenameWatch {
    /// `names` 是資料夾裡現在的所有檔案（不含資料夾）。第一次只記下來。
    pub fn observe<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        now: Instant,
    ) -> Option<Burst> {
        let current: HashSet<String> = names
            .into_iter()
            .map(|n| n.as_ref().to_lowercase())
            .collect();
        let found = self.last.take().and_then(|last| {
            self.compare(&last, &current, now);
            self.worst()
        });
        self.last = Some(current);
        found
    }

    fn compare(&mut self, last: &HashSet<String>, current: &HashSet<String>, now: Instant) {
        let recent = |at: &Instant| now.saturating_duration_since(*at) <= WINDOW;
        self.gone.retain(|_, at| recent(at));
        self.new.retain(|_, at| recent(at));
        let live: HashSet<&str> = self.new.keys().filter_map(|n| split(n).1).collect();
        self.had.retain(|e, _| live.contains(e.as_str()));

        for name in last.difference(current) {
            // 剛多出來又不見的（暫存檔）等於沒發生。
            if self.new.remove(name).is_none() {
                self.gone.insert(name.clone(), now);
            }
        }
        let mut before: Option<HashSet<&str>> = None;
        for name in current.difference(last) {
            // 不見又回來的（存檔時換掉原檔）也一樣。
            if self.gone.remove(name).is_some() {
                continue;
            }
            self.new.insert(name.clone(), now);
            if let Some(extension) = split(name).1
                && !self.had.contains_key(extension)
            {
                let had = before
                    .get_or_insert_with(|| last.iter().filter_map(|n| split(n).1).collect())
                    .contains(extension);
                self.had.insert(extension.to_owned(), had);
            }
        }
    }

    /// 「原名＋.xxx」或「主檔名相同、副檔名換成 .xxx」配得起來的最多的那一種。
    fn worst(&self) -> Option<Burst> {
        if self.gone.len() < THRESHOLD {
            return None;
        }
        let mut used: HashSet<&str> = HashSet::new();
        let mut count: HashMap<&str, usize> = HashMap::new();
        let mut rest: Vec<(&str, &str)> = Vec::new();
        for name in self.new.keys() {
            let (original, Some(extension)) = split(name) else {
                continue;
            };
            // 認得的格式（批次轉檔後刪原檔之類）不算。
            if self.had.get(extension) != Some(&false) || is_familiar_extension(extension) {
                continue;
            }
            match self.gone.get_key_value(original) {
                Some((gone, _)) if used.insert(gone) => *count.entry(extension).or_default() += 1,
                _ => rest.push((original, extension)),
            }
        }
        let mut stems: HashMap<&str, usize> = HashMap::new();
        for gone in self.gone.keys().filter(|g| !used.contains(g.as_str())) {
            *stems.entry(split(gone).0).or_default() += 1;
        }
        for (stem, extension) in rest {
            if let Some(left) = stems.get_mut(stem)
                && *left > 0
            {
                *left -= 1;
                *count.entry(extension).or_default() += 1;
            }
        }
        count
            .into_iter()
            .filter(|(_, n)| *n >= THRESHOLD)
            .max_by_key(|(_, n)| *n)
            .map(|(extension, count)| Burst {
                extension: extension.to_owned(),
                count,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("file{i}.docx")).collect()
    }

    fn renamed(names: &[String], n: usize, to: impl Fn(&str) -> String) -> Vec<String> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| if i < n { to(name) } else { name.clone() })
            .collect()
    }

    fn after(before: &[String], now: &[String]) -> Option<Burst> {
        let at = Instant::now();
        let mut watch = RenameWatch::default();
        assert_eq!(watch.observe(before, at), None);
        watch.observe(now, at)
    }

    fn locked(name: &str) -> String {
        format!("{name}.LOCKED")
    }

    #[test]
    fn twenty_renamed_to_one_new_extension_are_reported() {
        let before = docs(30);
        let found = after(&before, &renamed(&before, 20, locked)).unwrap();
        assert_eq!((found.extension.as_str(), found.count), ("locked", 20));
        // 主檔名相同、副檔名換掉的也算。
        let swapped = renamed(&before, 25, |n| n.replace(".docx", ".enc"));
        assert_eq!(after(&before, &swapped).unwrap().count, 25);
        assert_eq!(after(&before, &renamed(&before, 19, locked)), None);
    }

    #[test]
    fn the_changes_add_up_inside_a_minute_only() {
        let start = Instant::now();
        let before = docs(30);
        let half = renamed(&before, 10, locked);
        let all = renamed(&before, 20, locked);
        for (gap, expected) in [(30, true), (60, true), (61, false)] {
            let mut watch = RenameWatch::default();
            watch.observe(&before, start);
            assert_eq!(watch.observe(&half, start), None);
            let found = watch.observe(&all, start + Duration::from_secs(gap));
            assert_eq!(found.is_some(), expected, "{gap}");
        }
        // 分兩步（先寫新檔、之後才刪原檔）也配得起來。
        let only: Vec<String> = before.iter().map(|n| locked(n)).collect();
        let both: Vec<String> = before.iter().chain(&only).cloned().collect();
        let mut watch = RenameWatch::default();
        watch.observe(&before, start);
        assert_eq!(watch.observe(&both, start), None);
        assert_eq!(watch.observe(&only, start).unwrap().count, 30);
    }

    #[test]
    fn an_extension_the_folder_already_had_is_not_strange() {
        let mut before = docs(30);
        before.push("old.xyz".into());
        let now = renamed(&before, 25, |n| format!("{n}.xyz"));
        assert_eq!(after(&before, &now), None);
    }

    /// 存檔時的暫存檔改名：原名最後還在。
    #[test]
    fn ordinary_saving_says_nothing() {
        let start = Instant::now();
        let before = docs(30);
        let mut watch = RenameWatch::default();
        watch.observe(&before, start);
        // 中途剛好列到：原檔暫時換了名字。下一次原名回來就撤掉。
        let middle = renamed(&before, 30, |n| n.replace(".docx", ".tmp"));
        watch.observe(&middle, start);
        assert_eq!(watch.observe(&before, start + Duration::from_secs(1)), None);
        // 暫存檔改成原名（原名本來就在）。
        let parts = before.iter().map(|n| format!("{n}.part"));
        let temps: Vec<String> = before.iter().cloned().chain(parts).collect();
        assert_eq!(after(&temps, &before), None);
    }

    /// 批次轉檔後刪原檔、改成大家認得的格式，不提示；沒見過的照常。
    #[test]
    fn only_unfamiliar_extensions_are_reported() {
        let names = |e: &str| -> Vec<String> { (0..24).map(|i| format!("song{i}.{e}")).collect() };
        let before = names("wav");
        for familiar in ["mp3", "webp", "MKV", "opus", "bak", "part", "dng"] {
            assert_eq!(after(&before, &names(familiar)), None, "{familiar}");
        }
        for strange in ["locked", "abcd1234"] {
            assert_eq!(after(&before, &names(strange)).unwrap().extension, strange);
        }
    }

    #[test]
    fn deleting_or_adding_alone_says_nothing() {
        let before = docs(30);
        assert_eq!(after(&before, &[]), None);
        assert_eq!(after(&[], &before), None);
    }

    /// 一萬個檔案的資料夾：印出花多久（`--nocapture` 看得到），不設門檻。
    #[test]
    fn ten_thousand_files() {
        let before = docs(10_000);
        let now = renamed(&before, 5_000, locked);
        let mut watch = RenameWatch::default();
        let start = Instant::now();
        watch.observe(&before, start);
        println!("first {:?}", start.elapsed());
        let at = Instant::now();
        watch.observe(&before, start);
        println!("unchanged {:?}", at.elapsed());
        let at = Instant::now();
        assert_eq!(watch.observe(&now, start).unwrap().count, 5_000);
        println!("half renamed {:?}", at.elapsed());
    }
}
