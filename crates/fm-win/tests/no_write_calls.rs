//! 會改檔案的呼叫只准在 `src/ops/`（另外兩個例外是設定檔與操作紀錄）；
//! 永久刪除與覆蓋用的呼叫整個程式都不准出現。

use std::fs;
use std::path::{Path, PathBuf};

/// `src/ops/` 以外的 Windows 層不可以有。
const OUTSIDE_OPS: &[&str] = &[
    "MoveFile",
    "CopyFile",
    "IFileOperation",
    "SetFileInformationByHandle",
    "fs::remove",
    "fs::rename",
    "fs::write",
    "File::create",
    "GENERIC_WRITE",
    "fs::copy",
    "fs::create_dir",
    "CreateDirectory",
    "WriteFile",
    ".write(true)",
    ".append(true)",
];

/// 整個程式（含 `src/ops/`）都不准出現。
const NOWHERE: &[&str] = &[
    "DeleteFile",
    "RemoveDirectory",
    "fs::remove_dir_all",
    "SHEmptyRecycleBin",
    "SHFileOperation",
    "MOVEFILE_REPLACE_EXISTING",
    "FileDispositionInfo",
    "DELETE_ON_CLOSE",
    "ReplaceIfExists = true",
    "MoveFile",
    "CopyFile",
];

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else {
            found.push(path);
        }
    }
}

fn hits(files: &[PathBuf], words: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for path in files {
        let text = fs::read_to_string(path).unwrap();
        // 各檔案結尾的測試模組不是程式的一部分（它們清自己的暫存資料夾）。
        let program = text
            .split("\n#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or_default()
            .split("\r\n#[cfg(test)]\r\nmod tests")
            .next()
            .unwrap_or_default();
        for (number, line) in program.lines().enumerate() {
            for word in words.iter().filter(|w| line.contains(**w)) {
                found.push(format!("{}:{} {word}", path.display(), number + 1));
            }
        }
    }
    found
}

fn files(relative: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(relative),
        &mut found,
    );
    found
}

/// 整機清單的快照檔：另一個准許寫檔的地方。
fn is_snapshot(path: &Path) -> bool {
    path.ends_with("index/snapshot.rs")
}

#[test]
fn only_the_ops_folder_can_change_files() {
    let outside: Vec<PathBuf> = files("src")
        .into_iter()
        .chain(files("examples"))
        .filter(|p| !p.components().any(|c| c.as_os_str() == "ops"))
        .filter(|p| !is_snapshot(p))
        .filter(|p| !is_preview_cleanup(p))
        .collect();
    assert!(outside.len() > 10, "沒掃到原始碼");
    let mut found = hits(&outside, OUTSIDE_OPS);
    // 退讀卡機裡的一張卡要鎖住磁碟區，非得用寫入權限開它不可（開的是 `\\.\E:`，不是任何檔案）。
    found.retain(|hit| !(hit.contains("eject_card.rs:") && hit.ends_with(" GENERIC_WRITE")));
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn nothing_can_delete_for_good_or_overwrite() {
    let mut all = files("src");
    all.extend(files("../fm-core/src"));
    all.extend(files("../fm-app/src"));
    all.extend(files("../fm-ai/src"));
    assert!(all.len() > 40, "沒掃到原始碼");
    let found: Vec<_> = hits(&all, NOWHERE)
        .into_iter()
        .filter(|hit| {
            // 1.2 暫存清理只對操作紀錄上已核對檔案代號的控制代碼設定刪除。
            !(hit.contains("ops\\journal.rs:")
                && (hit.ends_with(" FileDispositionInfo") || hit.ends_with(" DeleteFile")))
        })
        // 1.3：預覽清 WebView2 自己的暫存資料夾（下面另外限定那個檔案只能有什麼）。
        .filter(|hit| {
            !(hit.contains("preview_cleanup.rs:") && hit.ends_with(" fs::remove_dir_all"))
        })
        // 1.4.3：一般檔案的複製用 `CopyFile2`（下面另外確認一定帶「已存在就失敗」）。
        .filter(|hit| !(hit.contains("ops\\quick.rs:") && hit.ends_with(" CopyFile")))
        .collect();
    let quick = fs::read_to_string("src/ops/quick.rs").unwrap();
    assert_eq!(quick.matches("CopyFile2(").count(), 1);
    assert!(quick.contains("dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS,"));
    // 放行的只有設定結構的那個欄位，不是 `DeleteFileW`。
    let journal = fs::read_to_string("src/ops/journal.rs").unwrap();
    assert_eq!(journal.matches("DeleteFile").count(), 1);
    assert!(journal.contains("DeleteFile: true"));
    assert!(found.is_empty(), "{found:#?}");
}

/// 預覽的暫存清理：只准刪 `webview2` 底下的，別的改檔呼叫都不准。
fn is_preview_cleanup(path: &Path) -> bool {
    path.ends_with("preview_cleanup.rs")
}

#[test]
fn the_preview_cleanup_only_removes_its_own_folder() {
    let text = fs::read_to_string("src/preview_cleanup.rs").unwrap();
    assert_eq!(text.matches("fs::").count(), 2);
    assert_eq!(text.matches(r#"data_dir.join("webview2")"#).count(), 2);
    let found = hits(&[PathBuf::from("src/preview_cleanup.rs")], OUTSIDE_OPS);
    assert!(
        found.iter().all(|h| h.ends_with(" fs::remove")),
        "{found:#?}"
    );
}

/// `fm-ai` 不改任何檔案；例外只有開管道與寫管道那兩處。
#[test]
fn the_ai_tool_cannot_change_files() {
    let pipe_only = |hit: &String| {
        (hit.contains("wire.rs") && hit.ends_with("WriteFile"))
            || (hit.contains("client.rs") && hit.ends_with("GENERIC_WRITE"))
    };
    let found = hits(&files("../fm-ai/src"), OUTSIDE_OPS);
    assert!(found.iter().all(pipe_only), "{found:#?}");
}

/// 標準庫的改名會蓋掉同名檔：Windows 層一律不用。
#[test]
fn the_windows_layer_never_uses_a_replacing_rename() {
    let program: Vec<PathBuf> = files("src")
        .into_iter()
        .filter(|p| !is_snapshot(p))
        .collect();
    let found = hits(&program, &["fs::rename"]);
    assert!(found.is_empty(), "{found:#?}");
}

/// 可以刪檔的只有兩處：操作紀錄自己過期的檔案、「編輯」自己下載的副本與紀錄。
#[test]
fn only_the_journal_and_the_edit_copies_remove_a_file() {
    let found = hits(&files("src"), &["remove_file"]);
    let (edit, others): (Vec<_>, Vec<_>) =
        found.into_iter().partition(|h| h.contains("ops\\edit.rs:"));
    assert_eq!(others.len(), 1, "{others:#?}");
    assert!(others[0].contains("journal.rs"), "{others:#?}");
    // 副本資料夾裡的三處：紀錄、`forget` 的副本、`drop_copy` 的副本。
    assert_eq!(edit.len(), 3, "{edit:#?}");
    let text = fs::read_to_string("src/ops/edit.rs").unwrap();
    // 刪副本前一定先確認是自己資料夾裡的。
    assert!(text.contains("if let Some(one) = self.own(file) {"));
    assert!(text.contains("if self.own(file).is_some() {"));
    assert!(!text.contains("remove_dir_all("));
}
