//! 拖著檔案停在資料夾上，停一下就打開（清單、側欄、麵包屑）。
//! 沒有放成（取消、放到不能放的地方、拖到別處放開）就回到原本的資料夾。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use fm_core::api::{ListEvent, Location};
use fm_core::drag::Dragged;
use fm_core::fileops::is_under;
use fm_core::pane::Origin;
use gpui_kit::*;

use super::{Dialog, Main};

/// 停這麼久才打開。
pub(crate) const DWELL: Duration = Duration::from_millis(700);

/// 一個停得開的地方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spring {
    /// 哪一欄（左右）；`None` 是作用中的那一欄（側欄、麵包屑）。
    pub side: Option<usize>,
    pub folder: PathBuf,
}

/// 這一格畫面上停得開的範圍。
pub(crate) type Springs = Rc<RefCell<Vec<(Bounds<Pixels>, Spring)>>>;

/// 量出所在元素的範圍並登記。父元素要是定位的基準。
pub(crate) fn spring_zone(springs: &Springs, spring: Spring) -> impl IntoElement + use<> {
    let springs = springs.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            springs.borrow_mut().push((visible, spring));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// 放下之後還在等的那件事：真的動手了才算放成。
#[derive(Clone, Copy, Debug)]
enum Waiting {
    Op(u64),
    Net(u64),
    Receiving,
}

/// 一欄自動打開前後。
struct Opened {
    pane: u64,
    origin: Origin,
    /// 拖的那幾個裡原本在那裡的。
    kept: Vec<PathBuf>,
    /// 最後打開到哪；使用者之後自己換了地方就不拉回去。
    folder: PathBuf,
}

/// 自動打開之前各欄在哪裡。
#[derive(Default)]
pub(crate) struct SpringBack {
    panes: Vec<Opened>,
    /// 原本作用中的是哪一欄。
    active: Option<usize>,
    waiting: Option<Waiting>,
}

/// 放下之前的編號，之後比對多出了什麼工作。
#[derive(Clone, Copy)]
pub(crate) struct Before {
    key: u64,
    job: Option<u64>,
}

impl SpringBack {
    pub(crate) fn pending(&self) -> bool {
        !self.panes.is_empty()
    }
}

/// 拖的東西裡本機的路徑。
fn paths(what: &Dragged) -> Vec<PathBuf> {
    match what {
        Dragged::Local { items, .. } => items.iter().map(|t| t.path.clone()).collect(),
        Dragged::External { paths, .. } => paths.clone(),
        Dragged::Remote { .. } | Dragged::Blocked { .. } => Vec::new(),
    }
}

impl Main {
    pub(super) fn spring_at(&self, at: Point<Pixels>) -> Option<Spring> {
        let springs = self.springs.borrow();
        let found = springs
            .iter()
            .rev()
            .find(|(bounds, _)| bounds.contains(&at));
        found.map(|(_, spring)| spring.clone())
    }

    /// 停滿了：先在背景確認開得了（離線的位置不打開），還停在上面才換過去。
    pub(super) fn spring_wait(
        &self,
        spring: Spring,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DWELL).await;
            let Ok(Some(receiver)) = this.update(cx, |main, _| {
                main.spring_wanted(&spring)
                    .then(|| main.backend.list(&Location::Folder(spring.folder.clone())))
            }) else {
                return;
            };
            // 回應慢、打不開的就算了。
            let Ok(ListEvent::Batch(_) | ListEvent::Done) = receiver.recv().await else {
                return;
            };
            drop(receiver);
            let _ = this.update_in(cx, |main, window, cx| {
                if main.spring_wanted(&spring) {
                    main.spring_open(spring, window, cx);
                }
            });
        })
    }

    fn spring_pane(&self, spring: &Spring) -> Option<u64> {
        let tab = self.ws.tab();
        let side = spring.side.unwrap_or(tab.active);
        (tab.dual || side == tab.active).then(|| tab.panes[side].id)
    }

    /// 還在拖、這裡不是拖著的東西自己（或它裡面）、那一欄也還沒在這個資料夾。
    fn spring_wanted(&self, spring: &Spring) -> bool {
        let Some(drag) = self.drag.as_ref().filter(|d| d.active) else {
            return false;
        };
        let here = self
            .spring_pane(spring)
            .and_then(|id| self.ws.pane_by_id(id))
            .is_some_and(|p| {
                p.location != Location::Folder(spring.folder.clone()) || self.showing_results(p.id)
            });
        here && !paths(&drag.what)
            .iter()
            .any(|item| is_under(&spring.folder, item))
    }

    fn spring_open(&mut self, spring: Spring, window: &mut Window, cx: &mut Context<Self>) {
        // 上一次放下的還在等回答：使用者已經在拖下一個了，留在那裡。
        if self.spring_back.waiting.is_some() {
            self.spring_keep();
        }
        let before = self.ws.tab().active;
        if let Some(side) = spring.side {
            self.activate(side, window, cx);
        }
        let id = self.active_id();
        if let Some(found) = self.spring_back.panes.iter_mut().find(|p| p.pane == id) {
            found.folder = spring.folder.clone();
        } else {
            let shown = self.drag.as_ref().map(|d| paths(&d.what));
            let pane = self.ws.pane();
            let kept = shown
                .unwrap_or_default()
                .into_iter()
                .filter(|p| pane.listing.row_of_path(p).is_some())
                .collect();
            self.spring_back.panes.push(Opened {
                pane: id,
                origin: pane.origin(),
                kept,
                folder: spring.folder.clone(),
            });
            self.spring_back.active.get_or_insert(before);
        }
        self.go(Location::Folder(spring.folder), window, cx);
    }

    /// 放成了：留在打開的地方。
    fn spring_keep(&mut self) {
        self.spring_back = SpringBack::default();
    }

    pub(super) fn spring_before(&self) -> Before {
        Before {
            key: self.files.next_key,
            job: self.net.jobs.last().map(|j| j.id),
        }
    }

    /// 放下之後看多出了什麼工作；什麼都沒有（例如放進暫存籃）就會回去。
    pub(super) fn spring_dropped(&mut self, before: Before) {
        if !self.spring_back.pending() {
            return;
        }
        let job = self.net.jobs.last().map(|j| j.id);
        self.spring_back.waiting = if job != before.job {
            job.map(Waiting::Net)
        } else if self.files.next_key != before.key && self.op_alive(self.files.next_key) {
            Some(Waiting::Op(self.files.next_key))
        } else if !self.files.receiving.is_empty() {
            Some(Waiting::Receiving)
        } else {
            None
        };
    }

    /// 這件本機動作開始改檔案了。
    pub(super) fn spring_started(&mut self, key: u64) {
        if matches!(self.spring_back.waiting, Some(Waiting::Op(k)) if k == key) {
            self.spring_keep();
        }
    }

    /// 這件傳輸開始動手了。
    pub(super) fn spring_transfer_started(&mut self, id: u64) {
        if matches!(self.spring_back.waiting, Some(Waiting::Net(k)) if k == id) {
            self.spring_keep();
        }
    }

    /// 還在檢查、問使用者或做。
    fn op_alive(&self, key: u64) -> bool {
        let asking = self.files.dialog.iter().chain(&self.files.waiting);
        let mut asking = asking.filter_map(|d| match d {
            Dialog::Confirm { op, .. } | Dialog::Conflicts { op, .. } => Some(op.key),
            Dialog::Password(form) => Some(form.op.key),
            Dialog::Large(form) => Some(form.op.key),
            _ => None,
        });
        self.files.preparing.iter().any(|p| p.key == key)
            || self.files.running.iter().any(|r| r.key == key)
            || asking.any(|k| k == key)
    }

    fn spring_waiting(&self) -> bool {
        match self.spring_back.waiting {
            Some(Waiting::Op(key)) => self.op_alive(key),
            Some(Waiting::Net(id)) => self.net.jobs.iter().any(|j| j.id == id),
            Some(Waiting::Receiving) => !self.files.receiving.is_empty(),
            None => false,
        }
    }

    /// 沒放成：各欄回到拖之前的資料夾。
    pub(crate) fn spring_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() || self.spring_waiting() {
            return;
        }
        let back = std::mem::take(&mut self.spring_back);
        let current = self.ws.tab().active;
        for opened in back.panes {
            let id = opened.pane;
            let Some(pane) = self.ws.pane_by_id_mut(id) else {
                continue;
            };
            if pane.location != Location::Folder(opened.folder) {
                continue;
            }
            pane.return_to(opened.origin, opened.kept);
            self.want(
                &self
                    .ws
                    .pane_by_id(id)
                    .map_or(Location::ThisPc, |p| p.location.clone()),
            );
            self.leave_search(id, cx);
            self.start_load(id, false, cx);
            self.entered(id, window, cx);
        }
        if let Some(side) = back.active.filter(|&side| side != current) {
            self.activate(side, window, cx);
        }
        self.focus_pane(window, cx);
    }
}
