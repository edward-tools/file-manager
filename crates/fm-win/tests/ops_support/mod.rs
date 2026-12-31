//! 檔案操作測試共用。
//!
//! 只動自己建的東西：D: 在 worktree 的 `target/testdata/`，C: 在系統暫存資料夾底下自己建的子資料夾。
//! 丟進資源回收筒的，結束時只清「原路徑在自己這兩個資料夾裡」的那幾個；不清空、不碰別的項目。
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use fm_core::api::{Backend, ListEvent, Location};
use fm_core::ops::{Choice, FileOps, ItemResult, Job, OpEvent, Outcome, Plan, Request, Target};
use fm_win::{WindowsBackend, WindowsFileOps};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;

static NEXT: AtomicU32 = AtomicU32::new(0);

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

pub fn verbatim(path: &Path) -> PathBuf {
    // `\\?\` 路徑不認 `/`。
    let text = path.display().to_string().replace('/', r"\");
    match text.strip_prefix(r"\\") {
        Some(share) => PathBuf::from(format!(r"\\?\UNC\{share}")),
        None => PathBuf::from(format!(r"\\?\{text}")),
    }
}

/// 一個測試的沙盒。`dir` 在 D:，`other` 在 C:（跨磁碟）。
pub struct Sandbox {
    pub dir: PathBuf,
    pub other: PathBuf,
    pub ops: WindowsFileOps,
}

impl Sandbox {
    pub fn new(name: &str) -> Self {
        let unique = format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = workspace()
            .join("target")
            .join("testdata")
            .join(format!("ops-{unique}"));
        let other = std::env::temp_dir().join(format!("fm-ops-test-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&other).unwrap();
        let ops = WindowsFileOps::new(dir.join(".config"));
        Self { dir, other, ops }
    }

    pub fn file(&self, relative: &str, content: &str) -> PathBuf {
        write(&self.dir.join(relative.replace('/', "\\")), content)
    }

    pub fn folder(&self, relative: &str) -> PathBuf {
        let path = self.dir.join(relative.replace('/', "\\"));
        fs::create_dir_all(verbatim(&path)).unwrap();
        path
    }

    pub fn prepare(&self, request: Request) -> Plan {
        self.ops
            .prepare(request)
            .recv_blocking()
            .expect("沒有回覆")
            .expect("prepare 失敗")
    }

    pub fn run(&self, request: Request, choices: Vec<Choice>) -> Outcome {
        let plan = self.prepare(request);
        finish(self.ops.start(plan, choices))
    }

    pub fn copy(&self, items: &[&Path], into: &Path) -> Outcome {
        self.run(
            Request::Copy {
                items: targets(items),
                into: into.to_path_buf(),
            },
            Vec::new(),
        )
    }

    pub fn move_to(&self, items: &[&Path], into: &Path) -> Outcome {
        self.run(
            Request::Move {
                items: targets(items),
                into: into.to_path_buf(),
            },
            Vec::new(),
        )
    }

    pub fn recycle(&self, items: &[&Path]) -> Outcome {
        self.run(
            Request::Recycle {
                items: targets(items),
            },
            Vec::new(),
        )
    }

    /// 復原上一個結果。
    pub fn undo(&self, outcome: &Outcome) -> (Plan, Outcome) {
        let token = outcome.undo.clone().expect("沒有可以復原的");
        let plan = self.prepare(Request::Undo(token));
        let copy = Plan {
            id: plan.id,
            request: plan.request.clone(),
            ready: plan.ready,
            bytes: plan.bytes,
            conflicts: plan.conflicts.clone(),
            blocked: plan.blocked.clone(),
            warnings: plan.warnings.clone(),
            need: None,
            by_ai: false,
            ai_grant: Vec::new(),
            exact: None,
        };
        (plan, finish(self.ops.start(copy, Vec::new())))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        purge_bin(&[&self.dir, &self.other]);
        // 先放開操作紀錄的檔案，沙盒才刪得掉。
        drop(std::mem::replace(
            &mut self.ops,
            WindowsFileOps::new(PathBuf::new()),
        ));
        for dir in [&self.dir, &self.other] {
            writable(&verbatim(dir));
            // 動作的執行緒可能還在收尾。
            for _ in 0..50 {
                if fs::remove_dir_all(verbatim(dir)).is_ok() || !dir.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}

/// 測試清理前把唯讀拿掉（只走自己的沙盒，不跟著連結）。
fn writable(dir: &Path) {
    let Ok(listing) = fs::read_dir(dir) else {
        return;
    };
    for entry in listing.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_type().is_symlink() {
            // 連結先拿掉本身，之後的遞迴刪除不會經過它。
            let _ = fs::remove_dir(entry.path());
            continue;
        }
        if meta.is_dir() {
            writable(&entry.path());
        } else if meta.permissions().readonly() {
            let mut permissions = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = fs::set_permissions(entry.path(), permissions);
        }
    }
}

/// `$I` 檔裡記的原路徑。
fn original_path(meta: &Path) -> Option<String> {
    let bytes = fs::read(meta).ok()?;
    let length = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
    let units: Vec<u16> = bytes
        .get(28..28 + length * 2)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// 回收筒裡原路徑在 `roots` 底下的項目：（`$I`，`$R`，原路徑）。
pub fn in_bin(roots: &[&Path]) -> Vec<(PathBuf, PathBuf, String)> {
    let mut found = Vec::new();
    for drive in ["C", "D"] {
        let Ok(users) = fs::read_dir(format!(r"{drive}:\$Recycle.Bin")) else {
            continue;
        };
        for user in users.flatten() {
            let Ok(entries) = fs::read_dir(user.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(tail) = name.strip_prefix("$I") else {
                    continue;
                };
                let Some(original) = original_path(&entry.path()) else {
                    continue;
                };
                // `$I` 記的是長檔名；沙盒路徑可能是短檔名寫法（TEMP 是 `RUNNER~1` 之類）。
                let mine = roots.iter().any(|root| {
                    let long = fs::canonicalize(root).map(|p| p.display().to_string());
                    let long = long.as_deref().map(|p| p.trim_start_matches(r"\\?\"));
                    [Ok(root.display().to_string().as_str()), long]
                        .into_iter()
                        .flatten()
                        .any(|root| original.starts_with(&format!("{root}\\")))
                });
                if mine {
                    let data = entry.path().with_file_name(format!("$R{tail}"));
                    found.push((entry.path(), data, original));
                }
            }
        }
    }
    found
}

fn purge_bin(roots: &[&Path]) {
    for (meta, data, _) in in_bin(roots) {
        if data.is_dir() {
            writable(&data);
            let _ = fs::remove_dir_all(&data);
        } else if let Ok(info) = fs::metadata(&data) {
            let mut permissions = info.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = fs::set_permissions(&data, permissions);
            let _ = fs::remove_file(&data);
        }
        let _ = fs::remove_file(&meta);
    }
}

pub fn write(path: &Path, content: &str) -> PathBuf {
    let long = verbatim(path);
    fs::create_dir_all(long.parent().unwrap()).unwrap();
    fs::write(long, content).unwrap();
    path.to_path_buf()
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(verbatim(path)).unwrap()
}

pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(verbatim(path)).is_ok()
}

/// 不占空間的大檔。
pub fn sparse(path: &Path, size: u64) {
    let file = File::create(path).unwrap();
    let mut returned = 0;
    // SAFETY: handle 由 file 持有；這個控制碼沒有輸入輸出緩衝區。
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_SPARSE,
            None,
            0,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }
    .unwrap();
    file.set_len(size).unwrap();
}

/// 相對路徑 → 內容（資料夾是 `None`）。不跟著連結。
pub type Snapshot = BTreeMap<PathBuf, Option<Vec<u8>>>;

pub fn snapshot(root: &Path) -> Snapshot {
    let base = verbatim(root);
    let mut found = Snapshot::new();
    let mut pending = vec![base.clone()];
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(&dir).unwrap() {
            let item = item.unwrap();
            let meta = item.metadata().unwrap();
            let relative = item.path().strip_prefix(&base).unwrap().to_path_buf();
            if relative.starts_with(".config") {
                continue;
            }
            let content = if meta.is_dir() && !meta.file_type().is_symlink() {
                pending.push(item.path());
                None
            } else if meta.is_file() {
                Some(fs::read(item.path()).unwrap())
            } else {
                None
            };
            found.insert(relative, content);
        }
    }
    found
}

/// 畫面上那一列：真的用列目錄拿 ID。
pub fn target(path: &Path) -> Target {
    let backend = WindowsBackend::new();
    let events = backend.list(&Location::Folder(path.parent().unwrap().to_path_buf()));
    let mut id = None;
    while let Ok(event) = events.recv_blocking() {
        if let ListEvent::Batch(entries) = event {
            for entry in entries {
                if Some(entry.name.as_os_str()) == path.file_name() {
                    id = entry.id;
                }
            }
        }
    }
    assert!(id.is_some(), "清單裡沒有 {}", path.display());
    Target {
        path: path.to_path_buf(),
        id,
    }
}

pub fn targets(paths: &[&Path]) -> Vec<Target> {
    paths.iter().map(|p| target(p)).collect()
}

pub fn finish(job: Job) -> Outcome {
    loop {
        if let OpEvent::Finished(outcome) = job.events.recv_blocking().expect("沒有結果") {
            return outcome;
        }
    }
}

pub fn all_done(outcome: &Outcome) {
    for item in &outcome.items {
        assert!(
            matches!(item.result, ItemResult::Done { .. }),
            "{}: {:?}",
            item.source.display(),
            item.result
        );
    }
    assert!(!outcome.items.is_empty());
}

pub fn failure(result: &ItemResult) -> &fm_core::api::FmError {
    match result {
        ItemResult::Failed(failure) => failure,
        other => panic!("應該失敗，卻是 {other:?}"),
    }
}
