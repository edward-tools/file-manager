//! 右鍵選單背後的 Windows 功能，只碰 `target\testdata` 裡自己建的檔案。
//! 不開終端機、不提權、不換桌布。

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use fm_core::shell::{HashEvent, SendTarget, Shell as _};
use fm_win::WindowsShell;

/// 名稱裡放中文、空白、`;`、`&`、單引號。
const ODD: &str = "中文 a;b & c'd";

fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let next = NEXT.fetch_add(1, Ordering::SeqCst);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("testdata")
        .join("menu_shell")
        .join(format!("{name}-{}-{next}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    // 不帶 `..` 的完整路徑。
    std::path::absolute(&root).unwrap()
}

fn shell() -> WindowsShell {
    WindowsShell::new(Vec::new())
}

fn hash_of(file: &Path) -> Result<String, String> {
    let events = shell().hash(file);
    loop {
        match events.recv_blocking().expect("沒有結果就斷了") {
            HashEvent::Progress { done, total } => assert!(done <= total.max(done)),
            HashEvent::Done(digest) => return Ok(digest),
            HashEvent::Failed(error) => return Err(error.message),
        }
    }
}

/// PowerShell 讀回來比對；路徑用環境變數傳，不組進指令。
fn powershell(script: &str, path: &Path) -> String {
    let script = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {script}");
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("FM_TEST_PATH", path)
        .env_remove("PSModulePath")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn sha256_equals_get_filehash() {
    let folder = folder("hash");
    let empty = folder.join("空檔");
    std::fs::write(&empty, b"").unwrap();
    let big = folder.join(format!("{ODD}.bin"));
    let data: Vec<u8> = (0..5_000_000u32).map(|n| (n * 31 + 7) as u8).collect();
    std::fs::write(&big, data).unwrap();
    for file in [empty, big] {
        let expected = powershell(
            "(Get-FileHash -LiteralPath $env:FM_TEST_PATH -Algorithm SHA256).Hash",
            &file,
        );
        assert_eq!(hash_of(&file).unwrap(), expected.to_lowercase());
    }
    assert!(hash_of(&folder.join("沒有這個檔")).is_err());
}

/// 大檔算到一半把接收端丟掉，讀檔的執行緒要停下來、放開檔案。
#[test]
fn dropping_the_receiver_stops_hashing() {
    let file = folder("cancel").join("大檔.bin");
    std::fs::File::create(&file)
        .unwrap()
        .set_len(2 << 30)
        .unwrap();
    let shell = shell();
    let started = Instant::now();
    let events = shell.hash(&file);
    assert!(matches!(
        events.recv_blocking().unwrap(),
        HashEvent::Progress { .. }
    ));
    assert!(started.elapsed() < Duration::from_secs(3), "先回報進度");
    drop(events);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let users = shell.holders(&file).recv_blocking().unwrap().unwrap();
        if users.iter().all(|u| u.pid != std::process::id()) {
            break;
        }
        assert!(Instant::now() < deadline, "取消後還開著檔案");
        std::thread::sleep(Duration::from_millis(100));
    }
    // 留 2 GB 的檔案沒有意義。
    std::fs::File::create(&file).unwrap();
}

#[test]
fn hashing_rejects_changes_to_length_or_modified_time() {
    use std::fs::{File, FileTimes, OpenOptions};

    let file = folder("hash-changing").join("changing.bin");
    for change_length in [true, false] {
        let writer = File::create(&file).unwrap();
        writer.set_len(2 << 30).unwrap();
        drop(writer);
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        let events = shell().hash(&file);
        assert!(matches!(
            events.recv_blocking().unwrap(),
            HashEvent::Progress { .. }
        ));

        let writer = OpenOptions::new().write(true).open(&file).unwrap();
        let modified = if change_length {
            writer.set_len(1 << 29).unwrap();
            before
        } else {
            before - Duration::from_secs(60)
        };
        writer
            .set_times(FileTimes::new().set_modified(modified))
            .unwrap();
        drop(writer);

        loop {
            match events.recv_blocking().unwrap() {
                HashEvent::Progress { .. } => {}
                HashEvent::Failed(error) => {
                    assert_eq!(error.message, "檔案在計算途中有變動");
                    break;
                }
                HashEvent::Done(_) => panic!("檔案變動時不可以回傳雜湊值"),
            }
        }
    }
    std::fs::remove_file(file).unwrap();
}

/// 由 `holders_names_the_process_that_has_the_file_open` 另外啟動：開著檔案直到 stdin 關閉。
#[test]
fn holder_child() {
    let Some(path) = std::env::var_os("FM_HOLD_FILE") else {
        return;
    };
    let _file = std::fs::File::open(path).unwrap();
    println!("holding");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
}

#[test]
fn holders_names_the_process_that_has_the_file_open() {
    let file = folder("holders").join(format!("{ODD}.txt"));
    std::fs::write(&file, b"x").unwrap();
    let shell = shell();
    let ask = || shell.holders(&file).recv_blocking().unwrap();
    assert_eq!(ask().unwrap(), Vec::new(), "沒有人占用");

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["holder_child", "--exact", "--nocapture"])
        .env("FM_HOLD_FILE", &file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(
        lines.any(|l| l.unwrap().contains("holding")),
        "子程式沒有開起來"
    );
    let found = ask().unwrap();
    assert!(found.iter().any(|h| h.pid == child.id()), "{found:?}");

    // 關掉 stdin 讓它自己結束。
    drop(child.stdin.take());
    for _ in lines {}
    child.wait().unwrap();
    assert_eq!(ask().unwrap(), Vec::new());

    // 查不到跟沒有人占用是兩回事。
    let missing = file.with_file_name("沒有這個檔");
    assert!(shell.holders(&missing).recv_blocking().unwrap().is_err());
    let parent = file.parent().unwrap();
    assert!(shell.holders(parent).recv_blocking().unwrap().is_err());
}

#[test]
fn shortcuts_point_at_the_item_and_never_overwrite() {
    let folder = folder("shortcut");
    let file = folder.join(format!("{ODD}.txt"));
    std::fs::write(&file, b"x").unwrap();
    let sub = folder.join(format!("資料夾 {ODD}"));
    std::fs::create_dir(&sub).unwrap();
    let shell = shell();
    let make = || {
        shell
            .create_shortcuts(vec![file.clone(), sub.clone()])
            .recv_blocking()
            .unwrap()
            .unwrap()
    };
    let first = make();
    let second = make();
    assert_eq!(first.len(), 2);
    assert!(first.iter().chain(&second).all(|link| link.is_file()));
    assert!(
        first.iter().all(|link| !second.contains(link)),
        "{second:?}"
    );
    for (link, target) in first.iter().zip([&file, &sub]) {
        // 不用 WScript.Shell 讀：它讀不了系統字碼頁以外的檔名（英文版 Windows 上的中文）。
        let read = powershell(
            "$f = Get-Item -LiteralPath $env:FM_TEST_PATH; (New-Object -ComObject Shell.Application).NameSpace($f.DirectoryName).ParseName($f.Name).GetLink.Path",
            link,
        );
        assert_eq!(Path::new(&read), target.as_path());
    }
}

/// 「傳送到」的目的地用自己建的資料夾；一律是複製，原檔留著。
#[test]
fn send_to_a_folder_copies() {
    let folder = folder("send");
    let file = folder.join(format!("{ODD}.txt"));
    std::fs::write(&file, b"payload").unwrap();
    let inbox = folder.join(format!("收件 {ODD}"));
    std::fs::create_dir(&inbox).unwrap();
    let target = SendTarget {
        name: "收件".into(),
        path: inbox.clone(),
    };
    shell()
        .send_to(&target, vec![file.clone()])
        .recv_blocking()
        .unwrap()
        .unwrap();
    let copy = inbox.join(file.file_name().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read(&copy).ok().as_deref() != Some(b"payload") {
        assert!(Instant::now() < deadline, "沒有複製過去");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(file.is_file(), "原檔要留著");
}

/// 只讀使用者的「傳送到」資料夾。
#[test]
fn the_send_to_list_can_be_read() {
    let targets = shell().send_to_targets().recv_blocking().unwrap().unwrap();
    assert!(
        targets
            .iter()
            .all(|t| !t.name.is_empty() && t.path.exists())
    );
}

/// 手動：真的開一次終端機與內容視窗（開完自己用視窗把它們關掉）。
/// `cargo test -p fm-win --test menu_shell for_real -- --ignored --test-threads=1`
#[test]
#[ignore = "會開出終端機視窗"]
fn terminal_for_real() {
    let folder = folder("terminal").join(ODD);
    std::fs::create_dir(&folder).unwrap();
    println!("folder={}", folder.display());
    shell()
        .open_terminal(&folder)
        .recv_blocking()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "會開出內容視窗，停 8 秒"]
fn properties_for_real() {
    let folder = folder("properties");
    let file = folder.join(format!("{ODD}.txt"));
    std::fs::write(&file, b"x").unwrap();
    let other = folder.join("另一個.txt");
    std::fs::write(&other, b"y").unwrap();
    let shell = shell();
    let third = folder.join("第三個.txt");
    std::fs::write(&third, b"z").unwrap();
    for items in [vec![file], vec![other, third]] {
        shell.properties(items).recv_blocking().unwrap().unwrap();
    }
    std::thread::sleep(Duration::from_secs(8));
}

/// 超過 260 字元的檔案（建立時用 `\\?\`）。回傳一般寫法。
fn long_file(name: &str) -> PathBuf {
    let mut folder = folder(name);
    for _ in 0..3 {
        folder.push("很長的資料夾名稱".repeat(12));
    }
    let verbatim = |p: &Path| PathBuf::from(format!(r"\\?\{}", p.display()));
    std::fs::create_dir_all(verbatim(&folder)).unwrap();
    let file = folder.join("檔案.txt");
    std::fs::write(verbatim(&file), b"x").unwrap();
    assert!(file.to_string_lossy().encode_utf16().count() > 300);
    file
}

#[test]
fn long_paths_get_a_readable_answer() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let file = long_file("long");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(format!(r"\\?\{}", file.display()))
        .unwrap();
    match shell().holders(&file).recv_blocking().unwrap() {
        // 查得到就要真的查到自己，不可以回「沒有人」。
        Ok(found) => {
            println!("holders: {found:?}");
            assert!(
                found.iter().any(|h| h.pid == std::process::id()),
                "{found:?}"
            );
        }
        Err(error) => {
            println!("holders: {}", error.message);
            assert!(error.message.contains("260"), "{error:?}");
        }
    }
    drop(held);
    let base = file.ancestors().nth(4).unwrap().to_path_buf();
    match shell()
        .create_shortcuts(vec![file])
        .recv_blocking()
        .unwrap()
    {
        Ok(made) => {
            println!("shortcut made");
            assert_eq!(made.len(), 1);
        }
        Err(error) => assert!(error.message.contains("260"), "{error:?}"),
    }
    // 很長的路徑留在原地不好清。
    std::fs::remove_dir_all(format!(r"\\?\{}", base.display())).unwrap();
}
