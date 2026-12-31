//! 「這個資料夾和子資料夾」的搜尋：一層一層往下看，邊找邊送。
//!
//! 只列目錄（名稱、屬性、大小、時間），不開檔案、不讀雲端檔案的內容。
//! 連結（junction、symlink）本身照列，但不跟進去，免得繞圈。
//! 在自己的執行緒做：離線的網路位置卡在系統呼叫裡也只卡住它自己。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender;
use fm_core::api::{Entry, ErrorKind, FmError, Receiver};
use fm_core::search::{UNDER_LIMIT, UnderEvent, UnderQuery};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::content;
use crate::error;
use crate::list::{Found, entry};
use crate::meta::TypeNames;
use crate::path::{self, wide};

/// 多久回報一次看到第幾個資料夾。
const PROGRESS: Duration = Duration::from_millis(200);
/// 一批最多幾個。
const BATCH: usize = 500;

/// `worker`：讀 Office 檔的執行檔（`None` 是自己）。
pub(crate) fn start(
    types: std::sync::Arc<TypeNames>,
    query: UnderQuery,
    worker: Option<PathBuf>,
) -> Receiver<UnderEvent> {
    let (events, receiver) = async_channel::unbounded();
    let sender = events.clone();
    let spawned = thread::Builder::new()
        .name("fm-under".into())
        .spawn(move || match query.content {
            true => content::search(&types, &query, &sender, UNDER_LIMIT, worker),
            false => walk(&types, &query, &sender, UNDER_LIMIT),
        });
    if let Err(failure) = spawned {
        let _ = events.try_send(UnderEvent::Failed(error::from_io(&failure)));
    }
    receiver
}

struct Find(HANDLE);

impl Drop for Find {
    fn drop(&mut self) {
        // SAFETY: 來自成功的 FindFirstFileExW，只關這一次。
        let _ = unsafe { FindClose(self.0) };
    }
}

/// 列一個資料夾；`each` 回 false 就停。
pub(crate) fn read(
    folder: &Path,
    types: &TypeNames,
    mut each: impl FnMut(Entry) -> bool,
) -> Result<(), FmError> {
    let absolute = path::absolute(folder)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?;
    let base = absolute.plain();
    let pattern = wide(absolute.verbatim().join("*"));
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: pattern 以 0 結尾；data 是 FindExInfoBasic 要求的 WIN32_FIND_DATAW。
    let found = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let handle = match found {
        Ok(handle) => Find(handle),
        // 空的磁碟根目錄沒有 "." 與 ".."。
        Err(failure) if failure.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(()),
        Err(failure) => return Err(error::from_windows(&failure)),
    };
    loop {
        if let Some(entry) = entry(Found::from(&data), &base, types)
            && !each(entry)
        {
            return Ok(());
        }
        // SAFETY: handle 有效；data 可寫。
        match unsafe { FindNextFileW(handle.0, &mut data) } {
            Ok(()) => {}
            Err(failure) if failure.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(()),
            Err(failure) => return Err(error::from_windows(&failure)),
        }
    }
}

fn walk(types: &TypeNames, query: &UnderQuery, events: &Sender<UnderEvent>, limit: usize) {
    let matches = query.matcher();
    let mut queue = VecDeque::from([query.folder.clone()]);
    let (mut folders, mut skipped, mut found) = (0u64, 0u64, 0usize);
    let mut batch: Vec<Entry> = Vec::new();
    let mut said = Instant::now();
    let mut truncated = false;
    while let Some(folder) = queue.pop_front() {
        // 沒人要了就停手。
        if events.is_closed() {
            return;
        }
        let mut deeper: Vec<PathBuf> = Vec::new();
        let result = read(&folder, types, |entry| {
            let hidden = entry.flags.hidden || entry.flags.system;
            if entry.kind == fm_core::api::EntryKind::Folder
                && !entry.flags.link
                && (query.show_hidden || !hidden)
            {
                deeper.push(entry.location.clone());
            }
            if matches(&entry) {
                if found == limit {
                    truncated = true;
                    return false;
                }
                found += 1;
                batch.push(entry);
                if batch.len() >= BATCH {
                    let full = std::mem::take(&mut batch);
                    let _ = events.try_send(UnderEvent::Found(full));
                }
            }
            !events.is_closed()
        });
        match result {
            Ok(()) => folders += 1,
            Err(failure) if folders == 0 && folder == query.folder => {
                let _ = events.try_send(UnderEvent::Failed(failure));
                return;
            }
            Err(_) => skipped += 1,
        }
        if !batch.is_empty() {
            let _ = events.try_send(UnderEvent::Found(std::mem::take(&mut batch)));
        }
        if said.elapsed() >= PROGRESS {
            said = Instant::now();
            let _ = events.try_send(UnderEvent::Progress(folders));
        }
        if truncated {
            break;
        }
        queue.extend(deeper);
    }
    let _ = events.try_send(UnderEvent::Done {
        folders,
        skipped,
        truncated,
    });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata/under")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        std::path::absolute(folder).unwrap()
    }

    struct Ran {
        names: Vec<String>,
        folders: u64,
        skipped: u64,
        truncated: bool,
    }

    fn run(query: &UnderQuery, limit: usize) -> Ran {
        let (events, receiver) = async_channel::unbounded();
        walk(&TypeNames::default(), query, &events, limit);
        let mut ran = Ran {
            names: Vec::new(),
            folders: 0,
            skipped: 0,
            truncated: false,
        };
        while let Ok(event) = receiver.try_recv() {
            match event {
                UnderEvent::Found(batch) => ran
                    .names
                    .extend(batch.iter().map(|e| e.name.to_string_lossy().into_owned())),
                UnderEvent::Progress(_) => {}
                UnderEvent::Done {
                    folders,
                    skipped,
                    truncated,
                } => {
                    ran.folders = folders;
                    ran.skipped = skipped;
                    ran.truncated = truncated;
                }
                UnderEvent::Failed(failure) => panic!("{failure:?}"),
                UnderEvent::Hits(_) | UnderEvent::Skipped(_) => panic!("找名稱不送內容結果"),
            }
        }
        ran
    }

    fn query(folder: &Path, text: &str) -> UnderQuery {
        UnderQuery {
            folder: folder.to_path_buf(),
            text: text.into(),
            ..UnderQuery::default()
        }
    }

    #[test]
    fn finds_in_deep_folders_and_does_not_follow_junctions() {
        let root = scratch("deep");
        let tree = root.join("tree");
        fs::create_dir_all(tree.join(r"a\b\c")).unwrap();
        fs::write(tree.join(r"a\b\c\needle.txt"), "x").unwrap();
        fs::write(tree.join(r"a\needle-2.txt"), "x").unwrap();
        fs::write(tree.join("other.txt"), "x").unwrap();
        // 指回上層的接合點：跟進去會繞圈。外面的資料夾用接合點指進來也不看。
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("needle-outside.txt"), "x").unwrap();
        for (link, target) in [("loop", &tree), ("needle-link", &outside)] {
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(tree.join("a").join(link))
                .arg(target)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        let ran = run(&query(&tree, "needle"), 1000);
        let mut names = ran.names;
        names.sort();
        // 接合點本身叫 needle-link，列得到；它裡面的 needle-outside.txt 不會。
        assert_eq!(names, ["needle-2.txt", "needle-link", "needle.txt"]);
        // tree、a、b、c。
        assert_eq!((ran.folders, ran.skipped, ran.truncated), (4, 0, false));
        // 到上限就停。
        let ran = run(&query(&tree, "needle"), 2);
        assert_eq!((ran.names.len(), ran.truncated), (2, true));
    }

    #[test]
    fn hidden_folders_are_entered_only_when_shown() {
        let root = scratch("hidden");
        let secret = root.join("secret");
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("needle.txt"), "x").unwrap();
        let hid = std::process::Command::new("attrib")
            .arg("+h")
            .arg(&secret)
            .status()
            .unwrap();
        assert!(hid.success());
        assert!(run(&query(&root, "needle"), 10).names.is_empty());
        let mut shown = query(&root, "needle");
        shown.show_hidden = true;
        assert_eq!(run(&shown, 10).names, ["needle.txt"]);
    }

    #[test]
    fn a_missing_start_folder_fails_and_dropping_the_receiver_stops() {
        let root = scratch("missing");
        let (events, receiver) = async_channel::unbounded();
        walk(
            &TypeNames::default(),
            &query(&root.join("nope"), "x"),
            &events,
            10,
        );
        assert!(matches!(receiver.try_recv(), Ok(UnderEvent::Failed(_))));
        drop(receiver);
        walk(&TypeNames::default(), &query(&root, "x"), &events, 10);
    }

    /// 量 1 萬個檔案（多層資料夾）的第一筆與全部找完時間：
    /// `cargo test --release -p fm-win --lib -- --ignored ten_thousand --nocapture`
    #[test]
    #[ignore = "量時間用"]
    fn ten_thousand_files() {
        let root = scratch("measure");
        for a in 0..10 {
            for b in 0..10 {
                let folder = root.join(format!(r"第{a}層\子{b}"));
                fs::create_dir_all(&folder).unwrap();
                for n in 0..100 {
                    fs::write(folder.join(format!("報告-{a}-{b}-{n}.txt")), "x").unwrap();
                }
            }
        }
        for round in 1..=3 {
            for (what, text) in [
                ("全部符合", "報告"),
                ("少數符合", "-9-9-99"),
                ("沒有符合", "zzz"),
            ] {
                let (events, receiver) = async_channel::unbounded();
                let started = std::time::Instant::now();
                let query = query(&root, text);
                let walker = std::thread::spawn(move || {
                    walk(&TypeNames::default(), &query, &events, UNDER_LIMIT);
                });
                let (mut first, mut count) = (None, 0);
                loop {
                    match receiver.recv_blocking().unwrap() {
                        UnderEvent::Found(batch) => {
                            first.get_or_insert(started.elapsed());
                            count += batch.len();
                        }
                        UnderEvent::Done { folders, .. } => {
                            println!(
                                "第 {round} 次 {what}：{count} 個、{folders} 個資料夾，第一筆 {:?} 毫秒，全部 {} 毫秒",
                                first.map(|d| d.as_secs_f64() * 1000.0),
                                started.elapsed().as_secs_f64() * 1000.0
                            );
                            break;
                        }
                        _ => {}
                    }
                }
                walker.join().unwrap();
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
