//! AI 提議改名、搬移、丟回收筒，與要求下載網址。這裡只檢查範圍；動手的是畫面，
//! 而且要使用者在視窗按了確定。

#![allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use fm_core::ai_job::StartupPlace;
use fm_core::remote::{AiWork, Answer, MOST_PROPOSED, Propose, Refusal, RenameItem};
use fm_core::t;

use super::answer::{Request, destination, not_allowed, refuse, writable};
use super::guard::{self, Allowed};
use crate::keep_out::{KeepOut, Place};

/// 網址最長幾個字。
const LONGEST_URL: usize = 4096;

pub(super) fn bad(message: impl Into<String>) -> Answer {
    refuse(Refusal::BadRequest, message)
}

/// 每一項都要在範圍內（它自己與它所在的資料夾），也不能是或裝著 AI 不能寫的位置。
/// 回傳「所在資料夾的真正位置＋名稱」：連結動的是連結本身。
fn items<'a>(
    allowed: &Allowed,
    paths: impl ExactSizeIterator<Item = &'a str>,
) -> Result<Vec<PathBuf>, Answer> {
    if paths.len() == 0 {
        return Err(bad(t!(win_ai::nothing_to_handle)));
    }
    if paths.len() > MOST_PROPOSED {
        return Err(bad(t!(win_ai::too_many_proposed(MOST_PROPOSED))));
    }
    let keep = KeepOut::new();
    let mut found: Vec<PathBuf> = Vec::new();
    for text in paths {
        let path = guard::acceptable(text).ok_or_else(not_allowed)?;
        let (Some(parent), Some(name)) = (path.parent().and_then(Path::to_str), path.file_name())
        else {
            return Err(not_allowed());
        };
        let parent = allowed.folder(parent).ok_or_else(not_allowed)?;
        if allowed.check(text).is_none() {
            return Err(not_allowed());
        }
        let real = parent.join(name);
        // 「啟動」資料夾裡的檔案改名可以問；那個資料夾本身與裝著它的不行。
        if keep.place(&real) == Place::Refused || keep.holds(&real) {
            return Err(refuse(Refusal::NotAllowed, t!(win_ai::keep_out)));
        }
        found.push(real);
    }
    // 同一項提兩次、或一項裝著另一項：做的順序不同結果就不同。
    for (at, one) in found.iter().enumerate() {
        if found[at + 1..]
            .iter()
            .any(|other| guard::looks_within(one, other) || guard::looks_within(other, one))
        {
            return Err(bad(t!(win_ai::overlapping)));
        }
    }
    Ok(found)
}

/// 這些項目都不在「啟動」資料夾裡。
fn outside_startup(found: &[PathBuf]) -> Result<(), Answer> {
    let keep = KeepOut::new();
    match found.iter().any(|path| keep.place(path) != Place::Free) {
        true => Err(refuse(Refusal::NotAllowed, t!(win_ai::keep_out))),
        false => Ok(()),
    }
}

/// 網址最後一段可以直接當檔名的話。
fn url_file(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let rest = rest.split(['?', '#']).next()?;
    let name = rest.split_once('/')?.1.rsplit('/').next()?;
    let plain = !name.is_empty()
        && !name.contains(['%', '\\'])
        && crate::ops::names::check(std::ffi::OsStr::new(name)).is_ok();
    plain.then(|| name.to_owned())
}

/// `folder` 裡已經有 `name` 就編號成「名稱 (1).副檔名」。
fn free_name(folder: &Path, name: String) -> String {
    let at = name.rfind('.').filter(|&at| at > 0).unwrap_or(name.len());
    let (stem, extension) = name.split_at(at);
    std::iter::once(name.clone())
        .chain((1..1000).map(|n| format!("{stem} ({n}){extension}")))
        .find(|candidate| std::fs::symlink_metadata(folder.join(candidate)).is_err())
        .unwrap_or(name)
}

/// 工作牽涉到的資料夾：之後查工作、收回權限時看這些（項目本身可能已經搬走）。
fn folders(found: &[PathBuf]) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = found
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    folders.sort();
    folders.dedup();
    folders
}

impl Request<'_> {
    fn propose(
        &self,
        tool: &'static str,
        title: String,
        paths: Vec<PathBuf>,
        places: Vec<StartupPlace>,
        work: Propose,
    ) -> Answer {
        match self.create_asking(tool, title, paths, places) {
            Ok(job) => self.run(job, AiWork::Propose(work)),
            Err(refused) => refused,
        }
    }

    pub(super) fn propose_rename(&self, allowed: &Allowed, wanted: &[RenameItem]) -> Answer {
        let found = match items(allowed, wanted.iter().map(|i| i.path.as_str())) {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        // 走現有的批次改名：一次只能同一個資料夾。
        if found.windows(2).any(|w| w[0].parent() != w[1].parent()) {
            return bad(t!(win::ops::batch_one_folder));
        }
        let mut renames = Vec::new();
        let mut targets = Vec::new();
        for (path, item) in found.iter().zip(wanted) {
            let name = OsString::from(&item.name);
            let target = path.with_file_name(&name);
            let plain = !item.name.contains(['\\', '/'])
                && target
                    .to_str()
                    .and_then(guard::acceptable)
                    .is_some_and(|p| {
                        p.file_name() == Some(name.as_os_str()) && p.parent() == path.parent()
                    });
            if !plain {
                return bad(t!(win_ai::propose_bad_name(&item.name)));
            }
            let parent = path.parent().unwrap_or(path).to_path_buf();
            targets.push((parent, Some(item.name.clone())));
            renames.push((path.clone(), name));
        }
        let places = match writable(targets) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_propose_rename(renames.len()));
        self.propose(
            "propose_rename",
            title,
            folders(&found),
            places,
            Propose::Rename(renames),
        )
    }

    pub(super) fn propose_move(
        &self,
        allowed: &Allowed,
        paths: &[String],
        into: &str,
        replace: bool,
    ) -> Answer {
        let Some(into) = destination(allowed, into) else {
            return not_allowed();
        };
        let found = match items(allowed, paths.iter().map(String::as_str)) {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        // 從「啟動」資料夾搬走不是「放進去」，照舊不行。
        if let Err(refused) = outside_startup(&found) {
            return refused;
        }
        let targets = found.iter().filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((into.clone(), Some(name)))
        });
        let places = match writable(targets) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        let title = t!(win_ai::title_propose_move(found.len()));
        let mut involved = folders(&found);
        involved.push(into.clone());
        involved.retain(|path| allowed.covers(path));
        let work = Propose::Move {
            paths: found,
            into,
            replace,
        };
        self.propose("propose_move", title, involved, places, work)
    }

    pub(super) fn propose_trash(&self, allowed: &Allowed, paths: &[String]) -> Answer {
        let found = match items(allowed, paths.iter().map(String::as_str)) {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        if let Err(refused) = outside_startup(&found) {
            return refused;
        }
        let title = t!(win_ai::title_propose_trash(found.len()));
        self.propose(
            "propose_trash",
            title,
            folders(&found),
            Vec::new(),
            Propose::Trash(found),
        )
    }

    pub(super) fn download_url(&self, allowed: &Allowed, url: &str, into: &str) -> Answer {
        let url = url.trim();
        let rest = url.split_once("://").filter(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        });
        let host = rest
            .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
            .unwrap_or_default();
        let odd = url.chars().any(|c| c.is_whitespace() || c.is_control());
        // 網址裡帶帳號密碼的不收。
        if host.is_empty() || host.contains(['@', '\\']) || odd || url.len() > LONGEST_URL {
            return bad(t!(win_ai::bad_url));
        }
        let Some(into) = destination(allowed, into) else {
            return not_allowed();
        };
        if into.to_string_lossy().starts_with(r"\\") {
            return bad(t!(win_ai::download_local_only));
        }
        // 放進「啟動」資料夾的話，視窗上列的檔名要跟下載下來的一樣：只用網址裡看得出來的。
        // 現在就撞名的話，列加好編號的那一個；寫入時只用視窗上這個名字。
        let file = url_file(url).map(|name| free_name(&into, name));
        let target = (into.clone(), file.clone());
        let places = match writable([target]) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        if !places.is_empty() && file.is_none() {
            return bad(t!(win_ai::download_needs_name));
        }
        let title = t!(win_ai::title_download_url(host));
        let mut paths = vec![into.clone()];
        paths.retain(|path| allowed.covers(path));
        match self.create_asking("download_url", title, paths, places) {
            Ok(job) => self.run(
                job,
                AiWork::DownloadUrl {
                    url: url.to_owned(),
                    into,
                },
            ),
            Err(refused) => refused,
        }
    }
}
