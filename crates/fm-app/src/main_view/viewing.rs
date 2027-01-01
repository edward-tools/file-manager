//! Ctrl＋滾輪換檢視大小；雙欄同步瀏覽。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use fm_core::api::{Entry, EntryKind, Location};
use fm_core::pane::{LoadState, ThumbSize, ViewMode};
use fm_core::path;
use gpui_kit::*;

use super::Main;

/// 由小到大的每一格；「緊湊」跟詳細算同一格。
const SIZES: [(ViewMode, Option<ThumbSize>); 5] = [
    (ViewMode::Details, None),
    (ViewMode::List, None),
    (ViewMode::Thumbnails, Some(ThumbSize::Small)),
    (ViewMode::Thumbnails, Some(ThumbSize::Medium)),
    (ViewMode::Thumbnails, Some(ThumbSize::Large)),
];

/// 觸控板送的是像素，累積這麼多算一格。
const PIXEL_STEP: f32 = 50.;

/// 另一欄還要跟著走進的子資料夾（它列完一層才找下一層）。
pub(super) struct Follow {
    /// 帶頭走的那一欄。
    leader: u64,
    pub(super) pane: u64,
    children: VecDeque<PathBuf>,
}

/// `entries` 裡跟 `child` 同名的資料夾。
/// 大小寫完全一樣的優先；本機再退一步不分大小寫，遠端只認完全一樣的。
fn same_folder<'a>(entries: &'a [Entry], child: &Path, remote: bool) -> Option<&'a Entry> {
    let name = child.file_name().unwrap_or(child.as_os_str());
    let folders = || entries.iter().filter(|e| e.kind != EntryKind::File);
    let exact = folders().find(|e| e.location == child || e.name == name);
    exact.or_else(|| {
        let name = name.to_string_lossy().to_lowercase();
        folders()
            .filter(|_| !remote)
            .find(|e| e.name.to_string_lossy().to_lowercase() == name)
    })
}

impl Main {
    pub fn toggle_sync(&mut self, cx: &mut Context<Self>) {
        let tab = self.ws.tab_mut();
        if !tab.dual {
            return;
        }
        tab.sync = !tab.sync;
        self.forget_follow();
        cx.notify();
    }

    /// 使用中的那一欄剛從 `before` 換了位置：進子資料夾或回上一層，另一欄跟著。
    pub(crate) fn follow_move(
        &mut self,
        id: u64,
        before: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.ws.tab();
        if !tab.dual || !tab.sync || tab.pane().id != id {
            return;
        }
        let other = tab.panes[1 - tab.active].id;
        let after = tab.pane().location.clone();
        if after == before {
            return;
        }
        // 換這一欄帶頭：另一欄原本欠的層數不算了。
        self.lag.remove(&other);
        let waiting = self.follow.take().filter(|f| f.pane == other);
        let behind = self.lag.get(&id).copied().unwrap_or(0);
        let busy = self.finder.results.contains_key(&other);
        if let Some((up, child)) = path::parent(&after)
            && up == before
        {
            // 沒跟上的時候再往下也不跟，只記層數。
            if behind > 0 || busy {
                self.lag.insert(id, behind + 1);
                return;
            }
            let mut follow = waiting.unwrap_or(Follow {
                leader: id,
                pane: other,
                children: VecDeque::new(),
            });
            follow.children.push_back(child);
            // 下一次畫面更新時找（那時另一欄可能還在列）。
            self.follow = Some(follow);
            cx.notify();
        } else if path::parent(&before).is_some_and(|(up, _)| up == after) {
            // 往上先抵掉沒跟進去的層數。
            if behind > 0 {
                match behind - 1 {
                    0 => self.lag.remove(&id),
                    left => self.lag.insert(id, left),
                };
                return;
            }
            // 還沒走進去的那一層直接不走了。
            if let Some(mut follow) = waiting
                && follow.children.pop_back().is_some()
            {
                self.follow = Some(follow).filter(|f| !f.children.is_empty());
                return;
            }
            if busy {
                return;
            }
            let at = self.ws.pane_by_id(other).map(|p| p.location.clone());
            if let Some((up, child)) = at.as_ref().and_then(path::parent) {
                self.move_other(other, up, Some(child), window, cx);
            }
        } else {
            // 跳到別處：從這裡重新算。
            self.lag.remove(&id);
        }
    }

    /// 等待中的跳轉不走了（切分頁）：那幾層算沒跟上。
    pub(crate) fn drop_follow(&mut self) {
        if let Some(follow) = self.follow.take()
            && !follow.children.is_empty()
        {
            *self.lag.entry(follow.leader).or_default() += follow.children.len();
        }
    }

    /// 關同步、關雙欄：這個分頁欠的都不算了。
    pub(crate) fn forget_follow(&mut self) {
        self.follow = None;
        for pane in &self.ws.tab().panes {
            self.lag.remove(&pane.id);
        }
    }

    /// 另一欄列好了就走進下一層；沒有同名的資料夾就停在原地說一聲。
    pub(crate) fn follow_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(follow) = &self.follow else {
            return;
        };
        let id = follow.pane;
        let Some(pane) = self.ws.pane_by_id(id) else {
            self.follow = None;
            return;
        };
        if !matches!(pane.state, LoadState::Done | LoadState::Failed(_)) {
            return;
        }
        let Some(child) = follow.children.front().cloned() else {
            self.follow = None;
            return;
        };
        let remote = matches!(pane.location, Location::Site { .. });
        let found = same_folder(pane.listing.all_entries(), &child, remote)
            .and_then(|e| self.folder_location(id, e));
        let Some(location) = found else {
            let shown = child.file_name().unwrap_or(child.as_os_str());
            let shown = shown.to_string_lossy();
            self.notice = Some(fm_core::t!(app_view::sync::no_folder(&shown)).into());
            self.lag.insert(follow.leader, follow.children.len());
            self.follow = None;
            cx.notify();
            return;
        };
        if let Some(follow) = &mut self.follow {
            follow.children.pop_front();
        }
        self.move_other(id, location, None, window, cx);
    }

    fn move_other(
        &mut self,
        id: u64,
        location: Location,
        reveal: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_search(id, cx);
        self.want(&location);
        let Some(pane) = self.ws.pane_by_id_mut(id) else {
            return;
        };
        pane.navigate(location, reveal);
        self.start_load(id, false, cx);
        self.entered(id, window, cx);
        cx.notify();
    }

    /// 滾輪往上放大、往下縮小；一格換一種。
    pub(crate) fn zoom_scroll(
        &mut self,
        index: usize,
        delta: ScrollDelta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.dialog.is_some() || self.files.menu.is_some() {
            return;
        }
        // 滑鼠一格至少一行；觸控板的小量累積起來。
        let moved = match delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / PIXEL_STEP,
        };
        if moved * self.zoom < 0. {
            self.zoom = 0.;
        }
        self.zoom += moved;
        if self.zoom.abs() < 1. {
            return;
        }
        let bigger = self.zoom > 0.;
        self.zoom = 0.;
        self.activate(index, window, cx);
        self.step_view(bigger, cx);
    }

    fn step_view(&mut self, bigger: bool, cx: &mut Context<Self>) {
        let pane = self.ws.pane();
        let at = SIZES
            .iter()
            .position(|&(view, thumb)| match thumb {
                Some(thumb) => pane.view == view && pane.thumb == thumb,
                None => pane.view == view,
            })
            .unwrap_or(0);
        let next = match bigger {
            true => (at + 1).min(SIZES.len() - 1),
            false => at.saturating_sub(1),
        };
        if next == at {
            return;
        }
        let (view, thumb) = SIZES[next];
        if let Some(thumb) = thumb {
            self.ws.pane_mut().thumb = thumb;
        }
        self.set_view(view, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, EntryKind, Path, same_folder};
    use fm_core::api::EntryFlags;

    fn folder(name: &str) -> Entry {
        Entry {
            name: name.into(),
            display: name.into(),
            location: Path::new(r"D:\there").join(name),
            kind: EntryKind::Folder,
            size: None,
            modified: None,
            type_name: "".into(),
            flags: EntryFlags::default(),
            id: None,
            sort_key: Vec::new().into(),
            remote: None,
            created: None,
            media: None,
            drive: None,
        }
    }

    #[test]
    fn the_exact_name_wins_and_remote_names_keep_their_case() {
        let entries = [folder("data"), folder("Data")];
        let child = Path::new(r"D:\here\Data");
        let name = |found: Option<&Entry>| found.map(|e| e.display.to_string());
        for remote in [false, true] {
            let found = same_folder(&entries, child, remote);
            assert_eq!(name(found).as_deref(), Some("Data"), "{remote}");
        }
        // 本機不分大小寫；遠端只有大小寫不同的不算。
        let other = [folder("DATA")];
        assert!(same_folder(&other, child, false).is_some());
        assert!(same_folder(&other, child, true).is_none());
    }
}
