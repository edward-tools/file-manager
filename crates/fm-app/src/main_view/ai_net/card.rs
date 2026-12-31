//! 不碰畫面狀態的小函式：走哪幾步、限制怎麼判、確認視窗寫什麼。

use super::*;

/// 要求取代、卻只能略過的原因，寫在 `notes`（同一句只寫一次）。
pub(super) fn note_why(out: &mut Transferred, clash: &Clash, moving: bool) {
    let Some(why) = &clash.cannot_replace else {
        return;
    };
    // 只有資料夾撞資料夾才有「改傳裡面的項目」這條路。
    let why = if clash.existing.folder && clash.incoming.folder {
        t!(app_ai::same_folder(moving))
    } else {
        why.clone()
    };
    if !out.notes.contains(&why) {
        out.notes.push(why);
    }
}

/// 父資料夾和裡面的項目一起要刪：裡面的跟著父資料夾就好，不重複列、不重複數。
pub(super) fn without_nested(
    items: Vec<RemoteTarget>,
    notes: &mut Vec<String>,
) -> Vec<RemoteTarget> {
    let folders: Vec<RemotePath> = items
        .iter()
        .filter(|i| i.kind == RemoteKind::Folder)
        .map(|i| i.path.clone())
        .collect();
    let mut kept: Vec<RemoteTarget> = Vec::new();
    for item in items {
        if let Some(parent) = folders
            .iter()
            .find(|f| **f != item.path && item.path.is_under(f))
        {
            notes.push(t!(app_ai::goes_with_folder(&item.path, parent)));
        } else if !kept.iter().any(|k| k.path == item.path) {
            kept.push(item);
        }
    }
    kept
}

/// 資料夾在前面，照名稱排；讀不出名稱的不列。
pub(super) fn page(
    site: SiteRef,
    folder: String,
    mut entries: Vec<RemoteEntry>,
    offset: u64,
) -> RemotePage {
    let all = entries.len();
    entries.retain(|e| e.path.is_some());
    let unreadable = all - entries.len();
    entries.sort_by_cached_key(|e| (e.kind != RemoteKind::Folder, site::sort_key(&e.name)));
    let total = entries.len() as u64;
    let mut chars = 0;
    let mut shown: Vec<RemoteItem> = Vec::new();
    for entry in entries.into_iter().skip(offset as usize).take(PAGE_ITEMS) {
        let Some(path) = entry.path else {
            continue;
        };
        chars += path.as_str().chars().count();
        if chars > PAGE_CHARS && !shown.is_empty() {
            break;
        }
        shown.push(RemoteItem {
            path: path.to_string(),
            kind: entry.kind,
            size: entry.size.filter(|_| entry.kind == RemoteKind::File),
            modified: entry.modified,
        });
    }
    let end = offset + shown.len() as u64;
    RemotePage {
        site,
        folder,
        entries: shown,
        total,
        offset,
        next_offset: (end < total).then_some(end),
        note: (unreadable > 0).then(|| t!(app_ai::unreadable_names(unreadable as u64))),
    }
}

/// 傳輸清單上的字與第一步。
pub(super) fn first_step(want: &AiWork, name: &str) -> Option<(String, Step)> {
    let many = |paths: &[RemotePath]| match paths {
        [one] => t!(app_ai::one_item(one.name().unwrap_or("/"))),
        _ => t!(app_ai::many_items(paths.len())),
    };
    let find = |then: Then, paths: &[RemotePath]| {
        let mut parents = VecDeque::new();
        for parent in paths.iter().filter_map(RemotePath::parent) {
            if !parents.contains(&parent) {
                parents.push_back(parent);
            }
        }
        Step::Find {
            then,
            paths: paths.to_vec(),
            parents,
            entries: Vec::new(),
            items: Vec::new(),
        }
    };
    Some(match want {
        AiWork::RemoteList { folder, offset, .. } => (
            t!(app_ai::title_list(name)),
            Step::List {
                folder: folder.clone(),
                offset: *offset,
                entries: Vec::new(),
            },
        ),
        AiWork::RemoteDownload { paths, into, .. } => (
            t!(app_ai::title_download(
                &many(paths),
                &into.to_string_lossy()
            )),
            find(Then::Download(into.clone()), paths),
        ),
        AiWork::RemoteUpload { sources, into, .. } => {
            let work = Work::Upload {
                items: sources.clone(),
                into: into.clone(),
            };
            (describe(&work), Step::Check(work))
        }
        AiWork::RemoteRename { path, name, .. } => (
            t!(app_ai::title_rename(path.name().unwrap_or("/"), name)),
            find(Then::Rename(name.clone()), std::slice::from_ref(path)),
        ),
        AiWork::RemoteDelete { paths, .. } => (
            t!(app_ai::title_delete(&many(paths))),
            find(Then::Delete, paths),
        ),
        AiWork::RemoteMove { paths, into, .. } => (
            t!(app_ai::title_move(&many(paths), into)),
            find(Then::Move(into.clone()), paths),
        ),
        _ => return None,
    })
}

/// 對一個遠端位置做什麼。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Touch {
    /// 走進這個資料夾（列出、上傳到、搬到）。
    Enter,
    /// 讀這一項。
    Read,
    /// 改名、刪除、搬走這一項：限定的資料夾本身不行。
    Change,
}

/// 這件工作碰到的遠端位置。
pub(super) fn touched(want: &AiWork) -> Vec<(&RemotePath, Touch)> {
    pub(super) fn each(
        paths: &[RemotePath],
        how: Touch,
    ) -> impl Iterator<Item = (&RemotePath, Touch)> {
        paths.iter().map(move |p| (p, how))
    }
    match want {
        AiWork::RemoteList { folder, .. } => folder.iter().map(|f| (f, Touch::Enter)).collect(),
        AiWork::RemoteDownload { paths, .. } => each(paths, Touch::Read).collect(),
        AiWork::RemoteUpload { into, .. } => vec![(into, Touch::Enter)],
        AiWork::RemoteRename { path, .. } => vec![(path, Touch::Change)],
        AiWork::RemoteDelete { paths, .. } => each(paths, Touch::Change).collect(),
        AiWork::RemoteMove { paths, into, .. } => each(paths, Touch::Change)
            .chain([(into, Touch::Enter)])
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn tool_of(want: &AiWork) -> &'static str {
    match want {
        AiWork::RemoteList { .. } => "remote_list",
        AiWork::RemoteDownload { .. } => "remote_download",
        AiWork::RemoteUpload { .. } => "remote_upload",
        AiWork::RemoteRename { .. } => "remote_rename",
        AiWork::RemoteDelete { .. } => "remote_delete",
        AiWork::RemoteMove { .. } => "remote_move",
        _ => "",
    }
}

pub(super) fn site_closed(site: &Site) -> String {
    t!(app_ai::site_closed(&site.name))
}

/// 這個連線現在不准做這件事的話，回要告訴 AI 的話。
pub(super) fn site_refusal(site: &Site, want: &AiWork) -> Option<String> {
    if !site.ai.allowed {
        return Some(site_closed(site));
    }
    let Ok(root) = site.ai.folder() else {
        return Some(t!(app_ai::site_bad_folder(&site.name)));
    };
    let outside = touched(want).into_iter().find(|(path, how)| {
        !site.ai.covers(path) || (*how == Touch::Change && root.as_ref() == Some(*path))
    });
    outside.map(|(path, _)| t!(app_ai::outside_folder(&path, site.ai.root.trim())))
}

/// 限定資料夾以下、動手時會走過的每一層（由淺到深）。
pub(super) fn walked(site: &Site, want: &AiWork) -> VecDeque<RemotePath> {
    let mut need = Vec::new();
    let Ok(Some(root)) = site.ai.folder() else {
        return need.into();
    };
    for (path, how) in touched(want) {
        let mut at = match how {
            Touch::Enter => Some(path.clone()),
            Touch::Read | Touch::Change => path.parent(),
        };
        while let Some(folder) = at.filter(|f| *f != root && f.is_under(&root)) {
            at = folder.parent();
            if !need.contains(&folder) {
                need.push(folder);
            }
        }
    }
    need.sort_by_key(|f| f.as_str().len());
    need.into()
}

/// [`first_step`]，前面加上需要的檢查。
pub(super) fn guarded_step(want: &AiWork, site: &Site) -> Option<(String, Step)> {
    let (title, step) = first_step(want, &site.name)?;
    let need = walked(site, want);
    let step = if need.is_empty() {
        step
    } else {
        Step::Guard {
            need,
            entries: Vec::new(),
            then: Box::new(step),
        }
    };
    Some((title, step))
}

pub(super) fn facts(facts: &Facts) -> String {
    let size = match (facts.folder, facts.size) {
        (true, _) => t!(app_ai::fact_folder).to_owned(),
        (false, Some(size)) => size_text(size),
        (false, None) => t!(app_ai::fact_size_unknown).to_owned(),
    };
    match facts.modified {
        Some(at) => t!(app_ai::fact_line(&size, &local_time_text(site::time(at)))),
        None => size,
    }
}

/// 這一項因為同名而不會做。
pub(super) fn skipping(clashes: &[Clash], source: &str, replace: bool) -> bool {
    clashes
        .iter()
        .any(|c| c.incoming.path == source && (!replace || c.cannot_replace.is_some()))
}

/// 這個上傳來源併進同名資料夾之後，裡面每個檔案都撞到不能取代的：沒有東西可傳。
pub(super) fn merged_with_nothing_new(clashes: &[Clash], inside: &[Inside], source: &str) -> bool {
    let Some(found) = inside.iter().find(|i| i.path == source) else {
        return false;
    };
    let stuck = clashes
        .iter()
        .filter(|c| {
            !c.incoming.folder
                && c.cannot_replace.is_some()
                && c.incoming.path != source
                && Path::new(&c.incoming.path).starts_with(source)
        })
        .count() as u64;
    found.files > 0 && stuck == found.files
}

/// 確認視窗的內容。`direct`：這台伺服器不能改名，取代是直接蓋掉原檔。
pub(super) fn confirm_card(job: u64, site: &Site, seen: &Seen, replace: bool) -> AiConfirm {
    let mut lines = vec![t!(app_ai::card_connection(&site.name, &seen.to.shown()))];
    let refused = |path: &str| seen.refused.iter().any(|r| r.path == path);
    let mut warnings = seen.warnings.clone();
    let (title, button) = match &seen.work {
        Work::Rename { item, name } => {
            lines.push(t!(app_ai::card_from_name(&item.path)));
            if let Some(to) = item.path.parent().and_then(|p| p.join(name)) {
                lines.push(t!(app_ai::card_to_name(&to)));
            }
            (
                t!(app_ai::card_rename).to_owned(),
                t!(app_ai::button_rename),
            )
        }
        Work::Delete { items } => {
            let going: Vec<&RemoteTarget> =
                items.iter().filter(|i| !refused(i.path.as_str())).collect();
            for item in &going {
                let what = match item.kind {
                    RemoteKind::Folder => {
                        match seen.inside.iter().find(|i| i.path == item.path.as_str()) {
                            Some(i) => {
                                t!(app_ai::card_folder_counts(i.files, i.folders))
                            }
                            None => t!(app_ai::card_folder_contents).to_owned(),
                        }
                    }
                    RemoteKind::Link => t!(app_ai::card_link_only).to_owned(),
                    _ => String::new(),
                };
                lines.push(format!("{}{what}", item.path));
            }
            warnings.push(t!(app_ai::card_no_recycle).into());
            (
                t!(app_ai::card_delete(going.len())),
                t!(app_ai::button_delete),
            )
        }
        Work::Move { items, into } => {
            let mut going = 0;
            for item in items.iter().filter(|i| !refused(i.path.as_str())) {
                let skip = skipping(&seen.clashes, item.path.as_str(), replace);
                let note = if skip {
                    t!(app_ai::card_skip_same)
                } else {
                    going += 1;
                    ""
                };
                lines.push(t!(app_ai::card_from(&item.path, note)));
            }
            lines.push(t!(app_ai::card_move_to(into)));
            (t!(app_ai::card_move(going)), t!(app_ai::button_move))
        }
        Work::Upload { items, into } => {
            for item in items {
                lines.push(t!(app_ai::card_upload(&item.to_string_lossy())));
            }
            lines.push(t!(app_ai::card_upload_to(into)));
            if site.direct {
                lines.push(t!(app_ai::card_direct).into());
            }
            if seen.clashes.is_empty() {
                lines.push(t!(app_ai::card_no_clash).into());
            }
            (
                t!(app_ai::card_overwrite).to_owned(),
                t!(app_ai::button_overwrite),
            )
        }
        _ => (t!(app_ai::card_other).to_owned(), t!(app_ai::button_ok)),
    };
    if replace {
        let mut overwrites = false;
        for clash in &seen.clashes {
            match &clash.cannot_replace {
                None => {
                    overwrites = true;
                    lines.push(t!(app_ai::card_will_overwrite(&clash.existing.path)));
                    lines.push(t!(app_ai::card_existing(&facts(&clash.existing))));
                    lines.push(t!(app_ai::card_incoming(&facts(&clash.incoming))));
                }
                Some(why) => lines.push(t!(app_ai::card_skip(&clash.existing.path, why))),
            }
        }
        if overwrites {
            warnings.push(t!(app_ai::card_cannot_restore).into());
            if site.direct && !warnings.iter().any(|w| fm_core::net::warns_direct(w)) {
                warnings.push(fm_core::t!(shared::direct_overwrite).into());
            }
        }
    }
    for item in &seen.refused {
        lines.push(t!(app_ai::card_refused(&item.path, &item.message)));
    }
    AiConfirm {
        job,
        title,
        button,
        lines: lines.iter().map(|l| visible(l)).collect(),
        warnings: warnings.iter().map(|w| visible(w)).collect(),
    }
}
