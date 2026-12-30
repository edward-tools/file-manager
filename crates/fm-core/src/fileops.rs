//! 檔案操作的畫面規則：對象怎麼固定、各種文字、衝突怎麼選、結果怎麼說。
//! 不呼叫任何會改檔案的東西。

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use crate::api::EntryKind;
use crate::format::error_text;
use crate::listing::Listing;
use crate::ops::{Choice, Conflict, ItemResult, Outcome, Request, Target, UndoToken};
use crate::tools::Make;

pub const UNDO_LIMIT: usize = 20;
pub const NEW_FOLDER: &str = "新增資料夾";

/// 按下的當下，把選取的項目固定下來。之後清單怎麼變都與它無關。
pub fn targets(listing: &Listing) -> Vec<Target> {
    listing
        .selected_entries()
        .filter(|e| matches!(e.kind, EntryKind::File | EntryKind::Folder))
        // 遠端項目不走本機的檔案動作。
        .filter(|e| e.remote.is_none() && !crate::site::is_key(&e.location))
        .map(|e| Target {
            path: e.location.clone(),
            id: e.id,
        })
        .collect()
}

fn same_part(a: Component, b: Component) -> bool {
    a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase()
}

/// `path` 是 `base` 或在它底下時，回傳剩下的部分。不分大小寫。
fn rest_of<'a>(path: &'a Path, base: &Path) -> Option<&'a Path> {
    let mut rest = path.components();
    for part in base.components() {
        if !same_part(rest.next()?, part) {
            return None;
        }
    }
    Some(rest.as_path())
}

pub fn is_under(path: &Path, base: &Path) -> bool {
    rest_of(path, base).is_some()
}

/// `from` 改到 `to` 之後，原本的 `path` 現在在哪；不受影響是 `None`。
pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = rest_of(path, from)?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// 「新增資料夾」「新增資料夾 (2)」……挑清單裡還沒有的。
pub fn free_folder_name(listing_names: &[OsString]) -> OsString {
    let taken: Vec<String> = listing_names
        .iter()
        .map(|n| n.to_string_lossy().to_lowercase())
        .collect();
    let mut name = NEW_FOLDER.to_owned();
    let mut number = 2;
    while taken.contains(&name.to_lowercase()) {
        name = format!("{NEW_FOLDER} ({number})");
        number += 1;
    }
    name.into()
}

/// 新檔案的名稱：`新增 文字文件.txt`，被用掉就加編號。
pub fn free_file_name(listing_names: &[OsString], kind: &str, extension: &str) -> OsString {
    let taken: Vec<String> = listing_names
        .iter()
        .map(|n| n.to_string_lossy().to_lowercase())
        .collect();
    // 登記的類型名稱可能有不能當檔名的字。
    let kind: String = kind
        .chars()
        .filter(|c| !r#"\/:*?"<>|"#.contains(*c) && !c.is_control())
        .collect();
    let mut name = format!("新增 {kind}{extension}");
    let mut number = 2;
    while taken.contains(&name.to_lowercase()) {
        name = format!("新增 {kind} ({number}){extension}");
        number += 1;
    }
    name.into()
}

/// 改名時先選取的長度：主檔名，不含副檔名。資料夾選全部。
pub fn stem_len(name: &str, folder: bool) -> usize {
    match name.rfind('.') {
        Some(dot) if !folder && dot > 0 => dot,
        _ => name.len(),
    }
}

/// 檔案的副檔名有沒有變（只改大小寫不算）。
pub fn changes_extension(old: &str, new: &str, folder: bool) -> bool {
    let extension = |name: &str| name[stem_len(name, false)..].to_lowercase();
    !folder && !extension(old).is_empty() && extension(old) != extension(new)
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn what(items: &[Target]) -> String {
    match items {
        [one] => format!("「{}」", file_name(&one.path)),
        _ => format!(" {} 個項目", items.len()),
    }
}

/// 進度上的那一句。
pub fn describe(request: &Request) -> String {
    let into = |folder: &Path| folder.to_string_lossy().into_owned();
    match request {
        Request::CreateFolder { name, .. } => {
            format!("新增資料夾「{}」", name.to_string_lossy())
        }
        Request::CreateFile { name, .. } => {
            format!("新增「{}」", name.to_string_lossy())
        }
        Request::Rename { item, name } => format!(
            "把「{}」改名為「{}」",
            file_name(&item.path),
            name.to_string_lossy()
        ),
        Request::Copy {
            items,
            into: folder,
        } => format!("複製{}到 {}", what(items), into(folder)),
        Request::Move {
            items,
            into: folder,
        } => format!("搬移{}到 {}", what(items), into(folder)),
        Request::Recycle { items } => format!("把{}丟到資源回收筒", what(items)),
        // 回收筒裡的檔名（`$R…`）沒有意義，只講幾個。
        Request::Restore { items } => format!("還原 {} 個項目", items.len()),
        Request::Purge { items } => format!("永久刪除 {} 個項目", items.len()),
        Request::RenameMany { items, .. } => format!("批次改名{}", what(items)),
        Request::Extract(x) => format!("解壓縮「{}」到 {}", file_name(&x.archive), into(&x.into)),
        Request::Compress(c) => {
            format!("把{}壓縮成「{}」", what(&c.items), c.name.to_string_lossy())
        }
        Request::Make(make) => describe_make(make),
        Request::Undo(token) => format!("復原：{}", token.label),
    }
}

fn describe_make(make: &Make) -> String {
    match make {
        Make::Images { items, .. } => match items.as_slice() {
            [one] => format!("轉換「{}」", file_name(one)),
            _ => format!("轉換 {} 張圖片", items.len()),
        },
        Make::Text { item, to, .. } => {
            format!("把「{}」另存成 {}", file_name(item), to.label())
        }
        Make::Split { item, .. } => format!("分割「{}」", file_name(item)),
        Make::Join { first } => format!("合併「{}」", file_name(first)),
    }
}

/// 全部做成功時的那一行。
fn done_text(request: &Request, count: usize) -> String {
    match request {
        Request::CreateFolder { name, .. } => {
            format!("已新增資料夾「{}」", name.to_string_lossy())
        }
        Request::CreateFile { name, .. } => format!("已新增「{}」", name.to_string_lossy()),
        Request::Rename { name, .. } => format!("已改名為「{}」", name.to_string_lossy()),
        Request::Copy { .. } => format!("已複製 {count} 個"),
        Request::Move { .. } => format!("已搬移 {count} 個"),
        Request::Recycle { .. } => format!("已丟到資源回收筒 {count} 個"),
        Request::Restore { .. } => format!("已還原 {count} 個"),
        Request::Purge { .. } => format!("已永久刪除 {count} 個"),
        Request::RenameMany { .. } => format!("已改名 {count} 個"),
        Request::Extract(_) => "已解壓縮".into(),
        Request::Compress(_) => "已壓縮".into(),
        Request::Make(Make::Images { .. }) => format!("已轉換 {count} 張，原檔沒有變"),
        Request::Make(Make::Text { .. }) => "已另存新檔，原檔沒有變".into(),
        Request::Make(Make::Split { .. }) => "已分割".into(),
        Request::Make(Make::Join { .. }) => "已合併".into(),
        Request::Undo(token) => format!("已復原：{}", token.label),
    }
}

fn verb(request: &Request) -> &'static str {
    match request {
        Request::CreateFolder { .. } => "新增資料夾",
        Request::CreateFile { .. } => "新增檔案",
        Request::Rename { .. } | Request::RenameMany { .. } => "改名",
        Request::Copy { .. } => "複製",
        Request::Move { .. } => "搬移",
        Request::Recycle { .. } => "丟到資源回收筒",
        Request::Restore { .. } => "還原",
        Request::Purge { .. } => "永久刪除",
        Request::Extract(_) => "解壓縮",
        Request::Compress(_) => "壓縮",
        Request::Make(make) => make.verb(),
        Request::Undo(_) => "復原",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportLine {
    pub path: PathBuf,
    pub text: String,
    /// 不知道做完沒有，跟失敗、成功都不同。
    pub uncertain: bool,
}

/// 有任何一項沒成功時，要一直留在畫面上的內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    pub lines: Vec<ReportLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Summary {
    /// 全部成功。
    Done(String),
    Problems(Report),
}

fn line(path: &Path, text: String, uncertain: bool) -> ReportLine {
    ReportLine {
        path: path.to_path_buf(),
        text,
        uncertain,
    }
}

/// 解壓時引擎用「壓縮檔\裡面的路徑」指壓縮檔裡的項目。這種項目整段相對路徑寫進文字裡：
/// 只取檔名的話，`..\evil` 之類的名字就看不出來了。
pub fn report_line(request: &Request, path: &Path, text: String, uncertain: bool) -> ReportLine {
    if let Request::Extract(x) = request {
        let prefix = format!("{}\\", x.archive.to_string_lossy());
        if let Some(inside) = path.to_string_lossy().strip_prefix(&prefix) {
            return line(Path::new(""), format!("{inside}：{text}"), uncertain);
        }
    }
    line(path, text, uncertain)
}

/// 衝突裡使用者選「略過」（或沒選）的來源。
pub fn skipped_by_choice(conflicts: &[Conflict], choices: &[Choice]) -> Vec<PathBuf> {
    conflicts
        .iter()
        .enumerate()
        .filter(|(index, _)| choices.get(*index).copied().unwrap_or_default() == Choice::Skip)
        .map(|(_, conflict)| conflict.incoming.path.clone())
        .collect()
}

/// 衝突列上的資料夾。太長就省略中間，最後面（最能分辨的部分）留著。
pub fn short_folder(item: &Path) -> String {
    const LONGEST: usize = 52;
    const HEAD: usize = 12;
    let folder = item.parent().unwrap_or(item).to_string_lossy();
    let chars: Vec<char> = folder.chars().collect();
    if chars.len() <= LONGEST {
        return folder.into_owned();
    }
    let head: String = chars[..HEAD].iter().collect();
    let tail: String = chars[chars.len() - (LONGEST - HEAD - 1)..].iter().collect();
    format!("{head}…{tail}")
}

/// 還原放回哪裡：都在同一個資料夾就寫出來。
fn restored_to(outcome: &Outcome) -> String {
    let mut folders = outcome.items.iter().filter_map(|item| match &item.result {
        ItemResult::Done { now: Some(now) } => now.parent(),
        _ => None,
    });
    let Some(first) = folders.next() else {
        return String::new();
    };
    match folders.all(|other| other == first) {
        true => format!("到 {}", first.display()),
        false => "到原位置".into(),
    }
}

/// `chosen`：使用者自己在衝突視窗選略過的來源。只有這些沒做、其他都成功時算成功。
pub fn summarize(request: &Request, outcome: &Outcome, chosen: &[PathBuf]) -> Summary {
    let verb = verb(request);
    let (mut done, mut unsure, mut skipped) = (0, 0, 0);
    let mut lines = Vec::new();
    for item in &outcome.items {
        match &item.result {
            ItemResult::Done { .. } => done += 1,
            ItemResult::Skipped if !outcome.cancelled && chosen.contains(&item.source) => {
                skipped += 1;
            }
            ItemResult::Skipped => {
                let text = if outcome.cancelled {
                    "已取消，沒有做"
                } else {
                    "略過，沒有動"
                };
                lines.push(report_line(request, &item.source, text.into(), false));
            }
            ItemResult::Failed(error) => {
                let text = error_text(error);
                lines.push(report_line(request, &item.source, text, false));
            }
            ItemResult::Uncertain(detail) => {
                unsure += 1;
                let text = format!("不確定有沒有做完：{detail}");
                lines.push(report_line(request, &item.source, text, true));
            }
        }
    }
    // 壓縮與解壓的說明第一句是做了多少；第二句起是要注意的事，留在畫面上不自己消失。
    let archive = matches!(request, Request::Extract(_) | Request::Compress(_));
    let remarks = archive && outcome.notes.len() > 1;
    if lines.is_empty() && !outcome.cancelled && done + skipped > 0 && !remarks {
        let mut text = done_text(request, done);
        if matches!(request, Request::Restore { .. }) {
            text = format!("{text}{}", restored_to(outcome));
        }
        if skipped > 0 {
            text = format!("{text}，略過 {skipped} 個");
        }
        for note in &outcome.notes {
            text = format!("{text}。{note}");
        }
        return Summary::Done(text);
    }
    let mut parts = vec![format!("{done} 個完成")];
    if skipped > 0 {
        parts.push(format!("{skipped} 個照你的選擇略過"));
    }
    let rest = lines.len() - unsure;
    if rest > 0 {
        parts.push(format!("{rest} 個沒有完成"));
    }
    if unsure > 0 {
        parts.push(format!("{unsure} 個不確定有沒有做完"));
    }
    if outcome.items.is_empty() {
        parts = vec!["沒有收到任何結果，請自己看一下".into()];
    }
    let cancelled = if outcome.cancelled {
        "（已取消）"
    } else {
        ""
    };
    // 壓縮與解壓的「幾個完成」是最上層的數目，看了反而誤會；引擎的說明自己講得清楚。
    if archive && !outcome.notes.is_empty() {
        let head = if lines.is_empty() {
            format!("{}{cancelled}", done_text(request, done))
        } else {
            format!("{verb}{cancelled}沒有全部完成")
        };
        // 注意事項可能很多筆：放在可以捲的清單裡，標題只留第一句。
        let mut title = vec![head];
        title.extend(outcome.notes.first().cloned());
        let mut all: Vec<ReportLine> = outcome.notes[1..]
            .iter()
            .map(|note| ReportLine {
                path: PathBuf::new(),
                text: note.clone(),
                uncertain: false,
            })
            .collect();
        all.extend(lines);
        return Summary::Problems(Report {
            title: title.join("。"),
            lines: all,
        });
    }
    Summary::Problems(Report {
        title: std::iter::once(format!("{verb}{cancelled}：{}", parts.join("，")))
            .chain(outcome.notes.iter().cloned())
            .collect::<Vec<_>>()
            .join("。"),
        lines,
    })
}

/// 衝突視窗的選擇。沒選的就是「略過」。
pub fn default_choices(conflicts: &[Conflict]) -> Vec<Choice> {
    vec![Choice::Skip; conflicts.len()]
}

/// 選某一個；不能取代的忽略「取代」。
pub fn choose(choices: &mut [Choice], conflicts: &[Conflict], index: usize, choice: Choice) {
    let Some(conflict) = conflicts.get(index) else {
        return;
    };
    if choice == Choice::Replace && conflict.cannot_replace.is_some() {
        return;
    }
    if let Some(slot) = choices.get_mut(index) {
        *slot = choice;
    }
}

pub fn choose_all(choices: &mut [Choice], conflicts: &[Conflict], choice: Choice) {
    for index in 0..conflicts.len() {
        choose(choices, conflicts, index, choice);
    }
}

/// 這次開啟期間可以復原的動作，最新的在最後。
#[derive(Default)]
pub struct UndoStack {
    /// （完成順序, 標記）
    items: Vec<(u64, UndoToken)>,
    /// 其中 AI 做的：完成提示上的「復原」還能按，Ctrl+Z 不會選到。
    by_ai: HashSet<u64>,
}

impl UndoStack {
    /// `order` 是那個動作開始的順序。
    pub fn push(&mut self, order: u64, token: UndoToken) {
        let at = self.items.partition_point(|(other, _)| *other <= order);
        let by_ai = self.by_ai.contains(&token.id);
        self.items.insert(at, (order, token));
        // 兩種各留各的，AI 做再多也不會擠掉使用者的。
        let same = |(_, t): &(u64, UndoToken)| self.by_ai.contains(&t.id) == by_ai;
        if self.items.iter().filter(|item| same(item)).count() > UNDO_LIMIT
            && let Some(oldest) = self.items.iter().position(same)
        {
            let (_, token) = self.items.remove(oldest);
            self.by_ai.remove(&token.id);
        }
    }

    pub fn push_by_ai(&mut self, order: u64, token: UndoToken) {
        self.by_ai.insert(token.id);
        self.push(order, token);
    }

    /// 使用者自己做的最後一件。
    pub fn top(&self) -> Option<&(u64, UndoToken)> {
        self.items
            .iter()
            .rfind(|(_, token)| !self.by_ai.contains(&token.id))
    }

    pub fn contains(&self, id: u64) -> bool {
        self.items.iter().any(|(_, token)| token.id == id)
    }

    pub fn take(&mut self, id: u64) -> Option<(u64, UndoToken)> {
        let at = self.items.iter().position(|(_, token)| token.id == id)?;
        Some(self.items.remove(at))
    }
}

/// 改名框裡的字換成送出去的名稱。
pub fn as_name(text: &str) -> OsString {
    OsStr::new(text).to_os_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ErrorKind, FmError};
    use crate::listing::Sort;
    use crate::listing::tests::entry;
    use crate::ops::{ItemOutcome, Side};

    fn listing() -> Listing {
        let mut listing = Listing::new(Sort::default(), false);
        listing.append(vec![
            entry("a.txt", EntryKind::File, 1),
            entry("b.txt", EntryKind::File, 1),
        ]);
        listing.refresh();
        listing
    }

    #[test]
    fn targets_are_a_copy_that_later_changes_cannot_reach() {
        let mut listing = listing();
        listing.click(0);
        let fixed = targets(&listing);
        listing.click(1);
        listing.reset();
        assert_eq!(fixed.len(), 1);
        assert!(fixed[0].path.ends_with("a.txt"));
    }

    #[test]
    fn paths_follow_a_renamed_folder_ignoring_case() {
        let moved = rebase(
            Path::new(r"D:\A\Sub\x"),
            Path::new(r"d:\a"),
            Path::new(r"D:\b"),
        );
        assert_eq!(moved, Some(PathBuf::from(r"D:\b\Sub\x")));
        assert_eq!(
            rebase(Path::new(r"D:\ab"), Path::new(r"D:\a"), Path::new(r"D:\b")),
            None
        );
        assert!(is_under(Path::new(r"D:\a"), Path::new(r"D:\a")));
    }

    #[test]
    fn names_for_editing() {
        assert_eq!(stem_len("報告.final.docx", false), "報告.final".len());
        assert_eq!(stem_len(".env", false), 4);
        assert_eq!(stem_len("v1.2", true), 4);
        assert!(changes_extension("a.txt", "a.md", false));
        assert!(changes_extension("a.txt", "a", false));
        assert!(!changes_extension("a.txt", "b.TXT", false));
        assert!(!changes_extension("a", "a.txt", false));
        assert!(!changes_extension("v1.2", "v1.3", true));
        let taken: Vec<OsString> = ["新增資料夾", "新增資料夾 (2)"].map(Into::into).into();
        assert_eq!(free_folder_name(&taken), "新增資料夾 (3)");
    }

    fn outcome(results: Vec<ItemResult>, cancelled: bool) -> Outcome {
        Outcome {
            items: results
                .into_iter()
                .map(|result| ItemOutcome {
                    source: r"C:\t\a".into(),
                    result,
                })
                .collect(),
            cancelled,
            undo: None,
            notes: Vec::new(),
        }
    }

    #[test]
    fn uncertain_is_neither_success_nor_failure() {
        let request = Request::Recycle { items: vec![] };
        let done = ItemResult::Done { now: None };
        let clean = summarize(&request, &outcome(vec![done.clone()], false), &[]);
        assert_eq!(clean, Summary::Done("已丟到資源回收筒 1 個".into()));
        let unsure = ItemResult::Uncertain("沒有回應".into());
        let both = outcome(vec![done, unsure], false);
        let Summary::Problems(report) = summarize(&request, &both, &[]) else {
            panic!("要留面板");
        };
        assert_eq!(
            report.title,
            "丟到資源回收筒：1 個完成，1 個不確定有沒有做完"
        );
        assert!(report.lines[0].uncertain);
        assert!(!report.lines[0].text.contains("失敗"));
    }

    #[test]
    fn anything_not_done_keeps_a_report() {
        let request = Request::Recycle { items: vec![] };
        let failed = ItemResult::Failed(FmError {
            kind: ErrorKind::InUse,
            message: "別的程式正在使用。".into(),
            code: Some(32),
        });
        for (results, cancelled) in [
            (vec![failed], false),
            (vec![ItemResult::Skipped], false),
            (vec![], false),
            (vec![ItemResult::Done { now: None }], true),
        ] {
            let summary = summarize(&request, &outcome(results, cancelled), &[]);
            assert!(matches!(summary, Summary::Problems(_)), "{summary:?}");
        }
    }

    #[test]
    fn only_the_users_own_skips_count_as_success() {
        let request = Request::Copy {
            items: vec![],
            into: r"C:\to".into(),
        };
        let done = ItemResult::Done { now: None };
        let mine = [PathBuf::from(r"C:\t\a")];
        let mixed = outcome(vec![done.clone(), ItemResult::Skipped], false);
        assert_eq!(
            summarize(&request, &mixed, &mine),
            Summary::Done("已複製 1 個，略過 1 個".into())
        );
        // 不是使用者選的略過、或是取消造成的，面板要留著。
        let other = summarize(&request, &mixed, &[]);
        assert!(matches!(other, Summary::Problems(_)), "{other:?}");
        let cancelled = outcome(vec![done, ItemResult::Skipped], true);
        let cancelled = summarize(&request, &cancelled, &mine);
        assert!(matches!(cancelled, Summary::Problems(_)), "{cancelled:?}");
    }

    #[test]
    fn a_long_folder_keeps_its_last_part() {
        assert_eq!(short_folder(Path::new(r"C:\a\b.txt")), r"C:\a");
        let long = format!(r"C:\{}\最後一層\x.txt", "很長的資料夾名稱".repeat(10));
        let short = short_folder(Path::new(&long));
        assert_eq!(short.chars().count(), 52);
        assert!(
            short.starts_with(r"C:\") && short.ends_with("最後一層"),
            "{short}"
        );
    }

    #[test]
    fn replace_is_refused_where_it_cannot_be_done() {
        let side = || Side {
            path: r"C:\t\a".into(),
            folder: false,
            size: None,
            modified: None,
        };
        let conflict = |no: Option<&str>| Conflict {
            incoming: side(),
            existing: side(),
            cannot_replace: no.map(Into::into),
        };
        let conflicts = [conflict(None), conflict(Some("網路上不能取代"))];
        let mut choices = default_choices(&conflicts);
        assert_eq!(choices, [Choice::Skip, Choice::Skip]);
        choose_all(&mut choices, &conflicts, Choice::Replace);
        assert_eq!(choices, [Choice::Replace, Choice::Skip]);
    }

    #[test]
    fn undo_keeps_the_latest_twenty_in_start_order() {
        let mut stack = UndoStack::default();
        let token = |id| UndoToken {
            id,
            label: String::new(),
        };
        for id in 1..=25 {
            stack.push(id, token(id));
        }
        // 較早開始、較晚做完的排在前面。
        stack.push(10, token(100));
        assert_eq!(stack.top().unwrap().1.id, 25);
        assert!(!stack.contains(5) && stack.contains(100));
        assert_eq!(stack.take(25).unwrap().0, 25);
        assert_eq!(stack.top().unwrap().1.id, 24);
    }

    #[test]
    fn what_the_ai_did_is_not_the_next_undo_and_pushes_nothing_out() {
        let mut stack = UndoStack::default();
        let token = |id| UndoToken {
            id,
            label: String::new(),
        };
        stack.push(1, token(1));
        for id in 2..=30 {
            stack.push_by_ai(id, token(id));
        }
        assert_eq!(stack.top().unwrap().1.id, 1);
        assert!(!stack.contains(10) && stack.contains(11) && stack.contains(30));
        // 從提示上按復原、沒做成放回去，還是算 AI 的。
        let (order, back) = stack.take(30).unwrap();
        stack.push(order, back);
        assert_eq!(stack.top().unwrap().1.id, 1);
        assert_eq!(stack.take(1).unwrap().0, 1);
        assert!(stack.top().is_none() && stack.contains(30));
    }
}
