//! 清單 → 要寫哪些檔。純邏輯，不碰磁碟。
//!
//! 流程：[`entries`] 解檔名並檢查 → [`layout`] 照選取與解壓方式決定相對路徑 →
//! [`resolve`] 處理只差大小寫的同名（略過或改名）。

use fm_core::t;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use fm_core::archive::{ArchiveEntry, ExtractMode, NameEncoding};
use serde::{Deserialize, Serialize};

use crate::encoding;
use crate::names;
use crate::read::{Item, Kind, RawName};

/// `ArchiveEntry::problem`：這種壓縮法解不了。
pub fn unsupported() -> &'static str {
    t!(archive::unsupported_method)
}

/// 解出每個項目的名稱並檢查。回傳（清單、舊式檔名用的編碼、有沒有舊式檔名）。
pub fn entries(items: &[Item], chosen: NameEncoding) -> (Vec<ArchiveEntry>, NameEncoding, bool) {
    let legacy = items.iter().filter_map(|i| match &i.name {
        RawName::Bytes(bytes) => Some(bytes.as_slice()),
        RawName::Text(_) => None,
    });
    let has_legacy = legacy.clone().next().is_some();
    let used = match chosen {
        NameEncoding::Auto if has_legacy => encoding::detect(legacy),
        NameEncoding::Auto => NameEncoding::Utf8,
        chosen => chosen,
    };
    let list = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let raw = match &item.name {
                RawName::Text(text) => text.clone(),
                RawName::Bytes(bytes) => encoding::decode(bytes, used),
            };
            let folder = item.kind == Kind::Folder;
            let checked = match item.kind {
                Kind::Link => Err(t!(archive::link_not_created).to_string()),
                Kind::Other => Err(t!(archive::not_a_file).to_string()),
                Kind::Unsupported => Err(unsupported().to_string()),
                Kind::Duplicate => Err(t!(archive::duplicate_entry).to_string()),
                Kind::File | Kind::Folder => names::segments(&raw),
            };
            let (path, problem) = match checked {
                Ok(parts) => (parts.join("/"), None),
                Err(problem) => (raw, Some(problem)),
            };
            ArchiveEntry {
                index: index as u32,
                path,
                folder,
                size: item.size,
                // 1970 以前的時間過不了管道，當作沒有。
                modified: item.modified.filter(|t| *t >= UNIX_EPOCH),
                encrypted: item.encrypted,
                problem,
            }
        })
        .collect();
    (list, used, has_legacy)
}

/// 一個要寫的項目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Planned {
    pub index: u32,
    /// 目的根目錄底下的每一段。
    pub parts: Vec<String>,
    pub folder: bool,
    /// 宣告的大小與修改時間（解壓時用）。
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug)]
pub struct Layout {
    /// 要先建的資料夾（智慧解壓或「解到資料夾」）。
    pub folder: Option<String>,
    /// 路徑不含 `folder`。
    pub items: Vec<Planned>,
    /// 選到但不能解的：(名稱, 原因)。
    pub rejected: Vec<(String, String)>,
}

/// `selection` 選到資料夾就含裡面的全部；`base` 是選取時所在的資料夾，解出的路徑去掉它。
pub fn layout(
    list: &[ArchiveEntry],
    mode: ExtractMode,
    selection: Option<&[u32]>,
    base: &str,
    stem: &str,
) -> Layout {
    let chosen: Option<HashSet<u32>> = selection.map(|s| s.iter().copied().collect());
    // 選到的資料夾路徑（清單裡沒有資料夾項目時，畫面傳的是裡面的檔案）。
    let folders: HashSet<&str> = list
        .iter()
        .filter(|e| e.folder && e.problem.is_none())
        .filter(|e| chosen.as_ref().is_some_and(|c| c.contains(&e.index)))
        .map(|e| e.path.as_str())
        .collect();
    let wanted = |e: &ArchiveEntry| match &chosen {
        None => true,
        Some(chosen) => {
            chosen.contains(&e.index)
                || e.path
                    .match_indices('/')
                    .any(|(at, _)| folders.contains(&e.path[..at]))
        }
    };
    let prefix = if base.is_empty() {
        String::new()
    } else {
        format!("{}/", base.trim_end_matches('/'))
    };
    let mut items = Vec::new();
    let mut rejected = Vec::new();
    for entry in list.iter().filter(|e| wanted(e)) {
        if let Some(problem) = &entry.problem {
            rejected.push((entry.path.clone(), problem.clone()));
            continue;
        }
        let path = entry.path.strip_prefix(&prefix).unwrap_or(&entry.path);
        items.push(Planned {
            index: entry.index,
            parts: path.split('/').map(str::to_string).collect(),
            folder: entry.folder,
            size: entry.size,
            modified: entry.modified,
        });
    }
    let folder = match mode {
        ExtractMode::Here => None,
        ExtractMode::NewFolder => Some(stem.to_string()),
        ExtractMode::Smart => {
            let mut tops = items.iter().map(|p| names::fold(&p.parts[0]));
            let first = tops.next();
            let single = tops.all(|t| Some(&t) == first.as_ref());
            (!single).then(|| stem.to_string())
        }
    };
    Layout {
        folder,
        items,
        rejected,
    }
}

/// 只差大小寫的同名（或檔案擋在資料夾的位置）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub index: u32,
    /// 排在前面、用了那個名稱的項目。
    pub first: u32,
}

#[derive(Clone, Copy)]
struct Taken {
    index: u32,
    folder: bool,
}

/// 照順序排定名稱。撞名的：`keep_both` 裡有就改名，沒有就略過。
/// 回傳（要寫的、所有撞名的）。
pub fn resolve(items: &[Planned], keep_both: &HashSet<u32>) -> (Vec<Planned>, Vec<Clash>) {
    let mut taken: HashMap<String, Taken> = HashMap::new();
    // 因為被檔案擋住而改了名的資料夾：後面同一個資料夾的項目跟著走。
    let mut moved: HashMap<String, String> = HashMap::new();
    let mut kept = Vec::with_capacity(items.len());
    let mut clashes = Vec::new();
    // 清單裡所有本來就有的名稱（含每一層）：改名取號要避開，不然會撞到後面的項目。
    let reserved: HashSet<String> = items
        .iter()
        .flat_map(|item| {
            item.parts.iter().scan(String::new(), |path, part| {
                path.push('/');
                path.push_str(&names::fold(part));
                Some(path.clone())
            })
        })
        .collect();
    'items: for item in items {
        let mut parts: Vec<String> = Vec::with_capacity(item.parts.len());
        let mut folded = String::new();
        let mut original = String::new();
        let mut claimed: Vec<(String, Taken)> = Vec::new();
        let mut clashed = None;
        for (level, part) in item.parts.iter().enumerate() {
            let last = level + 1 == item.parts.len();
            let folder = !last || item.folder;
            original.push('/');
            original.push_str(&names::fold(part));
            let mut name = moved
                .get(&original)
                .cloned()
                .unwrap_or_else(|| part.clone());
            let mut key = format!("{folded}/{}", names::fold(&name));
            if let Some(&other) = taken.get(&key)
                && !(folder && other.folder)
            {
                clashed.get_or_insert(other.index);
                if !keep_both.contains(&item.index) {
                    clashes.push(Clash {
                        index: item.index,
                        first: other.index,
                    });
                    continue 'items;
                }
                for n in 2u32.. {
                    name = names::numbered(part, folder, n);
                    key = format!("{folded}/{}", names::fold(&name));
                    if !reserved.contains(&key)
                        && taken.get(&key).is_none_or(|t| folder && t.folder)
                    {
                        break;
                    }
                }
                if folder {
                    moved.insert(original.clone(), name.clone());
                }
            }
            claimed.push((
                key.clone(),
                Taken {
                    index: item.index,
                    folder,
                },
            ));
            parts.push(name);
            folded = key;
        }
        if let Some(first) = clashed {
            clashes.push(Clash {
                index: item.index,
                first,
            });
        }
        for (key, what) in claimed {
            taken.entry(key).or_insert(what);
        }
        kept.push(Planned {
            index: item.index,
            parts,
            folder: item.folder,
            size: item.size,
            modified: item.modified,
        });
    }
    (kept, clashes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: u32, path: &str, folder: bool) -> ArchiveEntry {
        ArchiveEntry {
            index,
            path: path.into(),
            folder,
            size: Some(1),
            modified: None,
            encrypted: false,
            problem: None,
        }
    }

    fn paths(planned: &[Planned]) -> Vec<String> {
        planned.iter().map(|p| p.parts.join("/")).collect()
    }

    #[test]
    fn smart_mode_adds_a_folder_only_for_several_top_items() {
        let smart = |list: &[ArchiveEntry]| layout(list, ExtractMode::Smart, None, "", "s").folder;
        let one_folder = [
            entry(0, "a", true),
            entry(1, "a/b", false),
            entry(2, "A/c", false),
        ];
        assert_eq!(smart(&one_folder), None);
        assert_eq!(smart(&[entry(0, "a.txt", false)]), None);
        assert_eq!(
            smart(&[entry(0, "a", false), entry(1, "b", false)]),
            Some("s".into())
        );
    }

    #[test]
    fn selection_takes_folders_and_strips_the_base() {
        let list = [
            entry(0, "a", true),
            entry(1, "a/b", true),
            entry(2, "a/b/c", false),
            entry(3, "a/d", false),
        ];
        let got = layout(&list, ExtractMode::Here, Some(&[1]), "a", "s");
        assert_eq!(paths(&got.items), ["b", "b/c"]);
    }

    #[test]
    fn a_number_never_takes_a_name_that_comes_later() {
        let list = [
            entry(0, "a.txt", false),
            entry(1, "A.txt", false),
            entry(2, "a (2).txt", false),
            entry(3, "d", false),
            entry(4, "D/x", false),
            entry(5, "d (2)/y", false),
        ];
        let items = layout(&list, ExtractMode::Here, None, "", "s").items;
        let (kept, clashes) = resolve(&items, &[1, 4].into());
        assert_eq!(
            paths(&kept),
            ["a.txt", "A (3).txt", "a (2).txt", "d", "D (3)/x", "d (2)/y"]
        );
        assert_eq!(clashes.len(), 2);
    }

    #[test]
    fn clashes_are_skipped_or_renamed() {
        let list = [
            entry(0, "Read.me", false),
            entry(1, "read.ME", false),
            entry(2, "x", false),
            entry(3, "X/y", false),
            entry(4, "x/z", false),
            entry(5, "D/a", false),
            entry(6, "d/b", false),
        ];
        let items = layout(&list, ExtractMode::Here, None, "", "s").items;
        let (kept, clashes) = resolve(&items, &HashSet::new());
        assert_eq!(paths(&kept), ["Read.me", "x", "D/a", "d/b"]);
        assert_eq!(clashes.len(), 3);
        let (kept, _) = resolve(&items, &[1, 3, 4].into());
        assert_eq!(
            paths(&kept),
            [
                "Read.me",
                "read (2).ME",
                "x",
                "X (2)/y",
                "X (2)/z",
                "D/a",
                "d/b"
            ]
        );
    }
}
