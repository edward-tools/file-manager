//! 整個計畫的對照：亂數做幾百個一般計畫，在暫存資料夾真的做一次，磁碟要跟按確定時
//! 表上寫的一模一樣，沒列的檔一個都不能變。
//!
//! 丟掉用假的回收筒；下載上傳用示範伺服器，下載的檔由這裡照要求的名稱寫出來。

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use fm_app::demo::DemoServers;
use fm_app::main_view::plan_words::notes;
use fm_core::ai_plan::{AskStep, PlanKind, PlanReport, StepState};
use fm_core::net::{Command, Event, Servers, Work};
use fm_core::plan_sheet::{Hint, Sheet, StepTable, Table, Why};
use fm_core::remote::{AiSwitch, RenameItem};

use super::*;

/// 一個檔案的內容；壓縮檔看裡面有什麼。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Data {
    Text(String),
    /// 裡面的每一個（`/` 隔開的位置）；資料夾是 `None`。
    Zip(BTreeMap<String, Option<Data>>),
}

/// 小寫的相對位置 →（照原樣的位置、內容；資料夾是 `None`）。
type Tree = BTreeMap<String, (String, Option<Data>)>;

fn data(bytes: &[u8]) -> Data {
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else {
        return Data::Text(String::from_utf8_lossy(bytes).into_owned());
    };
    let mut inside = BTreeMap::new();
    for at in 0..zip.len() {
        let mut entry = zip.by_index(at).unwrap();
        let name = entry.name().unwrap().replace('\\', "/");
        let content = (!entry.is_dir()).then(|| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            data(&bytes)
        });
        inside.insert(name.trim_end_matches('/').to_owned(), content);
    }
    Data::Zip(plain(inside))
}

/// 有沒有另外寫出上層資料夾不算不一樣：全部補上。
fn plain(mut inside: BTreeMap<String, Option<Data>>) -> BTreeMap<String, Option<Data>> {
    for name in inside.keys().cloned().collect::<Vec<_>>() {
        let mut rest = name.as_str();
        while let Some((up, _)) = rest.rsplit_once('/') {
            inside.entry(up.to_owned()).or_insert(None);
            rest = up;
        }
    }
    inside
}

fn tree(root: &Path) -> Tree {
    fn walk(root: &Path, at: &Path, out: &mut Tree) {
        for entry in fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if path.is_dir() {
                walk(root, &path, out);
                out.insert(name.to_lowercase(), (name, None));
            } else {
                let found = data(&fs::read(&path).unwrap());
                out.insert(name.to_lowercase(), (name, Some(found)));
            }
        }
    }
    let mut out = Tree::new();
    walk(root, root, &mut out);
    out
}

/// 照表上寫的做一遍，只在記憶體裡。
struct Replay {
    root: String,
    tree: Tree,
}

impl Replay {
    fn rel(&self, path: &str) -> String {
        let head = path.get(..self.root.len()).unwrap_or_default();
        assert_eq!(head.to_lowercase(), self.root.to_lowercase(), "{path}");
        path[self.root.len()..].trim_matches('\\').to_owned()
    }

    fn get(&self, rel: &str) -> Option<&Data> {
        self.tree.get(&rel.to_lowercase())?.1.as_ref()
    }

    /// 拿走這個與裡面的；回傳（相對於它的位置，內容）。
    fn take(&mut self, rel: &str) -> Vec<(String, Option<Data>)> {
        let low = rel.to_lowercase();
        let inner = format!("{low}\\");
        let keys: Vec<String> = self
            .tree
            .keys()
            .filter(|k| **k == low || k.starts_with(&inner))
            .cloned()
            .collect();
        assert!(!keys.is_empty(), "表上的來源不在：{rel}");
        let all = keys.iter().map(|key| self.tree.remove(key).unwrap());
        all.map(|(path, found)| (path[rel.len()..].trim_matches('\\').to_owned(), found))
            .collect()
    }

    /// 放一個東西；原本有檔案的話，一定要是表上寫著會取代的。
    fn put(&mut self, rel: &str, found: Option<Data>, replaces: &[String]) {
        let mut rest = rel;
        while let Some((up, _)) = rest.rsplit_once('\\') {
            let folder = (up.to_owned(), None);
            let there = self.tree.entry(up.to_lowercase()).or_insert(folder);
            assert!(there.1.is_none(), "{rel} 要放進一個檔案裡");
            rest = up;
        }
        let low = rel.to_lowercase();
        match (self.tree.get(&low), &found) {
            (None, _) => {}
            (Some((_, None)), None) => return,
            _ => assert!(
                replaces.contains(&low),
                "表上沒寫會取代 {rel}：{replaces:?}"
            ),
        }
        self.tree.insert(low, (rel.to_owned(), found));
    }

    fn step(&mut self, kind: PlanKind, step: &StepTable) {
        let on: Vec<&str> = step
            .items
            .iter()
            .filter(|row| row.on)
            .filter_map(|row| row.from.as_deref())
            .collect();
        let replaces: Vec<String> = step
            .replaces()
            .map(|path| self.rel(path).to_lowercase())
            .collect();
        for path in &replaces {
            assert!(
                self.get(path).is_some(),
                "寫著會取代，但那裡沒有檔案：{path}"
            );
        }
        match kind {
            PlanKind::NewFolder if step.on() => {
                let to = self.rel(&step.outputs[0].to);
                self.put(&to, None, &[]);
            }
            PlanKind::Trash => {
                for from in on {
                    let from = self.rel(from);
                    self.take(&from);
                }
            }
            PlanKind::Rename | PlanKind::Move => {
                let mut held = Vec::new();
                for output in &step.outputs {
                    let from = step.items[output.item].from.as_deref().unwrap();
                    let from = self.rel(from);
                    held.push((self.rel(&output.to), self.take(&from)));
                }
                for (to, all) in held {
                    for (inner, found) in all {
                        let at = format!("{to}\\{inner}");
                        self.put(at.trim_end_matches('\\'), found, &replaces);
                    }
                }
            }
            PlanKind::Compress if step.on() => {
                let mut inside = BTreeMap::new();
                for from in on {
                    let from = self.rel(from);
                    let kept = self.tree.clone();
                    let name = from.rsplit('\\').next().unwrap().to_owned();
                    for (inner, found) in self.take(&from) {
                        let at = format!("{name}/{}", inner.replace('\\', "/"));
                        inside.insert(at.trim_end_matches('/').to_owned(), found);
                    }
                    self.tree = kept;
                }
                let to = self.rel(&step.outputs[0].to);
                self.put(&to, Some(Data::Zip(plain(inside))), &replaces);
            }
            PlanKind::Extract if step.on() => {
                let archive = self.rel(on[0]);
                let Some(Data::Zip(inside)) = self.get(&archive).cloned() else {
                    panic!("要解的不是壓縮檔：{archive}");
                };
                let mut inside = inside;
                let lone = inside.keys().filter(|k| !k.contains('/')).count() == 1;
                let one = inside.keys().next().cloned().unwrap_or_default();
                if step.unknown && lone && inside[&one].is_none() {
                    // 整包只有一個資料夾：它就是表上寫的那個新資料夾，不包兩層。
                    let all = std::mem::take(&mut inside).into_iter();
                    let all = all.filter_map(|(k, v)| {
                        Some((k.strip_prefix(&format!("{one}/"))?.to_owned(), v))
                    });
                    inside = all.collect();
                }
                for output in &step.outputs {
                    let to = self.rel(&output.to);
                    let top = output.top().filter(|_| !step.wrapped).unwrap_or_default();
                    self.put(&to, inside.get(top).cloned().flatten(), &replaces);
                    for (name, found) in &inside {
                        let inner = match top {
                            "" => Some(name.as_str()),
                            top => name.strip_prefix(top).and_then(|n| n.strip_prefix('/')),
                        };
                        if let Some(inner) = inner {
                            let at = format!("{to}\\{}", inner.replace('/', "\\"));
                            self.put(&at, found.clone(), &replaces);
                        }
                    }
                }
            }
            PlanKind::Download => {
                for output in &step.outputs {
                    let from = step.items[output.item].from.clone().unwrap();
                    let to = self.rel(&output.to);
                    self.put(&to, Some(Data::Text(from)), &[]);
                }
            }
            _ => {}
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, most: usize) -> usize {
        (self.next() % most.max(1) as u64) as usize
    }

    fn one(&mut self, all: &[String]) -> String {
        all[self.below(all.len())].clone()
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap()
}

fn up(path: &str) -> &str {
    path.rsplit_once('\\').unwrap().0
}

const REMOTE: [&str; 5] = [
    "/home/demo/文件/清單.csv",
    "/home/demo/照片/海邊.jpg",
    "/home/demo/報告.pdf",
    "/home/demo/文件/a.txt",
    "/home/demo/照片/a.txt",
];

/// 計畫裡搬走（`to` 是搬到哪裡）、丟掉之後，還叫得出來的路徑。
fn gone(all: &mut Vec<String>, from: &str, to: Option<&str>) {
    let inner = format!("{from}\\");
    all.retain_mut(|path| {
        if path != from && !path.starts_with(&inner) {
            return true;
        }
        if let Some(to) = to {
            *path = format!("{to}{}", &path[from.len()..]);
        }
        to.is_some()
    });
    all.sort();
    all.dedup();
}

/// 計畫裡互相換了名稱之後，每個路徑變成什麼。
fn swapped(all: &mut [String], a: &str, b: &str) {
    for path in all {
        for (from, to) in [(a, b), (b, a)] {
            let left = path.strip_prefix(from).map(str::to_owned);
            if let Some(left) = left.filter(|l| l.is_empty() || l.starts_with('\\')) {
                *path = format!("{to}{left}");
                break;
            }
        }
    }
}

/// 換了名稱的那幾個（換不成，用到它們的都不能做）與本來就在磁碟上的：搬走、丟掉跟著變。
/// 搬過去的地方已經有東西會另外取名，不再追。
fn follow(all: &mut Vec<String>, from: &str, to: Option<&str>, used: &[String]) {
    let to = to.filter(|to| !used.iter().any(|path| path == to));
    gone(all, from, to);
}

/// 計畫，與每一步開始時哪些路徑指的是換過名稱的。
type Made = (Vec<AskStep>, Vec<Vec<String>>);

/// 擺好檔案，想一個一般人會要的計畫；路徑照「每一步都用原本的名稱做成」來寫，跟 AI 一樣。
fn plan(random: &mut Random, app: &App, at: &str, remote: bool) -> Made {
    let path = |rel: &str| app.sandbox.text(&format!("{at}/{rel}"));
    let mut folders = vec![app.sandbox.text(at)];
    for name in ["x", "y", "x/in", "a"] {
        if random.below(4) > 0 {
            fs::create_dir_all(path(name)).unwrap();
            let parts: Vec<&str> = name.split('/').collect();
            for n in 1..=parts.len() {
                let folder = path(&parts[..n].join("/"));
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
        }
    }
    let mut files = Vec::new();
    let mut zips = Vec::new();
    for folder in &folders {
        for name in ["a.txt", "b.txt", "d.tar.gz", "c.zip"] {
            if random.below(2) == 0 {
                continue;
            }
            let file = format!("{folder}\\{name}");
            let rel = file[app.sandbox.root.to_str().unwrap().len() + 1..].to_owned();
            if name == "c.zip" {
                let shape: &[&str] = [
                    &["a.txt"][..],
                    &["a.txt", "b.txt"],
                    &["x/a.txt", "x/in/b.txt"],
                    &["c/a.txt", "c/n/b.txt"],
                    &["a.txt", "x/a.txt"],
                ][random.below(5)];
                let texts: Vec<String> = shape.iter().map(|n| format!("{rel}:{n}")).collect();
                let pairs = shape.iter().copied().zip(texts.iter().map(String::as_str));
                app.sandbox.zip(&rel, None, &pairs.collect::<Vec<_>>());
                zips.push(file.clone());
            } else {
                app.sandbox.file(&rel, &format!("{rel} 的內容"));
            }
            files.push(file);
        }
    }
    if files.is_empty() {
        app.sandbox.file(&format!("{at}/a.txt"), "只有一個");
        files.push(path("a.txt"));
    }
    let mut steps = Vec::new();
    let root = app.sandbox.text(at);
    let mut real = files.clone();
    real.extend(folders.iter().filter(|f| **f != root).cloned());
    let mut odd: Vec<String> = Vec::new();
    let mut marks: Vec<Vec<String>> = Vec::new();
    for _ in 0..2 + random.below(5) {
        let mut all = files.clone();
        all.extend(folders.iter().filter(|f| **f != root).cloned());
        if all.is_empty() {
            break;
        }
        let before = odd.clone();
        let replace = random.below(2) == 0;
        // 兩個來源：不同名、互不包含。
        let mut two = vec![random.one(&all), random.one(&all)];
        let nested = |a: &str, b: &str| a.starts_with(&format!("{b}\\"));
        if two[0] == two[1] || nested(&two[0], &two[1]) || nested(&two[1], &two[0]) {
            two.pop();
        }
        let kinds = if remote { 11 } else { 9 };
        steps.push(match random.below(kinds + 1) {
            swap if swap == kinds => {
                let a = random.one(&all);
                let near = all.iter().filter(|b| up(b) == up(&a) && **b != a);
                let near: Vec<String> = near.cloned().collect();
                if near.is_empty() {
                    continue;
                }
                let b = random.one(&near);
                for all in [&mut files, &mut folders, &mut zips, &mut real, &mut odd] {
                    swapped(all, &a, &b);
                }
                let inner = real.iter().filter(|p| nested(p, &a) || nested(p, &b));
                odd.extend(inner.cloned());
                let item = |path: &str, name: &str| RenameItem {
                    path: path.to_owned(),
                    name: leaf(name).to_owned(),
                };
                let items = vec![item(&a, &b), item(&b, &a)];
                odd.extend([a, b]);
                AskStep::Rename { items }
            }
            0 => {
                let name = ["x", "n", "a"][random.below(3)];
                let made = format!("{}\\{name}", random.one(&folders));
                folders.push(made.clone());
                AskStep::NewFolder { path: made }
            }
            1 | 2 => {
                let from = random.one(&all);
                let name = ["a.txt", "n.txt", "x", "c.zip", "x.tar.gz"][random.below(5)];
                let to = format!("{}\\{name}", up(&from));
                follow(&mut real, &from, Some(&to), &all);
                follow(&mut odd, &from, Some(&to), &all);
                // 偶爾忘了它已經改名、搬走，還用舊的路徑。
                if random.below(12) > 0 {
                    for all in [&mut files, &mut folders, &mut zips] {
                        gone(all, &from, Some(&to));
                    }
                }
                AskStep::Rename {
                    items: vec![RenameItem {
                        path: from,
                        name: name.into(),
                    }],
                }
            }
            3 | 4 => {
                let into = random.one(&folders);
                two.retain(|from| up(from) != into && into != *from && !nested(&into, from));
                if two.is_empty() {
                    continue;
                }
                for from in &two {
                    let to = format!("{into}\\{}", leaf(from));
                    follow(&mut real, from, Some(&to), &all);
                    follow(&mut odd, from, Some(&to), &all);
                    if random.below(12) > 0 {
                        for all in [&mut files, &mut folders, &mut zips] {
                            gone(all, from, Some(&to));
                        }
                    }
                }
                AskStep::Move {
                    paths: two,
                    into,
                    replace,
                }
            }
            5 => {
                let from = random.one(&all);
                follow(&mut real, &from, None, &all);
                follow(&mut odd, &from, None, &all);
                if random.below(6) > 0 {
                    for all in [&mut files, &mut folders, &mut zips] {
                        gone(all, &from, None);
                    }
                }
                AskStep::Trash { paths: vec![from] }
            }
            6 => {
                if two.len() == 2 && leaf(&two[0]) == leaf(&two[1]) {
                    two.pop();
                }
                let output = format!("{}\\c.zip", random.one(&folders));
                files.push(output.clone());
                zips.push(output.clone());
                AskStep::Compress {
                    output,
                    sources: two,
                    replace,
                }
            }
            7 | 8 => {
                if zips.is_empty() {
                    continue;
                }
                let into = random.one(&folders);
                files.push(format!("{into}\\c\\a.txt"));
                files.push(format!("{into}\\a.txt"));
                folders.push(format!("{into}\\c"));
                AskStep::Extract {
                    archive: random.one(&zips),
                    into: Some(into),
                    replace,
                }
            }
            9 => {
                let into = random.one(&folders);
                let mut paths = vec![REMOTE[random.below(5)], REMOTE[random.below(5)]];
                paths.dedup();
                files.extend(paths.iter().map(|p| format!("{into}\\{}", leaf(p))));
                AskStep::Download {
                    connection: "站".into(),
                    paths: paths.into_iter().map(str::to_owned).collect(),
                    into,
                }
            }
            _ => {
                if files.is_empty() {
                    continue;
                }
                AskStep::Upload {
                    connection: "站".into(),
                    sources: vec![random.one(&files)],
                    into: "/home/demo/備份".into(),
                }
            }
        });
        marks.push(before);
    }
    if steps.is_empty() {
        steps.push(AskStep::NewFolder { path: path("n") });
        marks.push(Vec::new());
    }
    (steps, marks)
}

/// 換不成名稱：用到換過的那幾個的，表上都不能做。回傳看了幾項。
fn nothing_uses_swapped(sheet: &Sheet, marks: &[Vec<String>]) -> usize {
    let mut seen = 0;
    for (at, (step, odd)) in sheet.plan().steps.iter().zip(marks).enumerate() {
        let into = match step.kind {
            PlanKind::Compress => step.into.as_deref().map(up),
            PlanKind::NewFolder => step.items[0].to.as_deref().map(up),
            _ => step.into.as_deref(),
        };
        // 要換的其中一個因為前面取消而沒有了：另一個只是一般的改名，做得成就不算交換。
        let rows = &sheet.table().steps[at].items;
        if step.kind == PlanKind::Rename && rows.len() == 2 && rows.iter().any(|row| row.on) {
            let other = rows.iter().find(|row| !row.on);
            let why = other.and_then(|row| Some(&row.blocked.as_ref()?.why));
            assert_eq!(
                why,
                Some(&Why::Cancelled),
                "互相交換卻做了\n{}",
                shown(sheet)
            );
            return seen;
        }
        let uses = |path: Option<&str>| path.is_some_and(|p| odd.iter().any(|o| o == p));
        for (index, item) in step.items.iter().enumerate() {
            if uses(into) || uses(item.from.as_deref()) {
                assert!(!sheet.on(at, index), "用到換不成名稱的\n{}", shown(sheet));
                seen += 1;
            }
        }
    }
    seen
}

/// 哪一件傳輸、放哪個資料夾、每個（遠端位置、寫成的名稱）。
type Wanted = (u64, PathBuf, Vec<(String, String)>);

/// 照表上的名稱把下載的檔寫出來（示範伺服器只回報，不碰磁碟）。
struct Writes {
    demo: DemoServers,
    wanted: Mutex<Vec<Wanted>>,
    clobbered: AtomicBool,
}

impl Servers for Writes {
    fn send(&self, command: Command) {
        let mut wanted = self.wanted.lock().unwrap();
        match &command {
            Command::Prepare {
                id,
                work: Work::Download { into, .. },
                exact,
                ..
            } => wanted.push((*id, into.clone(), exact.clone())),
            Command::Start { id, .. } => {
                let found = wanted.iter().find(|(one, ..)| one == id);
                for (from, name) in found.into_iter().flat_map(|(_, _, exact)| exact) {
                    let to = found.unwrap().1.join(name);
                    if to.exists() {
                        self.clobbered.store(true, SeqCst);
                    }
                    fs::write(to, from).unwrap();
                }
            }
            _ => {}
        }
        drop(wanted);
        self.demo.send(command);
    }
    fn events(&self) -> async_channel::Receiver<Event> {
        self.demo.events()
    }
    fn active(&self) -> usize {
        self.demo.active()
    }
    fn shut_down(&self) -> async_channel::Receiver<()> {
        self.demo.shut_down()
    }
}

/// 表寫成看得懂的樣子，對不起來的時候印。
fn shown(sheet: &Sheet) -> String {
    let mut out = String::new();
    for (at, step) in sheet.table().steps.iter().enumerate() {
        out += &format!("{}. {:?}\n", at + 1, sheet.plan().steps[at].kind);
        for (index, row) in step.items.iter().enumerate() {
            out += &format!("   {row:?} {:?}\n", notes(sheet, at, index).note);
        }
        for output in &step.outputs {
            out += &format!("   => {output:?}\n");
        }
    }
    out
}

#[derive(Default)]
struct Tally {
    ran: usize,
    refused: usize,
    unticked: usize,
    asked: usize,
    swapped: usize,
}

/// 做一個計畫，跟表對。
fn one(app: &mut App, random: &mut Random, at: &str, tally: &mut Tally, remote: bool) {
    fs::create_dir_all(app.sandbox.path(at)).unwrap();
    let (steps, marks) = plan(random, app, at, remote);
    let answer = app.ask(Ask::ProposePlan {
        steps: steps.clone(),
    });
    let Answer::Job(job) = answer else {
        tally.refused += 1;
        return;
    };
    let main = app.main.clone();
    // 看完壓縮檔裡面才跳出表；湊不起來的計畫在這時退回。
    let start = Instant::now();
    loop {
        if app.main.read_with(&app.cx, |m, _| {
            matches!(m.files.dialog, Some(Dialog::AiPlan(_))) && !m.ai_window_held()
        }) {
            break;
        }
        if start.elapsed() > Duration::from_millis(300) && app.job(job.id, false).status.finished()
        {
            tally.refused += 1;
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(30));
        app.quick();
    }
    let sheet = |app: &App, read: &mut dyn FnMut(&Sheet)| {
        app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
            Some(Dialog::AiPlan(form)) => read(&form.sheet),
            _ => panic!("沒有計畫的表"),
        });
    };
    if random.below(2) == 0 {
        for _ in 0..1 + random.below(2) {
            let step = random.below(steps.len());
            let mut count = 0;
            sheet(app, &mut |s| count = s.plan().steps[step].items.len());
            let item = random.below(count);
            main.update(&mut app.cx, |m, cx| m.toggle_plan_item(step, item, cx));
        }
        tally.unticked += 1;
    }
    sheet(app, &mut |s| {
        tally.swapped += nothing_uses_swapped(s, &marks)
    });
    let mut table = Table::default();
    let mut kinds = Vec::new();
    let mut text = String::new();
    let mut anything = false;
    sheet(app, &mut |s| {
        table = s.table().clone();
        kinds = s.plan().steps.iter().map(|s| s.kind).collect();
        let root = format!("{:?}", app.sandbox.text(at));
        text = shown(s).replace(root.trim_matches('"'), "~");
        anything = s.anything();
    });
    let before = tree(&app.sandbox.path(at));
    app.arm();
    app.cx.update(|window, cx| {
        main.update(cx, |m, cx| m.answer_plan(anything, window, cx));
    });

    // 要用的在看不到內容的壓縮檔裡：開表時只能猜。
    let guessed = |at: usize| {
        let mut rows = table.steps[at].items.iter();
        rows.any(|row| matches!(row.hint, Some(Hint::Extracted(from)) if table.steps[from].unknown))
    };
    // 表上寫「那時會先停下來問」的才可以問；回「停在這裡」。
    let mut stopped = None;
    let start = Instant::now();
    let report: PlanReport = loop {
        let question = main.read_with(&app.cx, |m, _| {
            let plan = m.ai.plans.iter().find(|p| p.id == job.id)?;
            let mut steps = plan.plan.steps.iter();
            let step = steps.position(|s| s.state == StepState::Asking)?;
            Some((step, plan.question.as_ref()?.0.clone()))
        });
        if let Some((step, question)) = question {
            let upload = kinds[step] == PlanKind::Upload && question.contains("遠端");
            let late = table.steps[step].unknown && question.contains("現在看得到");
            let fair = upload || late || guessed(step);
            assert!(fair, "不該停下來問：{question}\n{text}");
            stopped = Some(step);
            tally.asked += 1;
            app.cx.update(|window, cx| {
                main.update(cx, |m, cx| {
                    m.answer_plan_question(job.id, false, window, cx);
                });
            });
        }
        let running = |m: &Main| m.ai.plans.iter().any(|p| p.id == job.id && !p.finished);
        if !app.main.read_with(&app.cx, |m, _| running(m)) {
            let info = app.job(job.id, false);
            if info.status.finished() {
                match info.result.map(|r| *r) {
                    Some(Answer::Plan(report)) => break report,
                    other => panic!("{other:?}\n{text}"),
                }
            }
        }
        assert!(start.elapsed() < Duration::from_secs(60), "做不完\n{text}");
        app.quick();
    };
    // 解開看不到內容的壓縮檔之後，後面猜裡面有什麼猜錯了：那一步做不成，停在那裡。
    let failed = report
        .steps
        .iter()
        .position(|s| s.state == StepState::Failed);
    if let Some(at) = failed.filter(|_| stopped.is_none()) {
        let reason = report.steps[at].reason.clone().unwrap_or_default();
        // 把別的檔改名成 .zip 又拿去解，也做不成。
        let wrong = ["壓縮檔損壞", "不是壓縮檔"];
        let broken = kinds[at] == PlanKind::Extract && wrong.iter().any(|w| reason.contains(w));
        let fair = broken || guessed(at) && reason.contains("已經不在");
        assert!(fair, "{report:?}\n{text}");
        stopped = Some(at);
        tally.asked += 1;
    }
    if anything && stopped.is_none() {
        for (step, done) in table.steps.iter().zip(&report.steps) {
            let state = if step.on() {
                StepState::Done
            } else {
                StepState::Skipped
            };
            assert_eq!(done.state, state, "{done:?}\n{text}");
            // 遠端的看不到磁碟，看回報的位置。
            if done.action == PlanKind::Upload {
                let wanted: Vec<_> = step.outputs.iter().map(|o| Some(o.to.clone())).collect();
                let real: Vec<_> = done.done.iter().map(|c| c.to.clone()).collect();
                assert_eq!(real, wanted, "{text}");
            }
        }
    }
    let mut replay = Replay {
        root: app.sandbox.text(at),
        tree: before.clone(),
    };
    let last = stopped.unwrap_or(kinds.len());
    for (step, kind) in table.steps.iter().zip(&kinds).take(last) {
        if anything {
            replay.step(*kind, step);
        }
    }
    let after = tree(&app.sandbox.path(at));
    if after != replay.tree {
        let differs = |a: &Tree, b: &Tree| -> Vec<String> {
            let odd = a.iter().filter(|(key, found)| b.get(*key) != Some(found));
            odd.map(|(_, (path, found))| format!("{path}：{found:?}"))
                .collect()
        };
        panic!(
            "跟表不一樣\n{text}表上該有：{:#?}\n磁碟上是：{:#?}\n{report:?}",
            differs(&replay.tree, &after),
            differs(&after, &replay.tree),
        );
    }
    app.main
        .update(&mut app.cx, |m, cx| m.close_plan(job.id, cx));
    tally.ran += usize::from(anything);
    let _ = fs::remove_dir_all(app.sandbox.path(at));
}

/// `FM_COMPARE_SEED` 換一批計畫（平常固定同一批）。
fn rounds(mut app: App, seed: u64, count: usize, remote: bool) {
    let other = std::env::var("FM_COMPARE_SEED").ok();
    let other: u64 = other.and_then(|s| s.parse().ok()).unwrap_or(0);
    let seed = seed.wrapping_add(other.wrapping_mul(0x1_0001_0001));
    let bin = app.sandbox.path("bin");
    fs::create_dir_all(&bin).unwrap();
    fm_win::stand_in_bin(&app.sandbox.path("work"), &bin);
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx);
    });
    app.step();
    let mut tally = Tally::default();
    let started = Instant::now();
    for round in 0..count * 3 {
        if tally.ran >= count {
            break;
        }
        // 每一個計畫自己的種子：壞的那個可以單獨重跑。
        let mut random = Random(seed ^ (round as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        println!("計畫 {seed:#x}/{round}");
        one(
            &mut app,
            &mut random,
            &format!("work/p{round}"),
            &mut tally,
            remote,
        );
    }
    println!(
        "做了 {} 個（其中 {} 個有取消幾項、{} 個停下來問），退回 {} 個，用到換不成名稱的 {} 項，{:?}",
        tally.ran,
        tally.unticked,
        tally.asked,
        tally.refused,
        tally.swapped,
        started.elapsed()
    );
    assert_eq!(tally.ran, count, "做成的太少");
    assert!(tally.swapped > 0, "沒有換名稱的");
    app.close();
}

fn local(cx: &mut TestAppContext, seed: u64) {
    let sandbox = Sandbox::new(&format!("compare-{seed:x}"));
    let mut app = App::open(cx, sandbox);
    app.allow();
    rounds(app, seed, 80, false);
}

#[gpui_kit::test]
fn plans_do_exactly_what_the_table_says_1(cx: &mut TestAppContext) {
    local(cx, 0x0101_2027);
}

#[gpui_kit::test]
fn plans_do_exactly_what_the_table_says_2(cx: &mut TestAppContext) {
    local(cx, 0x5eed_0002);
}

#[gpui_kit::test]
fn plans_do_exactly_what_the_table_says_3(cx: &mut TestAppContext) {
    local(cx, 0x5eed_0003);
}

#[gpui_kit::test]
fn plans_do_exactly_what_the_table_says_4(cx: &mut TestAppContext) {
    local(cx, 0x5eed_0004);
}

/// 夾著下載、上傳的。
#[gpui_kit::test]
fn plans_with_transfers_do_exactly_what_the_table_says(cx: &mut TestAppContext) {
    let servers = Arc::new(Writes {
        demo: DemoServers::new(true),
        wanted: Mutex::default(),
        clobbered: AtomicBool::new(false),
    });
    let sandbox = Sandbox::new("compare-remote");
    sandbox.file("work/a.txt", "a");
    let mut app = App::open_with(cx, sandbox, Some(servers.clone()));
    app.allow();
    super::remote::allowed(&mut app, super::remote::add_agent("站", "open.example"));
    // 兩個遠端資料夾各有一個 a.txt。
    for into in ["/home/demo/文件", "/home/demo/照片"] {
        let answer = app.ask(Ask::RemoteUpload {
            connection: "站".into(),
            sources: vec![app.sandbox.text("work/a.txt")],
            into: into.into(),
            replace: false,
        });
        assert!(matches!(answer, Answer::Transferred(done) if done.complete));
    }
    rounds(app, 0x5eed_0005, 50, true);
    assert!(!servers.clobbered.load(SeqCst), "下載蓋掉了現有的檔");
}
