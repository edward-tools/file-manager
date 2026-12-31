//! 開著的本機資料夾被大量改名時，清單上方放一列提示。只看列出來的檔名，不另外輪詢。
//! 檔案總管自己（含 AI 提議、復原、解壓、下載、另一個視窗）正在做或剛做完的那段不算。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use fm_core::api::{EntryKind, PlaceKind};
use fm_core::download::ItemState;
use fm_core::mass_rename::{Burst, RenameWatch};
use fm_core::net::Work;
use fm_core::ops::{Request, Target};
use fm_core::path;
use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::Main;
use crate::theme::{Palette, SMALL};
use crate::ui::{icon, text_button};

/// 自己做完之後，監看通知可能晚一點才到。
const SETTLE: Duration = Duration::from_secs(3);
/// 別的視窗做完的事，在觀察時間內都不算。
const REMEMBER: u64 = 65;
#[derive(Default)]
pub(crate) struct Renames {
    /// 每一欄正在看的資料夾。
    watches: HashMap<u64, (String, RenameWatch)>,
    /// 要提示的資料夾。
    alerts: HashMap<String, Burst>,
    /// 按過「知道了」的資料夾與副檔名，到關閉程式為止。
    dismissed: HashSet<(String, String)>,
    /// 自己剛做完的：到什麼時候之前不算。
    settling: HashMap<String, Instant>,
    /// 寫給別的視窗看：（做完的時間、資料夾）。
    finished: Vec<(u64, String)>,
}

/// 比較用的寫法：Windows 不分大小寫。
fn key(folder: &Path) -> String {
    let text = folder.to_string_lossy().to_lowercase();
    text.trim_end_matches('\\').to_owned()
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn parents<'a>(items: impl IntoIterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
    items
        .into_iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect()
}

/// 這個動作會改到哪些資料夾裡的檔名。
pub(crate) fn request_folders(request: &Request) -> Vec<PathBuf> {
    let targets = |items: &[Target]| parents(items.iter().map(|t| &t.path));
    match request {
        Request::CreateFolder { parent, .. } | Request::CreateFile { parent, .. } => {
            vec![parent.clone()]
        }
        Request::Rename { item, .. } => targets(std::slice::from_ref(item)),
        Request::RenameMany { items, .. }
        | Request::Recycle { items }
        | Request::Restore { items }
        | Request::Purge { items } => targets(items),
        Request::Copy { into, .. } => vec![into.clone()],
        Request::Move { items, into } => {
            let mut folders = targets(items);
            folders.push(into.clone());
            folders
        }
        Request::Extract(extract) => vec![extract.into.clone()],
        Request::Compress(compress) => vec![compress.into.clone()],
        Request::Make(make) => parents(&make.sources()),
        // 要看復原清單記的路徑，見 `busy_here`。
        Request::Undo(_) => Vec::new(),
    }
}

/// 別的視窗寫的紀錄裡，`folder` 是不是正在做或剛做完。
fn mentions(text: &str, folder: &str, now: u64) -> bool {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, at)| *at == folder)
        .filter_map(|(time, _)| time.parse::<u64>().ok())
        // 0 是還在做。
        .any(|time| time == 0 || now.saturating_sub(time) <= REMEMBER)
}

impl Main {
    /// 只看本機資料夾。
    fn local_folder(&self, id: u64) -> Option<PathBuf> {
        let folder = path::folder(&self.ws.pane_by_id(id)?.location)?;
        let text = folder.to_string_lossy().to_lowercase();
        let mapped = self.places.iter().any(|p| {
            p.kind == PlaceKind::Network
                && path::folder(&p.location).is_some_and(|root| text.starts_with(&key(root)))
        });
        (!text.starts_with(r"\\") && !mapped).then(|| folder.to_path_buf())
    }

    /// 正在寫進這些資料夾的遠端下載與網址下載。
    fn download_folders(&self) -> impl Iterator<Item = &Path> {
        let remote = self.net.jobs.iter().filter_map(|job| match &job.work {
            Work::Download { into, .. } => Some(into.as_path()),
            _ => None,
        });
        let web = self
            .loads
            .items
            .iter()
            .filter(|i| matches!(i.state, ItemState::Running | ItemState::Checking))
            .map(|i| i.folder.as_path());
        let ai = self
            .net
            .ai
            .iter()
            .filter_map(|job| match job.running_work() {
                Some(Work::Download { into, .. }) => Some(into.as_path()),
                _ => None,
            });
        remote.chain(ai).chain(web)
    }

    /// 這個動作會改到哪些資料夾（復原要看紀錄）。
    pub(crate) fn folders_of(&self, request: &Request) -> Vec<PathBuf> {
        match request {
            Request::Undo(token) => {
                parents(self.files.undo_paths.get(&token.id).into_iter().flatten())
            }
            other => request_folders(other),
        }
    }

    /// 這個視窗的檔案動作正在改哪些資料夾。
    fn working_folders(&self) -> Vec<PathBuf> {
        let mut folders = Vec::new();
        for request in self.pending_requests() {
            folders.extend(self.folders_of(request));
        }
        folders.extend(self.download_folders().map(Path::to_path_buf));
        folders
    }

    /// 自己改過了：那些資料夾下一次列出來的當作起點。
    pub(crate) fn own_changed(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        let until = cx.background_executor().now() + SETTLE;
        let now = unix_seconds();
        for folder in folders {
            let folder = key(&folder);
            self.renames.watches.retain(|_, (at, _)| *at != folder);
            self.renames.settling.insert(folder.clone(), until);
            self.renames.finished.push((now, folder));
        }
        self.share_changes();
        // 過了別的視窗需要知道的時間，把紀錄拿掉。
        let after = Duration::from_secs(REMEMBER + 1);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, _| this.share_changes());
        })
        .detach();
    }

    /// 寫給同一台電腦上的其他檔案總管視窗看。寫不進去就算了。
    pub(crate) fn share_changes(&mut self) {
        self.share_with(Vec::new());
    }

    /// `starting`：馬上要開始改、清單上還看不出來的資料夾。
    pub(crate) fn share_with(&mut self, starting: Vec<PathBuf>) {
        let now = unix_seconds();
        self.renames
            .finished
            .retain(|(at, _)| now.saturating_sub(*at) <= REMEMBER);
        let Some(store) = &self.store else {
            return;
        };
        let mut text = String::new();
        for folder in self.working_folders().into_iter().chain(starting) {
            text.push_str(&format!("0\t{}\n", key(&folder)));
        }
        for (at, folder) in &self.renames.finished {
            text.push_str(&format!("{at}\t{folder}\n"));
        }
        let _ = store.write_own_changes(&text);
    }

    /// 視窗要關了：自己的紀錄（裡面有資料夾路徑）拿掉。
    pub(crate) fn drop_own_changes(&self) {
        if let Some(store) = &self.store {
            let _ = store.write_own_changes("");
        }
    }

    /// 背景分頁與斷掉的監看：中間發生什麼不知道，重新起算。
    pub(crate) fn forget_names(&mut self, id: u64) {
        self.renames.watches.remove(&id);
    }

    /// 一欄列完了：跟上一次比。
    pub(crate) fn watch_renames(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(folder) = self.local_folder(id) else {
            return self.forget_names(id);
        };
        let at = key(&folder);
        let now = cx.background_executor().now();
        let busy = self.renames.settling.get(&at).is_some_and(|t| now < *t)
            || self.working_folders().iter().any(|f| key(f) == at);
        let Some(pane) = self.ws.pane_by_id(id) else {
            return;
        };
        let watch = self.renames.watches.entry(id).or_default();
        if busy || watch.0 != at {
            *watch = (at.clone(), RenameWatch::default());
        }
        let names = pane
            .listing
            .all_entries()
            .iter()
            .filter(|e| e.kind == EntryKind::File)
            .map(|e| e.name.to_string_lossy());
        let Some(burst) = watch.1.observe(names, now) else {
            return;
        };
        let seen = (at.clone(), burst.extension.clone());
        if self.renames.dismissed.contains(&seen) {
            return;
        }
        let time = unix_seconds();
        if self
            .store
            .as_ref()
            .is_some_and(|s| s.other_changes().iter().any(|t| mentions(t, &at, time)))
        {
            return self.forget_names(id);
        }
        let shown = self
            .renames
            .alerts
            .entry(at)
            .or_insert_with(|| burst.clone());
        // 觀察時間往後移，數字會變少；留看過最多的那次。
        if shown.extension != burst.extension || shown.count < burst.count {
            *shown = burst;
        }
        cx.notify();
    }

    pub fn dismiss_rename_alert(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(folder) = self.local_folder(id) else {
            return;
        };
        let at = key(&folder);
        if let Some(burst) = self.renames.alerts.remove(&at) {
            self.renames.dismissed.insert((at, burst.extension));
        }
        cx.notify();
    }

    pub(crate) fn rename_alert(
        &self,
        id: u64,
        index: usize,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.finder.results.contains_key(&id) {
            return None;
        }
        let burst = self.renames.alerts.get(&key(&self.local_folder(id)?))?;
        let text = fm_core::t!(app_list::mass_rename::found(burst.count, &burst.extension));
        Some(
            div()
                .id(("rename-alert", index))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.))
                .py(px(4.))
                .border_b_1()
                .border_color(colors.warning)
                .text_size(px(SMALL))
                .child(icon(IconName::TriangleAlert, 14., colors.warning))
                .child(div().flex_1().min_w_0().child(text))
                .child(
                    text_button(
                        ("rename-alert-ok", index),
                        fm_core::t!(app_list::common::got_it),
                        false,
                        colors,
                    )
                    .test_support()
                    .on_click(cx.listener(move |m, _, _, cx| m.dismiss_rename_alert(id, cx))),
                )
                .test_support()
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{REMEMBER, mentions};

    #[test]
    fn what_another_window_is_doing_or_just_did_counts() {
        let now = 1_000;
        let old = now - REMEMBER - 1;
        let text = format!("0\tc:\\a\n{now}\tc:\\b\n{old}\tc:\\c\n");
        assert!(mentions(&text, r"c:\a", now));
        assert!(mentions(&text, r"c:\b", now));
        assert!(!mentions(&text, r"c:\c", now));
        assert!(!mentions(&text, r"c:\d", now));
    }
}
