//! 一台主機的連線：一條登入好的 `Link`，上面一條瀏覽線、最多兩條傳輸線。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::net::{Answer, Event, FailKind, Protocol, Question, RemotePath, Site};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::engine::Shared;
use crate::login::{Login, Ui};
use crate::resume::tag;
use crate::session::{Fail, Link, Result, Session};

pub const TRANSFER_LINES: usize = 2;
/// 搜尋與算大小同時最多幾條連線。
const BACKGROUND_LINES: usize = 2;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Current {
    link: Option<(u64, Arc<dyn Link>)>,
    /// 最後一次連線失敗：排在後面等的不要再問使用者一次。
    failed: Option<(u64, Fail)>,
}

/// 預覽重連時的「畫面」：什麼都不問，只記下「本來要問」。
struct Quiet {
    inner: Arc<dyn Ui>,
    asked: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl Ui for Quiet {
    async fn ask(&self, _: &str, _: Question) -> Answer {
        self.asked.store(true, Ordering::SeqCst);
        Answer::Cancel
    }

    fn site_changed(&self, site: &Site) {
        self.inner.site_changed(site);
    }
}

pub struct Host {
    site: Arc<Mutex<Site>>,
    current: tokio::sync::Mutex<Current>,
    attempts: AtomicU64,
    pub browse: tokio::sync::Mutex<Lane>,
    /// 預覽自己的一條線，跟瀏覽、傳輸分開。
    pub preview: tokio::sync::Mutex<Option<Box<dyn Session>>>,
    slots: Arc<Semaphore>,
    /// 搜尋、算大小的背景連線名額。
    background: Arc<Semaphore>,
    /// 開著的背景連線。
    behind: AtomicUsize,
    /// 瀏覽或傳輸正在等連線：背景的要讓出來。
    wanted: AtomicUsize,
    /// 伺服器不肯開、收掉的名額。
    dropped: AtomicUsize,
    idle: Mutex<Vec<(u64, Box<dyn Session>)>>,
    working: AtomicUsize,
    /// 暫停中、把名額讓出去的傳輸線有幾條。
    parked: AtomicUsize,
    /// 這條連線上試過的資料夾 → 能不能改名。重新連線就重試。
    renames: Mutex<HashMap<RemotePath, bool>>,
    /// 改得了名、但伺服器不准用改名取代的檔（例如別人的）。重新連線就重試。
    overwrite: Mutex<HashSet<RemotePath>>,
}

impl Host {
    pub fn new(site: Site) -> Arc<Self> {
        Arc::new(Self {
            site: Arc::new(Mutex::new(site)),
            current: Default::default(),
            attempts: AtomicU64::new(1),
            browse: Default::default(),
            preview: Default::default(),
            slots: Arc::new(Semaphore::new(TRANSFER_LINES)),
            background: Arc::new(Semaphore::new(BACKGROUND_LINES)),
            behind: AtomicUsize::new(0),
            wanted: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
            idle: Default::default(),
            working: AtomicUsize::new(0),
            parked: AtomicUsize::new(0),
            renames: Default::default(),
            overwrite: Default::default(),
        })
    }

    pub fn site(&self) -> Site {
        lock(&self.site).clone()
    }

    /// 目前的連線；沒有或斷了就重新連。
    async fn link(&self, shared: &Shared) -> Result<(u64, Arc<dyn Link>)> {
        self.link_asking(shared, shared.ui(), None).await
    }

    /// `quiet`：不准問使用者的那一次（預覽）。它要問就失敗，而且不讓排在後面的沿用這個失敗。
    async fn link_asking(
        &self,
        shared: &Shared,
        ui: Arc<dyn Ui>,
        quiet: Option<&AtomicBool>,
    ) -> Result<(u64, Arc<dyn Link>)> {
        let before = self.attempts.load(Ordering::SeqCst);
        let mut current = self.current.lock().await;
        if let Some((number, link)) = &current.link {
            if !link.is_closed() {
                return Ok((*number, link.clone()));
            }
            current.link = None;
        }
        if let Some((number, fail)) = &current.failed
            && *number >= before
        {
            return Err(fail.clone());
        }
        let number = self.attempts.fetch_add(1, Ordering::SeqCst);
        let mut login = Login::new(self.site(), ui, shared.vault.clone());
        // 認出的類型當場記下：連到一半被取消，下次也不再判斷。
        login.mirror = Some(self.site.clone());
        let connected = shared.connect.connect(&mut login).await;
        // 接受過的身分即使後來失敗也留著。
        self.keep(&login.site);
        match connected {
            Ok(link) => {
                if let Err(fail) = login.succeeded() {
                    shared.send(Event::Trouble {
                        message: fail.message,
                    });
                }
                self.keep(&login.site);
                lock(&self.renames).clear();
                lock(&self.overwrite).clear();
                current.link = Some((number, link.clone()));
                current.failed = None;
                Ok((number, link))
            }
            Err(fail) => match quiet {
                Some(asked) if asked.load(Ordering::SeqCst) => {
                    Err(Fail::other(fm_core::t!(net::preview_needs_login)))
                }
                Some(_) => Err(fail),
                None => {
                    current.failed = Some((number, fail.clone()));
                    Err(fail)
                }
            },
        }
    }

    /// 存回連線時用的設定；連線途中才發現的「不能改名」不要被蓋掉。
    fn keep(&self, used: &Site) {
        let mut site = lock(&self.site);
        let direct = site.direct;
        *site = used.clone();
        site.direct |= direct;
    }

    /// 上傳到這個資料夾要不要直接用正式名稱。設定沒勾的 SFTP 先試：把一個不存在的
    /// 名稱改成另一個不存在的名稱，不會留下任何東西。FTP 不試。
    pub async fn direct(
        &self,
        session: &mut Box<dyn Session>,
        folder: &RemotePath,
    ) -> Result<bool> {
        let site = self.site();
        if site.direct || site.protocol != Protocol::Sftp {
            return Ok(site.direct);
        }
        if let Some(&can) = lock(&self.renames).get(folder) {
            return Ok(!can);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("fmprobe.{}", tag(&[&now.to_string(), folder.as_str()]));
        let (Some(from), Some(to)) = (
            folder.join(&format!("{name}.a")),
            folder.join(&format!("{name}.b")),
        ) else {
            return Ok(false);
        };
        let can = match session.rename(&from, &to).await {
            Err(fail) if fail.lost => return Err(fail),
            Err(fail) => !matches!(fail.kind, FailKind::Denied | FailKind::Unsupported),
            Ok(()) => true,
        };
        lock(&self.renames).insert(folder.clone(), can);
        Ok(!can)
    }

    /// 傳完才發現不能改名。SFTP 試一下很便宜，只在這次連線記住這個資料夾；
    /// FTP 沒辦法先試，記進設定、請畫面存起來。
    pub fn found_no_rename(&self, shared: &Shared, folder: &RemotePath) {
        let mut site = lock(&self.site);
        if site.protocol == Protocol::Sftp {
            lock(&self.renames).insert(folder.clone(), false);
        } else if !site.direct {
            site.direct = true;
            shared.send(Event::NoRename {
                site: site.id.clone(),
                host: site.host.clone(),
            });
        }
    }

    /// 只有這一個檔要直接蓋掉才取代得了；同資料夾其他檔照舊。
    pub fn found_no_replace(&self, file: &RemotePath) {
        lock(&self.overwrite).insert(file.clone());
    }

    pub fn must_overwrite(&self, file: &RemotePath) -> bool {
        lock(&self.overwrite).contains(file)
    }

    /// 清理用的另一條線。`reconnect` 是假時只用現在還活著的連線，不重新登入。
    pub async fn another(&self, shared: &Shared, reconnect: bool) -> Result<Box<dyn Session>> {
        if reconnect {
            return Ok(self.open_new(shared).await?.1);
        }
        match &self.current.lock().await.link {
            Some((_, link)) if !link.is_closed() => link.open().await,
            _ => Err(Fail::lost(fm_core::t!(net::connection_dropped))),
        }
    }

    /// 有人在等連線。
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::SeqCst) > 0
    }

    /// 背景連線：最多兩條，開不出第二條就用一條，都開不出來就等。
    /// 不占傳輸名額，也不關別人的連線。
    pub async fn background(self: &Arc<Self>, shared: &Shared) -> Result<Background> {
        let permit = self
            .background
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Fail::other(fm_core::t!(net::connection_closed)))?;
        loop {
            if !self.wanted() {
                match self.preview_line(shared).await {
                    Ok(session) => {
                        self.behind.fetch_add(1, Ordering::SeqCst);
                        return Ok(Background {
                            host: self.clone(),
                            session,
                            _permit: permit,
                        });
                    }
                    // 要重新登入不是「主機不給開」：背景的等下去也不會好。
                    Err(fail) if fail.message == fm_core::t!(net::preview_needs_login) => {
                        return Err(Fail::new(FailKind::Login, fail.message));
                    }
                    Err(fail) if !fail.lost && fail.kind == FailKind::Other => self.lend(),
                    Err(fail) => return Err(fail),
                }
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    /// 只准一條連線的主機：背景一條都沒有、沒有傳輸、也沒有人在等時，把閒著的線收掉讓給背景。
    /// 正在用的拿不到鎖，不會被關。使用者一瀏覽，[`Host::open`] 會叫背景讓回來。
    fn lend(&self) {
        if self.behind.load(Ordering::SeqCst) > 0
            || self.working.load(Ordering::SeqCst) > 0
            || self.wanted()
        {
            return;
        }
        self.drop_idle_lines();
    }

    /// 閒著的線（備用的傳輸線、沒在用的瀏覽與預覽）收掉；正在用的拿不到鎖。
    pub fn drop_idle_lines(&self) {
        lock(&self.idle).clear();
        if let Ok(mut browse) = self.browse.try_lock() {
            browse.session = None;
        }
        if let Ok(mut preview) = self.preview.try_lock() {
            *preview = None;
        }
    }

    /// 前景預覽要一條線：被背景占著時等它做完手上那個資料夾（等的期間背景不再拿）。
    pub async fn preview_wait(&self, shared: &Shared) -> Result<Box<dyn Session>> {
        let mut wanting = None;
        // 背景收掉之後，伺服器可能還要一點時間才肯開。
        let mut after = 0;
        loop {
            match self.preview_line(shared).await {
                Err(fail)
                    if !fail.lost
                        && fail.kind == FailKind::Other
                        && fail.message != fm_core::t!(net::preview_needs_login)
                        && (self.behind.load(Ordering::SeqCst) > 0
                            || (wanting.is_some() && after < 6)) =>
                {
                    after += u32::from(self.behind.load(Ordering::SeqCst) == 0);
                    wanting.get_or_insert_with(|| Wanting::new(&self.wanted));
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                other => return other,
            }
        }
    }

    /// 預覽用的一條線。連線收掉了就用記住的密碼、金鑰、agent 重連，但什麼都不問。
    /// 開線時不握著共用的鎖，傳輸不用跟著等。
    pub async fn preview_line(&self, shared: &Shared) -> Result<Box<dyn Session>> {
        let asked = Arc::new(AtomicBool::new(false));
        let mut again = true;
        loop {
            let ui = Arc::new(Quiet {
                inner: shared.ui(),
                asked: asked.clone(),
            });
            let (number, link) = self.link_asking(shared, ui, Some(&asked)).await?;
            match link.open().await {
                // 有傳輸在做就不動它們的連線。
                Err(fail) if fail.lost && again && self.working.load(Ordering::SeqCst) == 0 => {
                    again = false;
                    self.drop_link(number).await;
                }
                other => return other,
            }
        }
    }

    /// 閒著的線只有在它那條連線還活著時才能再用。
    async fn alive(&self, number: u64) -> bool {
        let current = self.current.lock().await;
        current
            .link
            .as_ref()
            .is_some_and(|(n, link)| *n == number && !link.is_closed())
    }

    async fn drop_link(&self, number: u64) {
        let mut current = self.current.lock().await;
        if current.link.as_ref().is_some_and(|(n, _)| *n == number)
            && let Some((_, link)) = current.link.take()
        {
            drop(current);
            link.close().await;
        }
    }

    /// 一條閒著、而且連線還活著的傳輸線。
    async fn spare(&self) -> Option<(u64, Box<dyn Session>)> {
        loop {
            let (number, session) = lock(&self.idle).pop()?;
            if self.alive(number).await {
                return Some((number, session));
            }
        }
    }

    /// 給一條線：先用閒著的，沒有才開新的。只准一條連線的伺服器，閒著的那條占著名額。
    async fn open(&self, shared: &Shared) -> Result<(u64, Box<dyn Session>)> {
        if let Some(found) = self.spare().await {
            return Ok(found);
        }
        let mut tries = 0;
        // 等背景讓出來的期間一直掛著，背景才不會趁重試的空檔又開一條。
        let mut wanting = None;
        loop {
            let refused = match self.open_new(shared).await {
                Err(fail) if !fail.lost && fail.kind == FailKind::Other => fail,
                other => return other,
            };
            // 預覽讓給傳輸。
            if let Ok(mut preview) = self.preview.try_lock()
                && preview.take().is_some()
            {
                tokio::time::sleep(Duration::from_millis(300)).await;
                continue;
            }
            // 背景的讓給瀏覽與傳輸：它們做完手上那個資料夾就收掉。
            if self.behind.load(Ordering::SeqCst) > 0 {
                wanting.get_or_insert_with(|| Wanting::new(&self.wanted));
                tokio::time::sleep(Duration::from_millis(300)).await;
                continue;
            }
            // 有傳輸在做的話是真的只能開這麼多，由呼叫端少開一條。
            if self.working.load(Ordering::SeqCst) > 0 || tries == 6 {
                return Err(refused);
            }
            tries += 1;
            // 關掉閒著的（包含瀏覽那條），伺服器收掉舊連線要一點時間。
            lock(&self.idle).clear();
            if let Ok(mut browse) = self.browse.try_lock() {
                browse.session = None;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    /// 開一條新的線；舊連線已經死了就重連一次。
    async fn open_new(&self, shared: &Shared) -> Result<(u64, Box<dyn Session>)> {
        let (number, link) = self.link(shared).await?;
        match link.open().await {
            Ok(session) => Ok((number, session)),
            Err(fail) if fail.lost => {
                self.drop_link(number).await;
                let (number, link) = self.link(shared).await?;
                Ok((number, link.open().await?))
            }
            Err(fail) => Err(fail),
        }
    }

    pub async fn close(&self) {
        lock(&self.idle).clear();
        let link = self.current.lock().await.link.take();
        if let Ok(mut browse) = self.browse.try_lock() {
            browse.session = None;
        }
        if let Ok(mut preview) = self.preview.try_lock() {
            *preview = None;
        }
        if let Some((_, link)) = link {
            link.close().await;
        }
    }

    /// 一條傳輸線；沒有空位就等。伺服器不肯開第二條時自動降為一條。
    pub async fn transfer(self: &Arc<Self>, shared: &Shared) -> Result<TransferLane> {
        let mut freed = false;
        loop {
            let permit = self
                .slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| Fail::other(fm_core::t!(net::connection_closed)))?;
            let mut lane = Lane::default();
            match lane.session(self, shared).await.map(|_| ()) {
                Ok(()) => {
                    self.working.fetch_add(1, Ordering::SeqCst);
                    return Ok(self.held(lane, Lane::default(), permit, 1));
                }
                Err(fail) if fail.lost || fail.kind != FailKind::Other => return Err(fail),
                // 暫停中的傳輸還開著它的線：等它做完，名額不可以就此收掉。
                Err(_) if self.parked.load(Ordering::SeqCst) > 0 => {
                    drop(permit);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(_) if self.working.load(Ordering::SeqCst) > 0 => {
                    self.dropped.fetch_add(1, Ordering::SeqCst);
                    permit.forget();
                }
                // 只准一條線的伺服器：把瀏覽那條讓出來。
                Err(fail) => match self.browse.try_lock() {
                    Ok(mut browse) if !freed && browse.session.is_some() => {
                        browse.session = None;
                        freed = true;
                    }
                    _ => return Err(fail),
                },
            }
        }
    }

    fn held(
        self: &Arc<Self>,
        lane: Lane,
        second: Lane,
        permit: OwnedSemaphorePermit,
        count: u32,
    ) -> TransferLane {
        TransferLane {
            host: self.clone(),
            lane,
            second,
            stop: CancellationToken::new(),
            slot: Arc::new(Slot {
                host: self.clone(),
                permit: Mutex::new(Some(permit)),
                count,
            }),
        }
    }

    /// FTP 在主機上複製要一邊讀一邊寫：兩個名額一次拿齊，兩個工作才不會各占一條互等。
    pub async fn transfer_pair(self: &Arc<Self>, shared: &Shared) -> Result<TransferLane> {
        let only_one = || Fail::new(FailKind::Unsupported, fm_core::t!(net::copy_one_connection));
        let (permit, lane, second) = loop {
            let acquire = self.slots.clone().acquire_many_owned(TRANSFER_LINES as u32);
            tokio::pin!(acquire);
            let permit = loop {
                // 之前開不出第二條而收掉的名額還回來：那可能只是一時的，再試一次。
                let back = self.dropped.swap(0, Ordering::SeqCst);
                if back > 0 {
                    self.slots.add_permits(back);
                }
                tokio::select! {
                    permit = &mut acquire => {
                        break permit
                            .map_err(|_| Fail::other(fm_core::t!(net::connection_closed)))?;
                    }
                    () = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            };
            let mut lane = Lane::default();
            let mut second = Lane::default();
            let opened = match lane.session(self, shared).await.map(|_| ()) {
                Ok(()) => second.session(self, shared).await.map(|_| ()),
                Err(fail) => Err(fail),
            };
            match opened {
                Ok(()) => break (permit, lane, second),
                Err(fail) if fail.lost || fail.kind != FailKind::Other => return Err(fail),
                // 暫停中的傳輸還開著它的線，繼續時要名額：名額和已開的線都放掉，從頭再拿。
                Err(_) if self.parked.load(Ordering::SeqCst) > 0 => {
                    if let Some(session) = lane.session.take() {
                        lock(&self.idle).push((lane.number, session));
                    }
                    drop(permit);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(fail) if lane.session.is_none() => return Err(fail),
                Err(_) => return Err(only_one()),
            }
        };
        self.working.fetch_add(TRANSFER_LINES, Ordering::SeqCst);
        Ok(self.held(lane, second, permit, TRANSFER_LINES as u32))
    }
}

/// 一條線的位置：用到才開，壞了丟掉重開。
#[derive(Default)]
pub struct Lane {
    session: Option<Box<dyn Session>>,
    number: u64,
}

impl Lane {
    pub async fn session(&mut self, host: &Host, shared: &Shared) -> Result<&mut Box<dyn Session>> {
        if self.session.is_none() {
            let (number, session) = host.open(shared).await?;
            self.number = number;
            self.session = Some(session);
        }
        self.session
            .as_mut()
            .ok_or_else(|| Fail::other(fm_core::t!(net::connection_closed)))
    }

    /// 傳輸取消或出錯之後，這條線不再用。
    pub fn discard(&mut self) {
        self.session = None;
    }

    /// 連線中斷：整條連線重來。
    pub async fn reset(&mut self, host: &Host) {
        self.session = None;
        host.drop_link(self.number).await;
    }
}

/// 一條背景連線，丟掉就收掉。
pub struct Background {
    host: Arc<Host>,
    pub session: Box<dyn Session>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Background {
    fn drop(&mut self) {
        self.host.behind.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Wanting<'a>(&'a AtomicUsize);

impl<'a> Wanting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Wanting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct TransferLane {
    host: Arc<Host>,
    pub lane: Lane,
    /// 只有 FTP 的同機複製用得到（[`Host::transfer_pair`]）：讀來源的那一條。
    second: Lane,
    /// 工作的取消旗標：重新連線（可能正在問使用者）要停得下來。
    pub stop: CancellationToken,
    pub slot: Arc<Slot>,
}

/// 一條傳輸線占著的名額。暫停時讓出去給別的傳輸，連線本身留著（傳到一半的檔還開著）。
pub struct Slot {
    host: Arc<Host>,
    permit: Mutex<Option<OwnedSemaphorePermit>>,
    /// 占幾個名額。
    count: u32,
}

impl Slot {
    pub fn parked(&self) -> bool {
        lock(&self.permit).is_none()
    }

    pub fn park(&self) {
        if lock(&self.permit).take().is_some() {
            self.host.parked.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// 有空位就拿回來；回有沒有名額了。
    pub fn try_resume(&self) -> bool {
        if !self.parked() {
            return true;
        }
        match self.host.slots.clone().try_acquire_many_owned(self.count) {
            Ok(permit) => {
                self.keep(permit);
                true
            }
            Err(_) => false,
        }
    }

    /// 排隊等空位。
    pub async fn resume(&self) {
        // 這個 semaphore 不會關。
        if let Ok(permit) = self.host.slots.clone().acquire_many_owned(self.count).await {
            self.keep(permit);
        }
    }

    fn keep(&self, permit: OwnedSemaphorePermit) {
        let mut held = lock(&self.permit);
        if held.is_none() {
            *held = Some(permit);
            self.host.parked.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl TransferLane {
    /// 兩個檔之間暫停：線先放回閒置區，只准一條線的伺服器上別的傳輸才用得到。
    pub fn yield_session(&mut self) {
        for lane in [&mut self.lane, &mut self.second] {
            if let Some(session) = lane.session.take() {
                lock(&self.host.idle).push((lane.number, session));
            }
        }
    }

    /// 寫的那一條與讀的那一條。
    pub async fn pair(
        &mut self,
        shared: &Shared,
    ) -> Result<(&mut Box<dyn Session>, &mut Box<dyn Session>)> {
        let open = async {
            let first = self.lane.session(&self.host, shared).await?;
            let second = self.second.session(&self.host, shared).await?;
            Ok((first, second))
        };
        tokio::select! {
            biased;
            () = self.stop.cancelled() => Err(Fail::cancelled()),
            both = open => both,
        }
    }

    /// 傳到一半出錯的線可能還有沒收完的回覆：都不再用。
    pub fn discard(&mut self) {
        self.lane.discard();
        self.second.discard();
    }
}

impl TransferLane {
    pub async fn session(&mut self, shared: &Shared) -> Result<&mut Box<dyn Session>> {
        tokio::select! {
            biased;
            () = self.stop.cancelled() => Err(Fail::cancelled()),
            session = self.lane.session(&self.host, shared) => session,
        }
    }

    pub async fn reset(&mut self) {
        self.second.discard();
        self.lane.reset(&self.host).await;
    }
}

impl Drop for TransferLane {
    fn drop(&mut self) {
        self.host
            .working
            .fetch_sub(self.slot.count as usize, Ordering::SeqCst);
        if self.slot.parked() {
            self.host.parked.fetch_sub(1, Ordering::SeqCst);
        }
        self.yield_session();
    }
}

/// 對一條線做一件可以重來的事（讀取）：連線中斷就重連再做一次。
macro_rules! retry {
    ($lane:expr, $host:expr, $shared:expr, $s:ident => $call:expr) => {{
        let mut again = true;
        loop {
            let $s = match $lane.session($host, $shared).await {
                Ok(session) => session,
                Err(fail) => break Err(fail),
            };
            match $call.await {
                Err(fail) if fail.lost && again => {
                    again = false;
                    $lane.reset($host).await;
                }
                other => break other,
            }
        }
    }};
}
pub(crate) use retry;

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::session::{Reader, Sink, Stat, Writer};

    /// 只會回答改名的假線。
    struct Renaming {
        answer: Result<()>,
    }

    #[async_trait]
    impl Session for Renaming {
        async fn rename(&mut self, _: &RemotePath, _: &RemotePath) -> Result<()> {
            self.answer.clone()
        }
        async fn home(&mut self) -> Result<RemotePath> {
            unimplemented!()
        }
        async fn list(&mut self, _: &RemotePath, _: &mut Sink<'_>) -> Result<()> {
            unimplemented!()
        }
        async fn stat(&mut self, _: &RemotePath) -> Result<Option<Stat>> {
            unimplemented!()
        }
        async fn make_folder(&mut self, _: &RemotePath) -> Result<()> {
            unimplemented!()
        }
        fn can_replace(&self) -> bool {
            unimplemented!()
        }
        async fn replace(&mut self, _: &RemotePath, _: &RemotePath) -> Result<()> {
            unimplemented!()
        }
        async fn remove_file(&mut self, _: &RemotePath) -> Result<()> {
            unimplemented!()
        }
        async fn remove_folder(&mut self, _: &RemotePath) -> Result<()> {
            unimplemented!()
        }
        async fn reader(&mut self, _: &RemotePath, _: u64) -> Result<Box<dyn Reader>> {
            unimplemented!()
        }
        async fn writer(&mut self, _: &RemotePath, _: u64) -> Result<Box<dyn Writer>> {
            unimplemented!()
        }
        async fn set_modified(&mut self, _: &RemotePath, _: i64) -> Result<()> {
            unimplemented!()
        }
    }

    fn host(protocol: Protocol, direct: bool) -> Arc<Host> {
        Host::new(Site {
            id: "a".into(),
            name: "n".into(),
            protocol,
            host: "h".into(),
            port: 22,
            user: "u".into(),
            login: Default::default(),
            start: String::new(),
            remember: false,
            encoding: Default::default(),
            tls: Default::default(),
            trusted: None,
            plain_accepted: false,
            direct,
            detected: false,
            ai_added: false,
            ai_uploaded: false,
            ai: Default::default(),
        })
    }

    fn fake(answer: Result<()>) -> Box<dyn Session> {
        Box::new(Renaming { answer })
    }

    #[tokio::test]
    async fn only_denied_or_unsupported_means_no_rename() {
        for (kind, direct) in [
            (FailKind::Denied, true),
            (FailKind::Unsupported, true),
            (FailKind::NotFound, false),
            (FailKind::Other, false),
        ] {
            let host = host(Protocol::Sftp, false);
            let folder = RemotePath::root();
            let mut session = fake(Err(Fail::new(kind, "x")));
            assert_eq!(
                host.direct(&mut session, &folder).await,
                Ok(direct),
                "{kind:?}"
            );
            // 同一個資料夾不再問伺服器：換一條一問就看得出來的線。
            let mut session = fake(Err(Fail::lost("不該問")));
            assert_eq!(
                host.direct(&mut session, &folder).await,
                Ok(direct),
                "{kind:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_setting_and_ftp_are_not_probed() {
        for (host, direct) in [
            (host(Protocol::Sftp, true), true),
            (host(Protocol::Ftp, false), false),
            (host(Protocol::Ftp, true), true),
        ] {
            let mut session = fake(Err(Fail::lost("不該問")));
            let folder = RemotePath::root();
            assert_eq!(host.direct(&mut session, &folder).await, Ok(direct));
        }
    }

    /// 連線中斷不是答案：往上回、下次再試。
    #[tokio::test]
    async fn a_lost_connection_is_not_remembered() {
        let host = host(Protocol::Sftp, false);
        let folder = RemotePath::root();
        for (answer, expected) in [
            (Err(Fail::lost("斷")), None),
            (Err(Fail::new(FailKind::Denied, "x")), Some(true)),
        ] {
            let mut session = fake(answer);
            assert_eq!(host.direct(&mut session, &folder).await.ok(), expected);
        }
    }
}
