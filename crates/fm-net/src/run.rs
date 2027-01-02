//! `Start`：建資料夾、改名、搬移、刪除，以及傳輸的入口。
//! 改名、搬移、刪除斷線後不重送；做沒做到不知道就回 `Uncertain`。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use fm_core::net::{
    Clash, Decision, Event, FailKind, ItemReport, ItemState, RemoteKind, RemotePath, RemoteTarget,
    WorkProgress, moved_but,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::engine::Shared;
use crate::plan::{Delete, Move, Plan, Task, Top, changed};
use crate::pool::{Host, TransferLane};
use crate::session::{Fail, Result, Session, Stat};
use crate::transfer::{self, cancellable};

/// 單一項目沒做成。
pub enum Problem {
    /// 伺服器上多留了（或少了）東西；訊息寫明是哪一個。
    /// 取消了也要講；連線本身不用重來。
    Left(Left),
    Failed(Fail),
    /// 要求送出去了，但不知道伺服器做了沒。
    Uncertain(String),
}

impl From<Fail> for Problem {
    fn from(fail: Fail) -> Self {
        Self::Failed(fail)
    }
}

/// 改動類的要求：斷線就是不確定。
pub fn sure<T>(result: Result<T>) -> std::result::Result<T, Problem> {
    result.map_err(|fail| {
        if fail.lost {
            Problem::Uncertain(fm_core::t!(net::lost_after_request).into())
        } else {
            Problem::Failed(fail)
        }
    })
}

/// 視窗看 `message`，AI 只看 `brief`。
pub struct Left {
    pub message: String,
    pub brief: String,
    pub kind: FailKind,
}

impl Problem {
    /// `why` 是原因；`notice` 是固定的說法加遠端路徑。
    pub fn left(why: Option<&Fail>, notice: String) -> Self {
        let kind = why.map_or(FailKind::Other, |w| w.kind);
        let (message, brief) = match why {
            None => (notice.clone(), notice),
            Some(why) => (
                format!("{}{notice}", why.message),
                format!("{}{notice}", cause(kind)),
            ),
        };
        Self::Left(Left {
            message,
            brief,
            kind,
        })
    }
}

/// 只由種類決定的原因。
fn cause(kind: FailKind) -> &'static str {
    match kind {
        FailKind::Cancelled => fm_core::t!(net::was_cancelled),
        FailKind::Unreachable => fm_core::t!(net::lost_sentence),
        FailKind::Denied => fm_core::t!(net::denied_sentence),
        _ => fm_core::t!(net::not_transferred),
    }
}

pub fn report(source: String, result: std::result::Result<Option<String>, Problem>) -> ItemReport {
    let brief = match &result {
        Err(Problem::Left(left)) => Some(left.brief.clone()),
        _ => None,
    };
    ItemReport {
        source,
        brief,
        state: state_of(result),
    }
}

fn state_of(result: std::result::Result<Option<String>, Problem>) -> ItemState {
    match result {
        Ok(now) => ItemState::Done { now },
        Err(Problem::Failed(fail)) => ItemState::Failed {
            message: fail.message,
            kind: fail.kind,
        },
        Err(Problem::Left(left)) => ItemState::Failed {
            message: left.message,
            kind: left.kind,
        },
        Err(Problem::Uncertain(message)) => ItemState::Uncertain { message },
    }
}

/// 「名稱 (2).副檔名」，整個不超過 255 位元組。
pub fn numbered(name: &str, folder: bool, n: u32) -> String {
    let at = name
        .rfind('.')
        .filter(|&at| at > 0 && !folder)
        .unwrap_or(name.len());
    let (stem, extension) = name.split_at(at);
    let tail = format!(" ({n}){extension}");
    let mut end = stem.len().min(255usize.saturating_sub(tail.len()));
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{tail}", &stem[..end])
}

/// 遠端還沒人用的名稱。
pub async fn free_name(
    session: &mut Box<dyn Session>,
    into: &RemotePath,
    name: &str,
    folder: bool,
    reserved: &HashSet<String>,
) -> Result<RemotePath> {
    for n in 2..1000 {
        let Some(path) = into.join(&numbered(name, folder, n)) else {
            break;
        };
        if !reserved.contains(path.as_str()) && session.stat(&path).await?.is_none() {
            return Ok(path);
        }
    }
    Err(Fail::other(fm_core::t!(net::no_new_name)))
}

/// 取代時「舊檔改名 → 新檔就位」最多花這麼久，超過就回報舊檔現在的名稱。
const SWAP_WAIT: Duration = Duration::from_secs(15);
/// 一步取代的上限。
const REPLACE_WAIT: Duration = Duration::from_secs(60);

/// 要取代的還是詢問時看到的那一個嗎？
pub fn as_seen(there: &Stat, seen: (Option<u64>, Option<i64>)) -> Result<()> {
    if there.kind != RemoteKind::File && there.kind != RemoteKind::Link {
        return Err(Fail::other(fm_core::t!(net::target_not_replaceable)));
    }
    // 時間拿不到的那一邊不拿來比。
    let touched = there.modified.zip(seen.1).is_some_and(|(a, b)| a != b);
    if there.size != seen.0 || touched {
        return Err(Fail::other(fm_core::t!(net::target_changed)));
    }
    Ok(())
}

/// 把 `from` 放到 `dest`。`replace` 是詢問時看到的舊檔；`None` 表示不准蓋掉任何東西。
/// 呼叫端要拿著 `Shared::committing`。第一個改名之前可以立刻取消，之後做到底
/// （呼叫端不可以從外面把它切斷）。
/// `refused`：第一個改名或一步取代的指令沒做成（查詢目的地失敗不算）。
/// 回 `Some`：新檔就位了，但舊檔的備份刪不掉，還留在那裡。
/// `aside`：兩次改名的取代途中斷線時，舊檔的備份名（舊檔可能在那裡）。
pub async fn put_in_place(
    session: &mut Box<dyn Session>,
    from: &RemotePath,
    dest: &RemotePath,
    replace: Option<(Option<u64>, Option<i64>)>,
    cancel: &CancellationToken,
    refused: &mut bool,
    aside: &mut Option<RemotePath>,
) -> std::result::Result<Option<RemotePath>, Problem> {
    let there = match cancellable(cancel, session.taken_for_case_rename(from, dest)).await? {
        Some(false) => None,
        Some(true) => return Err(Fail::other(fm_core::t!(net::appeared_not_overwritten)).into()),
        None => cancellable(cancel, session.stat_sure(dest)).await?,
    };
    if cancel.is_cancelled() {
        return Err(Fail::cancelled().into());
    }
    let Some(there) = there else {
        let renamed = session.rename(from, dest).await;
        *refused = renamed.is_err();
        return sure(renamed).map(|()| None);
    };
    let Some(seen) = replace else {
        return Err(Fail::other(fm_core::t!(net::appeared_not_overwritten)).into());
    };
    as_seen(&there, seen)?;
    if session.can_replace() {
        return match tokio::time::timeout(REPLACE_WAIT, session.replace(from, dest)).await {
            Ok(replaced) => {
                *refused = replaced.is_err();
                sure(replaced).map(|()| None)
            }
            Err(_) => Err(Problem::Uncertain(fm_core::t!(net::replace_timeout_new(
                REPLACE_WAIT.as_secs()
            )))),
        };
    }
    // 不能一步取代：舊檔先改名留著，新檔就位才刪。
    let mut backup = None;
    for n in 1..100 {
        let name = format!("{}.fmold{n}", dest.name().unwrap_or("old"));
        if let Some(path) = dest.parent().and_then(|p| p.join(&name))
            && cancellable(cancel, session.stat(&path)).await?.is_none()
        {
            backup = Some(path);
            break;
        }
    }
    let backup = backup.ok_or_else(|| Fail::other(fm_core::t!(net::no_backup_name)))?;
    let kept = backup.to_string();
    if cancel.is_cancelled() {
        return Err(Fail::cancelled().into());
    }
    let swapping = swap(session, from, dest, &backup, &kept, refused, aside);
    let swapped = tokio::time::timeout(SWAP_WAIT, swapping).await;
    swapped.unwrap_or_else(|_| {
        *aside = Some(backup.clone());
        Err(Problem::Uncertain(fm_core::t!(net::replace_timeout_old(
            SWAP_WAIT.as_secs(),
            &kept
        ))))
    })
}

async fn swap(
    session: &mut Box<dyn Session>,
    from: &RemotePath,
    dest: &RemotePath,
    backup: &RemotePath,
    kept: &str,
    refused: &mut bool,
    aside: &mut Option<RemotePath>,
) -> std::result::Result<Option<RemotePath>, Problem> {
    session.rename(dest, backup).await.map_err(|fail| {
        *refused = true;
        if fail.lost {
            *aside = Some(backup.clone());
            Problem::Uncertain(fm_core::t!(net::lost_old_maybe_renamed(&kept)))
        } else {
            Problem::Failed(fail)
        }
    })?;
    match session.rename(from, dest).await {
        Ok(()) => {
            // 刪不掉只是多留一份舊檔，但要講出來。
            let gone = session.remove_file(backup).await.is_ok()
                || matches!(session.stat(backup).await, Ok(None));
            Ok((!gone).then(|| backup.clone()))
        }
        Err(fail) if fail.lost => {
            *aside = Some(backup.clone());
            Err(Problem::Uncertain(fm_core::t!(net::lost_new_unsure(&kept))))
        }
        Err(fail) => match session.rename(backup, dest).await {
            Ok(()) => Err(fail.into()),
            Err(_) => Err(Fail::other(fm_core::t!(net::replace_failed_rename_back(&kept))).into()),
        },
    }
}

/// 還是畫面上那一個。
async fn still(session: &mut Box<dyn Session>, item: &RemoteTarget) -> Result<Stat> {
    match session.stat_sure(&item.path).await? {
        Some(now)
            if now.kind == item.kind
                && (item.kind != RemoteKind::File
                    || item.size.is_none_or(|s| now.size == Some(s))) =>
        {
            Ok(now)
        }
        Some(_) => Err(Fail::other(changed())),
        None => Err(Fail::other(fm_core::t!(net::already_gone))),
    }
}

/// 刪除時用的清單快取。
#[derive(Default)]
struct Listings {
    folders: HashMap<RemotePath, (HashMap<String, RemoteKind>, bool)>,
    /// 確認過是真資料夾的上層。
    sure: HashSet<RemotePath>,
}

struct Run {
    shared: Arc<Shared>,
    id: u64,
    lane: TransferLane,
    cancel: CancellationToken,
    /// 正在刪的那一個裡面，已經不在的。
    gone: HashSet<RemotePath>,
    /// 刪到一半停下來時還在的。
    left: Vec<String>,
}

impl Run {
    async fn session(&mut self) -> Result<&mut Box<dyn Session>> {
        self.lane.session(&self.shared).await
    }

    /// 動手前的確認只是讀取：連線中斷就重連再看一次。回來的線是活的。
    async fn check(&mut self, item: &RemoteTarget) -> Result<Stat> {
        let mut again = true;
        loop {
            let session = self.lane.session(&self.shared).await?;
            match still(session, item).await {
                Err(fail) if fail.lost && again => {
                    again = false;
                    self.lane.reset().await;
                }
                other => return other,
            }
        }
    }

    fn progress(&self, done: usize, total: usize, current: &str) {
        self.shared.send(Event::Progress {
            id: self.id,
            progress: WorkProgress {
                items_done: done,
                items_total: total,
                current: current.to_owned(),
                ..Default::default()
            },
        });
    }

    async fn rename(
        &mut self,
        item: &RemoteTarget,
        to: &RemotePath,
    ) -> std::result::Result<Option<String>, Problem> {
        self.check(item).await?;
        let shared = self.shared.clone();
        let session = self.lane.session(&shared).await?;
        let _busy = shared.committing();
        put_in_place(
            session,
            &item.path,
            to,
            None,
            &self.cancel,
            &mut false,
            &mut None,
        )
        .await?;
        Ok(Some(to.to_string()))
    }

    async fn move_one(
        &mut self,
        moving: &Move,
        into: &RemotePath,
        clashes: &[Clash],
        decisions: &[Decision],
    ) -> Option<std::result::Result<Option<String>, Problem>> {
        let decision = moving.clash.map(|at| {
            let chosen = decisions.get(at).copied().unwrap_or_default();
            let blocked = clashes.get(at).is_some_and(|c| c.cannot_replace.is_some());
            if chosen == Decision::Replace && blocked {
                Decision::Skip
            } else {
                chosen
            }
        });
        if decision == Some(Decision::Skip) {
            return None;
        }
        Some(self.move_to(moving, into, decision).await)
    }

    async fn move_to(
        &mut self,
        moving: &Move,
        into: &RemotePath,
        decision: Option<Decision>,
    ) -> std::result::Result<Option<String>, Problem> {
        let item = &moving.item;
        let name = item.path.name().unwrap_or_default().to_owned();
        let folder = item.kind == RemoteKind::Folder;
        self.check(item).await?;
        let shared = self.shared.clone();
        let session = self.lane.session(&shared).await?;
        let dest = if decision == Some(Decision::KeepBoth) {
            free_name(session, into, &name, folder, &HashSet::new()).await?
        } else {
            into.join(&name)
                .ok_or_else(|| Fail::other(fm_core::t!(net::name_unusable)))?
        };
        let replace = moving.seen.filter(|_| decision == Some(Decision::Replace));
        let _busy = shared.committing();
        let kept = put_in_place(
            session,
            &item.path,
            &dest,
            replace,
            &self.cancel,
            &mut false,
            &mut None,
        )
        .await?;
        if let Some(kept) = kept {
            return Err(Problem::left(
                None,
                fm_core::t!(net::moved_backup_stays(moved_but(), &kept)),
            ));
        }
        Ok(Some(dest.to_string()))
    }

    /// 這一個（和它上面到 `top` 的每一層）現在還是清單上看到的那種東西嗎？
    /// `false` 是已經不在了。上層被換成捷徑、或清單看不懂，一律回錯。
    async fn confirm(
        &mut self,
        listings: &mut Listings,
        top: &RemotePath,
        path: &RemotePath,
        folder: bool,
    ) -> Result<bool> {
        let mut above = Vec::new();
        let mut at = path.parent();
        while let Some(parent) = at.filter(|p| p.is_under(top)) {
            at = parent.parent();
            above.push(parent);
        }
        for ancestor in above.into_iter().rev() {
            // 最上面那一層剛剛用 `check` 看過。
            if ancestor == *top || listings.sure.contains(&ancestor) {
                continue;
            }
            if self.look(listings, &ancestor, true).await? != Some(RemoteKind::Folder) {
                return Err(Fail::other(changed()));
            }
            listings.sure.insert(ancestor);
        }
        if path == top {
            return Ok(true);
        }
        match self.look(listings, path, folder).await? {
            None => Ok(false),
            Some(kind) if (kind == RemoteKind::Folder) == folder => Ok(true),
            Some(_) => Err(Fail::other(changed())),
        }
    }

    /// 在上層的清單裡找。`fresh` 表示一定重新列一次（資料夾）。
    async fn look(
        &mut self,
        listings: &mut Listings,
        path: &RemotePath,
        fresh: bool,
    ) -> Result<Option<RemoteKind>> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Err(Fail::other(changed()));
        };
        if fresh || !listings.folders.contains_key(&parent) {
            let session = self.lane.session(&self.shared).await?;
            let mut kinds = HashMap::new();
            let mut unknown = false;
            let listed = session
                .list(&parent, &mut |batch| {
                    for entry in batch {
                        match entry.path.as_ref().and_then(RemotePath::name) {
                            Some(name) => {
                                kinds.insert(name.to_owned(), entry.kind);
                            }
                            None => unknown = true,
                        }
                    }
                    true
                })
                .await;
            if let Err(fail) = listed {
                if fail.lost {
                    self.lane.lane.discard();
                }
                return Err(fail);
            }
            listings.folders.insert(parent.clone(), (kinds, unknown));
        }
        match &listings.folders[&parent] {
            (kinds, _) if kinds.contains_key(name) => Ok(kinds.get(name).copied()),
            (_, false) => Ok(None),
            _ => Err(Fail::other(fm_core::t!(net::listing_unsure_not_deleted))),
        }
    }

    async fn delete_one(
        &mut self,
        delete: &Delete,
        done: &mut usize,
        total: usize,
    ) -> std::result::Result<Option<String>, Problem> {
        let item = &delete.item;
        let now = self.check(item).await?;
        // 動手前用上層資料夾的清單確認每一個都不是捷徑；查不到就不動手。
        let top = (item.path.clone(), now.kind == RemoteKind::Folder);
        let mut removed = 0;
        self.gone.clear();
        let result = self
            .remove_all(delete, &top, done, total, &mut removed)
            .await;
        if result.is_err() && top.1 {
            let all = delete.inside.iter().chain([&top]);
            let left = all.filter(|(path, _)| !self.gone.contains(path));
            self.left.extend(left.map(|(path, _)| path.to_string()));
        }
        // 資料夾刪到一半停下來：講清楚刪了多少、還剩下什麼要重新看。
        result.map_err(|problem| match problem {
            _ if !top.1 => problem,
            Problem::Failed(fail) => Fail::new(
                fail.kind,
                fm_core::t!(net::partly_deleted(&fail.message, removed)),
            )
            .into(),
            Problem::Uncertain(message) => {
                Problem::Uncertain(fm_core::t!(net::partly_deleted_unsure(&message, removed)))
            }
            left => left,
        })
    }

    /// 由裡到外刪到 `top` 為止；`removed` 是真的刪掉幾個。
    async fn remove_all(
        &mut self,
        delete: &Delete,
        top: &(RemotePath, bool),
        done: &mut usize,
        total: usize,
        removed: &mut usize,
    ) -> std::result::Result<Option<String>, Problem> {
        let item = &delete.item;
        let mut listings = Listings::default();
        let mut problem: Option<Fail> = None;
        for (path, folder) in delete.inside.iter().chain([top]) {
            if self.cancel.is_cancelled() {
                return Err(Fail::other(fm_core::t!(net::cancelled_partly_deleted)).into());
            }
            if !self
                .confirm(&mut listings, &item.path, path, *folder)
                .await?
            {
                self.gone.insert(path.clone());
                *done += 1;
                continue;
            }
            let session = self.lane.session(&self.shared).await?;
            let result = if *folder {
                session.remove_folder(path).await
            } else {
                session.remove_file(path).await
            };
            match result {
                Ok(()) => {
                    *removed += 1;
                    self.gone.insert(path.clone());
                }
                Err(fail) if fail.kind == fm_core::net::FailKind::NotFound => {
                    self.gone.insert(path.clone());
                }
                Err(fail) if fail.lost => {
                    self.lane.lane.discard();
                    return sure(Err(fail));
                }
                Err(fail) => {
                    problem.get_or_insert(fail);
                }
            }
            *done += 1;
            if done.is_multiple_of(50) || *done == total {
                self.progress(*done, total, path.as_str());
            }
        }
        match problem {
            Some(fail) => {
                Err(Fail::new(fail.kind, fm_core::t!(net::not_all_deleted(&fail.message))).into())
            }
            None => Ok(None),
        }
    }
}

fn refused(source: &str, message: &str) -> ItemReport {
    ItemReport {
        brief: None,
        source: source.to_owned(),
        state: ItemState::Failed {
            message: message.to_owned(),
            kind: Default::default(),
        },
    }
}

fn skipped(source: String) -> ItemReport {
    ItemReport {
        brief: None,
        source,
        state: ItemState::Skipped,
    }
}

async fn changes(run: &mut Run, plan: Plan, decisions: &[Decision]) -> Vec<ItemReport> {
    let mut reports = Vec::new();
    match plan.task {
        Task::CreateFolder(Top::Ready(path)) => {
            let made = async {
                let session = run.session().await?;
                sure(session.make_folder(&path).await)?;
                Ok(Some(path.to_string()))
            }
            .await;
            reports.push(report(path.to_string(), made));
        }
        Task::Rename(Top::Ready((item, to))) => {
            let renamed = run.rename(&item, &to).await;
            reports.push(report(item.path.to_string(), renamed));
        }
        Task::CreateFolder(Top::Refused { source, message })
        | Task::Rename(Top::Refused { source, message }) => {
            reports.push(refused(&source, &message));
        }
        Task::Move { items, into } => {
            let total = items.len();
            for (at, top) in items.iter().enumerate() {
                let report = match top {
                    Top::Refused { source, message } => refused(source, message),
                    Top::Ready(moving) => {
                        let source = moving.item.path.to_string();
                        if run.cancel.is_cancelled() {
                            skipped(source)
                        } else {
                            run.progress(at, total, &source);
                            match run.move_one(moving, &into, &plan.clashes, decisions).await {
                                Some(result) => report(source, result),
                                None => skipped(source),
                            }
                        }
                    }
                };
                reports.push(report);
            }
        }
        Task::Delete(items) => {
            let total = items
                .iter()
                .map(|t| match t {
                    Top::Ready(d) => d.inside.len() + 1,
                    Top::Refused { .. } => 0,
                })
                .sum();
            let mut done = 0;
            for top in &items {
                let report = match top {
                    Top::Refused { source, message } => refused(source, message),
                    Top::Ready(delete) => {
                        let source = delete.item.path.to_string();
                        if run.cancel.is_cancelled() {
                            skipped(source)
                        } else {
                            report(source, run.delete_one(delete, &mut done, total).await)
                        }
                    }
                };
                reports.push(report);
            }
        }
        Task::Upload { .. } | Task::Download { .. } | Task::Copy { .. } => {}
    }
    reports
}

pub async fn run(
    shared: Arc<Shared>,
    host: Arc<Host>,
    id: u64,
    plan: Plan,
    decisions: Vec<Decision>,
    cancel: CancellationToken,
    paused: watch::Receiver<bool>,
) {
    if matches!(
        plan.task,
        Task::Upload { .. } | Task::Download { .. } | Task::Copy { .. }
    ) {
        transfer::run(shared, host, id, plan, decisions, cancel, paused).await;
        return;
    }
    let lane = tokio::select! {
        lane = host.transfer(&shared) => lane,
        () = cancel.cancelled() => Err(Fail::cancelled()),
    };
    let mut left = Vec::new();
    let (items, cancelled) = match lane {
        Ok(mut lane) => {
            // 中途重新連線、正在問密碼時也停得下來。
            lane.stop = cancel.clone();
            let mut run = Run {
                shared: shared.clone(),
                id,
                lane,
                cancel: cancel.clone(),
                gone: HashSet::new(),
                left: Vec::new(),
            };
            let items = changes(&mut run, plan, &decisions).await;
            // 取消可能停在半途，這條線上還有沒收完的回覆。
            if cancel.is_cancelled() {
                run.lane.lane.discard();
            }
            left = std::mem::take(&mut run.left);
            (items, cancel.is_cancelled())
        }
        Err(fail) => {
            let item = ItemReport {
                brief: None,
                source: String::new(),
                state: ItemState::Failed {
                    message: fail.message,
                    kind: fail.kind,
                },
            };
            (vec![item], cancel.is_cancelled())
        }
    };
    shared.send(Event::Finished {
        id,
        items,
        cancelled,
        resumable: false,
        left,
        from_start: false,
    });
}
