//! 整個計畫的那張表：每一步的每一項確切會從哪裡到哪裡、併進哪個資料夾、取代哪些檔。
//!
//! 只有這裡算（[`Sheet::open`]、勾選變動、[`Sheet::again`] 走同一段）；顯示、按確定、執行
//! 都用算出來的 [`Table`]。要另外取名的在這裡決定，寫在表上的就是要做的名稱。
//!
//! 後面的步驟認「原本就在的哪一個」或「第幾步做出來的哪一個」（[`Origin`]），開表時照
//! 全部勾著定好就不變；路徑只在算表時才換算。

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex, PoisonError};

use crate::ai_plan::{Plan, PlanKind, PlanStep};
use crate::plan_disk::{
    By, Look, Mark, Seen, World, join, key, leaf, numbered, on_disk, parent, rest,
};
use crate::rename_many::{self, Problem, ProblemKind};

/// 壓縮檔裡有什麼：（`a/b.txt`、是不是資料夾）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    entries: Vec<(String, bool)>,
    /// 最上層的名稱、是不是資料夾。
    tops: Vec<(String, bool)>,
}

impl Contents {
    pub fn new(entries: impl IntoIterator<Item = (String, bool)>) -> Self {
        let mut out = Self::default();
        let mut known: HashMap<String, usize> = HashMap::new();
        for (path, folder) in entries {
            let path = path.replace('/', "\\");
            let path = path.trim_matches('\\').to_owned();
            if path.is_empty() {
                continue;
            }
            let (top, deeper) = match path.split_once('\\') {
                Some((top, _)) => (top, true),
                None => (path.as_str(), false),
            };
            let at = *known.entry(top.to_lowercase()).or_insert_with(|| {
                out.tops.push((top.to_owned(), false));
                out.tops.len() - 1
            });
            out.tops[at].1 |= deeper || folder;
            out.entries.push((path, folder));
        }
        out
    }

    /// 最上層的名稱。
    pub fn tops(&self) -> impl Iterator<Item = &str> {
        self.tops.iter().map(|(name, _)| name.as_str())
    }

    /// `top` 底下的每一個，相對於 `top` 的位置；`top` 本身是空字串。
    fn under(&self, top: &str) -> Vec<(String, bool)> {
        let top = top.to_lowercase();
        self.entries
            .iter()
            .filter_map(|(path, folder)| {
                let (first, left) = path.split_once('\\').unwrap_or((path, ""));
                (first.to_lowercase() == top).then(|| (left.to_owned(), *folder))
            })
            .collect()
    }
}

/// 壓縮檔的主檔名：解到新資料夾時用它當資料夾名稱。
pub fn archive_stem(name: &str) -> String {
    const ENDS: [&str; 18] = [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst",
        ".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst", ".iso",
    ];
    let lower = name.to_ascii_lowercase();
    let mut kept = match ENDS.iter().find(|end| lower.ends_with(**end)) {
        Some(end) => &name[..name.len() - end.len()],
        None => name.rsplit_once('.').map_or(name, |(stem, _)| stem),
    };
    if lower.ends_with(".rar")
        && let Some((base, part)) = kept.rsplit_once('.')
        && let Some(digits) = part.to_ascii_lowercase().strip_prefix("part")
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        kept = base;
    }
    let kept = kept.trim_end_matches(['.', ' ']);
    match crate::rename_many::name_problem(kept.as_ref()) {
        None => kept.to_owned(),
        Some(_) => crate::t!(archive::extract_fallback).to_owned(),
    }
}

/// 算表要知道的、磁碟以外的事；一步一個。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// 解壓縮：看得到內容的壓縮檔裡有什麼。
    pub contents: Vec<Option<Contents>>,
    /// 開表時看不到內容、做到那一步才列出來的。
    pub late: Vec<bool>,
    /// 解壓縮不包一層（「啟動」資料夾：放進去的名稱要跟列出來的一樣）。
    pub direct: Vec<bool>,
    /// 問過之後整步一個都不取代。
    pub hold: Vec<bool>,
    /// 目的地平常就不能取代（網路位置、沒有資源回收筒）的原因：同名的另外取名。
    pub keep: Vec<Option<String>>,
    /// 遠端已經有人用的位置（要傳了才看得到）：（連線、路徑）。
    pub remote: Vec<(String, String)>,
}

impl Facts {
    pub fn new(steps: usize) -> Self {
        Self {
            contents: vec![None; steps],
            late: vec![false; steps],
            direct: vec![false; steps],
            hold: vec![false; steps],
            keep: vec![None; steps],
            remote: Vec::new(),
        }
    }
}

/// 為什麼這一項做不成。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// 靠的前面步驟取消了。
    Cancelled,
    /// 要用的名稱有人用（改名、建資料夾不另外取名）；`folder`：占著的是資料夾。
    Taken { path: String, folder: bool },
    /// 同一步裡互相交換名稱。
    Swap,
    /// 來源或目的資料夾不在了。
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    /// 是哪幾步造成的（從 0 起算）；不是前面步驟造成的是空的。
    pub steps: Vec<usize>,
    pub why: Why,
}

/// 這一項的來源（或目的資料夾）指的是誰，表上要說明的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    /// 第幾步解壓出來的（從 0 起算）。
    Extracted(usize),
    /// 原本就在的那一個，不是前面步驟另外取名的那個。
    Original,
}

/// 表上的一項。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// 會不會做。
    pub on: bool,
    pub blocked: Option<Blocked>,
    /// 做的時候來源的確切位置。
    pub from: Option<String>,
    /// 做完的確切位置。
    pub to: Option<String>,
    pub hint: Option<Hint>,
}

/// 一步會放到目的地的一個東西（解壓縮可能好幾個）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// 哪一項的。壓縮是第一個會壓進去的。
    pub item: usize,
    /// 原本要叫的名稱；跟 `to` 不一樣就是另外取了名。
    pub asked: String,
    /// 確切的完整路徑。
    pub to: String,
    /// 併進已經有的資料夾。
    pub merge: bool,
    /// 會被取代的檔案，完整路徑。
    pub replaces: Vec<String>,
    /// 解壓縮：壓縮檔裡的哪幾個位置放到這裡（空字串是整個壓縮檔）。
    roots: Vec<String>,
    /// 併進去的：新放進去的每一個。
    filled: Vec<String>,
}

impl Output {
    fn new(item: usize, asked: String, to: String) -> Self {
        Self {
            item,
            asked,
            to,
            merge: false,
            replaces: Vec::new(),
            roots: Vec::new(),
            filled: Vec::new(),
        }
    }

    /// 另外取的名稱。
    pub fn saved_as(&self) -> Option<&str> {
        let name = leaf(&self.to);
        (name != self.asked).then_some(name)
    }

    /// 這一個在壓縮檔裡叫什麼；`None` 是整個壓縮檔解到一個新資料夾。
    pub fn top(&self) -> Option<&str> {
        self.roots
            .iter()
            .map(String::as_str)
            .find(|r| !r.is_empty())
    }

    /// 併進現有資料夾時新放進去的每一個，完整路徑。
    pub fn inside(&self) -> &[String] {
        &self.filled
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepTable {
    pub items: Vec<Row>,
    /// 目的資料夾的確切位置；壓縮、建資料夾是放它的那一層。
    pub into: Option<String>,
    pub outputs: Vec<Output>,
    /// 解壓縮：內容要到那時才知道。
    pub unknown: bool,
    /// 解壓縮：包一層新資料夾。
    pub wrapped: bool,
    /// 建資料夾：已經有了，直接用它。
    pub existing: bool,
}

impl StepTable {
    pub fn on(&self) -> bool {
        self.items.iter().any(|row| row.on)
    }

    /// 會被取代的每一個檔案，完整路徑。
    pub fn replaces(&self) -> impl Iterator<Item = &str> {
        let all = self.outputs.iter().flat_map(|o| o.replaces.iter());
        all.map(String::as_str)
    }

    /// 重算出來的（`now`）跟同意過的這一步哪裡不一樣。少取代、少併進去的不算。
    pub fn changes(&self, now: &Self) -> Changes {
        let mut out = Changes::default();
        // 遠端的位置（`/` 開頭）分大小寫。
        let same = |a: &str, b: &str| a == b || !a.starts_with('/') && key(a) == key(b);
        let has = |mut all: &mut dyn Iterator<Item = &str>, path: &str| {
            Iterator::any(&mut all, |one| same(one, path))
        };
        let places = |table: &'_ Self| -> Vec<String> {
            table.outputs.iter().map(|o| o.to.clone()).collect()
        };
        let (before, after) = (places(self), places(now));
        let missing = |from: &[String], other: &[String]| -> Vec<String> {
            let found = from
                .iter()
                .filter(|p| !has(&mut other.iter().map(String::as_str), p));
            found.cloned().collect()
        };
        out.saved = missing(&after, &before);
        let merged = |table: &Self| -> Vec<String> {
            let found = table.outputs.iter().filter(|o| o.merge);
            found.map(|o| o.to.clone()).collect()
        };
        out.merges = missing(&merged(now), &merged(self));
        for path in now.replaces() {
            if !has(&mut self.replaces(), path) {
                out.replaces.push(path.to_owned());
            }
        }
        for (old, new) in self.items.iter().zip(&now.items) {
            if !old.on {
                continue;
            }
            if new.on {
                if let (Some(a), Some(b)) = (&old.from, &new.from)
                    && !same(a, b)
                {
                    out.from.push(b.clone());
                }
                continue;
            }
            match new.blocked.as_ref().map(|b| &b.why) {
                Some(Why::Taken { path, folder }) => out.named.push((path.clone(), *folder)),
                _ => out.lost.extend(old.from.clone().or_else(|| old.to.clone())),
            }
        }
        if out.lost.is_empty() && out.named.is_empty() {
            out.taken = missing(&before, &after);
        }
        out
    }
}

/// 開表（或上一次問過）之後，一步的結果哪裡變了；都是完整路徑。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// 改放到這裡。
    pub saved: Vec<String>,
    /// 本來要放這裡，現在有人用了。
    pub taken: Vec<String>,
    /// 多併進去的現有資料夾。
    pub merges: Vec<String>,
    /// 多取代的現有檔案。
    pub replaces: Vec<String>,
    /// 來源換了位置。
    pub from: Vec<String>,
    /// 來源（或目的資料夾）不在了的項目。
    pub lost: Vec<String>,
    /// 改名、建資料夾要用的名稱有人用：（誰、是不是資料夾）。
    pub named: Vec<(String, bool)>,
}

impl Changes {
    pub fn none(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub steps: Vec<StepTable>,
}

/// 開不了表的原因。`step` 從 0 起算。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindError {
    /// 現在沒有，前面的步驟也不會做出它。
    Missing { step: usize, path: String },
    /// 目的地到那時是檔案。
    NotFolder { step: usize, path: String },
    /// 前面的步驟已經把它移走或丟掉。
    Gone { step: usize, path: String },
    /// 改名、建資料夾要用的名稱有人用，前面的步驟也沒空出來。
    NameTaken { step: usize, path: String },
    /// 資料夾搬進自己裡面。
    IntoItself { step: usize, path: String },
}

impl BindError {
    /// 回給 AI 的說明。
    pub fn message(&self) -> String {
        let (step, why) = match self {
            Self::Missing { step, path } => (step, crate::t!(win_ai::plan_missing(path))),
            Self::NotFolder { step, path } => (step, crate::t!(win_ai::plan_not_folder(path))),
            Self::Gone { step, path } => (step, crate::t!(win_ai::plan_gone(path))),
            Self::NameTaken { step, path } => (step, crate::t!(win_ai::plan_name_taken(path))),
            Self::IntoItself { step, path } => (step, crate::t!(win_ai::plan_into_itself(path))),
        };
        crate::t!(win_ai::plan_step_bad(step + 1, &why))
    }
}

/// 一個來源或目的資料夾到底是誰。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Origin {
    /// 開表時就在這個位置的那一個。
    Disk(String),
    /// 第幾步第幾項做出來的（`inner` 是裡面的哪一個）。
    Made(Mark),
    /// 遠端的這個位置。
    Remote(String),
    /// 第幾步第幾項傳上去的，加上裡面的位置。
    Sent {
        step: usize,
        item: usize,
        inner: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Point {
    origin: Origin,
    /// 這幾步都要做，它才會在那裡。
    needs: Vec<By>,
    hint: Option<Hint>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Bound {
    items: Vec<Option<Point>>,
    into: Option<Point>,
    /// 要用的名稱本來有人用，是誰空出來的。
    freed: Vec<Option<By>>,
    /// 建資料夾：開表時就有了。
    existing: bool,
}

/// 已經做完的步驟：每一步實際拿走、搬了、做出什麼。
#[derive(Clone, Debug, Default)]
pub struct Past {
    steps: Vec<Event>,
}

#[derive(Clone, Debug, Default)]
struct Event {
    on: Vec<bool>,
    whole: bool,
    gone: Vec<String>,
    /// （原本、現在、哪一項）。
    moved: Vec<(String, String, usize)>,
    /// （哪一項、裡面的位置、實際位置）；併進原本就有的資料夾時，那個資料夾不是計畫放的。
    made: Vec<(usize, String, String)>,
    merged: Vec<String>,
    /// 併進現有資料夾時，新放進去的每一個。
    filled: Vec<String>,
    /// （連線、項目、遠端實際位置）。
    sent: Vec<(String, usize, String)>,
}

impl Past {
    /// 做完幾步（含沒做的）。
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// 記下剛做完的這一步。`actual`：表上第幾個 [`Output`] 實際放到哪裡（沒回報是 `None`）。
    pub fn record(
        &mut self,
        step: &PlanStep,
        table: &StepTable,
        actual: impl Fn(usize, &Output) -> Option<String>,
    ) {
        let mut event = Event {
            on: table.items.iter().map(|row| row.on).collect(),
            whole: step.kind == PlanKind::Compress,
            ..Event::default()
        };
        let now = |index: usize| {
            let output = &table.outputs[index];
            actual(index, output).unwrap_or_else(|| output.to.clone())
        };
        for row in table.items.iter().filter(|row| row.on) {
            if step.kind == PlanKind::Trash
                && let Some(from) = &row.from
            {
                event.gone.push(key(from));
            }
        }
        for (index, output) in table.outputs.iter().enumerate() {
            event.filled.extend(output.filled.iter().cloned());
            event.gone.extend(output.replaces.iter().map(|p| key(p)));
            let to = now(index);
            if output.merge {
                event.merged.push(to.clone());
            }
            match step.kind {
                PlanKind::Rename | PlanKind::Move => {
                    let from = table.items[output.item].from.as_deref();
                    if let Some(from) = from {
                        event.moved.push((key(from), to, output.item));
                    }
                }
                PlanKind::Upload => {
                    let connection = step.connection.clone().unwrap_or_default();
                    event.sent.push((connection, output.item, to));
                }
                PlanKind::Trash => {}
                PlanKind::NewFolder | PlanKind::Compress | PlanKind::Download => {
                    let item = match step.kind {
                        PlanKind::Download => output.item,
                        _ => 0,
                    };
                    event.made.push((item, String::new(), to));
                }
                PlanKind::Extract => {
                    for root in &output.roots {
                        event.made.push((0, key(root), to.clone()));
                    }
                }
            }
        }
        self.steps.push(event);
    }

    fn ran(&self, by: By) -> bool {
        self.steps.get(by.step).is_some_and(|event| match by.item {
            Some(item) => event.on.get(item).copied().unwrap_or(false),
            None => event.on.iter().any(|on| *on),
        })
    }

    /// `path` 是第 `from` 步之前的位置：現在在哪裡。
    fn follow(&self, path: &str, from: usize) -> Option<String> {
        let mut path = path.to_owned();
        for event in self.steps.iter().skip(from) {
            let now = key(&path);
            // 搬走的先看：同一步取代掉的是目的地原本那一個。
            let moved = event
                .moved
                .iter()
                .filter_map(|(old, new, _)| Some((old.len(), rest(&now, old)?, new)))
                .max_by_key(|(depth, ..)| *depth);
            if let Some((_, left, new)) = moved {
                path = below(new, tail(&path, left));
                continue;
            }
            if event.gone.iter().any(|gone| rest(&now, gone).is_some()) {
                return None;
            }
        }
        Some(path)
    }

    fn locate(&self, origin: &Origin) -> Option<String> {
        match origin {
            Origin::Disk(path) => self.follow(path, 0),
            Origin::Made(mark) => {
                let event = self.steps.get(mark.step)?;
                let inner = key(&mark.inner);
                let (_, left, path) = event
                    .made
                    .iter()
                    .filter(|(item, ..)| *item == mark.item)
                    .filter_map(|(_, root, path)| {
                        let left = match root.is_empty() {
                            true => inner.as_str(),
                            false => rest(&inner, root)?,
                        };
                        Some((root.len(), left, path))
                    })
                    .max_by_key(|(depth, ..)| *depth)?;
                let path = below(path, tail(&mark.inner, left));
                self.follow(&path, mark.step + 1)
            }
            Origin::Remote(_) | Origin::Sent { .. } => None,
        }
    }

    /// 計畫自己放的東西現在都在哪裡。
    fn ours(&self) -> Vec<(String, By)> {
        let mut out = Vec::new();
        for (step, event) in self.steps.iter().enumerate() {
            let by = |item: usize| By {
                step,
                item: (!event.whole).then_some(item),
            };
            let moved = event.moved.iter().map(|(_, to, item)| (to, *item));
            let made = event
                .made
                .iter()
                .filter(|(.., to)| !event.merged.contains(to));
            let made = made.map(|(item, _, to)| (to, *item));
            let filled = event.filled.iter().map(|path| (path, 0));
            for (path, item) in moved.chain(made).chain(filled) {
                if let Some(now) = self.follow(path, step + 1) {
                    out.push((now, by(item)));
                }
            }
        }
        out
    }
}

/// 看一個位置現在有沒有東西。
pub type DiskLook = Arc<dyn Fn(&str) -> Option<Seen> + Send + Sync>;

/// 看過的位置記著：勾來勾去看的都是開表時的磁碟。
struct Snapshot {
    look: DiskLook,
    seen: Mutex<HashMap<String, Option<Seen>>>,
}

impl Snapshot {
    fn at(&self, path: &str) -> Option<Seen> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        *seen.entry(key(path)).or_insert_with(|| (self.look)(path))
    }
}

/// 解壓縮放到目的資料夾最上層的一個。
struct Part {
    /// 要叫的名稱。
    asked: String,
    folder: bool,
    /// 在壓縮檔裡的位置；空的是整包。
    from: Vec<String>,
    /// 裡面的東西。
    entries: Vec<(String, bool)>,
}

/// 一個計畫、目前的勾選與算好的表。
pub struct Sheet {
    plan: Plan,
    facts: Facts,
    bound: Vec<Bound>,
    disk: Snapshot,
    table: Table,
}

impl Sheet {
    /// 開表：照全部勾著決定後面的步驟指誰，再照目前的勾選算表。
    pub fn open(plan: Plan, facts: Facts) -> Result<Self, BindError> {
        Self::open_on(plan, facts, Arc::new(on_disk))
    }

    pub fn open_on(plan: Plan, facts: Facts, look: DiskLook) -> Result<Self, BindError> {
        let disk = Snapshot {
            look,
            seen: Mutex::default(),
        };
        let bound = {
            let look = |path: &str| disk.at(path);
            let past = Past::default();
            let mut walk = Walk::new(&plan, &facts, &look, None, &past, None);
            for step in 0..plan.steps.len() {
                walk.step(step)?;
            }
            walk.bound
        };
        let mut sheet = Self {
            plan,
            facts,
            bound,
            disk,
            table: Table::default(),
        };
        sheet.table = sheet.work_out();
        Ok(sheet)
    }

    fn work_out(&self) -> Table {
        let look = |path: &str| self.disk.at(path);
        resolve(
            &self.plan,
            &self.facts,
            &self.bound,
            &Past::default(),
            None,
            &look,
        )
    }

    /// 用現在的磁碟重算還沒做的步驟；做完的（`past`）留空。只算 `agreed`（使用者同意的表）
    /// 上會做的項目：那時做不成的，後來做得成也不做。
    pub fn again(&self, facts: &Facts, past: &Past, agreed: &Table, look: Look<'_>) -> Table {
        resolve(&self.plan, facts, &self.bound, past, Some(agreed), look)
    }

    /// 這一項的來源是開表時就在本機的：那時的位置。前面步驟做出來的、遠端的是 `None`。
    pub fn original(&self, step: usize, item: usize) -> Option<&str> {
        match &self.bound.get(step)?.items.get(item)?.as_ref()?.origin {
            Origin::Disk(path) => Some(path),
            _ => None,
        }
    }

    /// 開表時就看得到的壓縮檔：（第幾步、完整路徑）。
    pub fn archives(&self) -> Vec<(usize, String)> {
        self.plan
            .steps
            .iter()
            .enumerate()
            .filter(|(_, step)| step.kind == PlanKind::Extract)
            .filter_map(|(at, _)| Some((at, self.original(at, 0)?.to_owned())))
            .collect()
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    pub fn row(&self, step: usize, item: usize) -> Option<&Row> {
        self.table.steps.get(step)?.items.get(item)
    }

    /// 這一項會不會做：自己勾著，而且做得成。
    pub fn on(&self, step: usize, item: usize) -> bool {
        self.row(step, item).is_some_and(|row| row.on)
    }

    pub fn step_on(&self, step: usize) -> bool {
        self.table.steps.get(step).is_some_and(StepTable::on)
    }

    /// 有沒有任何一項要做。
    pub fn anything(&self) -> bool {
        self.table.steps.iter().any(StepTable::on)
    }

    /// 勾或取消第 `step` 步的這幾項，重算整張表。
    pub fn set_items(&mut self, step: usize, items: &[usize], checked: bool) {
        for &item in items {
            self.plan.set_item(step, item, checked);
        }
        self.table = self.work_out();
    }
}

/// 照順序走一遍，算出 `past` 之後每一步的表。純函式：磁碟只透過 `look` 看。
fn resolve(
    plan: &Plan,
    facts: &Facts,
    bound: &[Bound],
    past: &Past,
    agreed: Option<&Table>,
    look: Look<'_>,
) -> Table {
    let mut walk = Walk::new(plan, facts, look, Some(bound), past, agreed);
    let steps = (0..plan.steps.len()).map(|step| match step < past.len() {
        true => StepTable::default(),
        // 只有開表那一次會回錯。
        false => walk.step(step).unwrap_or_default(),
    });
    Table {
        steps: steps.collect(),
    }
}

/// 走每一步時的狀態。
struct Walk<'a> {
    plan: &'a Plan,
    facts: &'a Facts,
    world: World<'a>,
    /// 開表：正在決定後面的步驟指誰（全部當作勾著）。
    binding: bool,
    bound: Vec<Bound>,
    past: &'a Past,
    /// 按了確定之後：只有這張表上會做的才做。
    agreed: Option<&'a Table>,
    /// 這次算的步驟哪些項目會做。
    on: Vec<Vec<bool>>,
    /// [`Origin`] 現在是假想磁碟上的哪一個。
    disk: HashMap<String, usize>,
    made: HashMap<Mark, usize>,
    /// 誰把這個名稱空出來。
    freed: HashMap<String, By>,
    /// 被拿走的位置。
    gone: Vec<String>,
    /// 另外取了名的：（原本要放的位置、實際那一個）。
    renamed: Vec<(String, usize)>,
    /// 看不到內容的壓縮檔：（解到哪個資料夾、實際的新資料夾）。
    unknown: Vec<(String, usize)>,
    /// 傳上去的：（連線、遠端位置、哪一項）。
    sent: Vec<(String, String, By)>,
    /// 正在解的壓縮檔：不能取代它自己。
    reading: Option<usize>,
}

/// `left` 是 `path` 尾巴的 [`key`] 寫法：換回原本的大小寫。
fn tail<'p>(path: &'p str, left: &'p str) -> &'p str {
    let path = path.trim_end_matches('\\');
    path.len()
        .checked_sub(left.len())
        .and_then(|at| path.get(at..))
        .unwrap_or(left)
}

fn below(folder: &str, inner: &str) -> String {
    match inner.is_empty() {
        true => folder.to_owned(),
        false => join(folder, inner),
    }
}

/// 遠端 `path` 在 `outer` 裡面（或就是它）時剩下的那一段。
fn remote_rest<'p>(path: &'p str, outer: &str) -> Option<&'p str> {
    let left = path.strip_prefix(outer.trim_end_matches('/'))?;
    match left.strip_prefix('/') {
        Some(left) => Some(left),
        None => left.is_empty().then_some(left),
    }
}

fn remote_join(folder: &str, name: &str) -> String {
    match name.is_empty() {
        true => folder.to_owned(),
        false => format!("{}/{name}", folder.trim_end_matches('/')),
    }
}

fn lowered(mark: &Mark) -> Mark {
    Mark {
        inner: key(&mark.inner),
        ..mark.clone()
    }
}

impl<'a> Walk<'a> {
    fn new(
        plan: &'a Plan,
        facts: &'a Facts,
        look: Look<'a>,
        bound: Option<&[Bound]>,
        past: &'a Past,
        agreed: Option<&'a Table>,
    ) -> Self {
        let mut walk = Self {
            plan,
            facts,
            world: World::new(look),
            binding: bound.is_none(),
            bound: bound.map(<[_]>::to_vec).unwrap_or_default(),
            past,
            agreed,
            on: past.steps.iter().map(|event| event.on.clone()).collect(),
            disk: HashMap::new(),
            made: HashMap::new(),
            freed: HashMap::new(),
            gone: Vec::new(),
            renamed: Vec::new(),
            unknown: Vec::new(),
            sent: Vec::new(),
            reading: None,
        };
        for (path, by) in past.ours() {
            if let Some(node) = walk.world.find(&path) {
                walk.world.nodes[node].placed = Some(by);
                // 下載的是檔案還是資料夾，開表時不知道；算法要跟那時一樣。
                if plan.steps[by.step].kind == PlanKind::Download {
                    walk.world.nodes[node].folder = None;
                }
            }
        }
        for (step, event) in past.steps.iter().enumerate() {
            for (connection, item, path) in &event.sent {
                let by = By {
                    step,
                    item: Some(*item),
                };
                walk.sent.push((connection.clone(), path.clone(), by));
            }
        }
        // 走之前就在的（原本就在的、前面已經做出來的）先找好。
        let points: Vec<Origin> = walk
            .bound
            .iter()
            .skip(past.len())
            .flat_map(|b| b.items.iter().flatten().chain(&b.into))
            .map(|point| point.origin.clone())
            .collect();
        for origin in points {
            let ready = match &origin {
                Origin::Disk(_) => true,
                Origin::Made(mark) => mark.step < past.len(),
                _ => false,
            };
            if !ready {
                continue;
            }
            let Some(node) = past.locate(&origin).and_then(|p| walk.world.find(&p)) else {
                continue;
            };
            match origin {
                Origin::Disk(path) => walk.disk.insert(key(&path), node),
                Origin::Made(mark) => {
                    if !mark.inner.is_empty() && walk.unsure(mark.step) {
                        walk.world.nodes[node].folder = None;
                    }
                    walk.made.insert(lowered(&mark), node)
                }
                _ => None,
            };
        }
        walk
    }

    /// 這一步做出來的東西裡面有什麼，開表時不知道。
    fn unsure(&self, step: usize) -> bool {
        match self.plan.steps[step].kind {
            PlanKind::Download => true,
            PlanKind::Extract => {
                let late = self.facts.late.get(step).copied().unwrap_or(false);
                late || self.facts.contents.get(step).is_none_or(Option::is_none)
            }
            _ => false,
        }
    }

    // ---- 開表時：決定指誰 ----

    fn hint_of(&self, node: usize, path: &str) -> Option<Hint> {
        if let Some(mark) = &self.world.nodes[node].made {
            return (self.plan.steps[mark.step].kind == PlanKind::Extract)
                .then_some(Hint::Extracted(mark.step));
        }
        let path = key(path);
        self.renamed
            .iter()
            .any(|(asked, _)| rest(&path, asked).is_some())
            .then_some(Hint::Original)
    }

    fn point_at(&mut self, node: usize, path: &str) -> Point {
        let found = &self.world.nodes[node];
        let origin = match (&found.made, &found.base) {
            (Some(mark), _) => {
                self.made.insert(lowered(mark), node);
                Origin::Made(mark.clone())
            }
            (None, base) => {
                let base = base.clone().unwrap_or_else(|| path.to_owned());
                self.disk.insert(key(&base), node);
                Origin::Disk(base)
            }
        };
        let mut needs = Vec::new();
        let mut at = Some(node);
        while let Some(here) = at {
            let node = &self.world.nodes[here];
            if let Some(by) = node.placed
                && !needs.contains(&by)
            {
                needs.push(by);
            }
            at = node.parent;
        }
        Point {
            origin,
            needs,
            hint: self.hint_of(node, path),
        }
    }

    /// 計畫寫的這個本機路徑，輪到這一步時是哪一個。
    fn point(&mut self, step: usize, path: &str) -> Result<Point, BindError> {
        if let Some(node) = self.world.find(path) {
            return Ok(self.point_at(node, path));
        }
        let wanted = key(path);
        // 前面的步驟本來要放在這裡、另外取了名的；再來是看不到內容的壓縮檔裡的。
        let mut near: Vec<(usize, &str, usize)> = self
            .renamed
            .iter()
            .filter_map(|(asked, node)| Some((asked.len(), rest(&wanted, asked)?, *node)))
            .collect();
        near.reverse();
        near.sort_by_key(|(depth, ..)| std::cmp::Reverse(*depth));
        let inside = self
            .unknown
            .iter()
            .rev()
            .filter_map(|(into, node)| Some((into.len(), rest(&wanted, into)?, *node)));
        near.extend(inside);
        for (_, left, node) in near {
            let left = tail(path, left);
            if self.world.there(node)
                && let Some(node) = self.world.descend(node, left, true)
            {
                return Ok(self.point_at(node, path));
            }
        }
        let path = path.to_owned();
        Err(
            match self.gone.iter().any(|gone| rest(&wanted, gone).is_some()) {
                true => BindError::Gone { step, path },
                false => BindError::Missing { step, path },
            },
        )
    }

    fn remote_point(&self, connection: &str, path: &str) -> Point {
        let found = self
            .sent
            .iter()
            .rev()
            .filter(|(there, ..)| there == connection)
            .filter_map(|(_, sent, by)| Some((sent.len(), remote_rest(path, sent)?, *by)))
            .max_by_key(|(depth, ..)| *depth);
        match found {
            Some((_, inner, by)) => Point {
                origin: Origin::Sent {
                    step: by.step,
                    item: by.item.unwrap_or_default(),
                    inner: inner.to_owned(),
                },
                needs: vec![by],
                hint: None,
            },
            None => Point {
                origin: Origin::Remote(path.to_owned()),
                needs: Vec::new(),
                hint: None,
            },
        }
    }

    fn bind(&mut self, at: usize) -> Result<(), BindError> {
        let step = &self.plan.steps[at];
        let connection = step.connection.clone().unwrap_or_default();
        let mut bound = Bound::default();
        for item in &step.items {
            bound.items.push(match &item.from {
                Some(from) if step.kind.remote_source() => {
                    Some(self.remote_point(&connection, from))
                }
                Some(from) => Some(self.point(at, from)?),
                None => None,
            });
            let freed = match (step.kind, &item.to) {
                (PlanKind::Rename | PlanKind::NewFolder, Some(to)) => {
                    self.freed.get(&key(to)).copied()
                }
                _ => None,
            };
            bound.freed.push(freed);
        }
        let into = match step.kind {
            PlanKind::Move | PlanKind::Extract | PlanKind::Download | PlanKind::Upload => {
                step.into.clone()
            }
            PlanKind::Compress => step.into.as_deref().and_then(parent),
            PlanKind::NewFolder => {
                let to = step.items.first().and_then(|i| i.to.as_deref());
                to.and_then(parent)
            }
            PlanKind::Rename | PlanKind::Trash => None,
        };
        if let Some(into) = into {
            bound.into = Some(match step.kind.remote_target() {
                true => self.remote_point(&connection, &into),
                false => self.point(at, &into)?,
            });
        }
        self.bound.push(bound);
        Ok(())
    }

    // ---- 走一步 ----

    fn ready(&self, by: By) -> bool {
        if by.step < self.past.len() {
            return self.past.ran(by);
        }
        self.on.get(by.step).is_some_and(|on| match by.item {
            Some(item) => on.get(item).copied().unwrap_or(false),
            None => on.iter().any(|on| *on),
        })
    }

    fn missing_steps(&self, point: &Point) -> Option<Blocked> {
        let mut steps: Vec<usize> = point
            .needs
            .iter()
            .filter(|by| !self.ready(**by))
            .map(|by| by.step)
            .collect();
        steps.sort_unstable();
        steps.dedup();
        (!steps.is_empty()).then_some(Blocked {
            steps,
            why: Why::Cancelled,
        })
    }

    /// 本機的那一個現在是哪個節點。
    fn node(&self, point: &Point) -> Result<usize, Blocked> {
        if let Some(blocked) = self.missing_steps(point) {
            return Err(blocked);
        }
        let node = match &point.origin {
            Origin::Disk(path) => self.disk.get(&key(path)),
            Origin::Made(mark) => self.made.get(&lowered(mark)),
            Origin::Remote(_) | Origin::Sent { .. } => None,
        };
        let taken = node.and_then(|&node| self.world.nodes[node].taken);
        node.copied()
            .filter(|&node| self.world.there(node))
            .ok_or_else(|| Blocked {
                steps: taken.map(|by| by.step).into_iter().collect(),
                why: Why::Lost,
            })
    }

    /// 遠端的那一個現在的位置。
    fn remote(&self, point: &Point) -> Result<String, Blocked> {
        if let Some(blocked) = self.missing_steps(point) {
            return Err(blocked);
        }
        match &point.origin {
            Origin::Remote(path) => Ok(path.clone()),
            Origin::Sent { step, item, inner } => {
                let by = By {
                    step: *step,
                    item: Some(*item),
                };
                let sent = self.sent.iter().find(|(.., b)| *b == by);
                sent.map(|(_, path, _)| remote_join(path, inner))
                    .ok_or(Blocked {
                        steps: vec![*step],
                        why: Why::Lost,
                    })
            }
            _ => Err(Blocked {
                steps: Vec::new(),
                why: Why::Lost,
            }),
        }
    }

    fn step(&mut self, at: usize) -> Result<StepTable, BindError> {
        if self.binding {
            self.bind(at)?;
        }
        self.reading = None;
        let step = &self.plan.steps[at];
        let kind = step.kind;
        let bound = self.bound[at].clone();
        let mut table = StepTable {
            items: step
                .items
                .iter()
                .map(|item| Row {
                    from: item.from.clone(),
                    to: item.to.clone(),
                    ..Row::default()
                })
                .collect(),
            into: match kind {
                PlanKind::Compress => step.into.as_deref().and_then(parent),
                _ => step.into.clone(),
            },
            ..StepTable::default()
        };
        // 目的資料夾；做不成的話整步都做不成。
        let mut into = None;
        let mut whole = None;
        if let Some(point) = &bound.into {
            let found = match kind.remote_target() {
                true => self.remote(point).map(|path| (0, path)),
                false => self.node(point).map(|node| (node, self.world.path(node))),
            };
            let folder =
                |node: usize| kind.remote_target() || self.world.nodes[node].folder != Some(false);
            match found {
                Ok((node, path)) if !folder(node) => {
                    if self.binding {
                        return Err(BindError::NotFolder { step: at, path });
                    }
                    whole = Some(Blocked {
                        steps: Vec::new(),
                        why: Why::Lost,
                    });
                }
                Ok((node, path)) => {
                    table.into = Some(path);
                    into = Some(node);
                }
                Err(blocked) => whole = Some(blocked),
            }
        }
        // 來源；這一步開始前在哪裡。
        let mut ready: Vec<(usize, usize)> = Vec::new();
        let agreed = self.agreed.and_then(|table| table.steps.get(at));
        for (index, item) in step.items.iter().enumerate() {
            // 同意的表上不做的，照那張表留著。
            let row = agreed.and_then(|step| step.items.get(index));
            if let Some(row) = row.filter(|row| !row.on) {
                table.items[index] = row.clone();
                continue;
            }
            let point = bound.items[index].as_ref();
            let into_hint = bound.into.as_ref().and_then(|p| p.hint);
            table.items[index].hint = point.and_then(|p| p.hint).or(match into_hint {
                Some(Hint::Extracted(step)) => Some(Hint::Extracted(step)),
                _ => None,
            });
            let found = match point {
                None => Ok(0),
                Some(point) if kind.remote_source() => self.remote(point).map(|path| {
                    table.items[index].from = Some(path);
                    0
                }),
                Some(point) => self.node(point).inspect(|&node| {
                    table.items[index].from = Some(self.world.path(node));
                }),
            };
            match (found, &whole) {
                (Err(blocked), _) => table.items[index].blocked = Some(blocked),
                (_, Some(blocked)) => table.items[index].blocked = Some(blocked.clone()),
                (Ok(node), None) if item.checked || self.binding => ready.push((index, node)),
                _ => {}
            }
        }
        let into = into.unwrap_or_default();
        match kind {
            PlanKind::NewFolder => self.new_folder(at, into, &ready, &bound, &mut table)?,
            PlanKind::Rename => self.rename(at, &ready, &bound, &mut table)?,
            PlanKind::Move => self.move_in(at, into, &ready, &mut table)?,
            PlanKind::Trash => {
                for &(index, node) in &ready {
                    self.take(node, at, index);
                    table.items[index].on = true;
                }
            }
            PlanKind::Compress => self.compress(at, into, &ready, &mut table),
            PlanKind::Extract => self.extract(at, into, &ready, &mut table),
            PlanKind::Upload => self.upload(at, &ready, &mut table),
            PlanKind::Download => self.download(at, into, &ready, &mut table),
        }
        self.on.push(table.items.iter().map(|row| row.on).collect());
        Ok(table)
    }

    /// 拿走（搬、丟）一個。
    fn take(&mut self, node: usize, step: usize, item: usize) {
        let by = By {
            step,
            item: Some(item),
        };
        let path = key(&self.world.path(node));
        self.world.detach(node, by);
        self.freed.insert(path.clone(), by);
        self.gone.push(path);
    }

    /// 放好了一個：另外取名的記著原本要放哪裡。
    fn placed(&mut self, node: usize, by: By, into: &str, asked: &str) {
        self.world.nodes[node].placed = Some(by);
        let wanted = join(into, asked);
        let real = self.world.path(node);
        if key(&wanted) != key(&real) {
            self.renamed.push((key(&wanted), node));
        }
    }

    /// 做出來的：後面指著它（或它裡面）的先找好，之後被搬走也認得。
    fn register(&mut self, step: usize, item: usize, roots: &[(String, usize)]) {
        if self.binding {
            return;
        }
        let wanted: Vec<Mark> = self
            .bound
            .iter()
            .skip(step + 1)
            .flat_map(|b| b.items.iter().flatten().chain(&b.into))
            .filter_map(|point| match &point.origin {
                Origin::Made(mark) if mark.step == step && mark.item == item => Some(mark.clone()),
                _ => None,
            })
            .collect();
        for mark in wanted {
            let inner = key(&mark.inner);
            let found = roots
                .iter()
                .filter_map(|(root, node)| {
                    let left = match root.is_empty() {
                        true => inner.as_str(),
                        false => rest(&inner, root)?,
                    };
                    Some((root.len(), left, *node))
                })
                .max_by_key(|(depth, ..)| *depth);
            if let Some((_, left, node)) = found {
                let left = tail(&mark.inner, left);
                if let Some(node) = self.world.descend(node, left, true) {
                    self.made.insert(lowered(&mark), node);
                }
            }
        }
    }

    /// 占著名稱的這個檔可不可以被取代：原本就在的一般檔案。計畫自己做出來、放過來的
    /// （或在那種資料夾裡的）不取代。
    fn replaceable(&self, node: usize) -> bool {
        if self.reading == Some(node) {
            return false;
        }
        let found = &self.world.nodes[node];
        let mut at = Some(node);
        while let Some(here) = at {
            let node = &self.world.nodes[here];
            if node.made.is_some() || node.placed.is_some() {
                return false;
            }
            at = node.parent;
        }
        found.folder == Some(false) && !found.link
    }

    /// `asked` 要放進 `into`：可以用的名稱，與被取代的檔。
    fn name_for(
        &mut self,
        into: usize,
        asked: &str,
        folder: Option<bool>,
        replace: bool,
        by: By,
    ) -> (String, Vec<String>) {
        let Some(there) = self.world.child(into, asked) else {
            return (asked.to_owned(), Vec::new());
        };
        if replace && folder == Some(false) && self.replaceable(there) {
            // 沿用舊檔名稱的大小寫。
            let name = self.world.nodes[there].name.clone();
            let path = self.world.path(there);
            self.world.detach(there, by);
            return (name, vec![path]);
        }
        let name = self.world.free_name(into, asked, folder == Some(true));
        (name, Vec::new())
    }

    fn new_folder(
        &mut self,
        at: usize,
        into: usize,
        ready: &[(usize, usize)],
        bound: &Bound,
        table: &mut StepTable,
    ) -> Result<(), BindError> {
        let Some(&(index, _)) = ready.first() else {
            return Ok(());
        };
        let asked = self.plan.steps[at].items[index]
            .to
            .clone()
            .unwrap_or_default();
        let name = leaf(&asked).to_owned();
        let by = By {
            step: at,
            item: Some(index),
        };
        if let Some(there) = self.world.child(into, &name) {
            let folder = self.world.nodes[there].folder == Some(true);
            let path = self.world.path(there);
            if self.binding && folder {
                self.bound[at].existing = true;
            } else if self.binding {
                return Err(BindError::NameTaken {
                    step: at,
                    path: asked,
                });
            }
            if !folder || !self.bound[at].existing && !self.hold(at) {
                table.items[index].blocked = Some(self.busy(at, &bound.freed, index, path, folder));
                return Ok(());
            }
            table.existing = true;
            table.items[index].to = Some(path.clone());
            table.items[index].on = true;
            table.outputs.push(Output {
                merge: true,
                ..Output::new(index, leaf(&path).to_owned(), path)
            });
            self.register(at, index, &[(String::new(), there)]);
            return Ok(());
        }
        let mark = Mark {
            step: at,
            item: 0,
            inner: String::new(),
        };
        let node = self
            .world
            .make(into, &name, Some(true), Some(mark), Some(by), false);
        self.register(at, 0, &[(String::new(), node)]);
        let to = self.world.path(node);
        table.items[index].to = Some(to.clone());
        table.items[index].on = true;
        table.outputs.push(Output::new(index, name, to));
        Ok(())
    }

    /// 名稱有人用：原本是前面哪一步要空出來的。
    fn busy(
        &self,
        at: usize,
        freed: &[Option<By>],
        index: usize,
        path: String,
        folder: bool,
    ) -> Blocked {
        let by = freed.get(index).copied().flatten();
        let cancelled = by.filter(|by| !self.ready(*by) && by.step < at);
        Blocked {
            steps: cancelled.map(|by| by.step).into_iter().collect(),
            why: match cancelled {
                Some(_) => Why::Cancelled,
                None => Why::Taken { path, folder },
            },
        }
    }

    fn hold(&self, at: usize) -> bool {
        self.facts.hold.get(at).copied().unwrap_or(false)
    }

    /// 這一步可不可以取代。
    fn replaces(&self, at: usize) -> bool {
        let kept = self.facts.keep.get(at).is_some_and(Option::is_some);
        self.plan.steps[at].replace && !self.hold(at) && !kept
    }

    /// 互相交換名稱的項目：批次改名排不出順序，跟平常一樣不做。
    fn swaps(&self, at: usize, ready: &[(usize, usize)]) -> Vec<usize> {
        let mut homes: HashMap<usize, Vec<(usize, OsString, OsString)>> = HashMap::new();
        for &(index, node) in ready {
            let found = &self.world.nodes[node];
            let to = self.plan.steps[at].items[index].to.as_deref();
            if let (Some(home), Some(to)) = (found.parent, to) {
                let pair = (index, found.name.clone().into(), leaf(to).into());
                homes.entry(home).or_default().push(pair);
            }
        }
        let mut out = Vec::new();
        for all in homes.into_values() {
            let names = all.iter().map(|(_, old, new)| (old.clone(), new.clone()));
            let pairs: Vec<_> = names.collect();
            let found = rename_many::arrange(&pairs, &[]).problems;
            let swaps =
                |p: &Option<Problem>| p.as_ref().is_some_and(|p| p.kind == ProblemKind::Cycle);
            let found = all.iter().zip(&found).filter(|(_, p)| swaps(p));
            out.extend(found.map(|((index, ..), _)| *index));
        }
        out
    }

    fn rename(
        &mut self,
        at: usize,
        ready: &[(usize, usize)],
        bound: &Bound,
        table: &mut StepTable,
    ) -> Result<(), BindError> {
        // 決定後面的步驟指誰時，當作換成了：指著它們的跟這一步連在一起，不會拿到沒換的那個。
        let swaps = match self.binding {
            true => Vec::new(),
            false => self.swaps(at, ready),
        };
        for &index in &swaps {
            table.items[index].blocked = Some(Blocked {
                steps: Vec::new(),
                why: Why::Swap,
            });
        }
        // 同一步裡的項目可以互相讓出名稱，所以先全部拿起來再放。
        let mut active: Vec<(usize, usize, usize, String, String)> = ready
            .iter()
            .filter(|(index, _)| !swaps.contains(index))
            .filter_map(|&(index, node)| {
                let to = self.plan.steps[at].items[index].to.as_deref()?;
                let found = &self.world.nodes[node];
                Some((
                    index,
                    node,
                    found.parent?,
                    found.name.clone(),
                    leaf(to).to_owned(),
                ))
            })
            .collect();
        loop {
            let by = |index| By {
                step: at,
                item: Some(index),
            };
            for (index, node, ..) in &active {
                self.world.detach(*node, by(*index));
            }
            let mut taken = None;
            let mut placed = 0;
            for (index, node, home, _, new) in &active {
                if let Some(there) = self.world.child(*home, new) {
                    taken = Some((*index, there));
                    break;
                }
                self.world.attach(*node, *home, new);
                placed += 1;
            }
            let Some((index, there)) = taken else {
                break;
            };
            let path = self.world.path(there);
            let folder = self.world.nodes[there].folder == Some(true);
            for (index, node, ..) in &active[..placed] {
                self.world.detach(*node, by(*index));
            }
            for (_, node, home, old, _) in &active {
                self.world.attach(*node, *home, old);
            }
            if self.binding {
                return Err(BindError::NameTaken { step: at, path });
            }
            table.items[index].blocked = Some(self.busy(at, &bound.freed, index, path, folder));
            active.retain(|(other, ..)| *other != index);
        }
        for (index, node, _, _, new) in active {
            let by = By {
                step: at,
                item: Some(index),
            };
            let from = table.items[index].from.clone().unwrap_or_default();
            let to = self.world.path(node);
            if key(&from) != key(&to) {
                self.freed.insert(key(&from), by);
                self.gone.push(key(&from));
            }
            self.world.nodes[node].placed = Some(by);
            table.items[index].to = Some(to.clone());
            table.items[index].on = true;
            table.outputs.push(Output::new(index, new, to));
        }
        Ok(())
    }

    fn move_in(
        &mut self,
        at: usize,
        into: usize,
        ready: &[(usize, usize)],
        table: &mut StepTable,
    ) -> Result<(), BindError> {
        let folder = self.world.path(into);
        let replace = self.replaces(at);
        for &(index, node) in ready {
            let by = By {
                step: at,
                item: Some(index),
            };
            if self.world.inside(into, node) && self.binding {
                let path = self.world.path(node);
                return Err(BindError::IntoItself { step: at, path });
            }
            // 前面取消了才會變成已經在那裡、或搬進自己裡面。
            if self.world.inside(into, node) || self.world.nodes[node].parent == Some(into) {
                table.items[index].blocked = Some(Blocked {
                    steps: Vec::new(),
                    why: Why::Lost,
                });
                continue;
            }
            let asked = self.world.nodes[node].name.clone();
            let is_folder = self.world.nodes[node].folder;
            self.take(node, at, index);
            let (name, replaces) = self.name_for(into, &asked, is_folder, replace, by);
            self.world.attach(node, into, &name);
            self.placed(node, by, &folder, &asked);
            let to = self.world.path(node);
            table.items[index].to = Some(to.clone());
            table.items[index].on = true;
            table.outputs.push(Output {
                replaces,
                ..Output::new(index, asked, to)
            });
        }
        Ok(())
    }

    fn compress(
        &mut self,
        at: usize,
        into: usize,
        ready: &[(usize, usize)],
        table: &mut StepTable,
    ) {
        let Some(&(first, _)) = ready.first() else {
            return;
        };
        let step = &self.plan.steps[at];
        let asked = leaf(step.into.as_deref().unwrap_or_default()).to_owned();
        let by = By {
            step: at,
            item: None,
        };
        // 要壓進去的就是（或裝著）那個同名的檔：不能取代它。
        let there = self.world.child(into, &asked);
        let source = there.is_some_and(|there| {
            ready
                .iter()
                .any(|&(_, node)| self.world.inside(there, node))
        });
        let replace = self.replaces(at) && !source;
        let (name, replaces) = self.name_for(into, &asked, Some(false), replace, by);
        let mark = Mark {
            step: at,
            item: 0,
            inner: String::new(),
        };
        let node = self
            .world
            .make(into, &name, Some(false), Some(mark), Some(by), false);
        let folder = self.world.path(into);
        self.placed(node, by, &folder, &asked);
        self.register(at, 0, &[(String::new(), node)]);
        let to = self.world.path(node);
        for row in &mut table.items {
            row.to = Some(to.clone());
        }
        for &(index, _) in ready {
            table.items[index].on = true;
        }
        table.outputs.push(Output {
            replaces,
            ..Output::new(first, asked, to)
        });
    }

    /// `top`（裡面是 `entries`）能不能併進 `there`：要併的都是資料夾對資料夾、檔案對檔案。
    /// 能的話回傳裡面會換掉幾個檔。
    fn merges(&mut self, there: usize, entries: &[(String, bool)]) -> Option<usize> {
        let plain =
            |node: &crate::plan_disk::Node, folder: bool| node.folder == Some(folder) && !node.link;
        if !plain(&self.world.nodes[there], true) {
            return None;
        }
        let mut over = 0;
        'entries: for (path, folder) in entries {
            let mut here = there;
            let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
            for (depth, part) in parts.iter().enumerate() {
                let Some(next) = self.world.child(here, part) else {
                    continue 'entries;
                };
                let file = depth + 1 == parts.len() && !folder;
                if !plain(&self.world.nodes[next], !file) || self.reading == Some(next) {
                    return None;
                }
                over += usize::from(file);
                here = next;
            }
        }
        Some(over)
    }

    /// 把 `entries` 放進 `top`；已經有的檔換掉，回傳換掉哪些、新放了哪些。
    fn fill(
        &mut self,
        at: usize,
        top: usize,
        inner: &str,
        entries: &[(String, bool)],
    ) -> (Vec<String>, Vec<String>) {
        let by = By {
            step: at,
            item: Some(0),
        };
        let (mut replaced, mut filled) = (Vec::new(), Vec::new());
        for (path, folder) in entries {
            let mut here = top;
            let mut at_inner = inner.to_owned();
            let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
            for (depth, part) in parts.iter().enumerate() {
                at_inner = match at_inner.is_empty() {
                    true => (*part).to_owned(),
                    false => format!("{at_inner}\\{part}"),
                };
                let file = depth + 1 == parts.len() && !folder;
                let mut name = (*part).to_owned();
                if let Some(there) = self.world.child(here, part) {
                    let ours = self.world.nodes[there].made.as_ref();
                    // 同一個壓縮檔裡只差大小寫的同名：引擎自己處理，不算取代。
                    if !file || ours.is_some_and(|mark| mark.step == at) {
                        here = there;
                        continue;
                    }
                    name = self.world.nodes[there].name.clone();
                    replaced.push(self.world.path(there));
                    self.world.detach(there, by);
                }
                let mark = Mark {
                    step: at,
                    item: 0,
                    inner: at_inner.clone(),
                };
                here = self
                    .world
                    .make(here, &name, Some(!file), Some(mark), Some(by), false);
                filled.push(self.world.path(here));
            }
        }
        (replaced, filled)
    }

    fn extract(&mut self, at: usize, into: usize, ready: &[(usize, usize)], table: &mut StepTable) {
        let Some(&(index, archive)) = ready.first() else {
            return;
        };
        table.items[index].on = true;
        self.reading = Some(archive);
        let stem = archive_stem(&self.world.nodes[archive].name);
        let folder = self.world.path(into);
        let by = By {
            step: at,
            item: Some(0),
        };
        let direct = self.facts.direct.get(at).copied().unwrap_or(false);
        let late = self.facts.late.get(at).copied().unwrap_or(false);
        let replace = self.replaces(at);
        let Some(contents) = self.facts.contents.get(at).and_then(Option::as_ref) else {
            // 內容要到那時才知道：解到一個確切名稱的新資料夾。
            table.unknown = true;
            table.wrapped = true;
            let (name, _) = self.name_for(into, &stem, Some(true), false, by);
            let mark = Mark {
                step: at,
                item: 0,
                inner: String::new(),
            };
            let node = self
                .world
                .make(into, &name, Some(true), Some(mark), Some(by), true);
            self.placed(node, by, &folder, &stem);
            self.unknown.push((key(&folder), node));
            self.register(at, 0, &[(String::new(), node)]);
            table.outputs.push(Output {
                roots: vec![String::new()],
                ..Output::new(index, stem, self.world.path(node))
            });
            return;
        };
        let wrapped = !direct && contents.tops.len() > 1;
        // 整包放進一個資料夾。
        let whole = || Part {
            asked: stem.clone(),
            folder: true,
            from: vec![String::new()],
            entries: contents.entries.clone(),
        };
        let mut parts: Vec<Part> = match wrapped {
            true => vec![whole()],
            false => contents
                .tops
                .iter()
                .map(|(top, is_folder)| {
                    let mut roots = vec![top.clone()];
                    if late && contents.tops.len() == 1 {
                        roots.push(String::new());
                    }
                    Part {
                        asked: top.clone(),
                        folder: *is_folder,
                        from: roots,
                        entries: contents.under(top),
                    }
                })
                .collect(),
        };
        // 那時才列得出來的：會取代東西才照平常的放法（停下來問），不然照表上寫的解到新資料夾。
        if late && !direct {
            let mut over = 0;
            for part in parts.iter().filter(|_| replace) {
                let there = self.world.child(into, &part.asked);
                over += there.map_or(0, |there| match part.folder {
                    true => self.merges(there, &part.entries).unwrap_or(0),
                    false => usize::from(self.replaceable(there)),
                });
            }
            let lifted = contents.tops.len() == 1 && contents.tops[0].1;
            if over == 0 && lifted {
                parts[0].asked = stem.clone();
            } else if over == 0 {
                parts = vec![whole()];
            }
            table.wrapped = over == 0 && !lifted || wrapped;
        } else {
            table.wrapped = wrapped;
        }
        // 新資料夾一定是新的：不併進已經有的。
        let fresh = late && !direct && parts.len() == 1 && {
            let part = &parts[0];
            let there = self.world.child(into, &part.asked);
            let over = |there| self.merges(there, &part.entries).unwrap_or(0) > 0;
            part.folder && !there.is_some_and(over)
        };
        let mut roots = Vec::new();
        for part in parts {
            let Part {
                asked,
                folder: is_folder,
                from,
                entries,
            } = part;
            // 後面的步驟認的位置：包一層的算在那一層底下，不包的從最上層的名稱算起。
            let inner = match (late, from.iter().all(String::is_empty)) {
                (true, _) => String::new(),
                (false, true) => stem.clone(),
                (false, false) => asked.clone(),
            };
            let there = self.world.child(into, &asked);
            let merge = is_folder && replace && !fresh;
            let merging = match there {
                Some(there) if merge => self.merges(there, &entries).map(|_| there),
                _ => None,
            };
            let (node, merged, replaces, filled) = match merging {
                Some(there) => {
                    let (replaces, filled) = self.fill(at, there, &inner, &entries);
                    (there, true, replaces, filled)
                }
                None => {
                    let (name, replaces) =
                        self.name_for(into, &asked, Some(is_folder), replace, by);
                    let mark = Mark {
                        step: at,
                        item: 0,
                        inner: inner.clone(),
                    };
                    let node =
                        self.world
                            .make(into, &name, Some(is_folder), Some(mark), Some(by), false);
                    self.fill(at, node, &inner, &entries);
                    self.placed(node, by, &folder, &asked);
                    (node, false, replaces, Vec::new())
                }
            };
            let from = match late {
                true => from,
                // 開表時就看得到的：位置從放到目的地的名稱算起。
                false => vec![inner.clone()],
            };
            roots.extend(from.iter().map(|root| (key(root), node)));
            table.outputs.push(Output {
                merge: merged,
                replaces,
                roots: from,
                filled: if merged { filled } else { Vec::new() },
                ..Output::new(index, asked, self.world.path(node))
            });
        }
        self.register(at, 0, &roots);
    }

    fn upload(&mut self, at: usize, ready: &[(usize, usize)], table: &mut StepTable) {
        let connection = self.plan.steps[at].connection.clone().unwrap_or_default();
        let into = table.into.clone().unwrap_or_default();
        for &(index, node) in ready {
            let asked = self.world.nodes[node].name.clone();
            let folder = self.world.nodes[node].folder == Some(true);
            let taken = |name: &str| {
                let path = remote_join(&into, name);
                let sent = self.sent.iter().map(|(there, sent, _)| (there, sent));
                let remote = self.facts.remote.iter().map(|(there, path)| (there, path));
                sent.chain(remote)
                    .any(|(there, used)| *there == connection && *used == path)
            };
            let mut name = asked.clone();
            let mut n = 2;
            while taken(&name) {
                name = numbered(&asked, folder, n);
                n += 1;
            }
            let to = remote_join(&into, &name);
            let by = By {
                step: at,
                item: Some(index),
            };
            self.sent.push((connection.clone(), to.clone(), by));
            table.items[index].to = Some(to.clone());
            table.items[index].on = true;
            table.outputs.push(Output::new(index, asked, to));
        }
    }

    fn download(
        &mut self,
        at: usize,
        into: usize,
        ready: &[(usize, usize)],
        table: &mut StepTable,
    ) {
        let folder = self.world.path(into);
        for &(index, _) in ready {
            let by = By {
                step: at,
                item: Some(index),
            };
            let to = self.plan.steps[at].items[index].to.as_deref();
            let asked = leaf(to.unwrap_or_default()).to_owned();
            // 是檔案還是資料夾要連上才知道：同名的一律另外取名，不併進去。
            let (name, _) = self.name_for(into, &asked, None, false, by);
            let mark = Mark {
                step: at,
                item: index,
                inner: String::new(),
            };
            let node = self
                .world
                .make(into, &name, None, Some(mark), Some(by), true);
            self.placed(node, by, &folder, &asked);
            self.register(at, index, &[(String::new(), node)]);
            let to = self.world.path(node);
            table.items[index].to = Some(to.clone());
            table.items[index].on = true;
            table.outputs.push(Output::new(index, asked, to));
        }
    }
}

#[cfg(test)]
mod tests;
