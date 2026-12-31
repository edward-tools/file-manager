//! 對真的網站程式（nginx、Apache、Caddy）測真的 `fm-dl.exe`。平常不跑。
//!
//! 先開測試場（在 Git Bash）：
//!   FMLAB_SSH=帳號@主機 bash crates/fm-dl/tests/lab/lab.sh up
//! 再跑（一次一項，才不會互相搶頻寬、重啟到別人的伺服器）：
//!   FMLAB_SSH=帳號@主機 cargo test --release -p fm-dl --test lab -- --ignored --test-threads=1 --nocapture
//! `FMLAB_EXE` 可以指定要測的 `fm-dl.exe`（例如出版建置的那一份）。
#![cfg(windows)]

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Command, Connections, Event, Item, ItemState, NewDownload};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetProcessTimes;

const NGINX: &str = "http://127.0.0.1:44100";
const HTTPD: &str = "http://127.0.0.1:44101";
const PROXY: &str = "127.0.0.1:44102";
const CADDY: &str = "http://127.0.0.1:44103";
const TLS: &str = "https://localhost:44104";
const NETEM: &str = "http://127.0.0.1:44105";

const AUTO: Connections = Connections::Auto;
const ONE: Connections = Connections::Fixed(1);
const FOUR: Connections = Connections::Fixed(4);

/// 這次測試用的資料夾，放在 `target/tmp`，用完刪掉。
struct Work(PathBuf);

impl Work {
    fn new() -> Work {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("fmdlab-{}-{n}", std::process::id()));
        fs::create_dir_all(path.join("out")).unwrap();
        Work(path)
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Exe {
    child: Child,
    input: Option<ChildStdin>,
    events: Receiver<Event>,
}

impl Exe {
    fn start(state: &Path) -> Exe {
        let exe = std::env::var("FMLAB_EXE").unwrap_or_else(|_| env!("CARGO_BIN_EXE_fm-dl").into());
        let mut child = Process::new(exe)
            .arg("--state-dir")
            .arg(state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).unwrap());
            }
        });
        let input = child.stdin.take();
        Exe {
            child,
            input,
            events,
        }
    }

    fn send(&mut self, command: &Command) {
        let line = serde_json::to_string(command).unwrap();
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    fn add(&mut self, work: &Work, url: &str, connections: Connections) {
        self.send(&Command::Start(NewDownload {
            ai: None,
            id: "a".into(),
            url: url.into(),
            folder: work.out(),
            connections,
            sha256: None,
            options: Default::default(),
        }));
    }

    fn until(&self, test: impl Fn(&Item) -> bool) -> Item {
        let deadline = Instant::now() + Duration::from_secs(900);
        let mut last = None;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = self
                .events
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("等不到（{e}）：{last:?}"));
            if let Event::Item(item) = event {
                if test(&item) {
                    return item;
                }
                last = Some(item);
            }
        }
    }

    fn settled(&self) -> Item {
        self.until(|i| {
            matches!(
                i.state,
                ItemState::Done
                    | ItemState::Failed { .. }
                    | ItemState::Changed
                    | ItemState::WebPage
                    | ItemState::Paused
            )
        })
    }

    fn resume(&mut self) {
        self.send(&Command::Resume { id: "a".into() });
    }

    /// (用掉的處理器秒數, 最高工作集位元組)
    fn usage(&self) -> (f64, usize) {
        usage(&self.child)
    }
}

impl Drop for Exe {
    /// 只結束自己啟動的這一個行程。
    fn drop(&mut self) {
        drop(self.input.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn usage(child: &Child) -> (f64, usize) {
    let handle = HANDLE(child.as_raw_handle());
    let (mut created, mut ended, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: 行程控制代碼由 child 持有；輸出變數在呼叫期間有效。
    unsafe {
        GetProcessTimes(handle, &mut created, &mut ended, &mut kernel, &mut user).unwrap();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        assert!(K32GetProcessMemoryInfo(handle, &mut memory, size).as_bool());
    }
    let seconds = |t: FILETIME| {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
    };
    (seconds(kernel) + seconds(user), memory.PeakWorkingSetSize)
}

/// 從頭下載一次到停下來。
fn fetch(url: &str, connections: Connections) -> (Work, Exe, Item) {
    let work = Work::new();
    let mut exe = Exe::start(&work.state());
    exe.add(&work, url, connections);
    let item = exe.settled();
    (work, exe, item)
}

fn sha_of(path: &Path) -> String {
    let mut file = fs::File::open(path).unwrap();
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 測試場產生的檔案的 SHA-256。
fn expected(name: &str) -> String {
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fmdlab/SHA256SUMS");
    let list = fs::read_to_string(list).expect("先跑 lab.sh up");
    let sums: HashMap<&str, &str> = list
        .lines()
        .filter_map(|l| l.split_once("  "))
        .map(|(sum, name)| (name, sum))
        .collect();
    sums[name].to_string()
}

fn assert_done(item: &Item, name: &str) {
    assert_eq!(item.state, ItemState::Done, "{item:?}");
    assert_eq!(
        sha_of(item.file.as_ref().unwrap()),
        expected(name),
        "{item:?}"
    );
}

fn told(item: &Item) -> String {
    let state = match &item.state {
        ItemState::Failed { message } => format!("Failed「{message}」"),
        other => format!("{other:?}"),
    };
    let note = item.note.as_deref().unwrap_or("");
    format!(
        "{state} 名稱={} {}/{:?} single={} {note}",
        item.name, item.done, item.total, item.single
    )
}

/// 控制測試場的容器。
fn docker(args: &[&str]) {
    let host = std::env::var("FMLAB_SSH").expect("請設定 FMLAB_SSH=帳號@主機");
    assert!(args.iter().any(|a| a.starts_with("fmdlab-")), "{args:?}");
    let status = Process::new("docker")
        .env("DOCKER_HOST", format!("ssh://{host}"))
        .args(args)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "docker {args:?}");
}

#[test]
#[ignore = "要先開測試場"]
fn same_content_from_every_server() {
    for server in [NGINX, HTTPD, CADDY] {
        for file in ["small.bin", "mid.bin"] {
            for n in [ONE, AUTO, Connections::Fixed(16)] {
                let started = Instant::now();
                let (_work, _exe, item) = fetch(&format!("{server}/{file}"), n);
                assert_done(&item, file);
                assert!(!item.single, "{item:?}");
                println!("{server}/{file} {n:?} {:?}", started.elapsed());
            }
        }
    }
}

/// 下到一半暫停再繼續。
fn pause_then_resume(url: &str, name: &str, after: u64, keeps: bool) {
    let work = Work::new();
    let mut exe = Exe::start(&work.state());
    exe.add(&work, url, FOUR);
    exe.until(|i| i.done > after);
    exe.send(&Command::Pause { id: "a".into() });
    let paused = exe.settled();
    assert_eq!(paused.state, ItemState::Paused, "{paused:?}");
    exe.resume();
    // 第一個回報是排隊／開始；等到真的又收到資料。
    let again = exe.until(|i| i.state == ItemState::Running && i.bytes_per_second > 0);
    if keeps {
        assert!(again.done >= paused.done, "{paused:?} → {again:?}");
    }
    let item = exe.settled();
    assert_done(&item, name);
    println!(
        "暫停後繼續 {url}：停在 {}，續傳後 {}，single={}",
        paused.done, again.done, item.single
    );
}

#[test]
#[ignore = "要先開測試場"]
fn pause_and_resume() {
    pause_then_resume(&format!("{NGINX}/medium/mid.bin"), "mid.bin", 8 << 20, true);
    pause_then_resume(&format!("{HTTPD}/slow/mid.bin"), "mid.bin", 8 << 20, true);
    pause_then_resume(&format!("{CADDY}/big.bin"), "big.bin", 100 << 20, true);
    pause_then_resume(
        &format!("{NGINX}/dateonly/big.bin"),
        "big.bin",
        100 << 20,
        true,
    );
}

#[test]
#[ignore = "要先開測試場"]
fn close_or_kill_then_reopen() {
    for kill in [false, true] {
        for (url, name) in [
            (format!("{NGINX}/medium/mid.bin"), "mid.bin"),
            (format!("{HTTPD}/slow/mid.bin"), "mid.bin"),
            (format!("{CADDY}/big.bin"), "big.bin"),
        ] {
            let work = Work::new();
            let mut exe = Exe::start(&work.state());
            exe.add(&work, &url, FOUR);
            let before = exe.until(|i| i.done > 24 << 20);
            if kill {
                exe.child.kill().unwrap();
                exe.child.wait().unwrap();
            }
            drop(exe);
            let mut exe = Exe::start(&work.state());
            exe.send(&Command::List);
            let listed = exe.until(|_| true);
            assert_eq!(listed.state, ItemState::Paused, "{listed:?}");
            exe.resume();
            let again = exe.until(|i| i.state == ItemState::Running && i.bytes_per_second > 0);
            assert!(again.done > 0, "{again:?}");
            let item = exe.settled();
            assert_done(&item, name);
            println!(
                "{} {url}：關掉前 {}，重開紀錄 {}，接著 {}",
                if kill { "強制結束" } else { "關閉輸入" },
                before.done,
                listed.done,
                again.done
            );
        }
    }
}

#[test]
#[ignore = "要先開測試場"]
fn without_ranges_or_length() {
    for (server, path, single) in [
        (NGINX, "norange", true),
        (HTTPD, "norange", true),
        (NGINX, "chunked", true),
        (HTTPD, "chunked", true),
        (NGINX, "noverify", true),
        (NGINX, "dateonly", false),
    ] {
        let url = format!("{server}/{path}/mid.bin");
        let (_work, _exe, item) = fetch(&url, FOUR);
        println!("{url}：{}", told(&item));
        assert_done(&item, "mid.bin");
        assert_eq!(item.single, single, "{item:?}");
    }
}

#[test]
#[ignore = "要先開測試場"]
fn pause_without_ranges_starts_over() {
    let url = format!("{NGINX}/norange/big.bin");
    let work = Work::new();
    let mut exe = Exe::start(&work.state());
    exe.add(&work, &url, FOUR);
    let running = exe.until(|i| i.done > 100 << 20);
    assert!(running.single, "{running:?}");
    exe.send(&Command::Pause { id: "a".into() });
    let paused = exe.settled();
    exe.resume();
    let again = exe.until(|i| i.state == ItemState::Running && i.bytes_per_second > 0);
    let item = exe.settled();
    println!(
        "不能續傳 {url}：暫停在 {}，繼續後第一筆進度 {}，{}",
        paused.done,
        again.done,
        told(&item)
    );
    assert_done(&item, "big.bin");
}

#[test]
#[ignore = "要先開測試場"]
fn compressed_answers() {
    for url in [
        format!("{NGINX}/gzip/page.html"),
        format!("{HTTPD}/gz/page.html"),
    ] {
        let (_work, _exe, item) = fetch(&url, AUTO);
        println!("{url}：{}", told(&item));
        assert_done(&item, "page.html");
    }
    for url in [
        format!("{NGINX}/gzip/data.bin"),
        format!("{NGINX}/gzip/archive.tar"),
        format!("{HTTPD}/gz/small.bin"),
    ] {
        let (work, _exe, item) = fetch(&url, AUTO);
        println!("{url}：{}", told(&item));
        assert!(
            matches!(&item.state, ItemState::Failed { message } if message.contains("壓縮")),
            "{item:?}"
        );
        assert_eq!(fs::read_dir(work.out()).unwrap().count(), 0);
    }
    let (_work, _exe, item) = fetch(&format!("{NGINX}/packed/archive.tar.gz"), AUTO);
    println!("標成 gzip 的 .tar.gz：{}", told(&item));
    assert_done(&item, "gzip/archive.tar.gz");
}

#[test]
#[ignore = "要先開測試場"]
fn redirects_with_chinese_addresses() {
    let mut cases = Vec::new();
    for server in [NGINX, HTTPD, CADDY] {
        cases.push((format!("{server}/r/301"), "中文檔案.bin"));
        cases.push((format!("{server}/r/302"), "中文檔案.bin"));
        cases.push((format!("{server}/r/307"), "中文 檔案 (1).bin"));
    }
    cases.push((format!("{NGINX}/r/308"), "中文檔案.bin"));
    cases.push((format!("{NGINX}/r/big5"), "中文.bin"));
    cases.push((
        format!("{NGINX}/中文資料夾/中文 檔案 (1).bin"),
        "中文 檔案 (1).bin",
    ));
    let mut wrong = Vec::new();
    for (url, name) in cases {
        let (_work, _exe, item) = fetch(&url, AUTO);
        println!("{url}：{}", told(&item));
        if item.state != ItemState::Done || item.name != name {
            wrong.push(format!("{url}：{}", told(&item)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "要先開測試場"]
fn file_names_from_headers() {
    let mut cases = vec![
        (format!("{NGINX}/cd/utf8"), "報表 中文.bin"),
        (format!("{NGINX}/cd/star"), "報表.bin"),
        (format!("{NGINX}/cd/percent"), "中文.bin"),
        (format!("{NGINX}/cd/percentbig5"), "中文.bin"),
        (format!("{NGINX}/cd/big5"), "許功蓋.bin"),
        (format!("{NGINX}/noname/"), "download.pdf"),
        // 網址最後一段沒有副檔名：依內容類型補上。
        (format!("{NGINX}/get/download"), "download.pdf"),
    ];
    for server in [HTTPD, CADDY] {
        cases.push((format!("{server}/cd/utf8"), "報表 中文.bin"));
        cases.push((format!("{server}/cd/star"), "報表.bin"));
    }
    let mut wrong = Vec::new();
    for (url, name) in cases {
        let (_work, _exe, item) = fetch(&url, AUTO);
        println!("{url}：{}", told(&item));
        if item.state != ItemState::Done || item.name != name {
            wrong.push(format!("{url} 要 {name}：{}", told(&item)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "要先開測試場"]
fn a_web_page_instead_of_the_file() {
    for (url, asked, saved) in [
        (
            format!("{NGINX}/members/report.zip"),
            "report.zip",
            "signin.html",
        ),
        (
            format!("{NGINX}/expired/report.xlsx"),
            "report.xlsx",
            "report.html",
        ),
    ] {
        let (work, mut exe, item) = fetch(&url, AUTO);
        println!("{url}：{}", told(&item));
        assert_eq!(item.state, ItemState::WebPage);
        assert_eq!(item.name, asked);
        assert_eq!(fs::read_dir(work.out()).unwrap().count(), 0);
        exe.resume();
        let item = exe.until(|i| i.state == ItemState::Done);
        println!("  照樣存：{}", told(&item));
        assert_eq!(item.name, saved);
    }
}

#[test]
#[ignore = "要先開測試場"]
fn refusals_say_why() {
    for (path, wanted) in [
        ("404", "404"),
        ("403", "403"),
        ("401", "401"),
        ("410", "410"),
        ("429", "429"),
        ("429long", "3600"),
        ("503", "503"),
        ("500", "500"),
    ] {
        let started = Instant::now();
        let (work, _exe, item) = fetch(&format!("{NGINX}/err/{path}.bin"), AUTO);
        println!("{path}：{}（{:.1?}）", told(&item), started.elapsed());
        assert!(
            matches!(&item.state, ItemState::Failed { message } if message.contains(wanted)),
            "{item:?}"
        );
        assert_eq!(fs::read_dir(work.out()).unwrap().count(), 0);
    }
    for url in ["http://127.0.0.1:1/x.bin", "http://fmdlab.invalid/x.bin"] {
        let (_work, _exe, item) = fetch(url, AUTO);
        println!("{url}：{}", told(&item));
    }
}

#[test]
#[ignore = "要先開測試場"]
fn server_says_slow_down() {
    for n in [AUTO, Connections::Fixed(8)] {
        let started = Instant::now();
        let (_work, _exe, item) = fetch(&format!("{NGINX}/busy/mid.bin"), n);
        println!(
            "429 限速要求數 {n:?}：{}（{:.1?}）",
            told(&item),
            started.elapsed()
        );
        assert_done(&item, "mid.bin");
    }
}

#[test]
#[ignore = "要先開測試場"]
fn connections_limited_per_address() {
    let mut wrong = Vec::new();
    for path in ["perip503", "perip429", "perip403", "perip1"] {
        for n in [AUTO, Connections::Fixed(8), Connections::Fixed(32)] {
            let started = Instant::now();
            let (_work, _exe, item) = fetch(&format!("{NGINX}/{path}/mid.bin"), n);
            let line = format!("{path} {n:?}：{}（{:.1?}）", told(&item), started.elapsed());
            println!("{line}");
            if item.state == ItemState::Done {
                assert_done(&item, "mid.bin");
            } else {
                wrong.push(line);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 三種伺服器各擋一次多餘的連線（403），nginx 另外直接關掉（444）。
#[test]
#[ignore = "要先開測試場"]
fn extra_connections_refused_by_each_server() {
    let mut wrong = Vec::new();
    for (url, name) in [
        (format!("{NGINX}/perip403/mid.bin"), "mid.bin"),
        (format!("{NGINX}/perip444/mid.bin"), "mid.bin"),
        (format!("{HTTPD}/limit/mid.bin"), "mid.bin"),
        (format!("{CADDY}/limit/big.bin"), "big.bin"),
    ] {
        for n in [AUTO, Connections::Fixed(8), Connections::Fixed(32)] {
            let started = Instant::now();
            let (_work, _exe, item) = fetch(&url, n);
            let line = format!("{url} {n:?}：{}（{:.1?}）", told(&item), started.elapsed());
            println!("{line}");
            if item.state == ItemState::Done {
                assert_done(&item, name);
            } else {
                wrong.push(line);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "要先開測試場"]
fn per_connection_speed_limit() {
    for n in [
        ONE,
        FOUR,
        Connections::Fixed(8),
        Connections::Fixed(16),
        Connections::Fixed(32),
        AUTO,
    ] {
        let started = Instant::now();
        let (_work, _exe, item) = fetch(&format!("{NGINX}/medium/mid.bin"), n);
        println!("每條 8 MB/s、64 MB，{n:?}：{:.1?}", started.elapsed());
        assert_done(&item, "mid.bin");
    }
}

#[test]
#[ignore = "要先開測試場"]
fn the_file_changes_midway() {
    // 修改時間要夠舊，只有 Last-Modified 時才算得上驗證資訊。
    let reset = "cp /data/mid.bin /data/change.bin && touch -d 2019-01-01 /data/change.bin";
    let replace =
        "head -c 67108864 /dev/urandom >/data/change.new && mv /data/change.new /data/change.bin";
    let touch = "touch -d 2020-01-01 /data/change.bin";
    let exec = |command: &str| docker(&["exec", "fmdlab-nginx", "sh", "-c", command]);
    for (path, change, what) in [
        ("medium", replace, "換內容（ETag 變）"),
        ("medium", touch, "只改修改時間（ETag 變）"),
        ("slowdate", touch, "只改修改時間（只有 Last-Modified）"),
    ] {
        // 暫停中換掉
        exec(reset);
        let url = format!("{NGINX}/{path}/change.bin");
        let work = Work::new();
        let mut exe = Exe::start(&work.state());
        exe.add(&work, &url, FOUR);
        exe.until(|i| i.done > 1 << 20);
        exe.send(&Command::Pause { id: "a".into() });
        let paused = exe.settled();
        assert_eq!(paused.state, ItemState::Paused, "{paused:?}");
        assert!(paused.done < 64 << 20, "{paused:?}");
        {
            exec(change);
            exe.resume();
            let item = exe.settled();
            println!("暫停中{what}：{}", told(&item));
            assert_eq!(item.state, ItemState::Changed, "{item:?}");
            exe.send(&Command::Restart { id: "a".into() });
            let item = exe.until(|i| i.state == ItemState::Done);
            println!("  重新下載：{}", told(&item));
        }
    }
    // 下載途中換掉、同時伺服器重啟：舊連線斷了，重連拿到的是新版。
    exec(reset);
    let work = Work::new();
    let mut exe = Exe::start(&work.state());
    exe.add(&work, &format!("{NGINX}/slow/change.bin"), FOUR);
    exe.until(|i| i.done > 4 << 20);
    exec(replace);
    docker(&["restart", "-t", "0", "fmdlab-nginx"]);
    let item = exe.settled();
    println!("下載途中換內容又重啟：{}", told(&item));
    assert_eq!(item.state, ItemState::Changed, "{item:?}");
    exec(reset);
}

#[test]
#[ignore = "要先開測試場"]
fn the_server_restarts_midway() {
    let mut wrong = Vec::new();
    for (container, url, name) in [
        ("fmdlab-nginx", format!("{NGINX}/medium/mid.bin"), "mid.bin"),
        ("fmdlab-httpd", format!("{HTTPD}/slow/mid.bin"), "mid.bin"),
        ("fmdlab-caddy", format!("{CADDY}/big.bin"), "big.bin"),
        (
            "fmdlab-nginx",
            format!("{NGINX}/norange/big.bin"),
            "big.bin",
        ),
    ] {
        let work = Work::new();
        let mut exe = Exe::start(&work.state());
        exe.add(&work, &url, FOUR);
        exe.until(|i| i.done > 8 << 20);
        let started = Instant::now();
        docker(&["restart", "-t", "0", container]);
        let item = exe.settled();
        let line = format!("重啟 {url}：{}（{:.1?}）", told(&item), started.elapsed());
        println!("{line}");
        if item.state == ItemState::Done {
            assert_done(&item, name);
        } else {
            wrong.push(line);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "要先開測試場"]
fn the_server_is_gone_for_a_minute() {
    let work = Work::new();
    let mut exe = Exe::start(&work.state());
    exe.add(&work, &format!("{NGINX}/medium/mid.bin"), FOUR);
    exe.until(|i| i.done > 8 << 20);
    docker(&["stop", "-t", "0", "fmdlab-nginx"]);
    let waiting = exe.until(|i| matches!(i.state, ItemState::Waiting { .. }));
    println!("伺服器停掉後：{:?}", waiting.state);
    let until = Instant::now() + Duration::from_secs(60);
    let mut gave_up = None;
    while Instant::now() < until {
        if let Ok(Event::Item(item)) = exe.events.recv_timeout(Duration::from_millis(200))
            && matches!(item.state, ItemState::Failed { .. })
        {
            gave_up = Some(item);
        }
    }
    docker(&["start", "fmdlab-nginx"]);
    assert!(gave_up.is_none(), "{gave_up:?}");
    let back = Instant::now();
    let item = exe.settled();
    println!("開回來後：{}（{:.1?}）", told(&item), back.elapsed());
    assert_done(&item, "mid.bin");
}

#[test]
#[ignore = "要先開測試場"]
fn delay_and_packet_loss() {
    for n in [
        ONE,
        FOUR,
        Connections::Fixed(8),
        Connections::Fixed(16),
        Connections::Fixed(32),
        AUTO,
    ] {
        let started = Instant::now();
        let (_work, _exe, item) = fetch(&format!("{NETEM}/small.bin"), n);
        let seconds = started.elapsed().as_secs_f64();
        println!(
            "延遲 200 ms、掉包 2%、8 MB，{n:?}：{seconds:.1} 秒（{:.2} MB/s）",
            8.0 / seconds
        );
        assert_done(&item, "small.bin");
    }
    let work = Work::new();
    let started = Instant::now();
    curl(&format!("{NETEM}/small.bin"), &work.out().join("c"));
    println!("curl.exe 同一個檔：{:.1?}", started.elapsed());
}

#[test]
#[ignore = "要先開測試場"]
fn self_signed_certificate() {
    let (work, _exe, item) = fetch(&format!("{TLS}/small.bin"), AUTO);
    println!("自簽憑證：{}", told(&item));
    assert!(
        matches!(&item.state, ItemState::Failed { message } if message.contains("憑證")),
        "{item:?}"
    );
    assert_eq!(fs::read_dir(work.out()).unwrap().count(), 0);
}

/// 代理要帳號密碼（不是 Windows 驗證）：真的 Apache 轉送代理。用引擎直接指定代理，不改系統設定。
#[test]
#[ignore = "要先開測試場"]
fn a_proxy_wanting_a_password() {
    use common::{Folder, Harness, new_download, tuning};
    use fm_dl::disk::RealDisk;
    use fm_dl::winhttp::{Shared, WinHttp};

    let folder = Folder::new();
    let http = WinHttp::with_proxy(PROXY, None).unwrap();
    let mut engine = Harness::over(
        folder.state(),
        Arc::new(Shared(Arc::new(http))),
        Arc::new(RealDisk),
        tuning(),
    );
    let url = "http://fmdlab-nginx/small.bin".to_string();
    engine.send(Command::Start(new_download("a", url, &folder, AUTO)));
    let item = engine.settled();
    println!("代理要帳密：{}", told(&item));
    assert!(
        matches!(&item.state, ItemState::Failed { message } if message.contains("407")),
        "{item:?}"
    );
}

fn curl(url: &str, to: &Path) -> (f64, usize) {
    let mut child = Process::new(r"C:\Windows\System32\curl.exe")
        .args(["-s", "--fail", "-o"])
        .arg(to)
        .arg(url)
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
    usage(&child)
}

/// 1 GB：各種連線數的時間、處理器、記憶體，跟 `curl.exe` 比。
#[test]
#[ignore = "要先開測試場"]
fn speed_of_one_gigabyte() {
    const MB: f64 = 1024.0;
    let row = |who: &str, seconds: f64, (cpu, memory): (f64, usize)| {
        println!(
            "| {who} | {seconds:.1} 秒 | {:.0} MB/s | CPU {cpu:.1} 秒 | {:.0} MB |",
            MB / seconds,
            memory as f64 / f64::from(1 << 20)
        );
    };
    let by_curl = |server: &str| {
        let work = Work::new();
        let to = work.out().join("big.bin");
        let started = Instant::now();
        let used = curl(&format!("{server}/big.bin"), &to);
        row(
            &format!("curl {server}"),
            started.elapsed().as_secs_f64(),
            used,
        );
    };
    let by_fm = |server: &str, n: Connections| {
        let work = Work::new();
        let mut exe = Exe::start(&work.state());
        let started = Instant::now();
        exe.add(&work, &format!("{server}/big.bin"), n);
        let item = exe.settled();
        let seconds = started.elapsed().as_secs_f64();
        row(&format!("fm-dl {server} {n:?}"), seconds, exe.usage());
        assert_done(&item, "big.bin");
    };
    by_curl(NGINX);
    for n in [
        ONE,
        FOUR,
        Connections::Fixed(8),
        Connections::Fixed(16),
        Connections::Fixed(32),
        AUTO,
    ] {
        by_fm(NGINX, n);
    }
    by_curl(NGINX);
    for server in [HTTPD, CADDY] {
        by_curl(server);
        by_fm(server, ONE);
        by_fm(server, AUTO);
    }
}
