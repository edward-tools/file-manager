//! 整個程式沒有任何改動使用者檔案的呼叫，也沒有會自己去載入東西的元件。
//! 只有設定檔模組可以寫檔。

use std::fs;
use std::path::{Path, PathBuf};

const FORBIDDEN_WRITES: [&str; 13] = [
    "DeleteFile",
    "MoveFile",
    "CopyFile",
    "IFileOperation",
    "SHFileOperation",
    "fs::remove",
    "fs::rename",
    "fs::write",
    "File::create",
    "GENERIC_WRITE",
    "OpenOptions",
    "fs::create_dir",
    "fs::copy",
];

/// 會依字串去讀檔或連網的東西。畫面只准畫後端給的點陣圖。
const FORBIDDEN_LOADERS: [&str; 6] = [
    "TextView",
    "SharedUri",
    "Resource::",
    "svg().path(",
    "external_path",
    "http",
];

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

fn all_sources() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    sources(&crates.join("fm-app/src"), &mut found);
    sources(&crates.join("fm-core/src"), &mut found);
    assert!(found.len() > 15, "掃到的檔案太少：{}", found.len());
    found
}

#[test]
fn no_call_can_change_user_files() {
    let mut hits = Vec::new();
    for file in all_sources() {
        // AI 動作紀錄只寫、只刪設定資料夾裡的 ai-log.jsonl。
        // 查空間的紀錄只寫、只刪設定資料夾裡的 space 資料夾。
        if file.ends_with("fm-core/src/settings.rs")
            || file.ends_with("fm-core/src/ai_log.rs")
            || file.ends_with("fm-core/src/space_history.rs")
        {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for word in FORBIDDEN_WRITES {
            if text.contains(word) {
                hits.push(format!("{}: {word}", file.display()));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

#[test]
fn nothing_loads_from_a_string() {
    let mut hits = Vec::new();
    for file in all_sources() {
        // 解析器的測試需要拿網址當輸入；假後端的示範文件裡也有。
        // 下載的接口與網址檢查只比對字串，不連網（連網的是另一個程式）。
        if file.ends_with("markdown.rs")
            || file.ends_with("demo.rs")
            || file.ends_with("download.rs")
            || file.ends_with("download_url.rs")
            // 紀錄裡的下載網址只切字串留主機與檔名，不連網。
            || file.ends_with("ai_log.rs")
            // 語言檔只有畫面上的字（下載的提示裡有網址開頭）。
            || file.parent().and_then(Path::parent).is_some_and(|p| p.ends_with("i18n"))
        {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for word in FORBIDDEN_LOADERS {
            if text.contains(word) {
                hits.push(format!("{}: {word}", file.display()));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

#[test]
fn no_http_dependency() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for name in ["fm-app", "fm-core", "fm-win"] {
        let manifest = fs::read_to_string(root.join(name).join("Cargo.toml")).unwrap();
        for word in [
            "reqwest", "hyper", "ureq", "curl", "http", "russh", "suppaftp", "rustls", "fm-net",
        ] {
            assert!(!manifest.contains(word), "{name} 不應該依賴 {word}");
        }
    }
}

/// 間接相依也不行：連線函式庫只在 `fm-net.exe` 裡。
#[test]
fn the_window_program_links_no_connection_library() {
    let tree = std::process::Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--locked", "-p", "fm-app"])
        .args(["-e", "normal", "--prefix", "none"])
        .args(["--target", "x86_64-pc-windows-msvc"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        tree.status.success(),
        "{}",
        String::from_utf8_lossy(&tree.stderr)
    );
    let text = String::from_utf8_lossy(&tree.stdout);
    let names: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert!(names.contains(&"fm-win"), "讀不懂相依清單");
    for banned in [
        "russh",
        "russh-sftp",
        "suppaftp",
        "rustls",
        "tokio-rustls",
        "aws-lc-rs",
        "fm-net",
    ] {
        assert!(!names.contains(&banned), "fm.exe 不應該相依 {banned}");
    }
}
