//! 每一種容易做錯的情況各一個例子，最後用亂數產生的計畫對一遍。

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::ai_plan::PlanItem;

/// 記憶體裡的磁碟：路徑 → （寫法、是不是資料夾、內容）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fake(BTreeMap<String, (String, bool, String)>);

impl Fake {
    /// 結尾是 `\` 的是空資料夾；檔案的內容就是它的路徑。
    fn new(paths: &[&str]) -> Self {
        let mut out = Self::default();
        out.put(r"D:\w", true, "");
        for path in paths {
            let folder = path.ends_with('\\');
            out.put(path.trim_end_matches('\\'), folder, path);
        }
        out
    }

    fn put(&mut self, path: &str, folder: bool, text: &str) {
        let mut up = parent(path);
        while let Some(folder) = up {
            up = parent(&folder);
            self.0
                .entry(key(&folder))
                .or_insert((folder, true, String::new()));
        }
        let old = self
            .0
            .insert(key(path), (path.to_owned(), folder, text.to_owned()));
        assert!(old.is_none_or(|old| old.1 && folder), "蓋掉了 {path}");
    }

    fn at(&self, path: &str) -> Option<Seen> {
        self.0.get(&key(path)).map(|(_, folder, _)| Seen {
            folder: *folder,
            link: false,
        })
    }

    fn text(&self, path: &str) -> &str {
        &self
            .0
            .get(&key(path))
            .unwrap_or_else(|| panic!("沒有 {path}"))
            .2
    }

    /// 拿走 `path` 與裡面的；回傳（相對位置、是不是資料夾、內容）。
    fn take(&mut self, path: &str) -> Vec<(String, bool, String)> {
        let outer = key(path);
        let inside: Vec<String> = self
            .0
            .keys()
            .filter(|k| rest(k, &outer).is_some())
            .cloned()
            .collect();
        assert!(!inside.is_empty(), "來源不在：{path}");
        let taken = inside.iter().map(|k| {
            let (full, folder, text) = self.0.remove(k).unwrap();
            let left = rest(k, &outer).unwrap();
            (tail(&full, left).to_owned(), folder, text)
        });
        taken.collect()
    }

    fn move_to(&mut self, from: &str, to: &str) {
        let taken = self.take(from);
        for (inner, folder, text) in taken {
            self.put(&below(to, &inner), folder, &text);
        }
    }
}

/// 照表做一步。名稱、取代、併入都只看表；有沒寫在表上的同名就失敗。
fn act(disk: &mut Fake, step: &PlanStep, table: &StepTable, contents: Option<&Contents>) {
    for output in &table.outputs {
        for old in &output.replaces {
            disk.take(old);
        }
    }
    let from = |output: &Output| table.items[output.item].from.clone().unwrap();
    match step.kind {
        PlanKind::Trash => {
            for row in table.items.iter().filter(|r| r.on) {
                disk.take(row.from.as_ref().unwrap());
            }
        }
        PlanKind::NewFolder => {
            if !table.existing {
                disk.put(&table.outputs[0].to, true, "");
            }
        }
        PlanKind::Rename => {
            let held: Vec<_> = table
                .outputs
                .iter()
                .map(|o| (o, disk.take(&from(o))))
                .collect();
            for (output, taken) in held {
                for (inner, folder, text) in taken {
                    disk.put(&below(&output.to, &inner), folder, &text);
                }
            }
        }
        PlanKind::Move => {
            for output in &table.outputs {
                disk.move_to(&from(output), &output.to);
            }
        }
        PlanKind::Compress => {
            let sources: Vec<String> = table
                .items
                .iter()
                .filter(|r| r.on)
                .map(|r| disk.text(r.from.as_ref().unwrap()).to_owned())
                .collect();
            let text = format!("zip({})", sources.join(","));
            disk.put(&table.outputs[0].to, false, &text);
        }
        PlanKind::Extract => {
            let contents = contents.cloned().unwrap_or_default();
            for output in &table.outputs {
                let inside: Vec<(String, bool)> = match output.top().filter(|_| !table.wrapped) {
                    Some(top) => contents.under(top),
                    None => contents.entries.clone(),
                };
                if table.wrapped {
                    disk.put(&output.to, true, "");
                }
                for (path, folder) in inside {
                    let to = below(&output.to, &path);
                    if !folder || disk.at(&to).is_none() {
                        disk.put(&to, folder, "unpacked");
                    }
                }
            }
        }
        PlanKind::Upload => {
            for row in table.items.iter().filter(|r| r.on) {
                assert!(disk.at(row.from.as_ref().unwrap()).is_some());
            }
        }
        PlanKind::Download => {
            for output in &table.outputs {
                disk.put(&output.to, false, &format!("remote {}", from(output)));
            }
        }
    }
}

fn step(kind: PlanKind, into: &str, items: &[(&str, &str)]) -> PlanStep {
    let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    PlanStep {
        kind,
        into: some(into),
        connection: matches!(kind, PlanKind::Upload | PlanKind::Download).then(|| "nas".to_owned()),
        items: items
            .iter()
            .map(|(from, to)| PlanItem {
                from: some(from),
                to: some(to),
                checked: true,
            })
            .collect(),
        ..PlanStep::default()
    }
}

fn replacing(step: PlanStep) -> PlanStep {
    PlanStep {
        replace: true,
        ..step
    }
}

fn new_folder(path: &str) -> PlanStep {
    step(PlanKind::NewFolder, "", &[("", path)])
}

fn rename(from: &str, name: &str) -> PlanStep {
    let to = join(&parent(from).unwrap(), name);
    step(PlanKind::Rename, "", &[(from, &to)])
}

fn trash(path: &str) -> PlanStep {
    step(PlanKind::Trash, "", &[(path, "")])
}

fn put_into(kind: PlanKind, froms: &[&str], into: &str) -> PlanStep {
    let tos: Vec<String> = froms
        .iter()
        .map(|from| match kind {
            PlanKind::Upload => format!("{into}/{}", leaf(from)),
            _ => join(into, leaf(from)),
        })
        .collect();
    let items: Vec<(&str, &str)> = froms
        .iter()
        .zip(&tos)
        .map(|(a, b)| (*a, b.as_str()))
        .collect();
    step(kind, into, &items)
}

fn moves(froms: &[&str], into: &str) -> PlanStep {
    put_into(PlanKind::Move, froms, into)
}

fn download(froms: &[&str], into: &str) -> PlanStep {
    put_into(PlanKind::Download, froms, into)
}

fn upload(from: &str) -> PlanStep {
    put_into(PlanKind::Upload, &[from], "/in")
}

fn compress(froms: &[&str], output: &str) -> PlanStep {
    let items: Vec<(&str, &str)> = froms.iter().map(|from| (*from, output)).collect();
    step(PlanKind::Compress, output, &items)
}

fn extract(archive: &str, into: &str) -> PlanStep {
    step(PlanKind::Extract, into, &[(archive, "")])
}

fn zip(files: &[&str]) -> Contents {
    Contents::new(
        files
            .iter()
            .map(|f| (f.trim_end_matches('/').replace('/', "\\"), f.ends_with('/'))),
    )
}

struct Case {
    sheet: Sheet,
    disk: Fake,
}

fn open_with(
    paths: &[&str],
    steps: Vec<PlanStep>,
    contents: &[(usize, Contents)],
) -> Result<Case, BindError> {
    let disk = Fake::new(paths);
    let mut facts = Facts::new(steps.len());
    for (at, found) in contents {
        facts.contents[*at] = Some(found.clone());
    }
    let look = disk.clone();
    let sheet = Sheet::open_on(Plan { steps }, facts, Arc::new(move |p| look.at(p)))?;
    Ok(Case { sheet, disk })
}

fn open(paths: &[&str], steps: Vec<PlanStep>) -> Case {
    open_with(paths, steps, &[]).unwrap()
}

impl Case {
    fn on(&self, step: usize) -> bool {
        self.sheet.step_on(step)
    }

    fn untick(&mut self, step: usize) {
        let all: Vec<usize> = (0..self.sheet.plan().steps[step].items.len()).collect();
        self.sheet.set_items(step, &all, false);
    }

    fn from(&self, step: usize) -> &str {
        self.sheet.row(step, 0).unwrap().from.as_deref().unwrap()
    }

    fn to(&self, step: usize) -> Vec<&str> {
        let outputs = &self.sheet.table().steps[step].outputs;
        outputs.iter().map(|o| o.to.as_str()).collect()
    }

    fn replaces(&self, step: usize) -> Vec<&str> {
        let outputs = &self.sheet.table().steps[step].outputs;
        outputs
            .iter()
            .flat_map(|o| &o.replaces)
            .map(String::as_str)
            .collect()
    }

    fn hint(&self, step: usize) -> Option<Hint> {
        self.sheet.row(step, 0).unwrap().hint
    }

    fn cancelled_by(&self, step: usize) -> Vec<usize> {
        let blocked = self.sheet.row(step, 0).unwrap().blocked.clone();
        blocked.map(|b| b.steps).unwrap_or_default()
    }

    /// 照表一步一步做；每一步之前用現在的磁碟重算，都要跟表上一樣（不該停下來問）。
    fn run(&self) -> Fake {
        let disk = Mutex::new(self.disk.clone());
        let mut past = Past::default();
        let table = self.sheet.table();
        for (at, step) in self.sheet.plan().steps.iter().enumerate() {
            let now = self.sheet.again(self.sheet.facts(), &past, table, &|p| {
                disk.lock().unwrap().at(p)
            });
            assert_eq!(
                now.steps[at..],
                table.steps[at..],
                "第 {at} 步之前重算：{:#?}",
                self.sheet.plan().steps
            );
            let contents = self.sheet.facts().contents[at].clone();
            if table.steps[at].on() {
                act(
                    &mut disk.lock().unwrap(),
                    step,
                    &table.steps[at],
                    contents.as_ref(),
                );
            }
            past.record(step, &table.steps[at], |_, _| None);
        }
        disk.into_inner().unwrap()
    }
}

// ---- 取代、改名與同名 ----

/// 解壓帶取代，會被取代的每一個都列出來；前一步做的壓縮檔不被後一步取代。
#[test]
fn everything_that_is_replaced_is_on_the_table() {
    let case = open_with(
        &[r"D:\w\p.zip", r"D:\w\out\p\a.txt", r"D:\w\out\p\mine.txt"],
        vec![replacing(extract(r"D:\w\p.zip", r"D:\w\out"))],
        &[(0, zip(&["a.txt", "b.txt"]))],
    )
    .unwrap();
    assert_eq!(case.to(0), [r"D:\w\out\p"]);
    assert!(case.sheet.table().steps[0].outputs[0].merge);
    assert_eq!(case.replaces(0), [r"D:\w\out\p\a.txt"]);
    let done = case.run();
    assert_eq!(done.text(r"D:\w\out\p\mine.txt"), r"D:\w\out\p\mine.txt");

    let case = open(
        &[r"D:\w\a.txt", r"D:\w\b.txt"],
        vec![
            replacing(compress(&[r"D:\w\a.txt"], r"D:\w\z.zip")),
            replacing(compress(&[r"D:\w\b.txt"], r"D:\w\z.zip")),
        ],
    );
    assert_eq!(case.to(1), [r"D:\w\z (2).zip"]);
    assert!(case.replaces(1).is_empty());
    case.run();
}

/// 下載遇同名另外取名之後，丟掉原名稱的是原本那個檔，表上說明。
#[test]
fn trashing_the_old_name_after_a_download_means_the_old_file() {
    let case = open(
        &[r"D:\w\r.pdf"],
        vec![download(&["/x/r.pdf"], r"D:\w"), trash(r"D:\w\r.pdf")],
    );
    assert_eq!(case.to(0), [r"D:\w\r (2).pdf"]);
    assert_eq!(case.from(1), r"D:\w\r.pdf");
    assert_eq!(case.hint(1), Some(Hint::Original));
    let done = case.run();
    assert!(done.at(r"D:\w\r.pdf").is_none());
    assert_eq!(done.text(r"D:\w\r (2).pdf"), "remote /x/r.pdf");
}

/// 取消先移走舊檔，要用那個名稱的改名、建資料夾跟著取消。
#[test]
fn a_rename_needs_the_step_that_frees_its_name() {
    let mut case = open(
        &[r"D:\w\a.txt", r"D:\w\b.txt", r"D:\w\old\"],
        vec![
            moves(&[r"D:\w\a.txt"], r"D:\w\old"),
            rename(r"D:\w\b.txt", "a.txt"),
        ],
    );
    assert!(case.on(1));
    case.run();
    case.untick(0);
    assert!(!case.on(1));
    assert_eq!(case.cancelled_by(1), [0]);
}

/// 先改資料夾裡的檔，再改資料夾，再用新的路徑。
#[test]
fn a_child_and_then_its_folder_are_renamed() {
    let case = open(
        &[r"D:\w\dir\a.txt"],
        vec![
            rename(r"D:\w\dir\a.txt", "b.txt"),
            rename(r"D:\w\dir", "dir2"),
            compress(&[r"D:\w\dir2\b.txt"], r"D:\w\b.zip"),
        ],
    );
    let done = case.run();
    assert_eq!(done.text(r"D:\w\dir2\b.txt"), r"D:\w\dir\a.txt");
    assert_eq!(done.text(r"D:\w\b.zip"), r"zip(D:\w\dir\a.txt)");
}

// ---- 後面的步驟指的是哪一個 ----

/// 取代的超過五個，一個都不少；子資料夾看得出來。
#[test]
fn every_replaced_file_is_listed_with_its_folder() {
    let old: Vec<String> = (1..=7)
        .map(|n| format!(r"D:\w\out\p\s{n}\same.txt"))
        .collect();
    let mut paths: Vec<&str> = old.iter().map(String::as_str).collect();
    paths.push(r"D:\w\p.zip");
    let files: Vec<String> = (1..=8).map(|n| format!("p/s{n}/same.txt")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let case = open_with(
        &paths,
        vec![replacing(extract(r"D:\w\p.zip", r"D:\w\out"))],
        &[(0, zip(&files))],
    )
    .unwrap();
    assert_eq!(case.replaces(0), old);
    case.run();
}

/// 「啟動」直接放、不包一層；同名的壓縮輸出寫出確切名稱。
#[test]
fn a_direct_extraction_lists_what_lands_in_the_folder_itself() {
    let mut facts = Facts::new(2);
    facts.contents[1] = Some(zip(&["run.bat", "t.txt"]));
    facts.direct[1] = true;
    let disk = Fake::new(&[
        r"D:\w\p.zip",
        r"D:\w\a.txt",
        r"D:\w\start\run.bat",
        r"D:\w\start\c.zip",
    ]);
    let look = disk.clone();
    let steps = vec![
        compress(&[r"D:\w\a.txt"], r"D:\w\start\c.zip"),
        replacing(extract(r"D:\w\p.zip", r"D:\w\start")),
    ];
    let sheet = Sheet::open_on(Plan { steps }, facts, Arc::new(move |p| look.at(p))).unwrap();
    let case = Case { sheet, disk };
    assert_eq!(case.to(0), [r"D:\w\start\c (2).zip"]);
    assert_eq!(case.to(1), [r"D:\w\start\run.bat", r"D:\w\start\t.txt"]);
    assert_eq!(case.replaces(1), [r"D:\w\start\run.bat"]);
    case.run();
}

/// 跨資料夾下載，每一項各自記著自己放到哪裡。
#[test]
fn downloads_from_several_folders_keep_their_own_places() {
    let case = open(
        &[],
        vec![
            download(&["/b/2.txt", "/a/1.txt", "/b/3.txt"], r"D:\w"),
            trash(r"D:\w\1.txt"),
        ],
    );
    let done = case.run();
    assert!(done.at(r"D:\w\1.txt").is_none());
    assert_eq!(done.text(r"D:\w\2.txt"), "remote /b/2.txt");
}

/// 壓縮檔裡真的有個 `x (2).txt`，不是 `x.txt` 的另名。
#[test]
fn a_file_really_named_with_a_number_is_itself() {
    let case = open_with(
        &[r"D:\w\x.zip", r"D:\w\out\x.txt"],
        vec![
            extract(r"D:\w\x.zip", r"D:\w\out"),
            rename(r"D:\w\out\x.txt", "y.txt"),
        ],
        &[(0, zip(&["x (2).txt"]))],
    )
    .unwrap();
    assert_eq!(case.to(0), [r"D:\w\out\x (2).txt"]);
    assert_eq!(case.hint(1), None);
    let done = case.run();
    assert_eq!(done.text(r"D:\w\out\y.txt"), r"D:\w\out\x.txt");
}

/// 解壓會取代它→指解壓出來的，取消解壓就連帶取消。
#[test]
fn a_replaced_file_becomes_the_extracted_one() {
    let mut case = open_with(
        &[r"D:\w\x.zip", r"D:\w\out\x.txt"],
        vec![
            replacing(extract(r"D:\w\x.zip", r"D:\w\out")),
            trash(r"D:\w\out\x.txt"),
        ],
        &[(0, zip(&["x.txt"]))],
    )
    .unwrap();
    assert_eq!(case.hint(1), Some(Hint::Extracted(0)));
    case.run();
    case.untick(0);
    assert!(!case.on(1), "原有的檔不可以被丟掉");
    assert_eq!(case.cancelled_by(1), [0]);
}

/// 不取代→指原本那個檔，不連帶；開表時不存在→指解壓出來的，連帶。
#[test]
fn an_extraction_under_another_name_leaves_the_old_name_to_the_old_file() {
    let mut case = open_with(
        &[r"D:\w\x.zip", r"D:\w\out\x.txt"],
        vec![
            extract(r"D:\w\x.zip", r"D:\w\out"),
            rename(r"D:\w\out\x.txt", "y.txt"),
        ],
        &[(0, zip(&["x.txt"]))],
    )
    .unwrap();
    assert_eq!(case.to(0), [r"D:\w\out\x (2).txt"]);
    assert_eq!(case.hint(1), Some(Hint::Original));
    assert_eq!(case.run().text(r"D:\w\out\y.txt"), r"D:\w\out\x.txt");
    case.untick(0);
    assert!(case.on(1));
    case.run();

    let mut case = open_with(
        &[r"D:\w\p.zip", r"D:\w\out\p\keep.txt"],
        vec![
            extract(r"D:\w\p.zip", r"D:\w\out"),
            rename(r"D:\w\out\p\b.txt", "c.txt"),
        ],
        &[(0, zip(&["a.txt", "b.txt"]))],
    )
    .unwrap();
    assert_eq!(case.from(1), r"D:\w\out\p (2)\b.txt");
    assert_eq!(case.to(1), [r"D:\w\out\p (2)\c.txt"]);
    assert_eq!(case.hint(1), Some(Hint::Extracted(0)));
    case.run();
    case.untick(0);
    assert!(!case.on(1));
}

/// 取消「丟掉舊的」，可以另外取名的不鎖住。
#[test]
fn what_can_take_another_name_is_not_locked() {
    let contents = zip(&["a.zip"]);
    for (name, wanted, second) in [
        (
            "a.zip",
            "a (2).zip",
            compress(&[r"D:\w\s.txt"], r"D:\w\a.zip"),
        ),
        ("a.zip", "a (2).zip", download(&["/x/a.zip"], r"D:\w")),
        ("a.zip", "a (2).zip", moves(&[r"D:\w\b\a.zip"], r"D:\w")),
        ("a.zip", "a (2).zip", extract(r"D:\w\q.zip", r"D:\w")),
    ] {
        let old = join(r"D:\w", name);
        let mut case = open_with(
            &[&old, r"D:\w\s.txt", r"D:\w\b\a.zip", r"D:\w\q.zip"],
            vec![trash(&old), second],
            &[(1, contents.clone())],
        )
        .unwrap();
        assert_eq!(case.to(1), [old.as_str()]);
        case.run();
        case.untick(0);
        assert!(case.on(1));
        assert_eq!(case.to(1), [join(r"D:\w", wanted)]);
        assert_eq!(case.run().text(&old), old, "舊的沒動");
    }
}

// ---- 前面做出來的、另外取名的 ----

/// 丟舊的→壓成同名→上傳、丟掉。取消丟棄：壓縮、上傳、丟掉都是新的那一個。
#[test]
fn what_an_earlier_step_made_is_followed_under_its_new_name() {
    let mut case = open(
        &[r"D:\w\z.zip", r"D:\w\a.txt"],
        vec![
            trash(r"D:\w\z.zip"),
            compress(&[r"D:\w\a.txt"], r"D:\w\z.zip"),
            upload(r"D:\w\z.zip"),
            trash(r"D:\w\z.zip"),
        ],
    );
    assert_eq!(case.from(2), r"D:\w\z.zip");
    case.run();
    case.untick(0);
    assert_eq!(case.to(1), [r"D:\w\z (2).zip"]);
    assert_eq!(case.from(2), r"D:\w\z (2).zip");
    assert_eq!(case.to(2), ["/in/z (2).zip"]);
    assert_eq!(case.from(3), r"D:\w\z (2).zip");
    let done = case.run();
    assert_eq!(done.text(r"D:\w\z.zip"), r"D:\w\z.zip");
    assert!(done.at(r"D:\w\z (2).zip").is_none());
    case.untick(1);
    assert!(!case.on(2) && !case.on(3), "沒有壓就沒有東西傳");
}

/// 下載後解壓同理。
#[test]
fn the_downloaded_archive_is_the_one_that_is_extracted() {
    let mut case = open(
        &[r"D:\w\a.zip", r"D:\w\out\"],
        vec![
            trash(r"D:\w\a.zip"),
            download(&["/x/a.zip"], r"D:\w"),
            extract(r"D:\w\a.zip", r"D:\w\out"),
        ],
    );
    assert!(case.sheet.archives().is_empty(), "內容不能照舊的那個列");
    assert!(case.sheet.table().steps[2].unknown);
    assert_eq!(case.to(2), [r"D:\w\out\a"]);
    case.run();
    case.untick(0);
    assert_eq!(case.from(2), r"D:\w\a (2).zip");
    assert_eq!(case.to(2), [r"D:\w\out\a (2)"]);
    case.run();
}

/// 同一批裡兩個同名的，各有各的名稱；兩個壓縮檔裡的同名檔也是。
#[test]
fn two_of_the_same_name_in_one_batch_get_their_own_names() {
    for second in [
        moves(&[r"D:\w\a\r.txt", r"D:\w\b\r.txt"], r"D:\w\in"),
        replacing(moves(&[r"D:\w\a\r.txt", r"D:\w\b\r.txt"], r"D:\w\in")),
        download(&["/a/r.txt", "/b/r.txt"], r"D:\w\in"),
    ] {
        let case = open(
            &[r"D:\w\a\r.txt", r"D:\w\b\r.txt", r"D:\w\in\"],
            vec![second, trash(r"D:\w\in\r.txt")],
        );
        assert_eq!(case.to(0), [r"D:\w\in\r.txt", r"D:\w\in\r (2).txt"]);
        let done = case.run();
        assert!(done.at(r"D:\w\in\r (2).txt").is_some());
    }

    let case = open_with(
        &[r"D:\w\1.zip", r"D:\w\2.zip", r"D:\w\out\p\r.txt"],
        vec![
            replacing(extract(r"D:\w\1.zip", r"D:\w\out")),
            replacing(extract(r"D:\w\2.zip", r"D:\w\out")),
        ],
        &[(0, zip(&["p/r.txt"])), (1, zip(&["p/r.txt", "p/n.txt"]))],
    )
    .unwrap();
    assert_eq!(case.replaces(0), [r"D:\w\out\p\r.txt"]);
    assert_eq!(
        case.replaces(1),
        [r"D:\w\out\p\r.txt"],
        "第一步放的也列出來"
    );
    case.run();
}

/// 舊資料夾改名備份→建同名→搬新檔：新資料夾是空的，不會撞名。
#[test]
fn a_new_folder_does_not_show_the_old_ones_contents() {
    let mut case = open(
        &[r"D:\w\x\f.txt", r"D:\w\f.txt"],
        vec![
            rename(r"D:\w\x", "x_old"),
            new_folder(r"D:\w\x"),
            moves(&[r"D:\w\f.txt"], r"D:\w\x"),
        ],
    );
    assert_eq!(case.to(2), [r"D:\w\x\f.txt"]);
    let done = case.run();
    assert_eq!(done.text(r"D:\w\x_old\f.txt"), r"D:\w\x\f.txt");
    assert_eq!(done.text(r"D:\w\x\f.txt"), r"D:\w\f.txt");
    case.untick(0);
    assert!(!case.on(1) && !case.on(2), "名稱沒空出來，建不了新的");
}

/// 丟舊的→下載新版→解壓取代：不照舊的那個列清單；做到那一步才列。
#[test]
fn contents_known_only_later_replace_nothing_until_asked() {
    let case = open(
        &[r"D:\w\p.zip", r"D:\w\out\p\a.txt"],
        vec![
            trash(r"D:\w\p.zip"),
            download(&["/x/p.zip"], r"D:\w"),
            replacing(extract(r"D:\w\p.zip", r"D:\w\out")),
        ],
    );
    assert!(case.sheet.table().steps[2].unknown);
    assert_eq!(case.to(2), [r"D:\w\out\p (2)"]);
    assert!(case.replaces(2).is_empty());
    let before = case.run();

    // 做到那一步，列得出內容了。
    let mut past = Past::default();
    for at in 0..2 {
        past.record(
            &case.sheet.plan().steps[at],
            &case.sheet.table().steps[at],
            |_, _| None,
        );
    }
    let mut disk = before.clone();
    disk.take(r"D:\w\out\p (2)");
    let mut facts = case.sheet.facts().clone();
    facts.late[2] = true;
    facts.contents[2] = Some(zip(&["a.txt", "b.txt"]));
    let now = case
        .sheet
        .again(&facts, &past, case.sheet.table(), &|p| disk.at(p));
    let out = &now.steps[2].outputs[0];
    assert!(out.merge);
    assert_eq!(out.replaces, [r"D:\w\out\p\a.txt"]);
    // 不取代：跟表上寫的一樣，解到新資料夾。
    facts.hold[2] = true;
    let now = case
        .sheet
        .again(&facts, &past, case.sheet.table(), &|p| disk.at(p));
    assert_eq!(now.steps[2].outputs[0].to, r"D:\w\out\p (2)");
    assert!(now.steps[2].wrapped);
    // 最上層只有一個資料夾的：那個資料夾就叫表上寫的名稱。
    facts.contents[2] = Some(zip(&["inner/a.txt"]));
    let now = case
        .sheet
        .again(&facts, &past, case.sheet.table(), &|p| disk.at(p));
    let out = &now.steps[2].outputs[0];
    assert_eq!(out.to, r"D:\w\out\p (2)");
    assert_eq!(out.top(), Some("inner"));
    assert!(!now.steps[2].wrapped);
}

/// 先壓後解也是「內容要到那時才知道」，解到確切名稱的新資料夾；裡面的東西認得出來。
#[test]
fn an_archive_packed_in_the_plan_goes_to_a_new_folder() {
    let mut case = open(
        &[r"D:\w\a.txt", r"D:\w\out\"],
        vec![
            compress(&[r"D:\w\a.txt"], r"D:\w\n.zip"),
            extract(r"D:\w\n.zip", r"D:\w\out"),
            rename(r"D:\w\out\n\a.txt", "b.txt"),
        ],
    );
    assert!(case.sheet.table().steps[1].unknown);
    assert_eq!(case.to(1), [r"D:\w\out\n"]);
    assert_eq!(case.to(2), [r"D:\w\out\n\b.txt"]);
    case.untick(0);
    assert!(!case.on(1) && !case.on(2));
}

/// `.tar.gz` 整個當副檔名，跟表上寫的一樣。
#[test]
fn a_tar_gz_keeps_its_whole_extension() {
    let contents = zip(&["x.tar.gz"]);
    for one in [
        moves(&[r"D:\w\a\x.tar.gz"], r"D:\w"),
        download(&["/a/x.tar.gz"], r"D:\w"),
        extract(r"D:\w\q.zip", r"D:\w"),
        compress(&[r"D:\w\q.zip"], r"D:\w\x.tar.gz"),
    ] {
        let case = open_with(
            &[r"D:\w\x.tar.gz", r"D:\w\a\x.tar.gz", r"D:\w\q.zip"],
            vec![one],
            &[(0, contents.clone())],
        )
        .unwrap();
        assert_eq!(case.to(0), [r"D:\w\x (2).tar.gz"]);
        case.run();
    }
}

/// 解壓併進現有資料夾之後，搬東西進去不靠解壓。
#[test]
fn moving_into_a_folder_that_was_there_does_not_need_the_extraction() {
    let mut case = open_with(
        &[r"D:\w\p.zip", r"D:\w\out\p\old.txt", r"D:\w\m.txt"],
        vec![
            replacing(extract(r"D:\w\p.zip", r"D:\w\out")),
            moves(&[r"D:\w\m.txt"], r"D:\w\out\p"),
        ],
        &[(0, zip(&["p/new.txt"]))],
    )
    .unwrap();
    assert!(case.sheet.table().steps[0].outputs[0].merge);
    assert_eq!(case.hint(1), None);
    case.run();
    case.untick(0);
    assert!(case.on(1));
    case.run();
}

// ---- 停下來問、開不了表 ----

/// 做到一半目的地多了同名的：重算就是新的名稱；不取代的那一種整步都不取代。
#[test]
fn a_name_that_appears_later_gives_a_new_table() {
    let case = open_with(
        &[r"D:\w\p.zip", r"D:\w\a.txt", r"D:\w\out\p\a.txt"],
        vec![
            replacing(extract(r"D:\w\p.zip", r"D:\w\out")),
            moves(&[r"D:\w\a.txt"], r"D:\w\out"),
            upload(r"D:\w\out\a.txt"),
        ],
        &[(0, zip(&["a.txt", "b.txt"]))],
    )
    .unwrap();
    let mut disk = case.disk.clone();
    disk.put(r"D:\w\out\p\b.txt", false, "mine");
    disk.put(r"D:\w\out\a.txt", false, "mine");
    let mut facts = case.sheet.facts().clone();
    let past = Past::default();
    let agreed = case.sheet.table();
    let now = case.sheet.again(&facts, &past, agreed, &|p| disk.at(p));
    assert_ne!(now.steps[0], agreed.steps[0]);
    facts.hold[0] = true;
    let now = case.sheet.again(&facts, &past, agreed, &|p| disk.at(p));
    assert_eq!(now.steps[0].outputs[0].to, r"D:\w\out\p (2)");
    assert!(now.steps[0].outputs[0].replaces.is_empty());
    assert_eq!(now.steps[1].outputs[0].to, r"D:\w\out\a (2).txt");
    assert_eq!(
        now.steps[2].items[0].from.as_deref(),
        Some(r"D:\w\out\a (2).txt")
    );
}

/// 建資料夾的名稱後來有了資料夾：做不成；使用者說照做就直接用它。
#[test]
fn a_folder_that_appears_can_be_used_when_agreed() {
    let case = open(
        &[r"D:\w\a.txt"],
        vec![new_folder(r"D:\w\n"), moves(&[r"D:\w\a.txt"], r"D:\w\n")],
    );
    let mut disk = case.disk.clone();
    disk.put(r"D:\w\n", true, "");
    let mut facts = case.sheet.facts().clone();
    let (agreed, past) = (case.sheet.table(), Past::default());
    let now = case.sheet.again(&facts, &past, agreed, &|p| disk.at(p));
    let blocked = now.steps[0].items[0].blocked.clone().unwrap();
    assert_eq!(
        blocked.why,
        Why::Taken {
            path: r"D:\w\n".into(),
            folder: true
        }
    );
    facts.hold[0] = true;
    let now = case.sheet.again(&facts, &past, agreed, &|p| disk.at(p));
    assert!(now.steps[0].existing && now.steps[1].on());
}

/// 壓縮檔裡有跟它自己同名的：不取代正在解的這一個，整包另外取名。
#[test]
fn an_archive_does_not_replace_itself() {
    let case = open_with(
        &[r"D:\w\a\a.txt", r"D:\w\k.zip"],
        vec![
            replacing(extract(r"D:\w\a\a.txt", r"D:\w")),
            replacing(extract(r"D:\w\k.zip", r"D:\w")),
        ],
        &[(0, zip(&["a.txt", "b.txt"])), (1, zip(&["k.zip"]))],
    )
    .unwrap();
    assert_eq!(
        (case.to(0), case.to(1)),
        (vec![r"D:\w\a (2)"], vec![r"D:\w\k (2).zip"])
    );
    assert!(case.replaces(0).is_empty() && case.replaces(1).is_empty());
}

/// 目的地到那時是解壓出來的檔案：開不了表，不是做到那步才發現。
#[test]
fn a_destination_that_is_a_file_by_then_is_refused() {
    let found = open_with(
        &[r"D:\w\c.zip", r"D:\w\k.txt"],
        vec![
            extract(r"D:\w\c.zip", r"D:\w"),
            moves(&[r"D:\w\k.txt"], r"D:\w\c\a.txt"),
        ],
        &[(0, zip(&["a.txt", "b.txt"]))],
    );
    let path = r"D:\w\c\a.txt".to_owned();
    assert_eq!(found.err(), Some(BindError::NotFolder { step: 1, path }));
}

#[test]
fn a_plan_that_cannot_work_is_refused() {
    let refused = |steps| open_with(&[r"D:\w\a.txt", r"D:\w\b.txt", r"D:\w\d\"], steps, &[]).err();
    let path = |p: &str| p.to_owned();
    assert_eq!(
        refused(vec![trash(r"D:\w\nope.txt")]),
        Some(BindError::Missing {
            step: 0,
            path: path(r"D:\w\nope.txt")
        })
    );
    assert_eq!(
        refused(vec![trash(r"D:\w\a.txt"), trash(r"D:\w\a.txt")]),
        Some(BindError::Gone {
            step: 1,
            path: path(r"D:\w\a.txt")
        })
    );
    assert_eq!(
        refused(vec![rename(r"D:\w\a.txt", "b.txt")]),
        Some(BindError::NameTaken {
            step: 0,
            path: path(r"D:\w\b.txt")
        })
    );
    assert_eq!(
        refused(vec![moves(&[r"D:\w\d"], r"D:\w\d")]),
        Some(BindError::IntoItself {
            step: 0,
            path: path(r"D:\w\d")
        })
    );
}

/// 五步計畫：取消建資料夾，後面靠它的都取消；取消搬一個，壓縮照做。
#[test]
fn unticking_takes_only_what_really_cannot_be_done() {
    let steps = vec![
        new_folder(r"D:\w\new"),
        moves(&[r"D:\w\a.txt", r"D:\w\b.txt"], r"D:\w\new"),
        rename(r"D:\w\new\a.txt", "c.txt"),
        compress(&[r"D:\w\new"], r"D:\w\new.zip"),
        upload(r"D:\w\new.zip"),
    ];
    let mut case = open(&[r"D:\w\a.txt", r"D:\w\b.txt"], steps);
    let done = case.run();
    assert_eq!(done.text(r"D:\w\new\c.txt"), r"D:\w\a.txt");
    case.sheet.set_items(1, &[0], false);
    assert!(!case.on(2) && case.on(3) && case.on(4));
    case.run();
    case.sheet.set_items(1, &[0], true);
    case.untick(0);
    assert!((1..5).all(|at| !case.on(at)));
    assert!(!case.sheet.anything());
}

/// 同一步裡互相讓出名稱、只改大小寫。
#[test]
fn renames_in_one_step_can_free_names_for_each_other() {
    let case = open(
        &[r"D:\w\1.txt", r"D:\w\2.txt", r"D:\w\C.txt"],
        vec![step(
            PlanKind::Rename,
            "",
            &[
                (r"D:\w\1.txt", r"D:\w\2.txt"),
                (r"D:\w\2.txt", r"D:\w\3.txt"),
                (r"D:\w\C.txt", r"D:\w\c.txt"),
            ],
        )],
    );
    let done = case.run();
    assert_eq!(done.text(r"D:\w\2.txt"), r"D:\w\1.txt");
    assert_eq!(done.text(r"D:\w\3.txt"), r"D:\w\2.txt");
}

#[test]
fn a_stem_names_the_new_folder() {
    for (name, stem) in [
        ("a.zip", "a"),
        ("a.b.tar.gz", "a.b"),
        ("x.part01.rar", "x"),
        ("x.party.rar", "x.party"),
        ("n.unknown", "n"),
    ] {
        assert_eq!(archive_stem(name), stem);
    }
}

// ---- 亂數計畫 ----

/// 幾千個亂數計畫在記憶體裡照表做：每一步之前重算都一樣、沒有一個同名沒寫在表上。
/// （真的在磁碟上做的對照測試在 `fm-app/tests/real_ai/compare.rs`。）
#[test]
fn random_plans_do_exactly_what_the_table_says() {
    let mut random = Random(0x5eed_2027);
    let (mut opened, mut acted) = (0, 0);
    for round in 0..6000 {
        let (paths, steps, contents) = random.plan();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let Ok(mut case) = open_with(&paths, steps, &contents) else {
            continue;
        };
        opened += 1;
        case.run();
        for _ in 0..random.below(4) {
            let at = random.below(case.sheet.plan().steps.len());
            let item = random.below(case.sheet.plan().steps[at].items.len());
            case.sheet.set_items(at, &[item], random.below(3) == 0);
        }
        case.run();
        acted += usize::from(case.sheet.anything());
        assert!(round < 6000);
    }
    assert!(opened > 2000 && acted > 1500, "{opened} {acted}");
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

    fn pick<'x>(&mut self, all: &'x [String]) -> &'x str {
        &all[self.below(all.len())]
    }

    #[allow(clippy::type_complexity)]
    fn plan(&mut self) -> (Vec<String>, Vec<PlanStep>, Vec<(usize, Contents)>) {
        const NAMES: [&str; 4] = ["a.txt", "b.txt", "c.zip", "d.tar.gz"];
        let mut folders = vec![r"D:\w".to_owned()];
        for name in ["x", "y", "x\\in", "a"] {
            if self.below(4) > 0 {
                folders.push(join(r"D:\w", name));
            }
        }
        let mut files = Vec::new();
        for folder in &folders {
            for name in NAMES {
                if self.below(2) == 0 {
                    files.push(join(folder, name));
                }
            }
        }
        if files.is_empty() {
            files.push(r"D:\w\a.txt".into());
        }
        let mut paths: Vec<String> = folders.iter().map(|f| format!("{f}\\")).collect();
        paths.extend(files.iter().cloned());
        let mut steps = Vec::new();
        let mut contents = Vec::new();
        for at in 0..2 + self.below(5) {
            let mut all = files.clone();
            all.extend(folders.iter().skip(1).cloned());
            let one = match self.below(9) {
                0 => {
                    let path = join(self.pick(&folders), ["x", "n", "a"][self.below(3)]);
                    folders.push(path.clone());
                    new_folder(&path)
                }
                1 | 2 => {
                    let from = self.pick(&all).to_owned();
                    let name = ["a.txt", "n.txt", "x", "c.zip"][self.below(4)];
                    let to = join(&parent(&from).unwrap(), name);
                    match folders.contains(&from) {
                        true => folders.push(to),
                        false => files.push(to),
                    }
                    rename(&from, name)
                }
                3 | 4 => {
                    let into = self.pick(&folders).to_owned();
                    let mut froms = vec![self.pick(&all).to_owned(), self.pick(&all).to_owned()];
                    froms.sort();
                    froms.dedup();
                    froms.retain(|f| parent(f).as_deref() != Some(&into));
                    if froms.len() == 2 && rest(&key(&froms[1]), &key(&froms[0])).is_some() {
                        froms.pop();
                    }
                    if froms.is_empty() {
                        continue;
                    }
                    files.extend(froms.iter().map(|f| join(&into, leaf(f))));
                    let froms: Vec<&str> = froms.iter().map(String::as_str).collect();
                    moves(&froms, &into)
                }
                5 => trash(self.pick(&all)),
                6 => {
                    let output = join(self.pick(&folders), "c.zip");
                    files.push(output.clone());
                    compress(&[self.pick(&all)], &output)
                }
                7 => {
                    let into = self.pick(&folders).to_owned();
                    files.push(join(&into, "a.txt"));
                    download(&["/r/a.txt"], &into)
                }
                _ => {
                    let archives: Vec<String> = files
                        .iter()
                        .filter(|f| f.ends_with(".zip"))
                        .cloned()
                        .collect();
                    if archives.is_empty() {
                        continue;
                    }
                    let into = self.pick(&folders).to_owned();
                    let inside = [
                        &["a.txt"][..],
                        &["a.txt", "b.txt"],
                        &["x/a.txt", "x/in/b.txt"],
                        &["c/a.txt", "c/n/"],
                        &["x/"],
                    ][self.below(5)];
                    contents.push((steps.len(), zip(inside)));
                    files.push(join(&into, "c\\a.txt"));
                    files.push(join(&into, "a.txt"));
                    folders.push(join(&into, "c"));
                    extract(self.pick(&archives), &into)
                }
            };
            let _ = at;
            steps.push(match self.below(2) {
                0 => replacing(one),
                _ => one,
            });
        }
        if steps.is_empty() {
            steps.push(trash(&files[0]));
        }
        (paths, steps, contents)
    }
}

/// 遠端要傳了才知道有人用：換一個名稱，後面指著它的跟著換。
#[test]
fn a_name_taken_on_the_server_gives_the_next_one() {
    let mut download = download(&["/in/a.txt"], r"D:\w\back");
    download.connection = Some("nas".into());
    let mut upload = upload(r"D:\w\a.txt");
    upload.connection = Some("nas".into());
    let case = open(&[r"D:\w\a.txt", r"D:\w\back\"], vec![upload, download]);
    let first = case.to(0)[0].to_owned();
    assert!(first.ends_with("/a.txt"), "{first}");
    let mut facts = case.sheet.facts().clone();
    facts.remote.push(("nas".into(), first.clone()));
    let look = |path: &str| case.disk.at(path);
    let agreed = case.sheet.table();
    let table = case.sheet.again(&facts, &Past::default(), agreed, &look);
    let now = &table.steps[0].outputs[0].to;
    assert_eq!(*now, first.replace("a.txt", "a (2).txt"));
    let changes = case.sheet.table().steps[0].changes(&table.steps[0]);
    assert_eq!(
        (&changes.saved, &changes.taken),
        (&vec![now.clone()], &vec![first])
    );
}

/// 重算出來少取代、少併入的不用問；多取代、換位置、來源不在的要。
#[test]
fn what_needs_asking_again_is_told_from_what_does_not() {
    let table = |outputs: &[(&str, bool, &[&str])], on: bool| StepTable {
        items: vec![Row {
            on,
            from: Some(r"D:\a".into()),
            ..Row::default()
        }],
        outputs: outputs
            .iter()
            .map(|(to, merge, replaces)| Output {
                merge: *merge,
                replaces: replaces.iter().map(|p| (*p).to_owned()).collect(),
                ..Output::new(0, leaf(to).to_owned(), (*to).to_owned())
            })
            .collect(),
        ..StepTable::default()
    };
    let was = table(&[(r"D:\x\p", true, &[r"D:\x\p\1", r"D:\x\p\2"])], true);
    assert!(
        was.changes(&table(&[(r"d:\X\p", false, &[r"D:\x\P\1"])], true))
            .none()
    );
    let more = was.changes(&table(&[(r"D:\x\p", true, &[r"D:\x\p\3"])], true));
    assert_eq!(more.replaces, [r"D:\x\p\3"]);
    let other = was.changes(&table(&[(r"D:\x\p (2)", false, &[])], true));
    assert_eq!((other.saved.len(), other.taken.len()), (1, 1));
    assert_eq!(was.changes(&table(&[], false)).lost, [r"D:\a"]);
}

// ---- 換不成的名稱、不能取代的地方 ----

fn renames(items: &[(&str, &str)]) -> PlanStep {
    step(PlanKind::Rename, "", items)
}

/// 按確定時做不成的項目，別處把名稱讓出來之後也不會自己恢復。
#[test]
fn only_what_the_agreed_table_did_is_done() {
    let mut case = open(
        &[r"D:\w\a.txt", r"D:\w\b.txt", r"D:\w\d.txt"],
        vec![
            trash(r"D:\w\a.txt"),
            renames(&[
                (r"D:\w\b.txt", r"D:\w\a.txt"),
                (r"D:\w\d.txt", r"D:\w\e.txt"),
            ]),
        ],
    );
    case.untick(0);
    let agreed = case.sheet.table().clone();
    let on = |table: &Table| [table.steps[1].items[0].on, table.steps[1].items[1].on];
    assert_eq!(on(&agreed), [false, true]);
    let mut disk = case.disk.clone();
    disk.take(r"D:\w\a.txt");
    let (facts, past) = (case.sheet.facts(), Past::default());
    let now = case.sheet.again(facts, &past, &agreed, &|p| disk.at(p));
    assert_eq!(on(&now), [false, true]);
    assert_eq!(now.steps[1].outputs, agreed.steps[1].outputs);
    assert!(agreed.steps[1].changes(&now.steps[1]).none());
}

/// 平常的批次改名不能互相交換名稱：表上就寫做不成，同一步其他的照做。
#[test]
fn names_swapped_in_one_step_are_not_done() {
    let files = [r"D:\w\a", r"D:\w\b", r"D:\w\c", r"D:\w\d"];
    let last = (r"D:\w\d", r"D:\w\e");
    let two = [(files[0], files[1]), (files[1], files[0]), last];
    let three = [
        (files[0], files[1]),
        (files[1], files[2]),
        (files[2], files[0]),
        last,
    ];
    for items in [&two[..], &three[..]] {
        let case = open(&files, vec![renames(items), trash(files[2])]);
        let rows = &case.sheet.table().steps[0].items;
        for row in &rows[..rows.len() - 1] {
            assert!(!row.on);
            assert_eq!(row.blocked.as_ref().unwrap().why, Why::Swap);
        }
        assert!(rows.last().unwrap().on);
        // 沒有要換的那一個照做；要換的跟著不做。
        assert_eq!(case.on(1), items.len() == 3);
        let done = case.run();
        assert_eq!(done.text(files[0]), files[0]);
        assert_eq!(done.text(files[1]), files[1]);
        assert_eq!(done.text(r"D:\w\e"), files[3]);
    }
}

/// 換不成名稱：後面用那個名稱的（丟掉、壓縮上傳、搬進去、裡面的檔）都跟著不做。
#[test]
fn steps_that_use_a_swapped_name_are_not_done() {
    let files = [r"D:\w\a", r"D:\w\b", r"D:\w\k\1.txt", r"D:\w\m\2.txt"];
    let swap = renames(&[(files[0], files[1]), (files[1], files[0])]);
    let zip = r"D:\w\z.zip";
    let folders = renames(&[(r"D:\w\k", r"D:\w\m"), (r"D:\w\m", r"D:\w\k")]);
    let plans = [
        vec![swap.clone(), trash(files[0])],
        vec![swap.clone(), trash(files[1])],
        vec![swap.clone(), compress(&[files[0]], zip), upload(zip)],
        vec![swap.clone(), rename(files[0], "n"), trash(r"D:\w\n")],
        vec![folders.clone(), moves(&[files[0]], r"D:\w\k")],
        vec![folders, trash(r"D:\w\k\2.txt")],
    ];
    for steps in plans {
        let case = open(&files, steps);
        for at in 1..case.sheet.plan().steps.len() {
            assert!(!case.on(at));
            assert_eq!(case.cancelled_by(at), [at - 1]);
        }
        let done = case.run();
        for file in files {
            assert_eq!(done.text(file), file);
        }
    }
}

/// 名稱沒空出來、改名做不成：之後要搬的是改名後的那一個，不可以搬走占著名稱的。
#[test]
fn moving_after_a_rename_that_could_not_happen_moves_nothing() {
    let files = [r"D:\w\a.txt", r"D:\w\b.txt"];
    let mut case = open(
        &[files[0], files[1], r"D:\w\out\"],
        vec![
            trash(files[0]),
            rename(files[1], "a.txt"),
            moves(&[files[0]], r"D:\w\out"),
        ],
    );
    case.untick(0);
    assert_eq!([case.on(0), case.on(1), case.on(2)], [false; 3]);
    assert_eq!(case.cancelled_by(2), [1]);
    let done = case.run();
    for file in files {
        assert_eq!(done.text(file), file);
    }
}

/// 不能取代的地方（網路位置、沒有資源回收筒）：要求取代的也另外取名。
#[test]
fn a_place_without_a_recycle_bin_saves_under_another_name() {
    let paths = [r"D:\w\a", r"D:\w\p.zip", r"N:\s\k.zip", r"N:\s\p\1.txt"];
    let steps = vec![
        replacing(compress(&[paths[0]], paths[2])),
        replacing(extract(paths[1], r"N:\s")),
    ];
    let mut facts = Facts::new(2);
    facts.contents[1] = Some(zip(&["1.txt", "2.txt"]));
    for (keep, wanted) in [
        (None, [r"N:\s\k.zip", r"N:\s\p"]),
        (Some("沒有".to_owned()), [r"N:\s\k (2).zip", r"N:\s\p (2)"]),
    ] {
        facts.keep = vec![keep.clone(); 2];
        let disk = Fake::new(&paths);
        let look = disk.clone();
        let plan = Plan {
            steps: steps.clone(),
        };
        let look = Arc::new(move |p: &str| look.at(p));
        let sheet = Sheet::open_on(plan, facts.clone(), look).unwrap();
        let case = Case { sheet, disk };
        for (at, to) in wanted.iter().enumerate() {
            assert_eq!(case.to(at), [*to]);
            assert_eq!(case.replaces(at).is_empty(), keep.is_some());
        }
        case.run();
    }
}
