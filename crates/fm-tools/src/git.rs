//! 資料夾的 Git 狀態。只讀；不執行 `git.exe`，也不執行儲存庫裡設定的任何程式或 hook。
//!
//! - 儲存庫設定裡的 `filter.*`（clean／smudge／process）先整段拿掉才比對。
//! - 不讀 Git 安裝處的設定要靠 `git.exe` 才找得到，這裡直接給路徑。
//! - 子模組不進去看。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fm_core::tools::{GitMark, GitStatus, ToolError};
use gix::bstr::ByteSlice;
use gix::open::permissions;
use gix::sec::Permission;
use gix::status::{Submodule, UntrackedFiles, index_worktree};

fn fail(e: impl std::fmt::Display) -> ToolError {
    ToolError::Failed(fm_core::t!(tools::git_failed(&e)))
}

/// Git for Windows 的系統設定（`core.autocrlf` 通常在這裡）。
fn system_config() -> PathBuf {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(r"Git\etc\gitconfig")
}

fn open(work_dir: &Path, includes: bool) -> Result<gix::Repository, ToolError> {
    let permissions = gix::open::Permissions {
        config: permissions::Config {
            git_binary: false,
            system: true,
            git: true,
            user: true,
            env: false,
            includes,
        },
        attributes: permissions::Attributes {
            git_binary: false,
            system: false,
            git: true,
        },
        env: permissions::Environment {
            home: Permission::Allow,
            xdg_config_home: Permission::Allow,
            ..permissions::Environment::isolated()
        },
    };
    // 給了路徑就不會去問 `git.exe` 系統設定在哪；檔案不存在就當沒有。
    let options = gix::open::Options::isolated()
        .permissions(permissions)
        .system_config_path(system_config());
    let mut repo = gix::open_opts(work_dir, options).map_err(fail)?;
    strip_filters(&mut repo)?;
    Ok(repo)
}

fn strip_filters(repo: &mut gix::Repository) -> Result<(), ToolError> {
    let mut config = repo.config_snapshot_mut();
    let ids: Vec<_> = config
        .sections_and_ids_by_name("filter")
        .map(|found| found.map(|(_, id)| id).collect())
        .unwrap_or_default();
    for id in ids {
        config.remove_section_by_id(id);
    }
    config.commit().map_err(fail)?;
    Ok(())
}

/// `folder` 不在工作目錄裡（或在 `.git` 裡面）回 `None`。
pub fn status(folder: &Path, cancel: Arc<AtomicBool>) -> Result<Option<GitStatus>, ToolError> {
    read(folder, cancel, None)
}

/// 給 AI 的：`.git`、共用目錄（`commondir`）、工作目錄任何一個 `inside` 說不行，
/// 就當作不是儲存庫；設定檔的 `include` 不讀。
pub fn status_within(
    folder: &Path,
    cancel: Arc<AtomicBool>,
    inside: &dyn Fn(&Path) -> bool,
) -> Result<Option<GitStatus>, ToolError> {
    read(folder, cancel, Some(inside))
}

fn read(
    folder: &Path,
    cancel: Arc<AtomicBool>,
    inside: Option<&dyn Fn(&Path) -> bool>,
) -> Result<Option<GitStatus>, ToolError> {
    let allowed = |path: &Path| inside.is_none_or(|inside| inside(path));
    let Ok((found, _)) = gix::discover::upwards(folder) else {
        return Ok(None);
    };
    let (git_dir, Some(work_dir)) = found.into_repository_and_work_tree_directories() else {
        return Ok(None);
    };
    // 開之前先擋：範圍外的設定檔連讀都不讀。
    if !allowed(&git_dir) || !allowed(&work_dir) {
        return Ok(None);
    }
    let Ok(relative) = folder.strip_prefix(&work_dir) else {
        return Ok(None);
    };
    let parts: Vec<String> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.iter().any(|p| p.eq_ignore_ascii_case(".git")) {
        return Ok(None);
    }
    let prefix: String = parts.iter().map(|p| format!("{p}/")).collect();
    let repo = open(&work_dir, inside.is_none())?;
    // 開起來才知道的：`commondir` 與 `core.worktree`。
    let real = [
        Some(repo.git_dir()),
        Some(repo.common_dir()),
        repo.workdir(),
    ];
    if !real.into_iter().flatten().all(allowed) {
        return Ok(None);
    }
    let mut out = GitStatus {
        root: work_dir,
        ..Default::default()
    };
    match repo.head_name().map_err(fail)? {
        Some(name) => out.branch = name.shorten().to_str_lossy().into_owned(),
        None => {
            out.detached = true;
            out.branch = repo
                .head_id()
                .map(|id| id.to_hex_with_len(7).to_string())
                .unwrap_or_default();
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(ToolError::Cancelled);
    }

    let items = repo
        .status(gix::progress::Discard)
        .map_err(fail)?
        .untracked_files(UntrackedFiles::Collapsed)
        .index_worktree_submodules(Submodule::Given {
            ignore: gix::submodule::config::Ignore::All,
            check_dirty: false,
        })
        .should_interrupt_owned(cancel.clone())
        .into_iter(Vec::new())
        .map_err(fail)?;
    // 同一個檔案在「暫存區」和「工作目錄」兩邊都可能出現，只算一次。
    let mut files: BTreeMap<String, GitMark> = BTreeMap::new();
    let mut deleted = std::collections::BTreeSet::new();
    for item in items {
        if cancel.load(Ordering::Relaxed) {
            return Err(ToolError::Cancelled);
        }
        let item = item.map_err(fail)?;
        let mut note = |path: &[u8], mark: GitMark| {
            let path = path.to_str_lossy().into_owned();
            let slot = files.entry(path).or_insert(mark);
            if mark == GitMark::Added {
                *slot = mark;
            }
        };
        match item {
            gix::status::Item::TreeIndex(change) => {
                use gix::diff::index::ChangeRef;
                match change {
                    ChangeRef::Addition { location, .. } => note(&location, GitMark::Added),
                    ChangeRef::Modification { location, .. } => note(&location, GitMark::Changed),
                    ChangeRef::Rewrite { location, .. } => note(&location, GitMark::Added),
                    ChangeRef::Deletion { location, .. } => {
                        deleted.insert(location.to_str_lossy().into_owned());
                    }
                }
            }
            gix::status::Item::IndexWorktree(item) => {
                use index_worktree::iter::Summary;
                let path = item.rela_path().to_owned();
                match item.summary() {
                    Some(Summary::Removed) => {
                        deleted.insert(path.to_str_lossy().into_owned());
                    }
                    Some(Summary::Added) => {
                        // 走資料夾看到的：未追蹤。整個沒追蹤的資料夾只回一項。
                        let mut path: Vec<u8> = path.into();
                        if matches!(&item, index_worktree::Item::DirectoryContents { entry, .. }
                            if entry.disk_kind == Some(gix::dir::entry::Kind::Directory))
                        {
                            path.push(b'/');
                        }
                        note(&path, GitMark::Untracked);
                    }
                    Some(Summary::IntentToAdd) => note(&path, GitMark::Added),
                    Some(_) => note(&path, GitMark::Changed),
                    None => {}
                }
            }
        }
    }

    out.deleted = deleted.len() as u32;
    for (path, mark) in &files {
        match mark {
            GitMark::Changed => out.changed += 1,
            GitMark::Added => out.added += 1,
            GitMark::Untracked => out.untracked += 1,
            GitMark::Inside => {}
        }
        if *mark == GitMark::Untracked && path.ends_with('/') && prefix.starts_with(path.as_str()) {
            out.untracked_folder = true;
        }
    }
    for (path, mark) in files.iter().map(|(p, m)| (p.as_str(), *m)).chain(
        // 裡面刪掉檔案的資料夾也算有改動。
        deleted.iter().map(|p| (p.as_str(), GitMark::Changed)),
    ) {
        let Some(rest) = strip_prefix_ignoring_case(path, &prefix) else {
            continue;
        };
        let (name, deeper) = match rest.split_once('/') {
            Some((name, tail)) => (name, !tail.is_empty()),
            None => (rest, false),
        };
        if name.is_empty() {
            continue;
        }
        let mark = if deeper { GitMark::Inside } else { mark };
        out.marks.entry(name.to_owned()).or_insert(mark);
    }
    Ok(Some(out))
}

/// Windows 路徑不分大小寫。
fn strip_prefix_ignoring_case<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let head = path.get(..prefix.len())?;
    (head.to_lowercase() == prefix.to_lowercase()).then(|| &path[prefix.len()..])
}
