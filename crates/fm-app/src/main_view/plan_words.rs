//! 整個計畫的表上與停下來問時要寫的話，全部照算好的表（`fm_core::plan_sheet`）寫。

use std::collections::HashSet;
use std::path::Path;

use fm_core::ai_plan::PlanKind;
use fm_core::plan_sheet::{Changes, Hint, Sheet, StepTable, Table, Why};
use fm_core::{fileops, t};

/// 表上的一項除了來源、目的之外要寫的。
#[derive(Default)]
pub struct Notes {
    /// 會被取代的那個檔的名稱。
    pub replaces: Option<String>,
    pub note: Option<String>,
    /// 做不成的原因。
    pub blocked: Option<String>,
}

fn name_of(path: &str) -> String {
    fileops::file_name(Path::new(path))
}

fn list(names: &[String]) -> String {
    names.join(t!(core_tools::list_sep))
}

fn names(paths: &[String], twice: &HashSet<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for path in paths {
        let name = name_of(path);
        let text = match twice.contains(&name.to_lowercase()) {
            true => path.clone(),
            false => name,
        };
        if seen.insert(text.to_lowercase()) {
            out.push(text);
        }
    }
    out
}

/// 不只一個位置用到的檔名（小寫）：只寫檔名分不出來。
fn same_names<'a>(paths: impl IntoIterator<Item = &'a String>) -> HashSet<String> {
    let mut first = std::collections::HashMap::new();
    let mut twice = std::collections::HashSet::new();
    for path in paths {
        let name = name_of(path).to_lowercase();
        let full = path.to_lowercase();
        if *first.entry(name.clone()).or_insert_with(|| full.clone()) != full {
            twice.insert(name);
        }
    }
    twice
}

/// 在目的資料夾裡的位置，看得出在哪個子資料夾；不在裡面就寫完整路徑。
fn inside(path: &str, into: Option<&str>) -> String {
    let into = into.unwrap_or_default().trim_end_matches('\\');
    let head = path.get(..into.len());
    let left = path.get(into.len()..).and_then(|l| l.strip_prefix('\\'));
    match (head, left) {
        (Some(head), Some(left))
            if !into.is_empty() && head.to_lowercase() == into.to_lowercase() =>
        {
            left.to_owned()
        }
        _ => path.to_owned(),
    }
}

/// 第 `at` 步第 `index` 項。
pub fn notes(sheet: &Sheet, at: usize, index: usize) -> Notes {
    let mut out = Notes::default();
    let (Some(step), Some(row)) = (sheet.table().steps.get(at), sheet.row(at, index)) else {
        return out;
    };
    let kind = sheet.plan().steps[at].kind;
    let mut said: Vec<String> = Vec::new();
    // AI 要求取代、那裡平常就不能取代：寫明為什麼另外取名。
    let kept = sheet.facts().keep.get(at).cloned().flatten();
    let outputs = || step.outputs.iter().filter(|o| o.item == index);
    if kind == PlanKind::Extract {
        let into = step.into.as_deref();
        let replaced: Vec<String> = outputs()
            .flat_map(|o| o.replaces.iter())
            .map(|path| inside(path, into))
            .collect();
        if !replaced.is_empty() {
            said.push(t!(app_ai::plan_replaces_inside(
                replaced.len(),
                &list(&replaced)
            )));
        }
        let merged: Vec<String> = outputs()
            .filter(|o| o.merge)
            .map(|o| name_of(&o.to))
            .collect();
        if !merged.is_empty() {
            said.push(t!(app_ai::plan_merged(&list(&merged))));
        }
        let saved: Vec<String> = outputs()
            .filter_map(|o| o.saved_as().map(str::to_owned))
            .collect();
        if !saved.is_empty() {
            said.push(t!(app_ai::plan_saved_as(&list(&saved))));
            said.extend(kept.clone().filter(|_| !step.unknown));
        }
        if let Some(output) = outputs().next().filter(|_| step.unknown) {
            let name = name_of(&output.to);
            let made = sheet.original(at, index).is_none();
            let replace = sheet.plan().steps[at].replace && kept.is_none();
            said.push(match (made, replace) {
                (false, _) => t!(app_ai::plan_unlisted(&name)),
                (true, false) => t!(app_ai::plan_unknown(&name)),
                (true, true) => t!(app_ai::plan_unknown_replace(&name)),
            });
        }
    } else if let Some(output) = outputs().next() {
        if let Some(old) = output.replaces.first() {
            out.replaces = Some(name_of(old));
            said.push(t!(app_ai::ask_replaces).to_owned());
        }
        if step.existing {
            said.push(t!(app_ai::plan_existing).to_owned());
        }
        if let Some(name) = output.saved_as().filter(|_| kind != PlanKind::Rename) {
            said.push(t!(app_ai::plan_saved_as(name)));
            said.extend(kept);
        }
    }
    match row.hint {
        Some(Hint::Extracted(step)) => said.push(t!(app_ai::plan_means_unpacked(step + 1))),
        Some(Hint::Original) => said.push(t!(app_ai::plan_means_original).to_owned()),
        None => {}
    }
    out.note = (!said.is_empty()).then(|| said.join(t!(app_ai::plan_ask_join)));
    out.blocked = row.blocked.as_ref().map(|blocked| match &blocked.why {
        Why::Cancelled => {
            let steps: Vec<String> = blocked.steps.iter().map(|s| (s + 1).to_string()).collect();
            let steps = steps.join(", ");
            match blocked.steps.iter().any(|&s| impossible(sheet, s)) {
                true => t!(app_ai::plan_blocked_impossible(&steps)),
                false => t!(app_ai::plan_blocked(&steps)),
            }
        }
        Why::Swap => t!(app_ai::plan_swap).to_owned(),
        _ => t!(app_ai::plan_impossible).to_owned(),
    });
    out
}

/// 這一步有沒有本來就做不成的（交換名稱，或靠那種結果的），不是使用者取消的。
fn impossible(sheet: &Sheet, at: usize) -> bool {
    let rows = sheet.table().steps[at].items.iter();
    rows.filter_map(|row| row.blocked.as_ref())
        .any(|blocked| match blocked.why {
            Why::Swap => true,
            Why::Cancelled => blocked
                .steps
                .iter()
                .any(|&s| s < at && impossible(sheet, s)),
            _ => false,
        })
}

/// 引擎實際放的位置跟表上寫的不一樣。
pub(super) fn strayed(wanted: &str, real: &str) -> String {
    strayed_among(wanted, real, &HashSet::new())
}

/// `twice`：要寫完整路徑的檔名。
fn strayed_among(wanted: &str, real: &str, twice: &HashSet<String>) -> String {
    let (short, now) = (name_of(wanted), name_of(real));
    let same = |name: &str| twice.contains(&name.to_lowercase());
    match short == now || same(&short) || same(&now) {
        true => t!(app_ai::plan_strayed(wanted, real)),
        false => t!(app_ai::plan_strayed(&short, &now)),
    }
}

/// 做一步之前看到的、跟使用者同意的不一樣的地方。
#[derive(Default)]
pub(super) struct Found {
    /// 前面做完的，實際位置跟表上不一樣：（表上的、實際的）。
    pub strayed: Vec<(String, String)>,
    /// 來源的內容被改過。
    pub changed: Vec<String>,
    /// 壓縮檔被改過。
    pub archive: Option<String>,
    /// 要被取代的檔被改過。
    pub replaced: Vec<String>,
    /// 遠端已經有的。
    pub remote: Vec<String>,
    /// 這時才看得到內容的壓縮檔會取代的。
    pub late: Vec<String>,
    /// 還沒改成不取代之前算出來的不同。
    pub first: Changes,
}

/// 停下來問的整段話；沒有不一樣是空的。`now` 是照做的話要換上的表。
pub(super) fn question(
    sheet: &Sheet,
    at: usize,
    old: &Table,
    now: &Table,
    found: &Found,
) -> String {
    let step = &sheet.plan().steps[at];
    let (was, new) = (&old.steps[at], &now.steps[at]);
    let into = new.into.as_deref();
    let changes = was.changes(new);
    let later: Vec<Changes> = (at + 1..now.steps.len())
        .map(|later| old.steps[later].changes(&now.steps[later]))
        .collect();
    // 整則問句裡提到的位置：有同名的，提到它的每一句都寫到分得出來。
    let named: Vec<String> = found.first.named.iter().map(|(p, _)| p.clone()).collect();
    let first = [
        &found.first.taken,
        &found.first.replaces,
        &found.first.merges,
    ];
    let twice = same_names(
        found
            .strayed
            .iter()
            .flat_map(|(wanted, real)| [wanted, real])
            .chain(&found.changed)
            .chain(&found.archive)
            .chain(&found.replaced)
            .chain(&found.remote)
            .chain(&found.late)
            .chain(first.into_iter().flatten())
            .chain(&named)
            .chain(&changes.from)
            .chain(&changes.saved)
            .chain(
                later
                    .iter()
                    .flat_map(|c| c.from.iter().chain(&c.saved).chain(&c.replaces)),
            ),
    );
    let mut said: Vec<String> = found
        .strayed
        .iter()
        .map(|(wanted, real)| strayed_among(wanted, real, &twice))
        .collect();
    if !said.is_empty() {
        said.push(t!(app_ai::plan_ask_strayed()).to_owned());
    }
    let names = |paths: &[String]| list(&names(paths, &twice));
    if !found.changed.is_empty() {
        said.push(t!(app_ai::plan_ask_changed(&names(&found.changed))));
    }
    if let Some(archive) = &found.archive {
        said.push(t!(app_ai::plan_ask_archive(&names(std::slice::from_ref(
            archive
        )))));
    }
    let place = |path: &str, into: Option<&str>| match twice.contains(&name_of(path).to_lowercase())
    {
        true => path.to_owned(),
        false => inside(path, into),
    };
    let shown = |paths: &mut dyn Iterator<Item = &String>| -> String {
        let mut out: Vec<String> = Vec::new();
        for path in paths {
            let text = place(path, into);
            if !out.contains(&text) {
                out.push(text);
            }
        }
        list(&out)
    };
    if !found.replaced.is_empty() {
        said.push(t!(app_ai::plan_ask_replaced(&shown(
            &mut found.replaced.iter()
        ))));
    }
    if !changes.from.is_empty() {
        said.push(t!(app_ai::plan_ask_from(&names(&changes.from))));
    }
    if !found.late.is_empty() {
        said.push(t!(app_ai::plan_ask_late(
            found.late.len(),
            &shown(&mut found.late.iter())
        )));
    } else {
        // 已經說被改過的那幾個不再說一次「已經有」。
        let known = |path: &&String| !found.replaced.contains(path) && !found.remote.contains(path);
        let mut appeared = found
            .first
            .taken
            .iter()
            .chain(&found.first.replaces)
            .chain(&found.first.merges)
            .filter(known)
            .peekable();
        if appeared.peek().is_some() && step.kind != PlanKind::NewFolder {
            said.push(t!(app_ai::plan_ask_appeared(&shown(&mut appeared))));
        }
        if !found.remote.is_empty() {
            said.push(t!(app_ai::plan_ask_remote(&names(&found.remote))));
        }
        for (path, folder) in &found.first.named {
            let name = names(std::slice::from_ref(path));
            said.push(match *folder && step.kind == PlanKind::NewFolder {
                true => t!(app_ai::plan_ask_folder(&name)),
                false => t!(app_ai::plan_ask_taken(&name)),
            });
        }
        if said.is_empty() {
            return String::new();
        }
        let refused = found.archive.is_some()
            || !found.replaced.is_empty()
            || !found.first.replaces.is_empty()
            || !found.first.merges.is_empty();
        if step.kind == PlanKind::Extract && step.replace && refused {
            said.push(t!(app_ai::plan_ask_no_replace).to_owned());
        }
        if !changes.saved.is_empty() {
            said.push(t!(app_ai::plan_ask_saved(&names(&changes.saved))));
        }
    }
    // 後面的步驟跟著變的。
    for (later, changes) in (at + 1..).zip(&later) {
        let moved: Vec<String> = changes.from.iter().chain(&changes.saved).cloned().collect();
        if !moved.is_empty() {
            said.push(t!(app_ai::plan_ask_later(later + 1, &names(&moved))));
        }
        // 按了繼續就照新的表做，後面的步驟不會再問：多取代的要在這裡列出來。
        if !changes.replaces.is_empty() {
            let into = now.steps[later].into.as_deref();
            let replaced: Vec<String> = changes.replaces.iter().map(|p| place(p, into)).collect();
            said.push(t!(app_ai::plan_ask_later_replaces(
                later + 1,
                &list(&replaced)
            )));
        }
        if !changes.lost.is_empty() || !changes.named.is_empty() {
            said.push(t!(app_ai::plan_ask_later_off(later + 1)));
        }
    }
    said.join(t!(app_ai::plan_ask_join))
}

/// 開表時就做不成、使用者沒得勾的原因：回報給 AI。
pub(super) fn never(sheet: &Sheet, at: usize) -> Option<String> {
    let step = &sheet.table().steps[at];
    if step.on() || !impossible(sheet, at) {
        return None;
    }
    (0..step.items.len()).find_map(|index| notes(sheet, at, index).blocked)
}

/// 這一步一項都做不成的原因。
pub(super) fn why_not(step: &StepTable) -> String {
    let taken = step
        .items
        .iter()
        .find_map(|row| match &row.blocked.as_ref()?.why {
            Why::Taken { path, .. } => Some(name_of(path)),
            _ => None,
        });
    match taken {
        Some(name) => t!(app_ai::plan_name_used(&name)),
        None => t!(app_ai::plan_impossible).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use fm_core::ai_plan::{Plan, PlanItem, PlanStep};
    use std::sync::Arc;

    use fm_core::plan_disk::Seen;
    use fm_core::plan_sheet::{Facts, Past};

    use super::*;

    /// 前面的步驟落成別的名稱，後面允許取代的步驟因此會多取代一個檔：問句要列出來。
    #[test]
    fn a_new_name_that_replaces_more_later_is_listed() {
        let at = |name: &str| format!(r"D:\t\{name}");
        // 假的磁碟：（位置、是不是資料夾）。
        let there = [
            (r"D:\t".to_owned(), true),
            (at("a.txt"), false),
            (at("x (3).txt"), false),
            (at("into"), true),
            (at(r"into\x (3).txt"), false),
        ];
        let look = move |path: &str| {
            let found = there.iter().find(|(p, _)| p.eq_ignore_ascii_case(path));
            found.map(|&(_, folder)| Seen {
                folder,
                link: false,
            })
        };
        let look = Arc::new(look);
        let step = |kind, from: Option<String>, to: String, into: Option<String>| PlanStep {
            kind,
            items: vec![PlanItem {
                from,
                to: Some(to),
                checked: true,
            }],
            replace: into.is_some(),
            into,
            ..PlanStep::default()
        };
        let plan = Plan {
            steps: vec![
                step(PlanKind::Rename, Some(at("a.txt")), at("x.txt"), None),
                step(PlanKind::NewFolder, None, at("other"), None),
                step(
                    PlanKind::Move,
                    Some(at("x.txt")),
                    at(r"into\x.txt"),
                    Some(at("into")),
                ),
            ],
        };
        let facts = Facts::new(plan.steps.len());
        let sheet = Sheet::open_on(plan, facts.clone(), look.clone()).unwrap();
        let old = sheet.table().clone();
        let mut past = Past::default();
        past.record(&sheet.plan().steps[0], &old.steps[0], |_, _| {
            Some(at("x (3).txt"))
        });
        let now = sheet.again(&facts, &past, &old, &*look);
        let found = Found {
            strayed: vec![(at("x.txt"), at("x (3).txt"))],
            ..Found::default()
        };
        let said = question(&sheet, 1, &old, &now, &found);
        // 來源（D:\t 的）跟會取代的（into 的）同名：寫到分得出來。
        let full = at(r"into\x (3).txt");
        let wanted = fm_core::t!(app_ai::plan_ask_later_replaces(3, &full));
        assert!(said.contains(&wanted), "{said}");

        // 問句裡另一個資料夾也有同名的：兩邊都要分得出來。
        let found = Found {
            late: vec![r"D:\other\x (3).txt".to_owned()],
            ..found
        };
        let said = question(&sheet, 1, &old, &now, &found);
        assert!(said.contains(&wanted), "{said}");
        assert!(said.contains(r"D:\other\x (3).txt"), "{said}");
        // 「實際放到」那一句也一樣。
        let landed = fm_core::t!(app_ai::plan_strayed(&at("x.txt"), &at("x (3).txt")));
        assert!(said.contains(&landed), "{said}");
    }

    #[test]
    fn same_names_from_different_folders_are_both_written() {
        let paths = |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).into()).collect() };
        let among = |list: &[&str]| {
            let list = paths(list);
            names(&list, &same_names(&list))
        };
        assert_eq!(
            among(&[r"D:\a\x.txt", r"D:\b\x.txt", r"D:\b\y.txt", r"d:\A\x.txt"]),
            [r"D:\a\x.txt", r"D:\b\x.txt", "y.txt"]
        );
    }
}
