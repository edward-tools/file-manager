//! `git_status` 不可以讀到允許範圍外：`.git` 檔、連結、`commondir`、`core.worktree`、`include`。
//! 儲存庫是自己寫幾個檔拼出來的（還沒有任何提交），不需要 `git.exe`。

mod common;

use common::*;
use fm_core::remote::{Answer, Ask, GitInfo};

/// 在 `dir` 放一個最小的 git 目錄。
fn store(f: &Fixture, dir: &str, branch: &str, config: &str) {
    f.file(
        &format!("{dir}/HEAD"),
        &format!("ref: refs/heads/{branch}\n"),
    );
    f.file(
        &format!("{dir}/config"),
        &format!("[core]\n\trepositoryformatversion = 0\n\tbare = false\n{config}"),
    );
    f.folder(&format!("{dir}/objects"));
    f.folder(&format!("{dir}/refs/heads"));
}

/// 設定檔與 `.git` 檔裡的路徑用斜線。
fn slashed(f: &Fixture, relative: &str) -> String {
    f.text(relative).replace('\\', "/")
}

fn git(f: &Fixture, folder: &str) -> GitInfo {
    match f.ask(Ask::GitStatus {
        folder: f.text(folder),
        offset: 0,
    }) {
        Answer::Git(info) => info,
        other => panic!("{other:?}"),
    }
}

fn refused(f: &Fixture, folder: &str) {
    let expected = GitInfo {
        folder: f.text(folder),
        ..GitInfo::default()
    };
    assert_eq!(git(f, folder), expected, "{folder}");
}

#[test]
fn a_repository_that_leads_outside_is_no_repository() {
    let f = Fixture::new("git-outside");
    f.file("outside/secret.txt", "secret");

    // `.git` 是檔案，指到範圍外。
    store(&f, "outside/store-file", "secret-file", "");
    f.file("A/by-file/new.txt", "x");
    f.file(
        "A/by-file/.git",
        &format!("gitdir: {}\n", slashed(&f, "outside/store-file")),
    );
    // `.git` 是指到範圍外的接合點。
    store(&f, "outside/store-link", "secret-link", "");
    f.file("A/by-link/new.txt", "x");
    f.junction("A/by-link/.git", "outside/store-link");
    // `.git` 在裡面，`commondir` 指到外面。
    store(&f, "outside/store-common", "secret-common", "");
    f.file("A/by-common/.git/HEAD", "ref: refs/heads/main\n");
    f.file(
        "A/by-common/.git/commondir",
        &format!("{}\n", slashed(&f, "outside/store-common")),
    );
    // `core.worktree` 指到外面：會列出外面的檔名。
    store(
        &f,
        "A/by-worktree/.git",
        "main",
        &format!("\tworktree = {}\n", slashed(&f, "outside")),
    );

    f.allow(&["A"]);
    for folder in ["A/by-file", "A/by-link", "A/by-common", "A/by-worktree"] {
        refused(&f, folder);
    }
}

#[test]
fn included_settings_are_not_read() {
    let f = Fixture::new("git-include");
    f.file("outside/ignore", "*.txt\n");
    f.file(
        "outside/extra",
        &format!(
            "[core]\n\texcludesFile = {}\n",
            slashed(&f, "outside/ignore")
        ),
    );
    store(
        &f,
        "A/repo/.git",
        "main",
        &format!("[include]\n\tpath = {}\n", slashed(&f, "outside/extra")),
    );
    f.file("A/repo/new.txt", "x");
    f.allow(&["A"]);
    assert_eq!(git(&f, "A/repo").untracked, 1);
}

#[test]
fn a_linked_worktree_inside_the_allowed_folder_still_works() {
    let f = Fixture::new("git-worktree");
    store(&f, "A/main/.git", "main", "");
    f.file("A/main/.git/worktrees/side/HEAD", "ref: refs/heads/side\n");
    f.file("A/main/.git/worktrees/side/commondir", "../..\n");
    f.file(
        "A/main/.git/worktrees/side/gitdir",
        &format!("{}\n", slashed(&f, "A/side/.git")),
    );
    f.file(
        "A/side/.git",
        &format!("gitdir: {}\n", slashed(&f, "A/main/.git/worktrees/side")),
    );
    f.file("A/side/new.txt", "x");
    f.allow(&["A"]);
    let side = git(&f, "A/side");
    assert_eq!((side.branch.as_str(), side.untracked), ("side", 1));
    let main = git(&f, "A/main");
    assert_eq!(main.branch, "main");
}
