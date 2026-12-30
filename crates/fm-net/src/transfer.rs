//! 上傳與下載。先寫 `名稱.<短雜湊>.fmpart`，大小核對過才改成正式名稱；
//! 失敗或取消時原本的檔案不動，半檔留著下次接。
//! 例外是不准改名的伺服器：上傳直接寫正式名稱，沒寫完的刪掉，刪不掉就講出來。

use std::collections::{HashSet, VecDeque};
use std::io::SeekFrom;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fm_core::net::{
    CHECK_SERVER, Decision, Event, FailKind, ItemReport, ItemState, LEFT_PARTIAL, ORIGINAL_GONE,
    Protocol, RemoteKind, RemotePath, UPLOADED_BUT, WorkProgress, ai_text, valid_name,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::engine::Shared;
use crate::local;
use crate::plan::{Node, Origin, Plan, Task, Top};
use crate::pool::{Host, TRANSFER_LINES, TransferLane, lock};
use crate::resume::{Claim, Record, copies_of, copy_key, key, tag};
use crate::run::{Left, Problem, as_seen, free_name, numbered, put_in_place, sure};
use crate::session::{Fail, Result, Session, Writer};

/// 事前沒警告過、所以沒蓋掉原檔時的說法。
const AGAIN: &str = "這台伺服器不能改名，要直接蓋掉原檔請再上傳一次。";
const AGAIN_ONE: &str = "伺服器不准用改名取代這個檔案，原檔沒有動；要直接蓋掉原檔請再上傳一次。";
/// 一次讀寫的大小。
const CHUNK: usize = 256 * 1024;
/// 這個大小以下算小檔，同一條線同時傳好幾個。
const SMALL: u64 = 1 << 20;
const SMALL_AT_ONCE: usize = 8;
/// 上傳接著傳時往回重寫這麼多：在途中的寫入不保證照順序落地。
const OVERLAP: u64 = 1 << 20;
/// 一個項目裡留下的東西超過這麼多個，先寫出還有幾個。
const UNCERTAIN_SHOWN: usize = 5;
const TICK: Duration = Duration::from_millis(250);
/// 刪寫到一半的檔：原本那條線最多等這麼久；取消時總共也只等這麼久
/// （要比引擎結束前等換檔的時間短）。
const CLEAR_FIRST: Duration = Duration::from_secs(10);
/// 沒有取消時，刪半檔（含重新連線）最多等這麼久。
const CLEAR_WAIT: Duration = Duration::from_secs(45);
/// 完成回覆沒收到時，查第二次大小之前等多久。
const RECHECK: Duration = Duration::from_secs(2);

/// 直接上傳沒走完。要不要刪目的檔只看是哪一種。
enum Stop {
    /// 確定不完整或不對（沒送完、伺服器明確回錯、來源變了、大小不同）：刪。
    Wrong(Fail),
    /// 整個檔送完了，但沒辦法確定：不刪。
    Unsure(String),
}

impl From<Fail> for Stop {
    fn from(why: Fail) -> Self {
        Self::Wrong(why)
    }
}

#[derive(Clone)]
enum Place {
    Remote(RemotePath),
    Local(PathBuf),
}

impl Place {
    fn shown(&self) -> String {
        match self {
            Self::Remote(path) => path.to_string(),
            Self::Local(path) => path.display().to_string(),
        }
    }

    fn file_name(&self) -> String {
        match self {
            Self::Remote(path) => path.name().unwrap_or_default().to_owned(),
            Self::Local(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

struct File {
    top: usize,
    from: Origin,
    dest: Place,
    size: u64,
    /// 使用者選了取代時，詢問時看到的舊檔。
    replace: Option<(Option<u64>, Option<i64>)>,
    retried: bool,
    /// 「兩個都留」改了名字：傳好後記下來，接著傳才認得。
    copy: Option<(String, Record)>,
}

#[derive(Default)]
struct Outcome {
    source: String,
    /// 頂層在目的地的位置與名稱。
    now: Option<String>,
    name: String,
    folder: bool,
    refused: Option<String>,
    done: usize,
    skipped: usize,
    failed: usize,
    first: Option<(FailKind, String)>,
    uncertain: Vec<String>,
    /// 同一批給 AI 的說法。
    brief: Vec<String>,
    /// `uncertain` 裡有真的不知道做完沒有的（不只是留下了東西）。
    unsure: bool,
    /// 還沒做到的檔案。
    pending: usize,
}

impl Outcome {
    fn fail(&mut self, kind: FailKind, message: String) {
        self.failed += 1;
        self.first.get_or_insert((kind, message));
    }

    fn keep(&mut self, left: Left) {
        self.uncertain.push(left.message);
        self.brief.push(left.brief);
    }

    fn unsure(&mut self, message: String) {
        self.unsure = true;
        self.brief.push(message.clone());
        self.uncertain.push(message);
    }

    /// 給 AI 的說法：只有留下東西或不確定時才有，跟 `state` 講的是同一件事。
    fn for_ai(&self) -> Option<String> {
        if self.refused.is_some() || self.brief.is_empty() {
            return None;
        }
        let notices = self.brief.join(" ");
        Some(match &self.first {
            None => format!("{}{notices}", self.unfinished()),
            Some((kind, first)) => format!(
                "有 {} 個項目沒有成功。第一個原因：{} 另外：{notices}",
                self.failed,
                ai_text(*kind, first)
            ),
        })
    }

    /// 取消時還有沒輪到的檔：整則不能用「已經傳好了」開頭，會被當成整個都傳好。
    fn unfinished(&self) -> &'static str {
        let notices_only = !self.uncertain.is_empty()
            && self.uncertain.iter().all(|m| m.starts_with(UPLOADED_BUT));
        if self.pending > 0 && self.first.is_none() && notices_only {
            "已取消，只完成一部分。"
        } else {
            ""
        }
    }

    fn state(&self) -> ItemState {
        if let Some(message) = &self.refused {
            return ItemState::Failed {
                message: message.clone(),
                kind: FailKind::Other,
            };
        }
        if !self.uncertain.is_empty() {
            // 寫出舊檔名稱的排前面；「已經傳好了」的排最後，整則才不會被當成都傳好了。
            let mut all: Vec<&str> = self.uncertain.iter().map(String::as_str).collect();
            all.sort_by_key(|m| (m.starts_with(UPLOADED_BUT), !m.contains(".fmold")));
            let (first, rest) = all.split_at(all.len().min(UNCERTAIN_SHOWN));
            let mut message = first.join(" ");
            if !rest.is_empty() {
                message.push_str(&format!(" 還有 {} 個：{}", rest.len(), rest.join(" ")));
            }
            // 同一個資料夾裡還有失敗的：失敗與原因不能被蓋掉。
            if let Some((kind, first)) = &self.first {
                let message = format!(
                    "有 {} 個項目沒有成功。第一個原因：{first} 另外：{message}",
                    self.failed
                );
                return ItemState::Failed {
                    message,
                    kind: *kind,
                };
            }
            let message = format!("{}{message}", self.unfinished());
            return if self.unsure {
                ItemState::Uncertain { message }
            } else {
                ItemState::Failed {
                    message,
                    kind: FailKind::Other,
                }
            };
        }
        if let Some((kind, first)) = &self.first {
            let message = if self.folder {
                format!("有 {} 個項目沒有成功。第一個原因：{first}", self.failed)
            } else {
                first.clone()
            };
            return ItemState::Failed {
                message,
                kind: *kind,
            };
        }
        if self.pending > 0 {
            return if self.done > 0 {
                ItemState::Failed {
                    message: "已取消，只完成一部分。".into(),
                    kind: FailKind::Cancelled,
                }
            } else {
                ItemState::Skipped
            };
        }
        if self.done == 0 && self.skipped > 0 {
            return ItemState::Skipped;
        }
        ItemState::Done {
            now: self.now.clone(),
        }
    }
}

struct Job {
    /// 協定、主機、埠、帳號。
    server: String,
    ftp: bool,
    shared: Arc<Shared>,
    host: Arc<Host>,
    id: u64,
    site: String,
    upload: bool,
    into: String,
    cancel: CancellationToken,
    large: Mutex<VecDeque<File>>,
    small: Mutex<VecDeque<File>>,
    outcomes: Mutex<Vec<Outcome>>,
    bytes: AtomicU64,
    bytes_total: u64,
    files: AtomicUsize,
    files_total: AtomicUsize,
    current: Mutex<String>,
    note: Mutex<Option<String>>,
    /// 事前警告過「取代會直接蓋掉」的資料夾。
    warned: HashSet<RemotePath>,
    /// 這次有直接上傳的。
    direct_used: AtomicBool,
    /// 正在直接蓋掉原檔的有幾個。
    overwriting: AtomicUsize,
    /// 寫好了、還沒記進續傳紀錄的另一份。
    copies: Mutex<Vec<(String, Record)>>,
}

/// 活著的時候算一個。
struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) async fn cancellable<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Fail::cancelled()),
        result = work => result,
    }
}

fn local_fail(error: std::io::Error) -> Fail {
    Fail::other(local::explain(&error))
}

/// 刪掉 `path`，回它是不是已經不在了；`None` 是這條線斷了，不知道。
async fn removed(session: &mut Box<dyn Session>, path: &RemotePath) -> Option<bool> {
    match session.remove_file(path).await {
        Ok(()) => Some(true),
        Err(fail) if fail.lost => None,
        Err(_) => match session.stat(path).await {
            Ok(found) => Some(found.is_none()),
            Err(fail) if fail.lost => None,
            Err(_) => Some(false),
        },
    }
}

/// 打開本機半檔，只分享讀取：別的視窗正在寫就開不起來，也刪不掉它。
/// `resume` 是可以接著傳時的來源大小；回傳檔案與起點。
fn open_part(part: &Path, resume: Option<u64>) -> Result<(std::fs::File, u64)> {
    const SHARE_READ: u32 = 1;
    const BUSY: i32 = 32;
    match std::fs::symlink_metadata(part) {
        Ok(meta) if meta.is_dir() => {
            return Err(Fail::other("暫存檔的名稱被一個資料夾占住了。"));
        }
        // 連結只刪掉它本身，不寫進它指的地方。
        Ok(meta) if !meta.is_file() => std::fs::remove_file(part).map_err(local_fail)?,
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(SHARE_READ)
        .open(part)
        .map_err(|e| {
            if e.raw_os_error() == Some(BUSY) {
                Fail::other("另一個視窗或程式正在寫這個檔案的暫存檔，沒有動它。")
            } else {
                local_fail(e)
            }
        })?;
    let length = file.metadata().map_err(local_fail)?.len();
    let offset = if resume.is_some_and(|size| length <= size) {
        length
    } else {
        file.set_len(0).map_err(local_fail)?;
        0
    };
    std::io::Seek::seek(&mut file, SeekFrom::Start(offset)).map_err(local_fail)?;
    Ok((file, offset))
}

impl Job {
    fn direction(&self) -> &'static str {
        if self.upload { "up" } else { "down" }
    }

    fn top_key(&self, source: &str) -> String {
        key(&["top", &self.site, self.direction(), source, &self.into])
    }

    fn remember_top(&self, outcome: &Outcome) {
        self.shared.resume.put(
            self.top_key(&outcome.source),
            Record {
                name: outcome.name.clone(),
                ..Default::default()
            },
        );
    }

    fn copies_of(&self, top: &str) -> String {
        copies_of(&self.site, self.direction(), &self.into, top)
    }

    fn save_copies(&self) {
        let new = std::mem::take(&mut *lock(&self.copies));
        self.shared.resume.put_all(new);
    }

    fn part_key(&self, source: &str, dest: &str) -> String {
        key(&["part", &self.server, self.direction(), source, dest])
    }

    fn progress(&self, speed: u64) {
        self.shared.send(Event::Progress {
            id: self.id,
            progress: WorkProgress {
                items_done: self.files.load(Ordering::Relaxed),
                items_total: self.files_total.load(Ordering::Relaxed),
                bytes_done: self.bytes.load(Ordering::Relaxed),
                bytes_total: self.bytes_total,
                bytes_per_second: speed,
                current: lock(&self.current).clone(),
                note: lock(&self.note).clone(),
                direct: self.direct_used.load(Ordering::Relaxed),
                overwriting: self.overwriting.load(Ordering::Relaxed) > 0,
            },
        });
    }

    /// `sent` 記這一個檔案算了多少，重做時扣回去。
    fn count(&self, sent: &mut u64, amount: u64) {
        *sent += amount;
        self.bytes.fetch_add(amount, Ordering::Relaxed);
        if lock(&self.note).is_some() {
            *lock(&self.note) = None;
        }
    }

    /// 佔住目的地；另一個傳輸（含別的視窗）正在寫同一個就不做。
    /// 下載寫的是本機檔，不分是哪一台主機來的。
    fn claim(&self, dest: &str) -> Result<Claim> {
        let server = if self.upload { &self.server } else { "" };
        self.shared
            .resume
            .claim(&[self.direction(), server, dest])
            .ok_or_else(|| Fail::other("另一個傳輸正在寫這個目的地，等它做完再按「繼續」。"))
    }

    /// 半檔名：來源換版本、換主機、換目的地都是另一個名稱，不會接到別人的。
    fn part_name(&self, source: &str, size: u64, modified: Option<i64>, dest: &str) -> String {
        let name = if self.upload {
            dest.rsplit('/').next().unwrap_or_default()
        } else {
            Path::new(dest)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
        };
        let tag = tag(&[
            self.direction(),
            &self.server,
            source,
            &size.to_string(),
            &modified.map_or_else(|| "?".into(), |m| m.to_string()),
            dest,
        ]);
        local::part_name(name, &tag)
    }

    /// 同一個來源與目的地以前留下、現在不會再用的那一個半檔名。
    fn stale(&self, record_key: &str, current: &str) -> Option<String> {
        self.shared
            .resume
            .get(record_key)
            .map(|r| r.name)
            .filter(|old| old != current && old.ends_with(".fmpart") && valid_name(old))
    }

    async fn upload(
        &self,
        session: &mut Box<dyn Session>,
        file: &File,
        source: &Path,
        dest: &RemotePath,
        sent: &mut u64,
    ) -> std::result::Result<(), Problem> {
        let cancel = &self.cancel;
        let meta = tokio::fs::symlink_metadata(source)
            .await
            .map_err(local_fail)?;
        if !meta.is_file() {
            return Err(Fail::other("本機的來源已經不是一般檔案了。").into());
        }
        let size = meta.len();
        let modified = meta.modified().ok().and_then(local::seconds);
        let shown = source.display().to_string();
        let name = self.part_name(&shown, size, modified, dest.as_str());
        let parent = dest
            .parent()
            .ok_or_else(|| Fail::other("這個名稱不能用。"))?;
        let part = parent
            .join(&name)
            .ok_or_else(|| Fail::other("這個名稱不能用。"))?;
        let _claim = self.claim(dest.as_str())?;
        let record_key = self.part_key(&shown, dest.as_str());
        let record = Record {
            size,
            modified: modified.unwrap_or_default(),
            name: name.clone(),
        };
        // 續傳紀錄對得上才證明半檔是這台建的；拿不到修改時間就認不出來源版本。
        let ours =
            modified.is_some() && self.shared.resume.get(&record_key) == Some(record.clone());
        let own = file.replace.is_some() && self.host.must_overwrite(dest);
        let direct = cancellable(cancel, self.host.direct(session, &parent)).await?;
        if direct || own {
            self.direct_used.store(true, Ordering::Relaxed);
            // 使用者選取代時還不知道這台不能改名：不可以就這樣蓋掉。
            if file.replace.is_some()
                && !self.warned.contains(&parent)
                && !self.warned.contains(dest)
            {
                // 不是這台建的半檔可能是別台電腦正在傳的，不可以刪。
                // 沒建過（或已經不在）的就不去刪，也不說留下了。
                let part = match ours {
                    true if matches!(session.stat(&part).await, Ok(Some(_))) => Some(&part),
                    _ => None,
                };
                let why = if direct { AGAIN } else { AGAIN_ONE };
                return Err(self.not_replaced(session, part, &record_key, why).await);
            }
            return self
                .upload_direct(session, file, source, dest, size, modified, sent)
                .await;
        }
        if let Some(old) = self.stale(&record_key, &name).and_then(|n| parent.join(&n)) {
            let found = cancellable(cancel, session.stat(&old)).await?;
            if found.is_some_and(|s| s.kind != RemoteKind::Folder) {
                // 刪不掉只是多留一份半檔。
                if let Err(fail) = session.remove_file(&old).await
                    && fail.lost
                {
                    return Err(fail.into());
                }
            }
        }
        let mut offset = 0;
        if cancellable(cancel, session.stat(&part)).await?.is_some() {
            let there = match cancellable(cancel, session.stat_sure(&part)).await {
                Ok(there) => there,
                // 清單不列點開頭檔的伺服器認不出半檔是不是捷徑：刪掉重傳（只刪它本身）。
                Err(fail)
                    if !fail.lost && !cancel.is_cancelled() && record.name.starts_with('.') =>
                {
                    None
                }
                Err(fail) => return Err(fail.into()),
            };
            match there.as_ref().map(|s| s.kind) {
                Some(RemoteKind::Folder) => {
                    return Err(Fail::other("暫存檔的名稱被一個資料夾占住了。").into());
                }
                Some(RemoteKind::File) if ours => {
                    let have = there.and_then(|s| s.size).filter(|&s| s <= size);
                    // SFTP 可以從任何位置寫，往回重寫一段比較保險；FTP 只能接在最後面。
                    offset = match have {
                        Some(have) if self.ftp => have,
                        Some(have) => have.saturating_sub(OVERLAP),
                        None => 0,
                    };
                }
                // 連結要刪掉而不是寫進去（只刪連結本身）。
                _ => {}
            }
            if offset == 0 {
                cancellable(cancel, session.remove_file(&part)).await?;
            }
        }
        if size > SMALL {
            self.shared.resume.put(record_key.clone(), record.clone());
        } else {
            self.shared.resume.remove(&record_key);
        }
        loop {
            let before = *sent;
            let wrote = self
                .send_part(session, source, &part, offset, size, sent)
                .await;
            match wrote {
                Ok(None) => break,
                // 傳完了卻核對不了：不改名、不刪、不重傳，也不算這台不能改名。
                Ok(Some(why)) => {
                    return Err(Problem::left(
                        None,
                        format!("檔案傳完了，但{why}，沒有換成正式名稱：{part}"),
                    ));
                }
                // FTP 接不上（伺服器不准 APPE、大小對不起來）：刪掉自己的半檔，從頭傳一次。
                Err(fail) if self.ftp && offset > 0 && !fail.lost && !cancel.is_cancelled() => {
                    self.bytes.fetch_sub(*sent - before, Ordering::Relaxed);
                    *sent = before;
                    offset = 0;
                    cancellable(cancel, session.remove_file(&part)).await?;
                }
                Err(fail) => return Err(fail.into()),
            }
        }
        let after = tokio::fs::metadata(source).await.map_err(local_fail)?;
        if after.len() != size || after.modified().ok().and_then(local::seconds) != modified {
            // 半檔接不下去了：刪掉。刪不掉就記著，下次由 `stale` 清。
            match cancellable(cancel, session.remove_file(&part)).await {
                Ok(()) => self.shared.resume.remove(&record_key),
                Err(_) => self.shared.resume.put(record_key, record),
            }
            return Err(Fail::other("上傳途中本機的檔案改變了，沒有換掉伺服器上的檔案。").into());
        }
        if let Some(modified) = modified {
            cancellable(cancel, session.set_modified(&part, modified)).await?;
        }
        if cancel.is_cancelled() {
            return Err(Fail::cancelled().into());
        }
        // 取代：新檔沿用原檔的權限（例如可執行）。設不成不影響結果。
        if file.replace.is_some() {
            cancellable(cancel, session.keep_mode(dest, &part)).await?;
        }
        // 第一個改名之前還可以取消；舊檔改名之後要做到底。
        let busy = self.shared.committing();
        let mut refused = false;
        let placed = put_in_place(session, &part, dest, file.replace, cancel, &mut refused).await;
        let problem = match placed {
            Ok(kept) => {
                self.shared.resume.remove(&record_key);
                return match kept {
                    None => Ok(()),
                    Some(kept) => Err(Problem::left(
                        None,
                        format!("{UPLOADED_BUT}但舊檔的備份刪不掉，伺服器上還留著：{kept}"),
                    )),
                };
            }
            Err(problem) => problem,
        };
        // 沒先試出來、改名或取代的指令才被擋。取代時原檔本來就在。
        let refused = refused
            && matches!(&problem, Problem::Failed(fail)
                if !fail.lost && matches!(fail.kind, FailKind::Denied | FailKind::Unsupported));
        if !refused {
            return Err(problem);
        }
        // 改名被拒之後任何一步做不下去，都要寫出暫存檔在哪。
        let may_be_left = |why: Fail, at: String| {
            Problem::left(Some(&why), format!("伺服器上可能還留著暫存檔：{at}"))
        };
        let rename_refused = async {
            if file.replace.is_none() && cancellable(cancel, session.stat(dest)).await?.is_some() {
                return Ok::<_, Fail>(false);
            }
            Ok(cancellable(cancel, session.stat(&part)).await?.is_some())
        }
        .await;
        match rename_refused {
            Ok(true) => {}
            Ok(false) => return Err(problem),
            Err(fail) => return Err(may_be_left(fail, part.to_string())),
        }
        // 取代被拒可能只是那一個檔不准動（例如別人的）：自己的暫存檔改得了名，就只記這個檔。
        if file.replace.is_some()
            && let Some(other) = parent.join(&local::part_name(
                dest.name().unwrap_or_default(),
                &tag(&["probe", &name]),
            ))
        {
            match cancellable(cancel, session.rename(&part, &other)).await {
                Ok(()) => {
                    self.host.found_no_replace(dest);
                    return Err(self
                        .not_replaced(session, Some(&other), &record_key, AGAIN_ONE)
                        .await);
                }
                Err(fail) if fail.lost || cancel.is_cancelled() => {
                    return Err(may_be_left(fail, format!("{part} 或 {other}")));
                }
                Err(_) => {}
            }
        }
        self.host.found_no_rename(&self.shared, &parent);
        self.direct_used.store(true, Ordering::Relaxed);
        if file.replace.is_some() && !self.warned.contains(&parent) {
            return Err(self
                .not_replaced(session, Some(&part), &record_key, AGAIN)
                .await);
        }
        let cleared = self.clear(session, &part, true).await == Some(true);
        self.shared.resume.remove(&record_key);
        drop(busy);
        self.bytes.fetch_sub(*sent, Ordering::Relaxed);
        *sent = 0;
        let again = self
            .upload_direct(session, file, source, dest, size, modified, sent)
            .await;
        if cleared {
            return again;
        }
        let left = format!("暫存檔刪不掉，伺服器上還留著：{part}");
        Err(match again {
            Ok(()) => Problem::left(None, format!("{UPLOADED_BUT}但{left}")),
            Err(Problem::Failed(fail)) => Problem::left(Some(&fail), left),
            Err(Problem::Uncertain(message)) => Problem::left(None, format!("{message} {left}")),
            Err(Problem::Left(first)) => Problem::Left(Left {
                message: format!("{} {left}", first.message),
                brief: format!("{} {left}", first.brief),
                kind: first.kind,
            }),
        })
    }

    /// 事前沒警告過就不蓋掉原檔：這個檔算沒傳，`part`（自己的暫存檔）清掉。
    async fn not_replaced(
        &self,
        session: &mut Box<dyn Session>,
        part: Option<&RemotePath>,
        record_key: &str,
        why: &str,
    ) -> Problem {
        let Some(part) = part else {
            return Fail::other(why).into();
        };
        let cleared = self.clear(session, part, true).await == Some(true);
        self.shared.resume.remove(record_key);
        if cleared {
            Fail::other(why).into()
        } else {
            Problem::left(None, format!("{why}暫存檔刪不掉，伺服器上還留著：{part}"))
        }
    }

    /// 不能改名的伺服器：直接寫正式名稱。不接著傳；沒寫完就刪掉，刪不掉要講出來。
    #[allow(clippy::too_many_arguments)]
    async fn upload_direct(
        &self,
        session: &mut Box<dyn Session>,
        file: &File,
        source: &Path,
        dest: &RemotePath,
        size: u64,
        modified: Option<i64>,
        sent: &mut u64,
    ) -> std::result::Result<(), Problem> {
        let cancel = &self.cancel;
        let there = cancellable(cancel, session.stat_sure(dest)).await?;
        let replace = match (there, file.replace) {
            (None, _) => false,
            (Some(there), Some(seen)) => {
                as_seen(&there, seen)?;
                // 寫進連結會改到它指的那個檔。
                if there.kind == RemoteKind::Link {
                    return Err(
                        Fail::other("要取代的是捷徑連結，這台伺服器不能改名，沒有取代。").into(),
                    );
                }
                true
            }
            (Some(_), None) => {
                return Err(Fail::other("目的地出現同名的項目，沒有覆蓋。").into());
            }
        };
        if cancel.is_cancelled() {
            return Err(Fail::cancelled().into());
        }
        let mut asked = false;
        let mut opened = false;
        // 到這個檔處理完（含清掉半檔）為止都算「正在蓋掉原檔」。
        let _overwriting = replace.then(|| Counted::new(&self.overwriting));
        let wrote = async {
            let mut input = tokio::fs::File::open(source).await.map_err(local_fail)?;
            if cancel.is_cancelled() {
                return Err(Fail::cancelled().into());
            }
            asked = true;
            let mut output = if replace {
                cancellable(cancel, session.overwriter(dest)).await?
            } else {
                cancellable(cancel, session.writer(dest, 0)).await?
            };
            opened = true;
            let written = self.pump(&mut input, &mut output, size, sent).await?;
            // 重連後查過大小了。
            let mut confirmed = false;
            if let Err(why) = cancellable(cancel, output.finish()).await {
                // 沒送完、或伺服器明確回錯（例如硬碟滿）。
                if written != size || !(why.lost || cancel.is_cancelled()) {
                    return Err(why.into());
                }
                // 取消的不重連。
                if cancel.is_cancelled() || !self.arrived(session, dest, size).await {
                    return Err(Stop::Unsure(
                        "檔案已經傳完，但沒收到伺服器的完成回覆，還沒核對".to_owned(),
                    ));
                }
                confirmed = true;
            }
            if written != size {
                return Err(Fail::other("伺服器上的大小跟本機對不上。").into());
            }
            // 到這裡整個檔伺服器都收下了：只有確定不對才清掉，查不到、取消都不刪。
            match tokio::fs::metadata(source).await {
                Ok(after)
                    if after.len() != size
                        || after.modified().ok().and_then(local::seconds) != modified =>
                {
                    return Err(Fail::other("上傳途中本機的檔案改變了。").into());
                }
                Ok(_) => {}
                Err(why) => {
                    return Err(Stop::Unsure(format!(
                        "檔案已經傳完，但本機的來源讀不到，沒辦法核對（{}）",
                        local::explain(&why).trim_end_matches('。')
                    )));
                }
            }
            if confirmed {
                return Ok(());
            }
            let unsure = match cancellable(cancel, session.stat(dest)).await {
                Ok(None) => "檔案已經傳完，但在伺服器上看不到它，可能已經被收走".to_owned(),
                Ok(Some(there)) => match there.size {
                    Some(there) if there != size => {
                        return Err(Fail::other("伺服器上的大小跟本機對不上。").into());
                    }
                    Some(_) => return Ok(()),
                    None => "檔案已經傳完，但伺服器沒有回大小，沒辦法核對".to_owned(),
                },
                Err(_) if cancel.is_cancelled() => "檔案已經傳完，還沒核對（已取消）".to_owned(),
                // 只准上傳的伺服器常常不准查詢；斷線、逾時也一樣。
                Err(why) => format!(
                    "檔案已經傳完，但沒辦法在伺服器上核對（{}）",
                    why.message.trim_end_matches('。')
                ),
            };
            Err(Stop::Unsure(unsure))
        }
        .await;
        // 能不能刪目的檔只看這裡：只有 `Stop::Wrong` 往下走到清理。
        let why = match wrote {
            Ok(()) => {
                // 內容已經核對過；時間設不成只是時間不同。
                if let Some(modified) = modified {
                    let _ = cancellable(cancel, session.set_modified(dest, modified)).await;
                }
                return Ok(());
            }
            // 伺服器可能已經收下整個檔：不能刪，也不能說成功或失敗。
            Err(Stop::Unsure(why)) => {
                return Err(Problem::Uncertain(format!("{why}；{CHECK_SERVER}{dest}")));
            }
            Err(Stop::Wrong(why)) => why,
        };
        if !opened {
            if !asked || (!why.lost && !cancel.is_cancelled()) {
                return Err(why.into());
            }
            // 開檔的回覆沒收到：不確定是不是自己建的（或原檔清空了沒），不能動手刪。
            let unsure = if replace {
                "不確定伺服器上的原檔有沒有被清空。"
            } else {
                "不確定伺服器上有沒有建立這個檔案，沒有刪任何東西。"
            };
            return Err(Problem::left(
                Some(&why),
                format!("{unsure}{CHECK_SERVER}{dest}"),
            ));
        }
        let _busy = self.shared.committing();
        let cleared = self.clear(session, dest, false).await;
        let original = if replace {
            format!(" {ORIGINAL_GONE}{dest}")
        } else {
            String::new()
        };
        match cleared {
            Some(true) if replace => {
                Err(Problem::left(Some(&why), format!("{ORIGINAL_GONE}{dest}")))
            }
            Some(true) => Err(why.into()),
            Some(false) => Err(Problem::left(
                Some(&why),
                format!("{LEFT_PARTIAL}{dest}{original}"),
            )),
            None => Err(Problem::left(
                Some(&why),
                format!("不確定有沒有清掉，{CHECK_SERVER}{dest}{original}"),
            )),
        }
    }

    /// 整個檔送完、完成回覆沒收到（傳大檔時閒著的控制連線常被防火牆切掉）：換一條線
    /// 看大小，一樣就是收到了，`session` 換成新的那一條。查不到或還不一樣回 `false`。
    async fn arrived(&self, session: &mut Box<dyn Session>, path: &RemotePath, size: u64) -> bool {
        let cancel = &self.cancel;
        for again in [false, true] {
            if again {
                let wait = async {
                    tokio::time::sleep(RECHECK).await;
                    Ok(())
                };
                if cancellable(cancel, wait).await.is_err() {
                    break;
                }
            }
            let Ok(mut fresh) = cancellable(cancel, self.host.another(&self.shared, true)).await
            else {
                continue;
            };
            let there = cancellable(cancel, fresh.stat(path)).await;
            if there.is_ok_and(|s| s.is_some_and(|s| s.size == Some(size))) {
                *session = fresh;
                return true;
            }
        }
        false
    }

    /// 刪掉寫到一半的檔。`Some(true)` 表示它已經不在了；`None` 是時限內沒有結果。
    /// 取消（含停止並關閉）之後最多再花 `CLEAR_FIRST`：引擎結束前等得到這個結果。
    /// `clean`：原本那條線沒有傳到一半的東西，可以先用它。
    async fn clear(
        &self,
        session: &mut Box<dyn Session>,
        dest: &RemotePath,
        clean: bool,
    ) -> Option<bool> {
        let cancelled = self.cancel.is_cancelled();
        let work = async {
            // FTP 傳到一半的控制連線還有沒收完的回覆，一定要換一條。
            // 取消時原本那條線只用一半的時間，留一半換線再試。
            let first = if cancelled {
                CLEAR_FIRST / 2
            } else {
                CLEAR_FIRST
            };
            if (!self.ftp || clean)
                && let Ok(Some(gone)) = tokio::time::timeout(first, removed(session, dest)).await
            {
                return gone;
            }
            let Ok(mut fresh) = self.host.another(&self.shared, !cancelled).await else {
                return false;
            };
            let gone = removed(&mut fresh, dest).await;
            *session = fresh;
            gone == Some(true)
        };
        let stopped = async {
            self.cancel.cancelled().await;
            tokio::time::sleep(CLEAR_FIRST).await;
        };
        tokio::select! {
            gone = work => Some(gone),
            () = stopped => None,
            () = tokio::time::sleep(CLEAR_WAIT) => None,
        }
    }

    /// 把 `input` 剩下的內容寫出去，回寫了多少。
    async fn pump(
        &self,
        input: &mut tokio::fs::File,
        output: &mut Box<dyn Writer>,
        size: u64,
        sent: &mut u64,
    ) -> Result<u64> {
        let cancel = &self.cancel;
        let mut buffer = vec![0; CHUNK.min(usize::try_from(size).unwrap_or(CHUNK).max(1))];
        let mut written = 0;
        loop {
            let read = input.read(&mut buffer).await.map_err(local_fail)?;
            if read == 0 {
                return Ok(written);
            }
            cancellable(cancel, output.write(&buffer[..read])).await?;
            written += read as u64;
            self.count(sent, read as u64);
        }
    }

    /// 從 `offset` 起把來源寫進半檔，寫完核對大小。回原因：寫完了但核對不了。
    async fn send_part(
        &self,
        session: &mut Box<dyn Session>,
        source: &Path,
        part: &RemotePath,
        offset: u64,
        size: u64,
        sent: &mut u64,
    ) -> Result<Option<String>> {
        let cancel = &self.cancel;
        let mut input = tokio::fs::File::open(source).await.map_err(local_fail)?;
        input
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(local_fail)?;
        let mut output = cancellable(cancel, session.writer(part, offset)).await?;
        self.count(sent, offset);
        let written = offset + self.pump(&mut input, &mut output, size, sent).await?;
        if let Err(why) = cancellable(cancel, output.finish()).await {
            // 同直接上傳：伺服器收到了就接著核對、改名，不重傳。
            let whole = written == size && why.lost && !cancel.is_cancelled();
            if !(whole && self.arrived(session, part, size).await) {
                return Err(why);
            }
        }
        let there = match cancellable(cancel, session.stat(part)).await {
            Ok(None) if written == size => {
                return Ok(Some("在伺服器上看不到暫存檔".into()));
            }
            Ok(there) => there,
            // 斷線照舊重連接著傳。
            Err(why) if why.lost || cancel.is_cancelled() => return Err(why),
            Err(why) => {
                let why = why.message.trim_end_matches('。');
                return Ok(Some(format!("沒辦法在伺服器上核對暫存檔（{why}）")));
            }
        };
        if written != size || there.and_then(|s| s.size) != Some(size) {
            return Err(Fail::other(
                "伺服器上的大小跟本機對不上，沒有換掉原本的檔案。",
            ));
        }
        Ok(None)
    }

    async fn download(
        &self,
        session: &mut Box<dyn Session>,
        file: &File,
        source: &RemotePath,
        dest: &Path,
        sent: &mut u64,
    ) -> std::result::Result<(), Problem> {
        let cancel = &self.cancel;
        let there = cancellable(cancel, session.stat(source))
            .await?
            .filter(|s| s.kind == RemoteKind::File)
            .ok_or_else(|| Fail::other("伺服器上的來源不見了或不是一般檔案了。"))?;
        let size = there.size.unwrap_or(file.size);
        let shown = dest.display().to_string();
        let name = self.part_name(source.as_str(), size, there.modified, &shown);
        let part = dest.with_file_name(&name);
        let _claim = self.claim(&shown.to_uppercase())?;
        let record_key = self.part_key(source.as_str(), &shown);
        if let Some(old) = self.stale(&record_key, &name) {
            // 另一個視窗開著它就刪不掉，那就留著。
            let _ = tokio::fs::remove_file(dest.with_file_name(old)).await;
        }
        let record = Record {
            size,
            modified: there.modified.unwrap_or_default(),
            name,
        };
        let ours =
            there.modified.is_some() && self.shared.resume.get(&record_key) == Some(record.clone());
        let (output, offset) = open_part(&part, ours.then_some(size))?;
        if size > SMALL && there.modified.is_some() {
            self.shared.resume.put(record_key.clone(), record);
        } else {
            self.shared.resume.remove(&record_key);
        }
        let mut input = cancellable(cancel, session.reader(source, offset)).await?;
        let mut output = tokio::fs::File::from_std(output);
        self.count(sent, offset);
        let mut buffer = vec![0; CHUNK.min(usize::try_from(size).unwrap_or(CHUNK).max(1))];
        let mut written = offset;
        let copied: std::result::Result<(), Problem> = async {
            loop {
                let read = cancellable(cancel, input.read(&mut buffer)).await?;
                if read == 0 {
                    return Ok(());
                }
                output
                    .write_all(&buffer[..read])
                    .await
                    .map_err(local_fail)?;
                written += read as u64;
                self.count(sent, read as u64);
            }
        }
        .await;
        // 出錯也要把已經收到的寫進磁碟，下次才接得上。
        let flushed = output.flush().await.map_err(local_fail);
        copied?;
        flushed?;
        cancellable(cancel, input.finish()).await?;
        let after = cancellable(cancel, session.stat(source)).await?;
        let on_disk = output.metadata().await.map_err(local_fail)?.len();
        if written != size
            || on_disk != size
            || after.is_none_or(|a| a.size != Some(size) || a.modified != there.modified)
        {
            drop(output);
            self.shared.resume.remove(&record_key);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(Fail::other("下載途中來源改變了，請重新下載。").into());
        }
        let output = output.into_std().await;
        if let Some(time) = there.modified.and_then(local::time_of) {
            // 設不成只是時間不同。
            let _ = output.set_modified(time);
        }
        drop(output);
        if cancel.is_cancelled() {
            return Err(Fail::cancelled().into());
        }
        let _busy = self.shared.committing();
        self.place_local(&part, dest, size, file.replace).await?;
        self.shared.resume.remove(&record_key);
        Ok(())
    }

    async fn place_local(
        &self,
        part: &Path,
        dest: &Path,
        size: u64,
        replace: Option<(Option<u64>, Option<i64>)>,
    ) -> Result<()> {
        let (part, dest, bin) = (
            part.to_path_buf(),
            dest.to_path_buf(),
            self.shared.bin.clone(),
        );
        tokio::task::spawn_blocking(move || {
            if std::fs::symlink_metadata(&part).map_err(local_fail)?.len() != size {
                return Err(Fail::other("暫存檔被別的程式改過，沒有換掉原本的檔案。"));
            }
            if let Ok(there) = std::fs::symlink_metadata(&dest) {
                let Some(seen) = replace else {
                    return Err(Fail::other("目的地出現同名的項目，沒有覆蓋。"));
                };
                let now = (
                    Some(there.len()),
                    there.modified().ok().and_then(local::seconds),
                );
                if !there.is_file() || now != seen {
                    return Err(Fail::other("要取代的檔案在詢問之後又變了，沒有取代。"));
                }
                bin.recycle(&dest).map_err(|why| {
                    Fail::other(format!("舊檔進不了資源回收筒，所以沒有取代。{why}"))
                })?;
            }
            // 不覆蓋的改名：這一瞬間多出同名檔就失敗。
            local::rename_keeping(&part, &dest).map_err(local_fail)
        })
        .await
        .unwrap_or_else(|_| Err(Fail::other("改名時發生內部錯誤。")))
    }

    async fn one(
        &self,
        session: &mut Box<dyn Session>,
        file: &File,
    ) -> std::result::Result<(), (Problem, u64)> {
        *lock(&self.current) = file.from.shown();
        let mut sent = 0;
        let result = match (&file.from, &file.dest) {
            (Origin::Local(source), Place::Remote(dest)) => {
                self.upload(session, file, source, dest, &mut sent).await
            }
            (Origin::Remote(source), Place::Local(dest)) => {
                self.download(session, file, source, dest, &mut sent).await
            }
            _ => Err(Fail::other("傳輸方向不對。").into()),
        };
        result.map_err(|problem| (problem, sent))
    }

    /// 記下一個檔案的結果。回 `true` 表示放回佇列重做。
    fn settle(&self, mut file: File, result: std::result::Result<(), (Problem, u64)>) -> bool {
        let top = file.top;
        match result {
            Ok(()) => {
                lock(&self.copies).extend(file.copy.take());
                self.files.fetch_add(1, Ordering::Relaxed);
                let mut outcomes = lock(&self.outcomes);
                outcomes[top].done += 1;
                outcomes[top].pending -= 1;
            }
            Err((problem, sent)) => {
                self.bytes.fetch_sub(sent, Ordering::Relaxed);
                let kept = matches!(problem, Problem::Uncertain(_) | Problem::Left(_));
                if self.cancel.is_cancelled() && !kept {
                    return false;
                }
                match problem {
                    Problem::Failed(fail) if fail.lost && !file.retried => {
                        file.retried = true;
                        *lock(&self.note) = Some("連線中斷，正在重新連線…".into());
                        self.queue(file, true);
                        return true;
                    }
                    Problem::Failed(fail) => {
                        let mut outcomes = lock(&self.outcomes);
                        outcomes[top].fail(fail.kind, fail.message);
                        outcomes[top].pending -= 1;
                    }
                    Problem::Uncertain(message) => {
                        let mut outcomes = lock(&self.outcomes);
                        outcomes[top].unsure(message);
                        outcomes[top].pending -= 1;
                    }
                    Problem::Left(left) => {
                        let mut outcomes = lock(&self.outcomes);
                        outcomes[top].keep(left);
                        outcomes[top].pending -= 1;
                    }
                }
            }
        }
        false
    }

    fn queue(&self, file: File, first: bool) {
        let queue = if file.size <= SMALL {
            &self.small
        } else {
            &self.large
        };
        if first {
            lock(queue).push_front(file);
        } else {
            lock(queue).push_back(file);
        }
    }

    fn next(&self, small_first: bool) -> Option<File> {
        let (a, b) = if small_first {
            (&self.small, &self.large)
        } else {
            (&self.large, &self.small)
        };
        let first = lock(a).pop_front();
        first.or_else(|| lock(b).pop_front())
    }

    fn waiting(&self) -> bool {
        !lock(&self.small).is_empty() || !lock(&self.large).is_empty()
    }
}

/// 一條傳輸線：大檔一次一個，小檔一次最多 8 個。
async fn worker(job: Arc<Job>, small_first: bool) -> Result<()> {
    if !job.waiting() {
        return Ok(());
    }
    let mut lane = cancellable(&job.cancel, job.host.transfer(&job.shared)).await?;
    lane.stop = job.cancel.clone();
    while !job.cancel.is_cancelled() {
        let Some(file) = job.next(small_first) else {
            break;
        };
        let session = match lane.session(&job.shared).await {
            Ok(session) => session,
            Err(fail) => {
                job.queue(file, true);
                return Err(fail);
            }
        };
        match session.fork() {
            Some(fork) if file.size <= SMALL => batch(&job, &mut lane, fork, file).await,
            _ => {
                let result = job.one(session, &file).await;
                after(&job, &mut lane, file, result).await;
            }
        }
    }
    if job.cancel.is_cancelled() {
        lane.lane.discard();
    }
    Ok(())
}

async fn after(
    job: &Job,
    lane: &mut TransferLane,
    file: File,
    result: std::result::Result<(), (Problem, u64)>,
) {
    let lost = matches!(&result, Err((Problem::Failed(f), _)) if f.lost)
        || matches!(&result, Err((Problem::Uncertain(_), _)));
    let broken = result.is_err();
    if lost {
        lane.reset().await;
    } else if broken {
        // 傳到一半出錯的線可能還有沒收完的回覆。
        lane.lane.discard();
    }
    job.settle(file, result);
}

async fn batch(job: &Arc<Job>, lane: &mut TransferLane, first: Box<dyn Session>, file: File) {
    let mut running = JoinSet::new();
    let start = |running: &mut JoinSet<_>, mut session: Box<dyn Session>, file: File| {
        let job = job.clone();
        running.spawn(async move {
            let result = job.one(&mut session, &file).await;
            (file, result)
        });
    };
    start(&mut running, first, file);
    let mut broken = false;
    loop {
        while !broken && running.len() < SMALL_AT_ONCE && !job.cancel.is_cancelled() {
            let Ok(session) = lane.session(&job.shared).await else {
                break;
            };
            let Some(fork) = session.fork() else {
                break;
            };
            let Some(file) = lock(&job.small).pop_front() else {
                break;
            };
            start(&mut running, fork, file);
        }
        let Some(joined) = running.join_next().await else {
            break;
        };
        if let Ok((file, result)) = joined {
            if matches!(&result, Err((Problem::Failed(f), _)) if f.lost) {
                broken = true;
            }
            job.settle(file, result);
        }
    }
    if broken {
        lane.reset().await;
    }
}

/// 建好資料夾、決定每個檔案的目的地。
struct Walk<'a> {
    job: &'a Job,
    clashes: &'a [fm_core::net::Clash],
    decisions: &'a [Decision],
    reserved: HashSet<String>,
    files: Vec<File>,
}

impl Walk<'_> {
    fn decision(&self, node: &Node) -> Option<Decision> {
        node.clash.map(|at| {
            let chosen = self.decisions.get(at).copied().unwrap_or_default();
            let blocked = self
                .clashes
                .get(at)
                .is_some_and(|c| c.cannot_replace.is_some());
            if chosen == Decision::Replace && blocked {
                Decision::Skip
            } else {
                chosen
            }
        })
    }

    async fn place(
        &mut self,
        session: &mut Box<dyn Session>,
        parent: &Place,
        node: &Node,
        keep_both: bool,
    ) -> Result<(Place, String)> {
        match parent {
            Place::Remote(folder) => {
                let path = if keep_both {
                    free_name(session, folder, &node.name, node.folder, &self.reserved).await?
                } else {
                    folder
                        .join(&node.name)
                        .ok_or_else(|| Fail::other("這個名稱不能用。"))?
                };
                self.reserved.insert(path.to_string());
                let name = path.name().unwrap_or_default().to_owned();
                Ok((Place::Remote(path), name))
            }
            Place::Local(folder) => {
                let mut name = node.name.clone();
                if keep_both {
                    let mut n = 2;
                    loop {
                        name = numbered(&node.name, node.folder, n);
                        let path = folder.join(&name);
                        let taken = self
                            .reserved
                            .contains(&path.display().to_string().to_uppercase())
                            || tokio::fs::symlink_metadata(&path).await.is_ok();
                        if !taken {
                            break;
                        }
                        n += 1;
                        if n > 999 {
                            return Err(Fail::other("找不到可以用的新名稱。"));
                        }
                    }
                }
                // 名稱裡有分隔字元的話 `join` 會跑出目的資料夾：最後再擋一次。
                if local::windows_name(&name) != name {
                    return Err(Fail::other("這個名稱不能用在本機。"));
                }
                let path = folder.join(&name);
                self.reserved
                    .insert(path.display().to_string().to_uppercase());
                Ok((Place::Local(path), name))
            }
        }
    }

    async fn make_folder(
        &self,
        session: &mut Box<dyn Session>,
        place: &Place,
        merge: bool,
    ) -> std::result::Result<(), Problem> {
        match place {
            Place::Remote(path) => match session.stat_sure(path).await? {
                Some(s) if merge && s.kind == RemoteKind::Folder => Ok(()),
                Some(_) => Err(Fail::other("目的地出現同名的項目，沒有覆蓋。").into()),
                None => sure(session.make_folder(path).await),
            },
            Place::Local(path) => match tokio::fs::symlink_metadata(path).await {
                Ok(m) if merge && m.is_dir() => Ok(()),
                Ok(_) => Err(Fail::other("目的地出現同名的項目，沒有覆蓋。").into()),
                Err(_) => Ok(tokio::fs::create_dir(path).await.map_err(local_fail)?),
            },
        }
    }

    async fn walk(
        &mut self,
        lane: &mut TransferLane,
        top: usize,
        parent: &Place,
        node: &Node,
        root: bool,
    ) -> Result<()> {
        if self.job.cancel.is_cancelled() {
            return Err(Fail::cancelled());
        }
        let decision = self.decision(node);
        if decision == Some(Decision::Skip) {
            lock(&self.job.outcomes)[top].skipped += 1;
            return Ok(());
        }
        let keep_both = decision == Some(Decision::KeepBoth);
        let mut again = true;
        let placed: std::result::Result<Place, Problem> = loop {
            let session = lane.session(&self.job.shared).await?;
            let attempt = async {
                let (place, name) = self.place(session, parent, node, keep_both).await?;
                if root {
                    let mut outcomes = lock(&self.job.outcomes);
                    let outcome = &mut outcomes[top];
                    outcome.now = Some(place.shown());
                    outcome.name = name;
                    // 做到一半當掉，下次也認得這個資料夾或改過的名字。
                    if node.folder || keep_both {
                        self.job.remember_top(outcome);
                    }
                }
                if node.folder {
                    self.make_folder(session, &place, node.merge).await?;
                }
                Ok(place)
            }
            .await;
            match attempt {
                Err(Problem::Failed(fail)) if fail.lost && again => {
                    again = false;
                    lane.reset().await;
                }
                other => break other,
            }
        };
        let place = match placed {
            Ok(place) => place,
            Err(Problem::Failed(fail)) => {
                lock(&self.job.outcomes)[top].fail(fail.kind, fail.message);
                return Ok(());
            }
            Err(Problem::Uncertain(message) | Problem::Left(Left { message, .. })) => {
                lane.reset().await;
                lock(&self.job.outcomes)[top].unsure(message);
                return Ok(());
            }
        };
        let copy = if keep_both && !root {
            let top_source = lock(&self.job.outcomes)[top].source.clone();
            Some((
                copy_key(
                    &self.job.copies_of(&top_source),
                    &node.from.shown(),
                    &parent.shown(),
                ),
                Record {
                    size: node.size,
                    name: place.file_name(),
                    ..Default::default()
                },
            ))
        } else {
            None
        };
        if node.folder {
            lock(&self.job.copies).extend(copy);
            for child in &node.children {
                Box::pin(self.walk(lane, top, &place, child, false)).await?;
            }
        } else if node.same {
            lock(&self.job.outcomes)[top].done += 1;
        } else {
            lock(&self.job.outcomes)[top].pending += 1;
            self.files.push(File {
                top,
                from: node.from.clone(),
                dest: place,
                size: node.size,
                replace: node.seen.filter(|_| decision == Some(Decision::Replace)),
                retried: false,
                copy,
            });
        }
        Ok(())
    }
}

/// 每秒大約四次進度，速度用最近三秒算。
async fn ticker(job: Arc<Job>) {
    let mut samples: VecDeque<(Instant, u64)> = VecDeque::new();
    loop {
        tokio::time::sleep(TICK).await;
        let now = (Instant::now(), job.bytes.load(Ordering::Relaxed));
        samples.push_back(now);
        while samples.len() > 12 {
            samples.pop_front();
        }
        let speed = samples.front().map_or(0, |first| {
            let seconds = now.0.duration_since(first.0).as_secs_f64();
            if seconds > 0.0 {
                (now.1.saturating_sub(first.1) as f64 / seconds) as u64
            } else {
                0
            }
        });
        job.progress(speed);
        job.save_copies();
    }
}

pub async fn run(
    shared: Arc<Shared>,
    host: Arc<Host>,
    id: u64,
    plan: Plan,
    decisions: Vec<Decision>,
    cancel: CancellationToken,
) {
    let (items, parent, upload) = match plan.task {
        Task::Upload { items, into } => (items, Place::Remote(into), true),
        Task::Download { items, into } => (items, Place::Local(into), false),
        _ => return,
    };
    let outcomes = items
        .iter()
        .map(|top| match top {
            Top::Ready(node) => Outcome {
                source: node.from.shown(),
                folder: node.folder,
                ..Default::default()
            },
            Top::Refused { source, message } => Outcome {
                source: source.clone(),
                refused: Some(message.clone()),
                ..Default::default()
            },
        })
        .collect();
    let bytes_total = items
        .iter()
        .map(|top| match top {
            Top::Ready(node) => planned_bytes(node, &plan.clashes, &decisions),
            Top::Refused { .. } => 0,
        })
        .sum();
    let at = host.site();
    let job = Arc::new(Job {
        server: key(&[
            &format!("{:?}", at.protocol),
            &at.host.to_lowercase(),
            &at.port.to_string(),
            &at.user,
        ]),
        ftp: at.protocol != Protocol::Sftp,
        site: at.id,
        shared: shared.clone(),
        host: host.clone(),
        id,
        upload,
        into: parent.shown(),
        cancel: cancel.clone(),
        large: Default::default(),
        small: Default::default(),
        outcomes: Mutex::new(outcomes),
        bytes: AtomicU64::new(0),
        bytes_total,
        files: AtomicUsize::new(0),
        files_total: AtomicUsize::new(0),
        current: Default::default(),
        note: Default::default(),
        warned: plan.direct,
        direct_used: AtomicBool::new(false),
        overwriting: AtomicUsize::new(0),
        copies: Default::default(),
    });
    let progress = tokio::spawn(ticker(job.clone()));
    let mut failure = None;

    // 先建資料夾、排好檔案。
    let mut walk = Walk {
        job: &job,
        clashes: &plan.clashes,
        decisions: &decisions,
        reserved: HashSet::new(),
        files: Vec::new(),
    };
    // 連不上或中途放棄：`from` 起的項目沒排到，不可以算成做完。
    let unstarted = |from: usize| {
        for (at, item) in items.iter().enumerate().skip(from) {
            if matches!(item, Top::Ready(_)) {
                lock(&job.outcomes)[at].pending += 1;
            }
        }
    };
    match cancellable(&cancel, host.transfer(&shared)).await {
        Ok(mut lane) => {
            // 中途重新連線、正在問密碼時也停得下來。
            lane.stop = cancel.clone();
            for (top, item) in items.iter().enumerate() {
                let Top::Ready(node) = item else {
                    continue;
                };
                if let Err(fail) = walk.walk(&mut lane, top, &parent, node, true).await {
                    failure = Some(fail);
                    // 這一項與後面的都沒排到。
                    unstarted(top);
                    break;
                }
            }
        }
        Err(fail) => {
            failure = Some(fail);
            unstarted(0);
        }
    }
    if failure.is_none() {
        job.files_total.store(walk.files.len(), Ordering::Relaxed);
        for file in walk.files {
            job.queue(file, false);
        }
        let mut workers = JoinSet::new();
        for at in 0..TRANSFER_LINES {
            workers.spawn(worker(job.clone(), at % 2 == 1));
        }
        while let Some(result) = workers.join_next().await {
            if let Ok(Err(fail)) = result {
                failure = Some(fail);
            }
        }
    }
    progress.abort();

    let cancelled = cancel.is_cancelled();
    // 沒做到的檔案：連線失敗的話要說原因。
    let left: Vec<File> = std::iter::from_fn(|| job.next(false)).collect();
    if let Some(fail) = failure.filter(|_| !cancelled) {
        let mut outcomes = lock(&job.outcomes);
        for file in &left {
            outcomes[file.top].fail(fail.kind, fail.message.clone());
        }
        for outcome in outcomes.iter_mut() {
            if outcome.refused.is_none() && outcome.first.is_none() && outcome.pending > 0 {
                outcome.fail(fail.kind, fail.message.clone());
            }
        }
    }
    let outcomes = std::mem::take(&mut *lock(&job.outcomes));
    let resumable = outcomes
        .iter()
        .any(|o| o.refused.is_none() && (o.first.is_some() || o.pending > 0));
    for outcome in outcomes.iter().filter(|o| !o.name.is_empty()) {
        if resumable {
            job.remember_top(outcome);
        } else {
            shared.resume.remove(&job.top_key(&outcome.source));
        }
    }
    if resumable {
        job.save_copies();
    } else {
        for outcome in &outcomes {
            shared.resume.remove_prefix(&job.copies_of(&outcome.source));
        }
    }
    job.progress(0);
    let items = outcomes
        .iter()
        .map(|o| ItemReport {
            brief: o.for_ai(),
            source: o.source.clone(),
            state: o.state(),
        })
        .collect();
    shared.send(Event::Finished {
        id,
        items,
        cancelled,
        resumable,
        left: Vec::new(),
        from_start: upload && (job.direct_used.load(Ordering::Relaxed) || host.site().direct),
    });
}

/// 照使用者的選擇，實際要傳多少。
fn planned_bytes(node: &Node, clashes: &[fm_core::net::Clash], decisions: &[Decision]) -> u64 {
    let skipped = node.clash.is_some_and(|at| {
        let chosen = decisions.get(at).copied().unwrap_or_default();
        chosen == Decision::Skip
            || (chosen == Decision::Replace
                && clashes.get(at).is_some_and(|c| c.cannot_replace.is_some()))
    });
    if skipped || node.same {
        0
    } else if node.folder {
        node.children
            .iter()
            .map(|c| planned_bytes(c, clashes, decisions))
            .sum()
    } else {
        node.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_uncertain_file_is_mentioned() {
        let outcome = Outcome {
            uncertain: (1..=7).map(|n| format!("舊檔在 /a/{n}.fmold1。")).collect(),
            unsure: true,
            ..Outcome::default()
        };
        let ItemState::Uncertain { message } = outcome.state() else {
            panic!("應該是不確定");
        };
        for n in 1..=7 {
            assert!(message.contains(&format!("/a/{n}.fmold1")), "{message}");
        }
        assert!(message.contains("還有 2 個："), "{message}");
    }

    /// 取消時還有沒輪到的檔：不能讀成整個傳好了（AI 那邊靠開頭判斷）。
    #[test]
    fn a_partly_sent_folder_never_reads_as_uploaded() {
        let notice = format!("{UPLOADED_BUT}但暫存檔刪不掉：/a/x.fmpart");
        let mut outcome = Outcome {
            folder: true,
            uncertain: vec![notice.clone()],
            brief: vec![notice],
            ..Outcome::default()
        };
        for (pending, whole) in [(0, true), (1, false)] {
            outcome.pending = pending;
            let ItemState::Failed { message, .. } = outcome.state() else {
                panic!("應該是失敗");
            };
            assert_eq!(message.starts_with(UPLOADED_BUT), whole, "{message}");
            let brief = outcome.for_ai().unwrap();
            assert_eq!(brief.starts_with(UPLOADED_BUT), whole, "{brief}");
        }
    }

    #[test]
    fn a_folder_with_failures_never_reads_as_uploaded() {
        let mut outcome = Outcome {
            folder: true,
            uncertain: vec![
                format!("{UPLOADED_BUT}但暫存檔刪不掉：/a/x.fmpart"),
                format!("連線中斷。{LEFT_PARTIAL}/a/y"),
            ],
            ..Outcome::default()
        };
        // 只有留下東西的：「已經傳好了」不排在最前面。
        let ItemState::Failed { message, .. } = outcome.state() else {
            panic!("結果是確定的");
        };
        assert!(!message.starts_with(UPLOADED_BUT), "{message}");
        outcome.fail(FailKind::Denied, "沒有權限。".into());
        let ItemState::Failed { message, .. } = outcome.state() else {
            panic!("要是失敗");
        };
        assert!(
            message.starts_with("有 1 個項目沒有成功。第一個原因：沒有權限。")
                && message.contains("/a/x.fmpart")
                && message.contains("/a/y"),
            "{message}"
        );
    }
}
