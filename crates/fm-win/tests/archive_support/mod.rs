//! 壓縮、解壓測試共用：樣本都在自己的沙盒裡做。

#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::archive::{Compress, Extract, Level, PackFormat, Secret};
use fm_core::ops::{Choice, FileOps, Outcome, Plan, Request};

use crate::ops_support::{Sandbox, finish, targets, verbatim, workspace};

pub const SYSTEM_TAR: &str = r"C:\Windows\System32\tar.exe";

/// `cargo test` 會一起建好的工作行程：在某一層上面的 `examples/`。
pub fn worker() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .map(|folder| folder.join("examples").join("fm-worker.exe"))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("沒有 fm-worker.exe：{}", test.display()))
}

pub fn sandbox(name: &str) -> Sandbox {
    let sandbox = Sandbox::new(name);
    sandbox.ops.set_archive_tools(Some(worker()), None, None);
    sandbox
}

pub fn fixture(name: &str) -> PathBuf {
    workspace()
        .join("crates")
        .join("fm-win")
        .join("tests")
        .join("fixtures")
        .join(name.replace('/', "\\"))
}

pub fn run(sandbox: &Sandbox, request: Extract) -> Outcome {
    sandbox.run(Request::Extract(request), Vec::new())
}

pub fn run_with(sandbox: &Sandbox, request: Extract, choice: Choice) -> (Plan, Outcome) {
    let plan = sandbox.prepare(Request::Extract(request.clone()));
    let choices = vec![choice; plan.conflicts.len()];
    let again = sandbox.prepare(Request::Extract(request));
    (plan, finish(sandbox.ops.start(again, choices)))
}

pub fn compress(
    sandbox: &Sandbox,
    items: &[&Path],
    into: &Path,
    name: &str,
    format: PackFormat,
    password: Option<&str>,
) -> Outcome {
    sandbox.run(
        Request::Compress(Compress {
            items: targets(items),
            into: into.to_path_buf(),
            name: name.into(),
            format,
            level: Level::Normal,
            password: password.map(Secret::new),
            replace: false,
        }),
        Vec::new(),
    )
}

/// 固定的修改時間（偶數秒：ZIP 的 DOS 時間兩秒一格）。
pub fn fixed_time() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_600_000_000)
}

pub fn put(path: &Path, content: &[u8]) {
    let long = verbatim(path);
    fs::create_dir_all(long.parent().unwrap()).unwrap();
    let mut file = File::create(&long).unwrap();
    file.write_all(content).unwrap();
    file.set_modified(fixed_time()).unwrap();
}

/// 系統的 `tar.exe` 只收系統字碼頁寫得出來的檔名（英文版 Windows 遇到中文名直接失敗）。
/// 實際試一次，不猜語系。
pub fn tar_takes_chinese() -> bool {
    static TAKES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TAKES.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("fm-test-tar-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("中.txt"), b"x").unwrap();
        let takes = Command::new(SYSTEM_TAR)
            .args(["-cf", "probe.tar", "中.txt"])
            .current_dir(&folder)
            .output()
            .is_ok_and(|out| out.status.success());
        let _ = fs::remove_dir_all(&folder);
        if !takes {
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                "\n::notice title=跟系統 tar.exe 對照的部分改用英文檔名::這台的 tar.exe 不收中文檔名\n"
                    .as_bytes(),
            );
        }
        takes
    })
}

/// 要交給系統 `tar.exe` 的名稱：它收中文就用 `chinese`，不收用 `ascii`。
pub fn tar_name(chinese: &'static str, ascii: &'static str) -> &'static str {
    if tar_takes_chinese() { chinese } else { ascii }
}

/// 要跟系統 `tar.exe` 對照的樹裡的三個有內容的檔。
pub fn tar_files() -> [String; 3] {
    let folder = tar_name("資料夾", "folder");
    [
        "a.txt".to_string(),
        format!("{folder}\\{}", tar_name("報告 2026.txt", "report 2026.txt")),
        format!("{folder}\\{}\\random.bin", tar_name("深一層", "deeper")),
    ]
}

/// 同 `tree`，但名稱是系統 `tar.exe` 收得了的。
pub fn tar_tree(root: &Path) {
    if tar_takes_chinese() {
        return tree(root);
    }
    put(&root.join("a.txt"), b"hello\n");
    put(
        &root.join("folder/report 2026.txt"),
        "內容".repeat(5000).as_bytes(),
    );
    put(&root.join("folder/deeper/random.bin"), &noise(3 << 20));
    put(&root.join("folder/empty.dat"), b"");
    fs::create_dir_all(verbatim(&root.join("empty folder"))).unwrap();
}

/// 一棵有中文名、空資料夾、大小不同檔案的樹。
pub fn tree(root: &Path) {
    put(&root.join("a.txt"), b"hello\n");
    put(
        &root.join("資料夾/報告 2026.txt"),
        "內容".repeat(5000).as_bytes(),
    );
    put(&root.join("資料夾/深一層/random.bin"), &noise(3 << 20));
    put(&root.join("資料夾/empty.dat"), b"");
    fs::create_dir_all(verbatim(&root.join("空資料夾"))).unwrap();
}

pub fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

pub fn modified(path: &Path) -> SystemTime {
    fs::metadata(verbatim(path)).unwrap().modified().unwrap()
}

pub fn near(path: &Path) {
    let got = modified(path);
    let off = got
        .duration_since(fixed_time())
        .unwrap_or_else(|e| e.duration());
    assert!(
        off <= Duration::from_secs(2),
        "{}: 差 {off:?}",
        path.display()
    );
}

/// 在 `folder` 裡跑 Windows 內建的 `tar.exe`。
pub fn system_tar(folder: &Path, arguments: &[&str]) {
    let status = Command::new(SYSTEM_TAR)
        .args(arguments)
        .current_dir(folder)
        .status()
        .unwrap();
    assert!(status.success(), "tar {arguments:?}");
}

pub fn python(script: &str, arguments: &[&Path]) -> bool {
    match Command::new("python")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .args(arguments)
        .status()
    {
        Ok(status) => {
            assert!(status.success(), "python 失敗");
            true
        }
        Err(error) => {
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                format!("\n::notice title=略過要 python 的部分::{error}\n").as_bytes(),
            );
            false
        }
    }
}

pub fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, content) in entries {
        let options = zip::write::SimpleFileOptions::default();
        if name.ends_with('/') {
            writer
                .add_directory(name.trim_end_matches('/'), options)
                .unwrap();
        } else {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
    }
    writer.finish().unwrap();
}

/// 名稱原封不動寫進 TAR（套件平常會擋 `..` 之類）。
pub fn tar_with(path: &Path, entries: &[(&str, tar::EntryType, &str, &[u8])]) {
    let mut builder = tar::Builder::new(File::create(path).unwrap());
    for (name, kind, link, content) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(*kind);
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_cksum();
        builder.append(&header, *content).unwrap();
    }
    builder.finish().unwrap();
}

pub fn iso(source: &Path, out: &Path, systems: u32, revision: u32) {
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(fixture("mkiso.ps1"))
        .arg(source)
        .arg(out)
        .args(["-Fs", &systems.to_string(), "-Rev", &revision.to_string()])
        .output()
        .unwrap();
    assert!(
        status.status.success() && out.is_file(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}
