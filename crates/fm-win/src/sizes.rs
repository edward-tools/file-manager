//! 資料夾大小：實作 `fm_core::search::Sizes`。列目錄加總，不跟連結、不讀內容。
//!
//! 本機同時算 4 個，每台伺服器 1 個。每個工作一條走訪執行緒、一條盯進度的執行緒；
//! 網路上的走訪太久沒動靜就放棄它（卡在 Windows 呼叫裡的執行緒不強制結束）。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use fm_core::api::{ErrorKind, FmError};
use fm_core::search::{FolderSize, SizeEvent, Sizes};

use crate::path;
use crate::sched::Key;
use crate::{TIMING, error, walk};

const PROGRESS: Duration = Duration::from_millis(200);
const LOCAL_AT_ONCE: usize = 4;
/// 網路上取消後，等走訪自己退出多久；正常的幾毫秒就回來。
const CANCEL_GRACE: Duration = Duration::from_secs(1);

/// 走訪的做法；測試換成假的。
type Walk = Arc<dyn Fn(&Path, &Job) -> Result<(), FmError> + Send + Sync>;

struct Request {
    folder: PathBuf,
    events: Sender<SizeEvent>,
}

/// 同一台（本機算一台）的排隊。
#[derive(Default)]
struct Gate {
    waiting: VecDeque<Request>,
    running: usize,
    /// 放棄了但還沒返回的走訪。
    stuck: Arc<AtomicUsize>,
}

type Gates = Arc<Mutex<HashMap<Key, Gate>>>;

pub struct WindowsSizes {
    gates: Gates,
    walk: Walk,
}

impl Default for WindowsSizes {
    fn default() -> Self {
        Self {
            gates: Gates::default(),
            walk: Arc::new(walk_tree),
        }
    }
}

impl WindowsSizes {
    pub fn new() -> Self {
        Self::default()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sizes for WindowsSizes {
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent> {
        let (events, receiver) = async_channel::unbounded();
        let key = path::server_key(folder);
        let limit = if key.is_network() { 1 } else { LOCAL_AT_ONCE };
        let mut gates = lock(&self.gates);
        let gate = gates.entry(key.clone()).or_default();
        gate.waiting.push_back(Request {
            folder: folder.to_path_buf(),
            events: events.clone(),
        });
        if gate.running < limit {
            gate.running += 1;
            let shared = self.gates.clone();
            let walk = self.walk.clone();
            let spawned = thread::Builder::new()
                .name("fm-size".into())
                .spawn(move || serve(&shared, &key, &walk));
            if let Err(failure) = spawned {
                gate.running -= 1;
                gate.waiting.pop_back();
                let _ = events.try_send(SizeEvent::Failed(error::from_io(&failure)));
            }
        }
        receiver
    }
}

/// 一個名額：做到這個佇列空了就結束。
fn serve(gates: &Gates, key: &Key, walk: &Walk) {
    loop {
        let (request, stuck) = {
            let mut gates = lock(gates);
            let Some(gate) = gates.get_mut(key) else {
                return;
            };
            let Some(request) = gate.waiting.pop_front() else {
                gate.running -= 1;
                return;
            };
            (request, gate.stuck.clone())
        };
        if request.events.is_closed() {
            continue;
        }
        if key.is_network() && stuck.load(Ordering::SeqCst) > 0 {
            let _ = request.events.try_send(SizeEvent::Failed(error::busy()));
            continue;
        }
        let timeout = key.is_network().then_some(TIMING.network_timeout);
        measure(&request, timeout, &stuck, walk.clone());
    }
}

/// 走訪與盯進度的兩邊共用。
struct Job {
    total: Mutex<(FolderSize, Instant)>,
    cancel: AtomicBool,
}

impl Job {
    fn add(&self, change: impl FnOnce(&mut FolderSize)) {
        let mut total = lock(&self.total);
        change(&mut total.0);
        total.1 = Instant::now();
    }

    fn snapshot(&self) -> (FolderSize, Instant) {
        *lock(&self.total)
    }
}

/// 放棄一個還沒返回的走訪：記帳，它退出時自己銷。
fn give_up(given_up: &AtomicBool, stuck: &AtomicUsize) {
    stuck.fetch_add(1, Ordering::SeqCst);
    if given_up.swap(true, Ordering::SeqCst) {
        stuck.fetch_sub(1, Ordering::SeqCst);
    }
}

fn measure(request: &Request, timeout: Option<Duration>, stuck: &Arc<AtomicUsize>, walk: Walk) {
    let job = Arc::new(Job {
        total: Mutex::new((FolderSize::default(), Instant::now())),
        cancel: AtomicBool::new(false),
    });
    let (finished, done) = mpsc::channel();
    let (walker, folder) = (job.clone(), request.folder.clone());
    // 誰後到誰負責把「卡住」的帳結掉。
    let given_up = Arc::new(AtomicBool::new(false));
    let (abandoned, count) = (given_up.clone(), stuck.clone());
    let spawned = thread::Builder::new()
        .name("fm-size-walk".into())
        .spawn(move || {
            let _ = finished.send(walk(&folder, &walker));
            if abandoned.swap(true, Ordering::SeqCst) {
                count.fetch_sub(1, Ordering::SeqCst);
            }
        });
    if let Err(failure) = spawned {
        let _ = request
            .events
            .try_send(SizeEvent::Failed(error::from_io(&failure)));
        return;
    }
    let event = loop {
        match done.recv_timeout(PROGRESS) {
            Ok(Ok(())) => break SizeEvent::Done(job.snapshot().0),
            Ok(Err(failure)) => break SizeEvent::Failed(failure),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break SizeEvent::Failed(error::new(
                    ErrorKind::Other,
                    fm_core::t!(win::size_crashed),
                ));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let (total, heard) = job.snapshot();
        if request.events.is_closed() {
            job.cancel.store(true, Ordering::Relaxed);
            // 伺服器失聯時走訪卡在 Windows 呼叫裡：不記帳的話，每取消重算一次多一條。
            if timeout.is_some()
                && matches!(
                    done.recv_timeout(CANCEL_GRACE),
                    Err(mpsc::RecvTimeoutError::Timeout)
                )
            {
                give_up(&given_up, stuck);
            }
            return;
        }
        if timeout.is_some_and(|limit| heard.elapsed() >= limit) {
            job.cancel.store(true, Ordering::Relaxed);
            give_up(&given_up, stuck);
            break SizeEvent::Failed(error::timed_out());
        }
        let _ = request.events.try_send(SizeEvent::Progress(total));
    };
    let _ = request.events.try_send(event);
}

/// 只有最上層打不開才算失敗；裡面讀不到的計數後繼續。
fn walk_tree(folder: &Path, job: &Job) -> Result<(), FmError> {
    let top = path::absolute(folder)
        .ok_or_else(|| error::new(ErrorKind::Unsupported, fm_core::t!(win::unsupported_path)))?
        .verbatim();
    // 資料夾本身是連結就不跟進去。磁碟根目錄問不到自己，照常列。
    if top.file_name().is_some() && walk::stat(&top)?.is_some_and(|item| item.meta.link) {
        return Ok(());
    }
    let mut pending = vec![top.clone()];
    while let Some(folder) = pending.pop() {
        if job.cancel.load(Ordering::Relaxed) {
            break;
        }
        let listed = walk::list(&folder, |item| {
            job.add(|total| {
                if item.meta.folder {
                    total.folders += 1;
                } else {
                    total.files += 1;
                    total.bytes += item.meta.size;
                }
            });
            if item.meta.folder && !item.meta.link {
                pending.push(folder.join(walk::os_string(&item.name)));
            }
            !job.cancel.load(Ordering::Relaxed)
        });
        match listed {
            Ok(()) => job.add(|_| {}),
            Err(failure) if folder == top => return Err(failure),
            // 算的途中被刪掉的不算讀不到。
            Err(failure) if failure.kind == ErrorKind::NotFound => {}
            Err(_) => job.add(|total| total.unreadable += 1),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 假走訪：`slow` 開頭的要等放行（像卡在 Windows 呼叫裡，不理取消）。
    fn sizes() -> (WindowsSizes, Arc<AtomicUsize>, mpsc::Sender<()>) {
        let started = Arc::new(AtomicUsize::new(0));
        let (release, gate) = mpsc::channel::<()>();
        let (count, gate) = (started.clone(), Mutex::new(gate));
        let sizes = WindowsSizes {
            gates: Gates::default(),
            walk: Arc::new(move |folder: &Path, _: &Job| {
                count.fetch_add(1, Ordering::SeqCst);
                if folder.ends_with("slow") {
                    let _ = lock(&gate).recv();
                }
                Ok(())
            }),
        };
        (sizes, started, release)
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < until, "等不到{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn finished(events: &Receiver<SizeEvent>) -> Result<(), ErrorKind> {
        loop {
            match events.recv_blocking().expect("沒有結果就斷了") {
                SizeEvent::Progress(_) => {}
                SizeEvent::Done(_) => return Ok(()),
                SizeEvent::Failed(failure) => return Err(failure.kind),
            }
        }
    }

    #[test]
    fn cancelling_a_hung_server_walk_does_not_pile_up_threads() {
        // 只用到路徑的字面，走訪是假的，不會連出去。
        let folder = Path::new(r"\\fm-no-such-server\share\slow");
        let (sizes, started, release) = sizes();
        let first = sizes.folder_size(folder);
        wait_for("走訪開始", || started.load(Ordering::SeqCst) == 1);
        drop(first);
        for _ in 0..3 {
            let again = sizes.folder_size(folder);
            assert!(finished(&again).is_err(), "舊的還沒退出，不開新的");
        }
        assert_eq!(started.load(Ordering::SeqCst), 1);
        release.send(()).unwrap();
        wait_for("舊走訪銷帳", || {
            lock(&sizes.gates)
                .values()
                .all(|gate| gate.stuck.load(Ordering::SeqCst) == 0)
        });
        let again = sizes.folder_size(folder);
        release.send(()).unwrap();
        assert_eq!(finished(&again), Ok(()));
    }

    #[test]
    fn cancelling_a_local_walk_blocks_nothing() {
        let (sizes, started, release) = sizes();
        let first = sizes.folder_size(Path::new(r"C:\fm-test\slow"));
        wait_for("走訪開始", || started.load(Ordering::SeqCst) == 1);
        drop(first);
        let since = Instant::now();
        let next = sizes.folder_size(Path::new(r"C:\fm-test\quick"));
        assert_eq!(finished(&next), Ok(()));
        assert!(since.elapsed() < CANCEL_GRACE);
        release.send(()).unwrap();
    }
}
