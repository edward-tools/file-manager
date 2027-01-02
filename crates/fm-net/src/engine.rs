//! 指令分派、詢問、取消、閒置與結束。

use fm_core::search::UnderQuery;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use fm_core::net::{
    Answer, Command, Event, FailKind, ItemReport, ItemState, Protocol, Question, RemotePath, Site,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::cred::Vault;
use crate::local::Recycler;
use crate::login::Ui;
use crate::plan::{self, Plan};
use crate::pool::{Host, lock, retry};
use crate::resume::Resume;
use crate::run;
use crate::session::{Connect, Fail, Result, Session};

/// 沒事做這麼久就回報 `Event::Idle`。沒勾記住密碼的人重開要再打一次，所以不要太短。
pub const IDLE_AFTER: Duration = Duration::from_secs(10 * 60);
/// 結束時最多等工作收尾這麼久。
const LAST_WAIT: Duration = Duration::from_secs(3);
/// 正在把新檔換上去（舊檔已經改名）的話，最多等到這麼久，不從中間切斷。
const COMMIT_WAIT: Duration = Duration::from_secs(17);
/// 換完之後再給這麼久把結果送出去。
const SENT_WAIT: Duration = Duration::from_secs(1);
/// 列目錄：第一批收到就送，之後湊到這麼多或這麼久。
const BATCH: usize = 1000;
const BATCH_WAIT: Duration = Duration::from_millis(100);
/// 沒有開始的檢查結果最多留幾份。
const PLANS_KEPT: usize = 16;

pub type Output = Box<dyn Fn(Event) + Send + Sync>;

/// 引擎需要的外部東西；測試換成假的。
pub struct Parts {
    pub connect: Arc<dyn Connect>,
    pub vault: Arc<dyn Vault>,
    pub bin: Arc<dyn Recycler>,
    pub state_dir: Option<PathBuf>,
    pub output: Output,
    pub idle_after: Duration,
}

struct Job {
    number: u64,
    site: String,
    cancel: CancellationToken,
    pause: watch::Sender<bool>,
}

pub struct Shared {
    output: Output,
    pub connect: Arc<dyn Connect>,
    pub vault: Arc<dyn Vault>,
    pub bin: Arc<dyn Recycler>,
    pub resume: Resume,
    /// 「編輯」的暫存副本放在這裡面。
    pub edit_copies: Option<PathBuf>,
    hosts: Mutex<HashMap<String, Arc<Host>>>,
    asks: Mutex<HashMap<u64, (String, oneshot::Sender<Answer>)>>,
    next: AtomicU64,
    jobs: Mutex<HashMap<u64, Job>>,
    plans: Mutex<BTreeMap<u64, Plan>>,
    /// 正在換檔的工作數。
    committing: AtomicUsize,
    me: Weak<Shared>,
}

/// 換檔中；丟掉就算做完。
pub struct Committing<'a>(&'a AtomicUsize);

impl Drop for Committing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Shared {
    pub fn committing(&self) -> Committing<'_> {
        self.committing.fetch_add(1, Ordering::SeqCst);
        Committing(&self.committing)
    }

    pub fn send(&self, event: Event) {
        (self.output)(event);
    }

    pub fn ui(&self) -> Arc<dyn Ui> {
        Arc::new(Screen(self.me.clone()))
    }

    fn host(&self, site: &str) -> Result<Arc<Host>> {
        lock(&self.hosts)
            .get(site)
            .cloned()
            .ok_or_else(|| Fail::other(fm_core::t!(net::no_settings)))
    }

    /// 停掉一個連線的所有工作與檢查結果。
    fn stop_site(&self, site: &str) {
        for job in lock(&self.jobs).values().filter(|j| j.site == site) {
            job.cancel.cancel();
        }
        lock(&self.plans).retain(|_, plan| plan.site != site);
    }
}

struct Screen(Weak<Shared>);

/// 丟掉時詢問還在清單裡＝沒有人回答、也沒有人在等了。
struct Gone(Weak<Shared>, u64);

impl Drop for Gone {
    fn drop(&mut self) {
        if let Some(shared) = self.0.upgrade()
            && lock(&shared.asks).remove(&self.1).is_some()
        {
            shared.send(Event::AskGone { ask: self.1 });
        }
    }
}

#[async_trait]
impl Ui for Screen {
    async fn ask(&self, site: &str, question: Question) -> Answer {
        let Some(shared) = self.0.upgrade() else {
            return Answer::Cancel;
        };
        let ask = shared.next.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        lock(&shared.asks).insert(ask, (site.to_owned(), sender));
        // 等到一半工作取消（這個等待整個丟掉）：告訴畫面把視窗收掉。
        let _gone = Gone(self.0.clone(), ask);
        shared.send(Event::Ask {
            ask,
            site: site.to_owned(),
            question,
        });
        drop(shared);
        receiver.await.unwrap_or(Answer::Cancel)
    }

    fn site_changed(&self, site: &Site) {
        if let Some(shared) = self.0.upgrade() {
            shared.send(Event::SiteChanged {
                site: site.id.clone(),
                host: site.host.clone(),
                protocol: site.protocol,
                port: site.port,
                trusted: site.trusted.clone(),
                tls: site.tls,
                plain_accepted: site.plain_accepted,
            });
        }
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    idle_after: Duration,
}

impl Engine {
    pub fn new(parts: Parts) -> Self {
        let edit_copies = parts.state_dir.as_ref().map(|dir| dir.join("edit"));
        let resume = Resume::open(parts.state_dir);
        let shared = Arc::new_cyclic(|me| Shared {
            output: parts.output,
            connect: parts.connect,
            vault: parts.vault,
            bin: parts.bin,
            resume,
            edit_copies,
            hosts: Default::default(),
            asks: Default::default(),
            next: AtomicU64::new(1),
            jobs: Default::default(),
            plans: Default::default(),
            committing: AtomicUsize::new(0),
            me: me.clone(),
        });
        Self {
            shared,
            idle_after: parts.idle_after,
        }
    }

    /// 跑到指令通道關閉（標準輸入關掉）為止。
    pub async fn run(self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let mut received = 0;
        let mut told = false;
        loop {
            let next = tokio::select! {
                next = commands.recv() => next,
                () = tokio::time::sleep(self.idle_after), if !told => {
                    if self.idle() {
                        self.shared.send(Event::Idle { commands: received });
                        told = true;
                    }
                    continue;
                }
            };
            let Some(command) = next else {
                break;
            };
            received += 1;
            told = false;
            self.command(command);
        }
        self.shut_down().await;
    }

    fn idle(&self) -> bool {
        lock(&self.shared.asks).retain(|_, (_, sender)| !sender.is_closed());
        lock(&self.shared.jobs).is_empty()
            && lock(&self.shared.plans).is_empty()
            && lock(&self.shared.asks).is_empty()
    }

    async fn shut_down(&self) {
        for job in lock(&self.shared.jobs).values() {
            job.cancel.cancel();
        }
        lock(&self.shared.asks).clear();
        let finished = async {
            while !lock(&self.shared.jobs).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let hosts: Vec<_> = lock(&self.shared.hosts).drain().map(|(_, h)| h).collect();
            for host in hosts {
                host.close().await;
            }
        };
        tokio::pin!(finished);
        if tokio::time::timeout(LAST_WAIT, &mut finished)
            .await
            .is_err()
        {
            let committed = async {
                while self.shared.committing.load(Ordering::SeqCst) > 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            let _ = tokio::time::timeout(COMMIT_WAIT - LAST_WAIT, committed).await;
            let sent = async {
                while !lock(&self.shared.jobs).is_empty() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            let _ = tokio::time::timeout(SENT_WAIT, sent).await;
        }
    }

    /// 開一個工作。同一個 `id` 的舊工作會先取消。
    fn spawn<F>(
        &self,
        id: u64,
        site: &str,
        work: impl FnOnce(Arc<Shared>, CancellationToken, watch::Receiver<bool>) -> F,
    ) where
        F: Future<Output = ()> + Send + 'static,
    {
        let cancel = CancellationToken::new();
        let (pause, paused) = watch::channel(false);
        let number = self.shared.next.fetch_add(1, Ordering::SeqCst);
        let job = Job {
            number,
            site: site.to_owned(),
            cancel: cancel.clone(),
            pause,
        };
        if let Some(old) = lock(&self.shared.jobs).insert(id, job) {
            old.cancel.cancel();
        }
        let shared = self.shared.clone();
        let running = work(shared.clone(), cancel, paused);
        tokio::spawn(async move {
            // 工作自己 panic 也要從清單拿掉。
            if tokio::spawn(running).await.is_err() {
                shared.send(Event::Failed {
                    id,
                    kind: FailKind::Other,
                    message: fm_core::t!(net::internal_error).into(),
                });
            }
            let mut jobs = lock(&shared.jobs);
            if jobs.get(&id).is_some_and(|j| j.number == number) {
                jobs.remove(&id);
            }
        });
    }

    fn command(&self, command: Command) {
        let shared = &self.shared;
        match command {
            Command::Language { lang } => fm_core::i18n::set(lang),
            Command::Site { site } => self.site(*site),
            Command::List { id, site, path } => {
                let name = site.clone();
                self.spawn(id, &name, |shared, cancel, _| async move {
                    let work = async {
                        let host = shared.host(&site)?;
                        list(&shared, &host, id, path).await
                    };
                    let result = tokio::select! {
                        result = work => result,
                        () = cancel.cancelled() => Err(Fail::cancelled()),
                    };
                    if let Err(fail) = result {
                        failed(&shared, id, fail);
                    }
                });
            }
            Command::Preview {
                id,
                site,
                path,
                limit,
            } => {
                let name = site.clone();
                self.spawn(id, &name, |shared, cancel, _| async move {
                    let work = async {
                        let host = shared.host(&site)?;
                        preview(&shared, &host, id, &path, limit).await
                    };
                    let result = tokio::select! {
                        result = work => result,
                        () = cancel.cancelled() => Err(Fail::cancelled()),
                    };
                    if let Err(fail) = result {
                        failed(&shared, id, fail);
                    }
                });
            }
            Command::Prepare {
                id,
                site,
                work,
                by_ai,
                grant,
                exact,
            } => {
                let name = site.clone();
                self.spawn(id, &name, |shared, cancel, _| async move {
                    let checking = async {
                        let host = shared.host(&site)?;
                        plan::prepare(&shared, &host, work, exact).await
                    };
                    let result = tokio::select! {
                        result = checking => result,
                        () = cancel.cancelled() => Err(Fail::cancelled()),
                    };
                    match result {
                        Ok(mut plan) => {
                            plan.site = site;
                            plan.by_ai = by_ai;
                            plan.grant = grant;
                            let event = plan.prepared(id);
                            let mut plans = lock(&shared.plans);
                            plans.insert(id, plan);
                            while plans.len() > PLANS_KEPT {
                                plans.pop_first();
                            }
                            drop(plans);
                            shared.send(event);
                        }
                        Err(fail) => failed(&shared, id, fail),
                    }
                });
            }
            Command::Start { id, decisions } => {
                let Some(plan) = lock(&shared.plans).remove(&id) else {
                    shared.send(Event::Finished {
                        id,
                        items: vec![ItemReport {
                            brief: None,
                            source: String::new(),
                            state: ItemState::Failed {
                                message: fm_core::t!(net::check_expired).into(),
                                kind: FailKind::Other,
                            },
                        }],
                        cancelled: false,
                        resumable: false,
                        left: Vec::new(),
                        from_start: false,
                    });
                    return;
                };
                let name = plan.site.clone();
                self.spawn(id, &name, |shared, cancel, paused| async move {
                    match shared.host(&plan.site) {
                        Ok(host) => {
                            run::run(shared, host, id, plan, decisions, cancel, paused).await
                        }
                        Err(fail) => failed(&shared, id, fail),
                    }
                });
            }
            Command::Search {
                id,
                site,
                folder,
                text,
                kind,
                size,
                after,
                before,
                show_hidden,
            } => {
                let name = site.clone();
                let query = UnderQuery {
                    text,
                    kind,
                    size,
                    after,
                    before,
                    show_hidden,
                    ..UnderQuery::default()
                };
                self.spawn(id, &name, |shared, cancel, _| async move {
                    match shared.host(&site) {
                        Ok(host) => {
                            crate::walk::search(shared, host, id, folder, query, cancel).await;
                        }
                        Err(fail) => shared.send(Event::Failed {
                            id,
                            kind: fail.kind,
                            message: fail.message,
                        }),
                    }
                });
            }
            Command::Size { id, site, folder } => {
                let name = site.clone();
                self.spawn(id, &name, |shared, cancel, _| async move {
                    match shared.host(&site) {
                        Ok(host) => crate::walk::size(shared, host, id, folder, cancel).await,
                        Err(fail) => shared.send(Event::Failed {
                            id,
                            kind: fail.kind,
                            message: fail.message,
                        }),
                    }
                });
            }
            Command::Cancel { id } => {
                lock(&shared.plans).remove(&id);
                if let Some(job) = lock(&shared.jobs).get(&id) {
                    job.cancel.cancel();
                }
            }
            Command::Pause { id, paused } => {
                if let Some(job) = lock(&shared.jobs).get(&id) {
                    job.pause.send_replace(paused);
                }
            }
            Command::Answer { ask, answer } => {
                if let Some((_, sender)) = lock(&shared.asks).remove(&ask) {
                    let _ = sender.send(answer);
                }
            }
            Command::Disconnect { site } => {
                shared.stop_site(&site);
                lock(&shared.asks).retain(|_, (s, _)| *s != site);
                let old = {
                    let mut hosts = lock(&shared.hosts);
                    let old = hosts.get(&site).cloned();
                    // 換一個全新的，舊的在背景關。
                    if let Some(old) = &old {
                        hosts.insert(site.clone(), Host::new(old.site()));
                    }
                    old
                };
                if let Some(old) = old {
                    tokio::spawn(async move { old.close().await });
                }
                shared.send(Event::Disconnected {
                    site,
                    kind: FailKind::Other,
                    message: None,
                });
            }
            Command::Forget { site } => {
                if let Err(fail) = shared.vault.delete(&site) {
                    shared.send(Event::Trouble {
                        message: fail.message,
                    });
                }
            }
        }
    }

    fn site(&self, site: Site) {
        let shared = &self.shared;
        let old = lock(&shared.hosts).get(&site.id).cloned();
        if old.as_ref().is_some_and(|h| h.site() == site) {
            return;
        }
        if old.is_some() {
            shared.stop_site(&site.id);
        }
        lock(&shared.hosts).insert(site.id.clone(), Host::new(site));
        if let Some(old) = old {
            tokio::spawn(async move { old.close().await });
        }
    }
}

fn failed(shared: &Shared, id: u64, fail: Fail) {
    shared.send(Event::Failed {
        id,
        kind: fail.kind,
        message: fail.message,
    });
}

/// 預覽一次送這麼多。
const PREVIEW_CHUNK: usize = 256 * 1024;

async fn preview(
    shared: &Shared,
    host: &Arc<Host>,
    id: u64,
    path: &RemotePath,
    limit: u64,
) -> Result<()> {
    let mut held = host.preview.lock().await;
    let mut again = true;
    loop {
        // 先拿出來：取消或出錯時這條線就丟掉。
        let (mut session, reused) = match held.take() {
            Some(session) => (session, true),
            None => (host.preview_wait(shared).await?, false),
        };
        let mut sent = false;
        match send_head(shared, session.as_mut(), id, path, limit, &mut sent).await {
            Ok(more) => {
                // 只讀了開頭的 FTP 控制連線狀態不乾淨，不能再用；SFTP 只是關掉那個檔。
                if !more || host.site().protocol == Protocol::Sftp {
                    *held = Some(session);
                }
                shared.send(Event::Previewed { id, more });
                return Ok(());
            }
            // 放著的那一條被伺服器收掉了：換一條再一次。
            Err(fail) if fail.lost && reused && again && !sent => again = false,
            Err(fail) => return Err(fail),
        }
    }
}

/// 從頭讀、分段送出，最多 `limit`；回傳後面是不是還有。
async fn send_head(
    shared: &Shared,
    session: &mut dyn Session,
    id: u64,
    path: &RemotePath,
    limit: u64,
    sent: &mut bool,
) -> Result<bool> {
    let mut reader = session.reader(path, 0).await?;
    let mut left = limit;
    let mut buffer = vec![0; PREVIEW_CHUNK];
    let mut filled = 0;
    let more = loop {
        // 多讀 1 位元組才知道後面還有沒有。
        let want = (buffer.len() - filled) as u64;
        let want = want.min(left.saturating_add(1)) as usize;
        let got = reader.read(&mut buffer[filled..filled + want]).await?;
        if got == 0 {
            break false;
        }
        let keep = (got as u64).min(left) as usize;
        filled += keep;
        left -= keep as u64;
        if keep < got {
            break true;
        }
        if filled == buffer.len() {
            *sent = true;
            shared.send(Event::PreviewData {
                id,
                data: BASE64.encode(&buffer),
            });
            filled = 0;
        }
    };
    if filled > 0 {
        *sent = true;
        shared.send(Event::PreviewData {
            id,
            data: BASE64.encode(&buffer[..filled]),
        });
    }
    if !more {
        reader.finish().await?;
    }
    Ok(more)
}

async fn list(shared: &Shared, host: &Arc<Host>, id: u64, path: Option<RemotePath>) -> Result<()> {
    let mut browse = host.browse.lock().await;
    // 取消時整條線丟掉（裡面可能有還沒收完的回覆）：先拿出來，成功才放回去。
    let mut lane = std::mem::take(&mut *browse);
    let folder = match path {
        Some(path) => path,
        None => {
            let start = host.site().start;
            match RemotePath::parse(&start) {
                Some(path) => path,
                None => {
                    let home = retry!(lane, host, shared, s => s.home())?;
                    start
                        .split('/')
                        .filter(|p| !p.is_empty() && *p != ".")
                        .try_fold(home, |at, name| at.join(name))
                        .ok_or_else(|| Fail::other(fm_core::t!(net::bad_start_folder)))?
                }
            }
        }
    };
    let mut again = true;
    loop {
        let session = lane.session(host, shared).await?;
        let mut waiting = Vec::new();
        let mut sent = 0;
        let mut last = tokio::time::Instant::now();
        let listed = {
            let mut sink = |batch: Vec<_>| {
                waiting.extend(batch);
                if sent == 0 || waiting.len() >= BATCH || last.elapsed() >= BATCH_WAIT {
                    sent += waiting.len();
                    last = tokio::time::Instant::now();
                    shared.send(Event::Entries {
                        id,
                        path: folder.clone(),
                        entries: std::mem::take(&mut waiting),
                    });
                }
                true
            };
            session.list(&folder, &mut sink).await
        };
        match listed {
            Ok(()) => {
                if !waiting.is_empty() || sent == 0 {
                    shared.send(Event::Entries {
                        id,
                        path: folder.clone(),
                        entries: waiting,
                    });
                }
                *browse = lane;
                shared.send(Event::Listed { id, path: folder });
                return Ok(());
            }
            // 已經送出一部分的不能重來，不然畫面上會重複。
            Err(fail) if fail.lost && again && sent == 0 => {
                again = false;
                lane.reset(host).await;
            }
            Err(fail) => {
                if fail.lost {
                    lane.reset(host).await;
                    shared.send(Event::Disconnected {
                        site: host.site().id,
                        kind: fail.kind,
                        message: Some(fail.message.clone()),
                    });
                } else {
                    *browse = lane;
                }
                return Err(fail);
            }
        }
    }
}
