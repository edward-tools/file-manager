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
    /// 規則運算式取代；`with` 裡的 `$1` 是第一組。
    Pattern {
        pattern: String,
        with: String,
        ignore_case: bool,
    },
    /// 把日期加到名稱上。`stamps` 跟項目一一對應，沒有日期的那一項不改。
    Date {
        stamps: Vec<Option<Stamp>>,
        /// `YYYY`、`YY`、`MM`、`DD`、`hh`、`mm`、`ss` 換成日期與時間，其他字照抄。
        format: String,
        place: DatePlace,
        /// 日期和原名稱中間的字。
        separator: String,
        /// `stamps` 是拍攝時間（沒有時說的話不一樣）。
        taken: bool,
    },
    /// 每個項目一行的新名稱；行數要跟項目一樣多。
    Lines(Vec<String>),
}

/// 本地時間。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Stamp {
    /// 照片裡的寫法 `2026:12:29 18:05:30`。
    pub fn from_exif(text: &str) -> Option<Stamp> {
        let mut numbers = text
            .trim_end_matches('\0')
            .trim()
            .split([':', ' ', '-', 'T'])
            .map(|part| part.parse::<u32>().ok());
        let mut next = || numbers.next().flatten();
        let stamp = Stamp {
            year: i32::try_from(next()?).ok()?,
            month: next()?,
            day: next()?,
            hour: next()?,
            minute: next()?,
            second: next()?,
        };
        // 相機沒設定時間時會寫全部是 0。
        (stamp.year > 0 && (1..=12).contains(&stamp.month) && (1..=31).contains(&stamp.day))
            .then_some(stamp)
    }

    pub fn format(&self, format: &str) -> String {
        let mut out = String::new();
        let mut rest = format;
        while let Some(c) = rest.chars().next() {
            let token = [
                ("YYYY", format!("{:04}", self.year)),
                ("YY", format!("{:02}", self.year.rem_euclid(100))),
                ("MM", format!("{:02}", self.month)),
                ("DD", format!("{:02}", self.day)),
                ("hh", format!("{:02}", self.hour)),
                ("mm", format!("{:02}", self.minute)),
                ("ss", format!("{:02}", self.second)),
            ]
            .into_iter()
            .find(|(name, _)| rest.starts_with(name));
            match token {
                Some((name, value)) => {
                    out.push_str(&value);
                    rest = &rest[name.len()..];
                }
                None => {
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        out
    }
}

/// 日期放在名稱的哪裡。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DatePlace {
    #[default]
    Before,
    After,
    /// 整個名稱換成日期。
    Whole,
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
    /// 這一項略過的原因（沒有拍攝時間），不擋其他項目。
    pub note: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    /// 與輸入一一對應。
    pub rows: Vec<Row>,
    /// 同 [`Arranged::order`]。
    pub order: Vec<usize>,
    /// 規則本身有問題（規則運算式寫錯、行數不一樣）：不能按確定。
    pub error: Option<String>,
}

impl Preview {
    /// 可以按確定：有東西要改，而且沒有任何問題。
    pub fn ready(&self) -> bool {
        !self.order.is_empty() && self.error.is_none()
    }
}

/// `existing`：資料夾裡現在全部的名稱（含選取的）。
pub fn preview(items: &[Item], existing: &[OsString], rename: &Rename) -> Preview {
    let mut error = None;
    let pattern = match &rename.rule {
        Rule::Pattern {
            pattern,
            ignore_case,
            ..
        } if !pattern.is_empty() => regex::RegexBuilder::new(pattern)
            .case_insensitive(*ignore_case)
            .build()
            .map_err(|e| {
                // 最後一行是原因，前面是指出位置的圖。
                let why = e.to_string();
                let why = why.lines().last().unwrap_or_default();
                let why = why.trim_start_matches("error: ");
                error = Some(crate::t!(core_tools::rename::bad_pattern(why)));
            })
            .ok(),
        _ => None,
    };
    if let Rule::Lines(lines) = &rename.rule
        && lines.len() != items.len()
    {
        error = Some(crate::t!(core_tools::rename::line_count(
            lines.len(),
            items.len()
        )));
    }
    let pairs: Vec<(OsString, OsString)> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let new = new_name(item, rename, pattern.as_ref(), index);
            (item.name.clone(), new)
        })
        .collect();
    let mut arranged = arrange(&pairs, existing);
    // 只改主檔名、主檔名卻是空的：剩下的副檔名不能當成檔名。
    for (index, (item, (old, new))) in items.iter().zip(&pairs).enumerate() {
        if rename.stem_only && !item.folder && old != new && emptied(old, new) {
            arranged.problems[index] = Some(Problem {
                kind: ProblemKind::Invalid,
                message: crate::t!(core_tools::rename::empty).to_string(),
            });
            arranged.order.clear();
        }
    }
    let rows = pairs
        .into_iter()
        .zip(arranged.problems)
        .enumerate()
        .map(|(index, ((old, new), problem))| Row {
            changed: old != new,
            old,
            new,
            problem,
            note: match &rename.rule {
                Rule::Date { stamps, taken, .. } if !matches!(stamps.get(index), Some(Some(_))) => {
                    Some(match taken {
                        true => crate::t!(core_tools::rename::no_taken_time),
                        false => crate::t!(core_tools::rename::no_modified_time),
                    })
                }
                _ => None,
            },
        })
        .collect();
    Preview {
        rows,
        order: arranged.order,
        error,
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

/// `$1後面接字` 會被當成叫那個名字的組：數字一律加上大括號。
fn braced(with: &str) -> String {
    let mut out = String::new();
    let mut chars = with.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '$' {
            continue;
        }
        if chars.next_if_eq(&'$').is_some() {
            out.push('$');
            continue;
        }
        let mut number = String::new();
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            number.push(d);
        }
        if !number.is_empty() {
            out.push('{');
            out.push_str(&number);
            out.push('}');
        }
    }
    out
}

fn new_name(
    item: &Item,
    rename: &Rename,
    pattern: Option<&regex::Regex>,
    index: usize,
) -> OsString {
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
        Rule::Pattern { with, .. } => match pattern {
            Some(pattern) => pattern.replace_all(stem, braced(with)).into_owned(),
            None => stem.to_string(),
        },
        Rule::Date {
            stamps,
            format,
            place,
            separator,
            ..
        } => match stamps.get(index).copied().flatten() {
            Some(stamp) if !format.is_empty() => {
                let date = stamp.format(format);
                match place {
                    DatePlace::Before => format!("{date}{separator}{stem}"),
                    DatePlace::After => format!("{stem}{separator}{date}"),
                    DatePlace::Whole => date,
                }
            }
            _ => stem.to_string(),
        },
        Rule::Lines(lines) => match lines.get(index) {
            Some(line) => line.clone(),
            None => stem.to_string(),
        },
    };
    OsString::from(format!("{stem}{extension}"))
}

/// `new` 是不是只剩 `old` 的副檔名。
fn emptied(old: &OsStr, new: &OsStr) -> bool {
    let (Some(old), Some(new)) = (old.to_str(), new.to_str()) else {
        return false;
    };
    let extension = split(old).1;
    !extension.is_empty()
        && new
            .strip_suffix(extension)
            .is_some_and(|stem| stem.trim().is_empty())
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
    fn patterns_use_groups_and_say_when_they_are_wrong() {
        let rule = |pattern: &str, with: &str| Rule::Pattern {
            pattern: pattern.into(),
            with: with.into(),
            ignore_case: true,
        };
        let preview = run(&["img_0012.JPG"], &[], rule(r"IMG_(\d+)", "$1旅行$$"), true);
        assert_eq!(new_names(&preview), ["0012旅行$.JPG"]);
        assert!(preview.ready());
        let preview = run(&["a.txt"], &[], rule("(a", "x"), true);
        assert!(!preview.ready() && preview.error.is_some());
        assert_eq!(new_names(&preview), ["a.txt"]);
        // 還沒打字：什麼都不變、也不算錯。
        let preview = run(&["a.txt"], &[], rule("", "x"), true);
        assert!(!preview.ready() && preview.error.is_none());
    }

    #[test]
    fn dates_skip_items_without_one() {
        let stamp = Stamp::from_exif("2026:12:29 08:05:09\0").unwrap();
        assert_eq!(
            stamp.format("YYYY-MM-DD hh.mm.ss（YY）"),
            "2026-12-29 08.05.09（26）"
        );
        assert_eq!(Stamp::from_exif("0000:00:00 00:00:00"), None);
        assert_eq!(Stamp::from_exif("    "), None);
        let rule = |place| Rule::Date {
            stamps: vec![Some(stamp), None],
            format: "YYYYMMDD".into(),
            place,
            separator: "_".into(),
            taken: true,
        };
        let preview = run(&["a.jpg", "b.jpg"], &[], rule(DatePlace::Before), true);
        assert_eq!(new_names(&preview), ["20261229_a.jpg", "b.jpg"]);
        assert!(preview.ready());
        assert!(preview.rows[0].note.is_none() && preview.rows[1].note.is_some());
        let preview = run(&["a.jpg"], &[], rule(DatePlace::After), true);
        assert_eq!(new_names(&preview), ["a_20261229.jpg"]);
        let preview = run(&["a.jpg"], &["20261229.JPG"], rule(DatePlace::Whole), true);
        assert_eq!(new_names(&preview), ["20261229.jpg"]);
        assert!(!preview.ready(), "同名照樣擋");
    }

    #[test]
    fn a_line_per_item_and_the_count_must_match() {
        let lines = |list: &[&str]| Rule::Lines(list.iter().map(|l| l.to_string()).collect());
        let preview = run(&["1.txt", "2.txt"], &[], lines(&["甲", "乙"]), true);
        assert_eq!(new_names(&preview), ["甲.txt", "乙.txt"]);
        assert!(preview.ready());
        for wrong in [&["甲"][..], &["甲", "乙", "丙"]] {
            let preview = run(&["1.txt", "2.txt"], &[], lines(wrong), true);
            assert!(!preview.ready() && preview.error.is_some(), "{wrong:?}");
        }
        let preview = run(&["1.txt", "2.txt"], &[], lines(&["甲.md", ""]), false);
        assert_eq!(new_names(&preview), ["甲.md", ""]);
        assert!(!preview.ready(), "空行不是檔名");
    }

    #[test]
    fn an_empty_stem_is_not_a_name() {
        let lines = Rule::Lines(vec!["甲".into(), String::new()]);
        let preview = run(&["1.txt", "2.txt"], &[], lines, true);
        assert!(!preview.ready() && preview.error.is_none());
        assert!(preview.rows[0].problem.is_none());
        let problem = preview.rows[1].problem.as_ref().unwrap();
        assert_eq!(problem.kind, ProblemKind::Invalid);
        // 整個名稱可以改時，點開頭的名稱是合法的。
        let preview = run(&["a.txt"], &[], replacing("a", ""), false);
        assert!(preview.ready());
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
