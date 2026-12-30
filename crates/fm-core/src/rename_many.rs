//! 批次改名的規則。純函式，不碰硬碟。
//!
//! 畫面用 [`preview`] 列出「原名稱 → 新名稱」；Windows 層用 [`arrange`] 對磁碟再核對一次。
//! 兩邊用同一套依賴順序，任何時候都不會有兩個同名。

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};

/// 一個檔名最多幾個 UTF-16 字元。
const LONGEST: usize = 255;

/// 畫面上依序的一個項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: OsString,
    /// 資料夾沒有副檔名，整個名稱都是主檔名。
    pub folder: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    /// `find` 是空的就什麼都不變。
    Replace {
        find: String,
        with: String,
        ignore_case: bool,
    },
    Add {
        before: String,
        after: String,
    },
    /// 新名稱＋號碼：第一個是 `start`，之後照順序加一，不足 `digits` 位補 0。
    Number {
        name: String,
        start: u64,
        digits: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub rule: Rule,
    /// 只改主檔名，副檔名原樣保留。
    pub stem_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// Windows 不能用的名稱。
    Invalid,
    /// 跟別的項目撞名。
    Taken,
    /// 互相交換名稱。
    Cycle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// 給使用者看的繁體中文原因。
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arranged {
    /// 與輸入一一對應。
    pub problems: Vec<Option<Problem>>,
    /// 有變的項目照這個順序改（輸入的索引）；有任何問題時是空的。
    pub order: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: OsString,
    pub new: OsString,
    /// 沒變的自動略過。
    pub changed: bool,
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// 與輸入一一對應。
    pub rows: Vec<Row>,
    /// 同 [`Arranged::order`]。
    pub order: Vec<usize>,
}

impl Preview {
    /// 可以按確定：有東西要改，而且沒有任何問題。
    pub fn ready(&self) -> bool {
        !self.order.is_empty()
    }
}

/// `existing`：資料夾裡現在全部的名稱（含選取的）。
pub fn preview(items: &[Item], existing: &[OsString], rename: &Rename) -> Preview {
    let pairs: Vec<(OsString, OsString)> = items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.name.clone(), new_name(item, rename, index)))
        .collect();
    let arranged = arrange(&pairs, existing);
    let rows = pairs
        .into_iter()
        .zip(arranged.problems)
        .map(|((old, new), problem)| Row {
            changed: old != new,
            old,
            new,
            problem,
        })
        .collect();
    Preview {
        rows,
        order: arranged.order,
    }
}

/// 檢查（原名稱, 新名稱）並排出執行順序。`existing` 同 [`preview`]。
pub fn arrange(pairs: &[(OsString, OsString)], existing: &[OsString]) -> Arranged {
    let changed = |i: usize| pairs[i].0 != pairs[i].1;
    let mut problems: Vec<Option<Problem>> = vec![None; pairs.len()];
    for (i, (_, new)) in pairs.iter().enumerate() {
        if changed(i) {
            problems[i] = name_problem(new).map(|message| Problem {
                kind: ProblemKind::Invalid,
                message,
            });
        }
    }
    duplicates(pairs, &mut problems);
    taken(pairs, existing, &mut problems);
    let order = order(pairs, &mut problems);
    Arranged {
        order: if problems.iter().all(Option::is_none) {
            order
        } else {
            Vec::new()
        },
        problems,
    }
}

fn mark(problems: &mut [Option<Problem>], index: usize, kind: ProblemKind, message: &str) {
    problems[index].get_or_insert_with(|| Problem {
        kind,
        message: message.to_string(),
    });
}

/// 改完之後彼此不可以同名（沒變的也算）。
fn duplicates(pairs: &[(OsString, OsString)], problems: &mut [Option<Problem>]) {
    let mut finals: HashMap<String, Vec<usize>> = HashMap::new();
    let mut olds = HashSet::new();
    for (i, (old, new)) in pairs.iter().enumerate() {
        finals.entry(key(new)).or_default().push(i);
        if !olds.insert(key(old)) {
            mark(
                problems,
                i,
                ProblemKind::Taken,
                crate::t!(core_tools::rename::listed_twice),
            );
        }
    }
    for same in finals.values().filter(|same| same.len() > 1) {
        for &i in same.iter().filter(|&&i| pairs[i].0 != pairs[i].1) {
            mark(
                problems,
                i,
                ProblemKind::Taken,
                crate::t!(core_tools::rename::same_as_selected),
            );
        }
    }
}

/// 不可以跟資料夾裡沒被選到的同名。
fn taken(pairs: &[(OsString, OsString)], existing: &[OsString], problems: &mut [Option<Problem>]) {
    // 用完全相同的字串認「這是被選到的那一個」，只差一點的都當成別人。
    let selected: HashSet<&OsString> = pairs.iter().map(|p| &p.0).collect();
    let others: HashSet<String> = existing
        .iter()
        .filter(|name| !selected.contains(name))
        .map(|name| key(name))
        .collect();
    for (i, (old, new)) in pairs.iter().enumerate() {
        if old != new && others.contains(&key(new)) {
            mark(
                problems,
                i,
                ProblemKind::Taken,
                crate::t!(core_tools::rename::already_exists),
            );
        }
    }
}

/// 新名稱是另一項的舊名稱時，那一項要先改。繞一圈回到自己的不支援。
fn order(pairs: &[(OsString, OsString)], problems: &mut [Option<Problem>]) -> Vec<usize> {
    let changed: Vec<usize> = (0..pairs.len())
        .filter(|&i| pairs[i].0 != pairs[i].1)
        .collect();
    let by_old: HashMap<String, usize> = changed.iter().map(|&i| (key(&pairs[i].0), i)).collect();
    let next = |i: usize| {
        by_old
            .get(&key(&pairs[i].1))
            .copied()
            // 只改大小寫指到的是自己。
            .filter(|&j| j != i)
    };
    let mut order = Vec::with_capacity(changed.len());
    let mut done = vec![false; pairs.len()];
    let mut on_path = vec![false; pairs.len()];
    for &start in &changed {
        let mut path = Vec::new();
        let mut at = Some(start);
        while let Some(i) = at.filter(|&i| !done[i] && !on_path[i]) {
            on_path[i] = true;
            path.push(i);
            at = next(i);
        }
        if let Some(entry) = at.filter(|&i| on_path[i]) {
            let from = path.iter().position(|&i| i == entry).unwrap_or(0);
            for &i in &path[from..] {
                mark(
                    problems,
                    i,
                    ProblemKind::Cycle,
                    crate::t!(core_tools::rename::swapping),
                );
            }
        }
        // 鏈尾（不用等別人的）先做。
        for &i in path.iter().rev() {
            on_path[i] = false;
            done[i] = true;
            order.push(i);
        }
    }
    order
}

/// 不分大小寫比對用的鍵。只收「大小寫互相轉得回來」的字，跟 NTFS 的做法接近。
fn fold(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) if u == c || u.to_lowercase().eq([c]) => u,
        _ => c,
    }
}

fn key(name: &OsStr) -> String {
    name.to_string_lossy().chars().map(fold).collect()
}

fn new_name(item: &Item, rename: &Rename, index: usize) -> OsString {
    // 不是合法 Unicode 的名稱改了會走樣，原樣不動。
    let Some(name) = item.name.to_str() else {
        return item.name.clone();
    };
    let (stem, extension) = if rename.stem_only && !item.folder {
        split(name)
    } else {
        (name, "")
    };
    let stem = match &rename.rule {
        Rule::Replace {
            find,
            with,
            ignore_case,
        } => replace(stem, find, with, *ignore_case),
        Rule::Add { before, after } => format!("{before}{stem}{after}"),
        Rule::Number {
            name,
            start,
            digits,
        } => {
            let number = start.saturating_add(index as u64);
            format!("{name}{number:0width$}", width = (*digits).min(LONGEST))
        }
    };
    OsString::from(format!("{stem}{extension}"))
}

/// 主檔名與副檔名（含點）；開頭是點的名稱不拆。
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

fn replace(text: &str, find: &str, with: &str, ignore_case: bool) -> String {
    if find.is_empty() {
        return text.to_string();
    }
    if !ignore_case {
        return text.replace(find, with);
    }
    let needle: Vec<char> = find.chars().map(fold).collect();
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let hit = chars
            .get(at..at + needle.len())
            .is_some_and(|part| part.iter().map(|&c| fold(c)).eq(needle.iter().copied()));
        if hit {
            out.push_str(with);
            at += needle.len();
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&upper.as_str()) {
        return true;
    }
    let digit = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"));
    digit.is_some_and(|d| {
        d.chars().count() == 1 && d.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c))
    })
}

/// 這個名稱 Windows 能不能用；不能的話回原因。單一改名、新增資料夾與批次改名共用。
pub fn name_problem(name: &OsStr) -> Option<String> {
    let text = name.to_string_lossy();
    let units = text.encode_utf16().count();
    let problem = if text.trim().is_empty() {
        crate::t!(core_tools::rename::empty).to_string()
    } else if units > LONGEST {
        crate::t!(core_tools::rename::too_long(LONGEST))
    } else if text.chars().any(|c| r#"\/:*?"<>|"#.contains(c)) {
        crate::t!(core_tools::rename::bad_characters).to_string()
    } else if text.chars().any(char::is_control) {
        crate::t!(core_tools::rename::control_characters).to_string()
    } else if text.ends_with([' ', '.']) {
        crate::t!(core_tools::rename::bad_ending).to_string()
    } else if reserved(&text) {
        crate::t!(core_tools::rename::reserved(&text))
    } else {
        return None;
    };
    Some(problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<Item> {
        names
            .iter()
            .map(|name| Item {
                name: name.into(),
                folder: false,
            })
            .collect()
    }

    fn names(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn run(items: &[&str], existing: &[&str], rule: Rule, stem_only: bool) -> Preview {
        preview(&files(items), &names(existing), &Rename { rule, stem_only })
    }

    fn replacing(find: &str, with: &str) -> Rule {
        Rule::Replace {
            find: find.into(),
            with: with.into(),
            ignore_case: false,
        }
    }

    fn new_names(preview: &Preview) -> Vec<String> {
        preview
            .rows
            .iter()
            .map(|r| r.new.to_string_lossy().into_owned())
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        list.iter().map(|(a, b)| (a.into(), b.into())).collect()
    }

    fn kinds(arranged: &Arranged) -> Vec<Option<ProblemKind>> {
        arranged
            .problems
            .iter()
            .map(|p| p.as_ref().map(|p| p.kind))
            .collect()
    }

    #[test]
    fn replace_add_and_number() {
        let preview = run(&["a.a", "b.txt"], &[], replacing("a", "x"), true);
        assert_eq!(new_names(&preview), ["x.a", "b.txt"]);
        assert!(!preview.rows[1].changed && preview.ready());
        let preview = run(&["a.a"], &[], replacing("a", "x"), false);
        assert_eq!(new_names(&preview), ["x.x"]);

        let ignore = Rule::Replace {
            find: "img".into(),
            with: "照片".into(),
            ignore_case: true,
        };
        let preview = run(&["IMG_1.JPG", "Img_img.jpg"], &[], ignore, true);
        assert_eq!(new_names(&preview), ["照片_1.JPG", "照片_照片.jpg"]);

        let suffix = Rule::Add {
            before: String::new(),
            after: "-舊".into(),
        };
        let preview = run(&["a.tar.gz", ".env"], &[], suffix, true);
        assert_eq!(new_names(&preview), ["a.tar-舊.gz", ".env-舊"]);

        let number = Rule::Number {
            name: "照片".into(),
            start: 9,
            digits: 3,
        };
        let preview = run(&["z.jpg", "a.png"], &[], number, true);
        assert_eq!(new_names(&preview), ["照片009.jpg", "照片010.png"]);
    }

    #[test]
    fn folders_have_no_extension() {
        let items = [Item {
            name: "v1.0".into(),
            folder: true,
        }];
        let rule = Rule::Add {
            before: String::new(),
            after: "x".into(),
        };
        let preview = preview(
            &items,
            &[],
            &Rename {
                rule,
                stem_only: true,
            },
        );
        assert_eq!(new_names(&preview), ["v1.0x"]);
    }

    #[test]
    fn chains_run_from_the_far_end() {
        let arranged = arrange(&pairs(&[("1", "2"), ("2", "3"), ("3", "4")]), &[]);
        assert_eq!(arranged.order, [2, 1, 0]);
        let arranged = arrange(&pairs(&[("3", "2"), ("2", "1")]), &[]);
        assert_eq!(arranged.order, [1, 0]);
        // 大小寫不同也是同一個名稱。
        let arranged = arrange(&pairs(&[("a", "B"), ("b", "c")]), &[]);
        assert_eq!(arranged.order, [1, 0]);
    }

    #[test]
    fn swaps_and_longer_cycles_are_problems() {
        for list in [
            &[("a", "b"), ("b", "a")][..],
            &[("a", "b"), ("b", "c"), ("c", "A")],
        ] {
            let arranged = arrange(&pairs(list), &[]);
            assert!(arranged.order.is_empty());
            assert!(
                kinds(&arranged)
                    .iter()
                    .all(|k| *k == Some(ProblemKind::Cycle))
            );
        }
    }

    #[test]
    fn case_only_changes_are_allowed() {
        let arranged = arrange(&pairs(&[("abc", "ABC")]), &names(&["abc"]));
        assert_eq!((arranged.order, arranged.problems), (vec![0], vec![None]));
    }

    #[test]
    fn taken_and_duplicate_names_are_problems() {
        use ProblemKind::{Invalid, Taken};
        let arranged = arrange(&pairs(&[("a", "X")]), &names(&["a", "x"]));
        assert_eq!(kinds(&arranged), [Some(Taken)]);
        let arranged = arrange(&pairs(&[("a", "n"), ("b", "N")]), &[]);
        assert_eq!(kinds(&arranged), [Some(Taken), Some(Taken)]);
        // 沒變的仍然占著名稱。
        let arranged = arrange(&pairs(&[("a", "b"), ("b", "b")]), &[]);
        assert_eq!(kinds(&arranged), [Some(Taken), None]);
        let arranged = arrange(&pairs(&[("a", "CON"), ("b", "x?")]), &[]);
        assert_eq!(kinds(&arranged), [Some(Invalid), Some(Invalid)]);
        assert!(arranged.order.is_empty());
    }

    #[test]
    fn nothing_changed_is_not_ready() {
        let preview = run(&["a"], &["a"], replacing("", "x"), true);
        assert!(!preview.ready());
        assert!(preview.rows.iter().all(|r| !r.changed));
    }

    #[test]
    fn huge_numbers_and_widths_do_not_panic() {
        let rule = Rule::Number {
            name: "n".into(),
            start: u64::MAX,
            digits: usize::MAX,
        };
        let preview = run(&["a", "b"], &[], rule, true);
        assert!(!preview.ready());
    }
}
