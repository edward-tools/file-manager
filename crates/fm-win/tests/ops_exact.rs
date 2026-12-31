//! 照確切名稱做（AI 的計畫）：放到寫的位置、只動寫明的現有東西，遇到別的同名就停。
//! 平常的做法（`Plan::exact` 是 `None`）在其他測試檔。

mod archive_support;
mod ops_support;

use std::path::{Path, PathBuf};

use archive_support::{compress, sandbox};
use fm_core::archive::{Compress, Extract, ExtractMode, Level, NameEncoding, PackFormat};
use fm_core::ops::{Choice, Exact, FileOps, ItemResult, Outcome, Request};
use ops_support::{Sandbox, finish, targets};

fn run(sandbox: &Sandbox, request: Request, exact: Exact) -> Outcome {
    let mut plan = sandbox.prepare(request);
    plan.exact = Some(exact);
    // 選什麼都一樣：只看 `exact`。
    let choices = vec![Choice::Skip; plan.conflicts.len()];
    finish(sandbox.ops.start(plan, choices))
}

fn to(from: &Path, target: PathBuf) -> (PathBuf, PathBuf) {
    (from.to_path_buf(), target)
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}：{e}", path.display()))
}

fn failures(outcome: &Outcome) -> usize {
    let failed = |i: &&fm_core::ops::ItemOutcome| matches!(i.result, ItemResult::Failed(_));
    outcome.items.iter().filter(failed).count()
}

#[test]
fn a_move_goes_exactly_where_it_says_or_not_at_all() {
    let s = Sandbox::new("exact-move");
    let a = s.file("a/r.txt", "a");
    let b = s.file("b/r.txt", "b");
    let c = s.file("c/x.tar.gz", "c");
    let d = s.file("d/old.txt", "new");
    let into = s.folder("into");
    s.file("into/x.tar.gz", "there");
    s.file("into/old.txt", "old");
    let moving = |items: &[&Path]| Request::Move {
        items: targets(items),
        into: into.clone(),
    };
    let done = run(
        &s,
        moving(&[&a, &b, &c, &d]),
        Exact {
            places: vec![
                to(&a, into.join("r.txt")),
                to(&b, into.join("r (2).txt")),
                to(&c, into.join("x (2).tar.gz")),
                to(&d, into.join("old.txt")),
            ],
            replace: vec![into.join("old.txt")],
            ..Exact::default()
        },
    );
    assert_eq!(failures(&done), 0, "{:?}", done.items);
    assert_eq!(read(into.join("r (2).txt")), "b");
    assert_eq!(read(into.join("x (2).tar.gz")), "c");
    assert_eq!(read(into.join("x.tar.gz")), "there");
    assert_eq!(read(into.join("old.txt")), "new");

    // 寫的位置有別的東西、沒寫可以取代：不做，也不另外取名。
    let again = s.file("a/r.txt", "again");
    let done = run(
        &s,
        moving(&[&again]),
        Exact {
            places: vec![to(&again, into.join("r.txt"))],
            ..Exact::default()
        },
    );
    assert_eq!(failures(&done), 1);
    assert_eq!(read(again), "again");
    assert_eq!(read(into.join("r.txt")), "a");
    assert_eq!(std::fs::read_dir(&into).unwrap().count(), 5);
}

fn extract(archive: &Path, into: &Path, mode: ExtractMode) -> Request {
    Request::Extract(Extract {
        archive: archive.to_path_buf(),
        stamp: None,
        into: into.to_path_buf(),
        entries: None,
        base: String::new(),
        mode,
        passwords: Vec::new(),
        encoding: NameEncoding::Auto,
        allow_large: false,
    })
}

#[test]
fn an_extraction_only_replaces_the_files_that_are_listed() {
    let s = sandbox("exact-extract");
    s.file("src/p/a.txt", "new a");
    s.file("src/p/b.txt", "new b");
    s.file("src/p/c.txt", "new c");
    let zip = s.dir.join("p.zip");
    compress(
        &s,
        &[&s.dir.join("src/p")],
        &s.dir,
        "p.zip",
        PackFormat::Zip,
        None,
    );
    let into = s.folder("into");
    s.file("into/p/a.txt", "old a");
    s.file("into/p/b.txt", "old b");
    let place = |name: &str| vec![to(Path::new("p"), into.join(name))];
    // b.txt 沒寫在表上：那一個不做，其他照做。
    let done = run(
        &s,
        extract(&zip, &into, ExtractMode::Here),
        Exact {
            places: place("p"),
            merge: vec![into.join("p")],
            replace: vec![into.join("p").join("a.txt")],
        },
    );
    assert_eq!(failures(&done), 1, "{:?}", done.items);
    assert_eq!(read(into.join("p/a.txt")), "new a");
    assert_eq!(read(into.join("p/b.txt")), "old b");
    assert_eq!(read(into.join("p/c.txt")), "new c");
    // 最上層那個資料夾用寫的名稱。
    let done = run(
        &s,
        extract(&zip, &into, ExtractMode::Here),
        Exact {
            places: place("other"),
            ..Exact::default()
        },
    );
    assert_eq!(failures(&done), 0, "{:?}", done.items);
    assert_eq!(read(into.join("other/b.txt")), "new b");
    // 包一層的那個資料夾也是；已經有同名的就不做。
    for (name, failed) in [("whole", 0), ("other", 1)] {
        let done = run(
            &s,
            extract(&zip, &into, ExtractMode::NewFolder),
            Exact {
                places: vec![to(Path::new(""), into.join(name))],
                ..Exact::default()
            },
        );
        assert_eq!(failures(&done), failed, "{:?}", done.items);
    }
    assert_eq!(read(into.join("whole/p/a.txt")), "new a");
    assert!(!into.join("other/p").exists());
    assert_eq!(std::fs::read_dir(&into).unwrap().count(), 3);
}

#[test]
fn an_archive_gets_exactly_its_name_or_is_not_made() {
    let s = sandbox("exact-compress");
    let a = s.file("a.txt", "a");
    s.file("z.zip", "someone else's");
    let pack = |name: &str, replace: bool| {
        Request::Compress(Compress {
            items: targets(&[&a]),
            into: s.dir.clone(),
            name: name.into(),
            format: PackFormat::Zip,
            level: Level::Fast,
            password: None,
            replace,
        })
    };
    let done = run(&s, pack("z.zip", false), Exact::default());
    assert!(failures(&done) > 0);
    assert_eq!(read(s.dir.join("z.zip")), "someone else's");
    assert!(!s.dir.join("z (2).zip").exists());
    let done = run(&s, pack("z (2).zip", false), Exact::default());
    assert_eq!(failures(&done), 0, "{:?}", done.items);
    assert!(s.dir.join("z (2).zip").exists());
}
