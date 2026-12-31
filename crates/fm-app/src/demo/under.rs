//! 示範資料的「這個資料夾和子資料夾」搜尋。

use super::words::{d, zh};
use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

use fm_core::api::{EntryKind, ErrorKind, FmError, Receiver};
use fm_core::search::{ContentSkips, Needle, Place, UNDER_LIMIT, UnderEvent, UnderQuery};

use super::DemoBackend;
use super::world::World;

pub(super) fn search_under(backend: &DemoBackend, query: UnderQuery) -> Receiver<UnderEvent> {
    let (events, receiver) = async_channel::unbounded();
    let world = backend.world.clone();
    if backend.instant {
        walk(&world, &query, &events, Duration::ZERO);
    } else {
        thread::spawn(move || walk(&world, &query, &events, Duration::from_millis(60)));
    }
    receiver
}

fn walk(
    world: &World,
    query: &UnderQuery,
    events: &async_channel::Sender<UnderEvent>,
    pause: Duration,
) {
    if world.entries(&query.folder).is_none() {
        let _ = events.try_send(UnderEvent::Failed(FmError {
            kind: ErrorKind::NotFound,
            message: d("找不到資料夾。", "Can't find the folder.").into(),
            code: Some(3),
        }));
        return;
    }
    let matches = query.matcher();
    let mut queue = VecDeque::from([query.folder.clone()]);
    let (mut folders, mut skipped, mut found) = (0u64, 0u64, 0usize);
    let mut truncated = false;
    let needle = query.content.then(|| Needle::new(&query.text)).flatten();
    let mut skips = ContentSkips::default();
    while let Some(folder) = queue.pop_front() {
        if events.is_closed() {
            return;
        }
        if zh(&folder.to_string_lossy()).ends_with("沒有權限") {
            skipped += 1;
            continue;
        }
        let Some(entries) = world.entries(&folder) else {
            continue;
        };
        folders += 1;
        let mut batch = Vec::new();
        let mut hits = Vec::new();
        for mut entry in entries {
            let hidden = entry.flags.hidden || entry.flags.system;
            if entry.kind == EntryKind::Folder
                && !entry.flags.link
                && (query.show_hidden || !hidden)
            {
                queue.push_back(entry.location.clone());
            }
            if query.content {
                if entry.kind != EntryKind::File || !matches(&entry) {
                    continue;
                }
                let Some(text) = super::searchable(&entry.location) else {
                    continue;
                };
                if entry.flags.cloud_only {
                    skips.cloud += 1;
                } else if let Some(mut hit) = needle.as_ref().and_then(|n| n.text(&text)) {
                    if let (Place::Line(line), Some("docx")) = (
                        &hit.place,
                        entry.location.extension().and_then(|e| e.to_str()),
                    ) {
                        hit.place = Place::Paragraph(*line);
                    }
                    entry.id = None;
                    hits.push((entry, hit));
                }
                continue;
            }
            if matches(&entry) {
                if found == UNDER_LIMIT {
                    truncated = true;
                    break;
                }
                found += 1;
                entry.id = None;
                batch.push(entry);
            }
        }
        if !batch.is_empty() {
            let _ = events.try_send(UnderEvent::Found(batch));
        }
        if !hits.is_empty() {
            let _ = events.try_send(UnderEvent::Hits(hits));
        }
        let _ = events.try_send(UnderEvent::Progress(folders));
        if truncated {
            break;
        }
        thread::sleep(pause);
    }
    if query.content {
        let _ = events.try_send(UnderEvent::Skipped(skips));
    }
    let _ = events.try_send(UnderEvent::Done {
        folders,
        skipped,
        truncated,
    });
}

/// 示範用：只讓紀錄檔不是明文，不是真的加密。
pub(super) fn flip(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(|b| b ^ 0x5A).collect()
}
