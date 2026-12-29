//! 實機量測：掃整台的本機磁碟。**只印數字**，不印任何檔名或路徑。
//!
//! `cargo test --release -p fm-win --test index_measure -- --ignored --nocapture`

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::Receiver;
use fm_core::search::{Found, IndexStatus, Query, Scope, Search};
use fm_win::WindowsSearch;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

const SAMPLES: usize = 200;

/// （私有記憶體、尖峰工作集），單位 MB。
fn memory() -> (f64, f64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: 結構與大小相符；EX 版是原版加一欄。
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    }
    .unwrap();
    let mb = |bytes: usize| bytes as f64 / 1024.0 / 1024.0;
    (mb(counters.PrivateUsage), mb(counters.PeakWorkingSetSize))
}

fn cpu() -> Duration {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: 四個輸出位置都有效。
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .unwrap();
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

fn wait_ready(status: &Receiver<IndexStatus>) -> (u64, u64) {
    let start = Instant::now();
    loop {
        while let Ok(now) = status.try_recv() {
            if let IndexStatus::Ready { items, skipped } = now {
                return (items, skipped);
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(900),
            "掃描超過 15 分鐘"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn find(search: &WindowsSearch, text: &str, scope: Scope) -> Found {
    let query = Query {
        text: text.into(),
        scope,
        limit: 1000,
    };
    search.find(query).recv_blocking().unwrap().unwrap()
}

fn queries(search: &WindowsSearch) {
    for (label, text) in [
        ("單一字母", "a"),
        ("兩個中文字", "報告"),
        ("*.pdf", "*.pdf"),
        ("多詞", "win sys dll"),
        ("含路徑", "windows\\system32 .dll"),
    ] {
        let mut times = Vec::new();
        let mut total = 0;
        for _ in 0..7 {
            let start = Instant::now();
            total = find(search, text, Scope::Everything).total;
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "查詢 {label}: 中位 {:.1} ms、最慢 {:.1} ms、符合 {total}",
            times[3], times[6]
        );
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

/// 不靠索引，自己走一遍，蓄水池抽樣。
fn sample(roots: &[PathBuf]) -> (Vec<PathBuf>, u64) {
    let seed = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    let mut random = Random(seed.as_nanos() as u64 | 1);
    let mut chosen = Vec::new();
    let mut seen = 0u64;
    for root in roots {
        let mut pending = vec![root.clone()];
        while let Some(folder) = pending.pop() {
            let Ok(items) = fs::read_dir(&folder) else {
                continue;
            };
            for item in items.flatten() {
                let Ok(kind) = item.file_type() else {
                    continue;
                };
                if folder == *root {
                    let name = item.file_name().to_ascii_lowercase();
                    if name == "$recycle.bin" || name == "system volume information" {
                        continue;
                    }
                }
                if kind.is_dir() {
                    pending.push(item.path());
                } else if kind.is_file() {
                    seen += 1;
                    if chosen.len() < SAMPLES {
                        chosen.push(item.path());
                    } else if let Some(slot) = chosen.get_mut(random.below(seen) as usize) {
                        *slot = item.path();
                    }
                }
            }
        }
    }
    (chosen, seen)
}

fn check_samples(search: &WindowsSearch, files: &[PathBuf]) {
    let (mut found, mut vanished, mut missed) = (0, 0, 0);
    for file in files {
        let name = file.file_name().unwrap().to_string_lossy();
        let parent = file.parent().unwrap().to_path_buf();
        let result = find(search, &name, Scope::Under(vec![parent]));
        if result.entries.iter().any(|e| e.location == *file) {
            found += 1;
        } else if !file.exists() {
            vanished += 1;
        } else {
            missed += 1;
        }
    }
    println!(
        "抽樣 {}: 找到 {found}、抽樣後已被刪 {vanished}、找不到 {missed}",
        files.len()
    );
}

/// 在 `folder`（自己建的）裡新增、改名、刪除，量多久查得到。
fn latency(search: &WindowsSearch, label: &str, folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    let marker = format!("fmmeasure{}", std::process::id());
    let until = |text: &str, wanted: usize| {
        let start = Instant::now();
        while find(search, text, Scope::Everything).total != wanted {
            assert!(start.elapsed() < Duration::from_secs(30), "變動沒有反映");
            thread::sleep(Duration::from_millis(50));
        }
        start.elapsed().as_secs_f64()
    };
    thread::sleep(Duration::from_secs(1));
    let first = folder.join(format!("{marker}-a"));
    let second = folder.join(format!("{marker}-b"));
    fs::write(&first, b"").unwrap();
    let added = until(&format!("{marker}-a"), 1);
    fs::rename(&first, &second).unwrap();
    let renamed = until(&format!("{marker}-b"), 1);
    fs::remove_file(&second).unwrap();
    let removed = until(&format!("{marker}-b"), 0);
    fs::remove_dir(folder).unwrap();
    println!("變動反映 {label}: 新增 {added:.2} 秒、改名 {renamed:.2} 秒、刪除 {removed:.2} 秒");
}

fn idle(status: &Receiver<IndexStatus>) {
    while status.try_recv().is_ok() {}
    let (before, start) = (cpu(), Instant::now());
    thread::sleep(Duration::from_secs(60));
    let used = (cpu() - before).as_secs_f64() / start.elapsed().as_secs_f64();
    let (mut rescans, mut changes) = (0, 0);
    while let Ok(now) = status.try_recv() {
        changes += 1;
        rescans += usize::from(matches!(now, IndexStatus::Scanning { .. }));
    }
    println!(
        "閒置 60 秒: CPU {:.2}%（單核心）、狀態通知 {changes}、重掃 {rescans}",
        used * 100.0
    );
}

#[test]
#[ignore = "掃整台的本機磁碟，手動執行"]
fn measure() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf();
    let work = workspace.join("target").join("measure-index");
    let _ = fs::remove_dir_all(&work);
    let roots: Vec<PathBuf> = ["C:\\", "D:\\"].map(PathBuf::from).into();
    let (baseline, _) = memory();

    let search = WindowsSearch::new(work.clone());
    let status = search.status();
    let (start, before) = (Instant::now(), cpu());
    search.wake();
    let (items, skipped) = wait_ready(&status);
    println!(
        "全部掃完: {:.1} 秒（CPU {:.1} 秒）、項目 {items}、略過資料夾 {skipped}",
        start.elapsed().as_secs_f64(),
        (cpu() - before).as_secs_f64()
    );
    thread::sleep(Duration::from_secs(3));
    let (now, peak) = memory();
    println!(
        "記憶體: 多用 {:.0} MB、尖峰工作集 {peak:.0} MB",
        now - baseline
    );
    queries(&search);
    latency(&search, "C:", &std::env::temp_dir().join("fm-measure"));
    latency(&search, "D:", &work.join("latency"));
    let (files, seen) = sample(&roots);
    println!("獨立走訪看到的檔案: {seen}");
    check_samples(&search, &files);
    idle(&status);
    drop(status);
    drop(search);

    let snapshot = work.join("index").join("names.fmi");
    let size = fs::metadata(&snapshot).unwrap().len() as f64 / 1024.0 / 1024.0;
    let start = Instant::now();
    let data = fs::read(&snapshot).unwrap();
    let trees = fm_index::decode(&data).unwrap();
    println!(
        "快照: {size:.0} MB、讀檔加解碼 {:.2} 秒",
        start.elapsed().as_secs_f64()
    );
    drop((data, trees));

    let (baseline_again, _) = memory();
    let search = WindowsSearch::new(work.clone());
    let status = search.status();
    let start = Instant::now();
    let first = find(&search, "a", Scope::Everything);
    println!(
        "用快照啟動到第一個結果: {:.2} 秒、符合 {}、標示不完整 {}",
        start.elapsed().as_secs_f64(),
        first.total,
        first.partial
    );
    queries(&search);
    println!("重掃中記憶體: 多用 {:.0} MB", memory().0 - baseline_again);
    wait_ready(&status);
    println!("背景重掃完: {:.1} 秒", start.elapsed().as_secs_f64());
    thread::sleep(Duration::from_secs(3));
    let (now, peak) = memory();
    println!(
        "重掃後記憶體: 比全新啟動前多 {:.0} MB、尖峰工作集 {peak:.0} MB",
        now - baseline
    );
    idle(&status);
    drop(search);
    fs::remove_dir_all(&work).unwrap();
}
