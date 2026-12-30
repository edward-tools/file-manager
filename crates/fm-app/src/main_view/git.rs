//! 每一欄的 Git 狀態：清單列完才在背景問；換資料夾就取消，不擋畫面。

use std::collections::HashMap;
use std::path::PathBuf;

use fm_core::tools::{GitMark, GitStatus, ToolEvent};
use gpui_kit::*;

use super::Main;

pub struct GitView {
    folder: PathBuf,
    status: Option<GitStatus>,
    /// 名稱轉小寫 → 標記（Windows 檔名不分大小寫）。
    marks: HashMap<String, GitMark>,
    /// 丟掉就丟掉 `Receiver`，後端停手。
    _task: Option<Task<()>>,
}

impl Main {
    /// 換到別的資料夾：舊的不顯示、還在跑的取消。
    pub(crate) fn drop_git_if_moved(&mut self, pane: u64) {
        let folder = self.folder_of(pane);
        if self
            .git
            .get(&pane)
            .is_some_and(|view| Some(&view.folder) != folder.as_ref())
        {
            self.git.remove(&pane);
        }
    }

    /// 清單列完之後叫。同一個資料夾重列時，新結果回來前先留著舊的。
    pub(crate) fn refresh_git(&mut self, pane: u64, cx: &mut Context<Self>) {
        let (Some(tools), Some(folder)) = (self.tools.clone(), self.folder_of(pane)) else {
            self.git.remove(&pane);
            return;
        };
        let receiver = tools.git_status(folder.clone());
        let asked = folder.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let found = match event {
                    ToolEvent::Progress(_) => continue,
                    ToolEvent::Done(status) => status,
                    // 讀不出來就不顯示，不打擾瀏覽。
                    ToolEvent::Failed(_) => None,
                };
                let _ = this.update(cx, |main, cx| {
                    if let Some(view) = main.git.get_mut(&pane)
                        && view.folder == asked
                    {
                        view.marks = found
                            .iter()
                            .flat_map(|s| &s.marks)
                            .map(|(name, mark)| (name.to_lowercase(), *mark))
                            .collect();
                        view.status = found;
                        cx.notify();
                    }
                });
                break;
            }
        });
        let previous = self.git.remove(&pane).filter(|v| v.folder == folder);
        let (status, marks) = previous.map_or_else(Default::default, |v| (v.status, v.marks));
        self.git.insert(
            pane,
            GitView {
                folder,
                status,
                marks,
                _task: Some(task),
            },
        );
    }

    /// 清單上某一項要加的標記。
    pub fn git_mark(&self, pane: u64, name: &str) -> Option<GitMark> {
        // 搜尋結果的項目來自別的資料夾，同名不代表同一個。
        if self.showing_results(pane) {
            return None;
        }
        let view = self.git.get(&pane)?;
        let status = view.status.as_ref()?;
        if status.untracked_folder {
            return Some(GitMark::Untracked);
        }
        view.marks.get(&name.to_lowercase()).copied()
    }

    /// 狀態列上的那一段。
    pub fn git_text(&self, pane: u64) -> Option<String> {
        let view = self.git.get(&pane)?;
        // 「最近」、「本機」這類不是資料夾的頁面不沿用上一個資料夾的。
        if self.folder_of(pane).as_ref() != Some(&view.folder) {
            return None;
        }
        let status = view.status.as_ref()?;
        let mut parts = vec![if status.detached {
            fm_core::t!(app_tools::git::detached(&status.branch))
        } else {
            fm_core::t!(app_tools::git::branch(&status.branch))
        }];
        for (label, count) in [
            (fm_core::t!(app_tools::git::changed), status.changed),
            (fm_core::t!(app_tools::git::added), status.added),
            (fm_core::t!(app_tools::git::untracked), status.untracked),
            (fm_core::t!(app_tools::git::deleted), status.deleted),
        ] {
            if count > 0 {
                parts.push(format!("{label} {count}"));
            }
        }
        if parts.len() == 1 {
            parts.push(fm_core::t!(app_tools::git::clean).into());
        }
        Some(parts.join(" · "))
    }
}
