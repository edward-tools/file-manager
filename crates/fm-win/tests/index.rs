//! 整機搜尋：用自己建的資料夾當根，實際掃描、監看、快照。

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use common::TestDir;
use fm_core::search::{Found, IndexStatus, Query, Scope, Search};
use fm_win::WindowsSearch;

/// 檔案變動 3 秒內反映。
const REFLECT: Duration = Duration::from_secs(3);
/// 掃描用背景優先權，機器忙的時候會慢。
const SCAN: Duration = Duration::from_secs(60);

struct Sandbox {
    _dir: TestDir,
    root: PathBuf,
    config: PathBuf,
    outside: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let dir = TestDir::new(name);
        let [root, config, outside] = ["root", "config", "outside"].map(|d| dir.path().join(d));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        Self {
            _dir: dir,
            root,
            config,
            outside,
        }
    }

    fn file(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn search(&self) -> WindowsSearch {
        WindowsSearch::with_roots(self.config.clone(), vec![self.root.clone()])
    }

    fn ready(&self) -> WindowsSearch {
        let search = self.search();
        search.wake();
        wait_ready(&search);
        search
    }

    fn snapshot(&self) -> PathBuf {
        self.config.join("index").join("names.fmi")
    }
}

fn wait_ready(search: &WindowsSearch) -> (u64, u64) {
    let status = search.status();
    let start = Instant::now();
    while start.elapsed() < SCAN {
        while let Ok(now) = status.try_recv() {
            if let IndexStatus::Ready { items, skipped } = now {
                return (items, skipped);
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("一直沒有就緒");
}

fn query(search: &WindowsSearch, text: &str, scope: Scope) -> Found {
    let query = Query {
        text: text.into(),
        scope,
        limit: 1000,
    };
    search.find(query).recv_blocking().unwrap().unwrap()
}

/// 符合的相對路徑，排序過。
fn paths(sandbox: &Sandbox, search: &WindowsSearch, text: &str) -> Vec<String> {
    let found = query(search, text, Scope::Everything);
    let mut paths: Vec<String> = found
        .entries
        .iter()
        .map(|e| {
            let relative = e.location.strip_prefix(&sandbox.root).unwrap();
            relative.to_string_lossy().into_owned()
        })
        .collect();
    paths.sort();
    paths
}

/// 3 秒內要變成預期的樣子。
fn expect(sandbox: &Sandbox, search: &WindowsSearch, text: &str, wanted: &[&str]) {
    let start = Instant::now();
    loop {
        let found = paths(sandbox, search, text);
        if found == wanted {
            return;
        }
        assert!(start.elapsed() < REFLECT, "{text}：{found:?} ≠ {wanted:?}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn junction(link: &Path, to: &Path) {
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(to)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn nothing_happens_until_first_use() {
    let sandbox = Sandbox::new("index-idle");
    let search = sandbox.search();
    let status = search.status();
    search.forget(&sandbox.root.join("x"));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(status.try_recv(), Ok(IndexStatus::Off));
    assert!(status.try_recv().is_err());
    assert!(!sandbox.config.exists());
}

#[test]
fn scans_and_answers_with_complete_entries() {
    let sandbox = Sandbox::new("index-scan");
    sandbox.file("文件\\深\\年度報告.PDF", "12345");
    sandbox.file("a b.txt", "");
    sandbox.file("$Recycle.Bin\\trash.txt", "");
    sandbox.file("x\\$Recycle.Bin\\kept.txt", "");
    fs::write(sandbox.outside.join("secret.txt"), "").unwrap();
    junction(&sandbox.root.join("連結"), &sandbox.outside);
    let search = sandbox.search();

    // 第一次搜尋就開始；結果可能不完整。
    query(&search, "a", Scope::Everything);
    let (items, skipped) = wait_ready(&search);
    assert_eq!((items, skipped), (8, 0));

    let found = query(&search, "年度 報告", Scope::Everything);
    assert!(!found.partial);
    assert_eq!(found.total, 1);
    let entry = &found.entries[0];
    assert_eq!(entry.location, sandbox.root.join("文件\\深\\年度報告.PDF"));
    assert_eq!(entry.name, "年度報告.PDF");
    assert_eq!(entry.size, Some(5));
    assert!(entry.modified.is_some() && entry.id.is_none());
    assert!(!entry.type_name.is_empty() && !entry.sort_key.is_empty());

    let link = query(&search, "連結", Scope::Everything);
    assert!(link.entries[0].flags.link);
    assert!(paths(&sandbox, &search, "secret").is_empty());
    assert!(paths(&sandbox, &search, "trash").is_empty());
    assert_eq!(paths(&sandbox, &search, "kept").len(), 1);
    assert_eq!(
        paths(&sandbox, &search, "深\\年"),
        ["文件\\深\\年度報告.PDF"]
    );

    let under = |folders: Vec<PathBuf>| query(&search, "e", Scope::Under(folders)).total;
    assert_eq!(under(vec![]), 0);
    assert_eq!(under(vec![sandbox.root.join("x")]), 2);
    assert_eq!(under(vec![sandbox.root.join("X").join("$recycle.bin")]), 1);
    assert_eq!(under(vec![sandbox.outside.clone()]), 0);
}

#[test]
fn changes_show_up_within_three_seconds() {
    let sandbox = Sandbox::new("index-watch");
    sandbox.file("old\\sub\\deep.txt", "1");
    let search = sandbox.ready();
    let root = &sandbox.root;

    sandbox.file("new.txt", "abc");
    expect(&sandbox, &search, "new", &["new.txt"]);
    fs::write(root.join("new.txt"), "abcdef").unwrap();
    let start = Instant::now();
    while query(&search, "new", Scope::Everything).entries[0].size != Some(6) {
        assert!(start.elapsed() < REFLECT, "大小沒更新");
        thread::sleep(Duration::from_millis(50));
    }

    fs::rename(root.join("new.txt"), root.join("renamed.txt")).unwrap();
    expect(&sandbox, &search, "new", &[]);
    expect(&sandbox, &search, "renamed", &["renamed.txt"]);

    fs::rename(root.join("renamed.txt"), root.join("RENAMED.txt")).unwrap();
    expect(&sandbox, &search, "renamed", &["RENAMED.txt"]);

    // 資料夾改名、再搬到別處，底下的路徑跟著走。
    fs::rename(root.join("old"), root.join("moved")).unwrap();
    expect(&sandbox, &search, "deep", &["moved\\sub\\deep.txt"]);
    fs::create_dir(root.join("into")).unwrap();
    fs::rename(root.join("moved"), root.join("into\\moved")).unwrap();
    expect(&sandbox, &search, "deep", &["into\\moved\\sub\\deep.txt"]);

    // 從外面整個搬進來：裡面的東西沒有個別通知。
    fs::create_dir_all(sandbox.outside.join("pack\\inner")).unwrap();
    fs::write(sandbox.outside.join("pack\\inner\\carried.bin"), "").unwrap();
    fs::rename(sandbox.outside.join("pack"), root.join("pack")).unwrap();
    expect(&sandbox, &search, "carried", &["pack\\inner\\carried.bin"]);

    // 搬出去與刪除。
    fs::rename(root.join("pack"), sandbox.outside.join("pack")).unwrap();
    expect(&sandbox, &search, "carried", &[]);
    fs::remove_dir_all(root.join("into")).unwrap();
    expect(&sandbox, &search, "deep", &[]);
    fs::remove_file(root.join("RENAMED.txt")).unwrap();
    expect(&sandbox, &search, "renamed", &[]);

    // 刪掉馬上建同名的。
    sandbox.file("again\\first.txt", "");
    expect(&sandbox, &search, "first", &["again\\first.txt"]);
    fs::remove_dir_all(root.join("again")).unwrap();
    sandbox.file("again\\second.txt", "");
    expect(&sandbox, &search, "second", &["again\\second.txt"]);
    expect(&sandbox, &search, "first", &[]);
}

#[test]
fn changes_during_the_scan_are_not_lost() {
    let sandbox = Sandbox::new("index-race");
    for folder in 0..200 {
        for file in 0..10 {
            sandbox.file(&format!("d{folder:03}\\f{file}.dat"), "");
        }
    }
    let search = sandbox.search();
    search.wake();
    for folder in 0..200 {
        let base = sandbox.root.join(format!("d{folder:03}"));
        match folder % 4 {
            0 => fs::write(base.join("added.late"), "").unwrap(),
            1 => fs::remove_file(base.join("f0.dat")).unwrap(),
            2 => fs::rename(&base, sandbox.root.join(format!("r{folder:03}"))).unwrap(),
            _ => {}
        }
    }
    wait_ready(&search);
    let start = Instant::now();
    loop {
        let late = query(&search, "late", Scope::Everything).total;
        let zero = query(&search, "f0.dat", Scope::Everything).total;
        let renamed = query(&search, "\\r???\\f9.dat", Scope::Everything).total;
        if (late, zero, renamed) == (50, 150, 50) {
            break;
        }
        assert!(start.elapsed() < REFLECT, "{late} {zero} {renamed}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn snapshot_is_used_next_time_and_rebuilt_when_broken() {
    let sandbox = Sandbox::new("index-snapshot");
    sandbox.file("keep\\stay.txt", "");
    let gone = sandbox.file("gone.txt", "");
    drop(sandbox.ready());
    let saved = fs::read(sandbox.snapshot()).unwrap();

    // 關掉的期間有變動：下次先用快照，重掃後跟上。
    fs::remove_file(gone).unwrap();
    sandbox.file("fresh.txt", "");
    let search = sandbox.ready();
    assert_eq!(
        paths(&sandbox, &search, ".txt"),
        ["fresh.txt", "keep\\stay.txt"]
    );
    drop(search);
    assert_ne!(fs::read(sandbox.snapshot()).unwrap(), saved);

    for broken in [&b"garbage"[..], &saved[..saved.len() / 2]] {
        fs::write(sandbox.snapshot(), broken).unwrap();
        let search = sandbox.ready();
        assert_eq!(paths(&sandbox, &search, "stay"), ["keep\\stay.txt"]);
        drop(search);
        assert!(fs::read(sandbox.snapshot()).unwrap().starts_with(b"FMIDX"));
    }
}

#[test]
fn only_one_instance_writes() {
    let sandbox = Sandbox::new("index-writers");
    sandbox.file("one.txt", "");
    let first = sandbox.ready();
    let wait = Instant::now();
    while !sandbox.snapshot().exists() {
        assert!(wait.elapsed() < SCAN);
        thread::sleep(Duration::from_millis(10));
    }
    let written = fs::read(sandbox.snapshot()).unwrap();
    let second = sandbox.ready();
    sandbox.file("two.txt", "");
    expect(&sandbox, &second, "two", &["two.txt"]);
    drop(second);
    assert_eq!(fs::read(sandbox.snapshot()).unwrap(), written);
    drop(first);
    assert_ne!(fs::read(sandbox.snapshot()).unwrap(), written);
}

#[test]
fn forget_drops_only_what_is_really_gone() {
    let sandbox = Sandbox::new("index-forget");
    let there = sandbox.file("there.txt", "");
    let search = sandbox.ready();
    search.forget(&there);
    search.forget(&sandbox.root.join("never.txt"));
    thread::sleep(Duration::from_millis(400));
    assert_eq!(paths(&sandbox, &search, "there"), ["there.txt"]);
}

#[test]
fn folders_without_permission_are_counted() {
    let sandbox = Sandbox::new("index-denied");
    sandbox.file("locked\\hidden.txt", "");
    let locked = sandbox.root.join("locked");
    let icacls = |args: &[&str]| {
        let done = Command::new("icacls").arg(&locked).args(args).output();
        assert!(done.unwrap().status.success());
    };
    icacls(&["/deny", "*S-1-1-0:(RD)"]);
    let search = sandbox.ready();
    let result = (
        wait_ready(&sandbox.ready()),
        paths(&sandbox, &search, "hidden").len(),
    );
    icacls(&["/remove:d", "*S-1-1-0"]);
    assert_eq!(result, ((1, 1), 0));
}

#[test]
fn a_dropped_query_and_a_missing_root_do_no_harm() {
    let sandbox = Sandbox::new("index-missing");
    let search =
        WindowsSearch::with_roots(sandbox.config.clone(), vec![sandbox.root.join("不存在")]);
    let dropped = search.find(Query {
        text: "a".into(),
        scope: Scope::Everything,
        limit: 1,
    });
    drop(dropped);
    let status = search.status();
    let start = Instant::now();
    loop {
        if let Ok(IndexStatus::Failed(message)) = status.try_recv() {
            assert!(!message.is_empty());
            break;
        }
        assert!(start.elapsed() < SCAN);
        thread::sleep(Duration::from_millis(10));
    }
}

/// A4：只改名就關掉，快照裡要是新名字。
#[test]
fn a_rename_alone_is_saved() {
    let sandbox = Sandbox::new("index-rename-only");
    sandbox.file("before.txt", "");
    let search = sandbox.ready();
    let wait = Instant::now();
    while !sandbox.snapshot().exists() {
        assert!(wait.elapsed() < SCAN);
        thread::sleep(Duration::from_millis(10));
    }
    fs::rename(
        sandbox.root.join("before.txt"),
        sandbox.root.join("after.txt"),
    )
    .unwrap();
    expect(&sandbox, &search, "after", &["after.txt"]);
    drop(search);
    let trees = fm_index::decode(&fs::read(sandbox.snapshot()).unwrap()).unwrap();
    assert!(trees[0].resolve(b"after.txt").is_some(), "快照還是舊名字");
    assert!(trees[0].resolve(b"before.txt").is_none());
}

/// 改名後一秒內就關閉：還在等合併的變動也要存下，關閉照樣很快。
#[test]
fn a_rename_just_before_closing_is_saved() {
    let sandbox = Sandbox::new("index-rename-quick");
    sandbox.file("before.txt", "");
    // 沒有待辦時關閉要多久。
    let idle = sandbox.ready();
    thread::sleep(Duration::from_millis(1500));
    let start = Instant::now();
    drop(idle);
    let quiet = start.elapsed();

    let search = sandbox.ready();
    thread::sleep(Duration::from_millis(1500));
    fs::rename(
        sandbox.root.join("before.txt"),
        sandbox.root.join("after.txt"),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    drop(search);
    let pending = start.elapsed();
    println!("關閉：沒有待辦 {quiet:?}，有待辦 {pending:?}");
    assert!(pending < Duration::from_secs(1), "{pending:?}");
    let trees = fm_index::decode(&fs::read(sandbox.snapshot()).unwrap()).unwrap();
    assert!(trees[0].resolve(b"after.txt").is_some(), "快照還是舊名字");
    assert!(trees[0].resolve(b"before.txt").is_none());
}
