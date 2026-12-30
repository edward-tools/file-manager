//! 放下的內容怎麼拿進來而不讓畫面停住。
//!
//! 現成的檔案直接交出去。暫存資料夾裡的來源可能在放下後就被刪掉：回去之前先把檔案
//! 開好（分享模式讓來源照樣刪得掉），到背景抄。還不是檔案的內容，來源支援
//! `IDataObjectAsyncCapability` 時交給背景的 STA 讀；不支援的只能當場讀完。

use std::ffi::{OsString, c_void};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::external::{Arrival, Incoming, Receiving, Step};
use fm_core::ops::Progress;
use windows::Win32::Foundation::{E_FAIL, HANDLE, S_OK, WAIT_OBJECT_0};
use windows::Win32::System::Com::Marshal::CoMarshalInterThreadInterfaceInStream;
use windows::Win32::System::Com::StructuredStorage::CoGetInterfaceAndReleaseStream;
use windows::Win32::System::Com::{IDataObject, IStream};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::UI::Shell::IDataObjectAsyncCapability;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, PostQuitMessage, QS_ALLINPUT, TranslateMessage, WM_QUIT,
};
use windows::core::{IUnknown, Interface};

use super::{Shared, clipboard, incoming, origin};
use crate::{error, reply};

const REPARSE_POINT: u32 = 0x400;
const READONLY: u32 = 0x1;
/// 抄過去時保留的屬性：隱藏、系統、封存。
const KEPT: u32 = 0x2 | 0x4 | 0x20;
/// 進度多久報一次。
const EVERY: Duration = Duration::from_millis(100);

/// 抄寫中的進度，順便看還要不要做下去。
pub(super) struct Report {
    to: Option<(async_channel::Sender<Step>, Arc<AtomicBool>)>,
    progress: Progress,
    last: Instant,
}

impl Report {
    /// 當場做完的：沒有人在看。
    pub(super) fn silent() -> Self {
        Self {
            to: None,
            progress: Progress::default(),
            last: Instant::now(),
        }
    }

    pub(super) fn new(items: usize, bytes: u64) -> (Self, Receiving) {
        let (send, steps) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut report = Self::silent();
        report.to = Some((send, cancel.clone()));
        report.progress.items_total = items;
        report.progress.bytes_total = bytes;
        report.send();
        (report, Receiving { steps, cancel })
    }

    fn send(&mut self) {
        self.last = Instant::now();
        if let Some((send, _)) = &self.to {
            let _ = send.try_send(Step::Progress(self.progress.clone()));
        }
    }

    /// 取消了，或收的人不在了。
    fn unwanted(&self) -> bool {
        self.to
            .as_ref()
            .is_some_and(|(send, cancel)| cancel.load(Ordering::Relaxed) || send.is_closed())
    }

    /// 開始下一個；取消了就停在這裡（空檔案、只有資料夾的也停得下來）。
    pub(super) fn start(&mut self, current: &Path) -> Result<(), FmError> {
        self.progress.current = current.to_path_buf();
        self.add(0)
    }

    pub(super) fn add(&mut self, bytes: u64) -> Result<(), FmError> {
        self.progress.bytes_done += bytes;
        // 來源宣稱的大小可能不準：進度照實際收到的。
        if self.progress.bytes_total > 0 {
            self.progress.bytes_total = self.progress.bytes_total.max(self.progress.bytes_done);
        }
        if self.unwanted() {
            return Err(error::new(
                ErrorKind::Other,
                fm_core::t!(win::ops::cancelled_sentence),
            ));
        }
        if self.last.elapsed() >= EVERY {
            self.send();
        }
        Ok(())
    }

    pub(super) fn done(&mut self) {
        self.progress.items_done += 1;
    }

    /// 交出結果；沒有人要了就把暫存資料夾清掉。
    ///
    /// 清完才放掉送的那一端：畫面看到通道關了，就知道已經清乾淨。
    pub(super) fn finish(self, shared: &Shared, result: Result<Incoming, FmError>) {
        let staging = result.as_ref().ok().and_then(|r| r.staging.clone());
        let unwanted = self.unwanted();
        let sent = !unwanted
            && self
                .to
                .is_some_and(|(send, _)| send.try_send(Step::Done(result)).is_ok());
        if !sent && let Some(dir) = staging {
            incoming::discard(shared, &dir);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// 測試用：假裝開不了更多檔案。
    pub(super) static NO_MORE_HANDLES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 分享模式是預設的（讀、寫、刪都讓）：開著的時候來源照樣刪得掉。
fn open(path: &Path) -> io::Result<File> {
    #[cfg(test)]
    if NO_MORE_HANDLES.get() {
        return Err(io::Error::from_raw_os_error(4));
    }
    File::open(path)
}

/// 是不是「開不了更多」這一類。
fn out_of_handles(e: &io::Error) -> bool {
    // TOO_MANY_OPEN_FILES、NOT_ENOUGH_MEMORY、OUTOFMEMORY、NO_SYSTEM_RESOURCES。
    matches!(e.raw_os_error(), Some(4 | 8 | 14 | 1450))
}

/// 開好（或只記下路徑）的一個檔案。
struct Source {
    from: PathBuf,
    opened: Option<File>,
    found: Metadata,
    /// 「從網路下載」的標記要跟著走。
    zone: Option<Vec<u8>>,
}

enum Node {
    File(Box<Source>),
    Folder(Vec<(OsString, Node)>),
}

fn stream_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":Zone.Identifier");
    name.into()
}

/// 列出來源；`keep_open` 時每個檔案當場開好。回傳的數字累加大小。
fn list(path: &Path, keep_open: bool, bytes: &mut u64) -> io::Result<Node> {
    let found = path.symlink_metadata()?;
    if found.file_attributes() & REPARSE_POINT != 0 {
        return Err(io::Error::other(fm_core::t!(win::ops::contains_link)));
    }
    if found.is_dir() {
        let mut children = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            children.push((entry.file_name(), list(&entry.path(), keep_open, bytes)?));
        }
        return Ok(Node::Folder(children));
    }
    *bytes += found.len();
    let opened = match keep_open {
        true => Some(open(path)?),
        false => None,
    };
    Ok(Node::File(Box::new(Source {
        from: path.to_path_buf(),
        opened,
        found,
        zone: fs::read(stream_of(path)).ok(),
    })))
}

fn copy(node: Node, to: &Path, report: &mut Report) -> Result<(), FmError> {
    let io_failed = |e: io::Error| error::from_io(&e);
    let mut source = match node {
        Node::Folder(children) => {
            fs::create_dir(to).map_err(io_failed)?;
            for (name, child) in children {
                copy(child, &to.join(name), report)?;
            }
            return Ok(());
        }
        Node::File(source) => source,
    };
    report.start(&source.from)?;
    let mut from = match source.opened.take() {
        Some(file) => file,
        None => File::open(&source.from).map_err(io_failed)?,
    };
    let attributes = source.found.file_attributes();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .attributes(attributes & KEPT)
        .open(to)
        .map_err(io_failed)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = from.read(&mut buffer).map_err(io_failed)?;
        if read == 0 {
            break;
        }
        report.add(read as u64)?;
        file.write_all(&buffer[..read]).map_err(io_failed)?;
    }
    if let Some(zone) = &source.zone {
        let _ = fs::write(stream_of(to), zone);
    }
    // 時間與唯讀設不上去不算失敗。
    if let Ok(modified) = source.found.modified() {
        let _ = file.set_modified(modified);
    }
    if attributes & READONLY != 0
        && let Ok(found) = file.metadata()
    {
        let mut permissions = found.permissions();
        permissions.set_readonly(true);
        let _ = file.set_permissions(permissions);
    }
    Ok(())
}

/// 放下當時的樣子。
fn record(node: &Node, at: &Path, into: &mut origin::Origin) {
    match node {
        Node::Folder(children) => {
            into.folder(at);
            for (name, child) in children {
                record(child, &at.join(name), into);
            }
        }
        Node::File(source) => into.file(
            at,
            source.opened.as_ref().and_then(super::identity::id_of),
            source.found.len(),
            source.found.last_write_time(),
        ),
    }
}

pub(super) struct Arrived {
    pub(super) arrival: Arrival,
    /// 來源的檔案沒能全部開好：放下要等這條執行緒抄完才回去。
    pub(super) wait: Option<JoinHandle<()>>,
}

impl Arrived {
    fn ready(incoming: Incoming) -> Self {
        Self {
            arrival: Arrival::Ready(incoming),
            wait: None,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// 測試用：假裝開不了執行緒。
    pub(super) static NO_THREADS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn background(f: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, FmError> {
    #[cfg(test)]
    if NO_THREADS.get() {
        drop(f);
        return Err(error::from_io(&io::Error::from_raw_os_error(8)));
    }
    thread::Builder::new()
        .name("fm-receive".into())
        .spawn(f)
        .map_err(|e| error::from_io(&e))
}

/// 暫存資料夾裡的檔案清單：另存一份。
fn keep_files(shared: &Arc<Shared>, paths: Vec<PathBuf>) -> Result<Arrived, FmError> {
    let io_failed = |e: io::Error| error::from_io(&e);
    let listed = |keep_open: bool| {
        let mut bytes = 0;
        let nodes: io::Result<Vec<_>> = paths
            .iter()
            .map(|path| Ok((path.clone(), list(path, keep_open, &mut bytes)?)))
            .collect();
        nodes.map(|nodes| (nodes, bytes))
    };
    let (found, must_wait) = match listed(true) {
        Ok(found) => (found, false),
        Err(e) if out_of_handles(&e) => (listed(false).map_err(io_failed)?, true),
        Err(e) => return Err(io_failed(e)),
    };
    let (nodes, bytes) = found;
    let (mut report, receiving) = Report::new(nodes.len(), bytes);
    let shared = shared.clone();
    let thread = background(move || {
        let mut origins = Vec::new();
        let result = incoming::staged(&shared, |dir| {
            nodes
                .into_iter()
                .map(|(from, node)| {
                    let name = from
                        .file_name()
                        .ok_or_else(|| incoming::unreadable(fm_core::t!(win::drop::bad_name)))?;
                    let to = incoming::free(dir, name, matches!(node, Node::Folder(_)));
                    // 按 Shift 搬移時要靠這份紀錄刪原檔：抄之前先記下樣子。
                    let mut origin = origin::Origin::at(&from);
                    record(&node, &from, &mut origin);
                    copy(node, &to, &mut report)?;
                    report.done();
                    origins.push((to.clone(), origin));
                    Ok(to)
                })
                .collect()
        });
        if result.is_ok() {
            origin::remember(&shared, origins);
        }
        report.finish(&shared, result);
    })?;
    Ok(Arrived {
        arrival: Arrival::Coming(receiving),
        wait: must_wait.then_some(thread),
    })
}

/// 交給另一條執行緒的介面（`CoMarshalInterThreadInterfaceInStream` 的結果）。
/// 沒有人接手就丟掉時，串流裡那一份照樣放掉。
pub(super) struct Marshaled(Option<*mut c_void>);

// SAFETY: 這個串流就是拿來跨執行緒的，只有接手的那一條會用。
unsafe impl Send for Marshaled {}

impl Marshaled {
    pub(super) fn new<T: Interface>(object: &T) -> windows::core::Result<Self> {
        let unknown: IUnknown = object.cast()?;
        // SAFETY: 介面與它自己的 IID。
        let stream = unsafe { CoMarshalInterThreadInterfaceInStream(&T::IID, &unknown) }?;
        Ok(Self(Some(stream.into_raw())))
    }

    pub(super) fn take<T: Interface>(mut self) -> windows::core::Result<T> {
        Self::unmarshal(self.0.take().ok_or(E_FAIL)?)
    }

    fn unmarshal<T: Interface>(stream: *mut c_void) -> windows::core::Result<T> {
        // SAFETY: new 放進來的串流，只拿一次；下面那個函式會釋放它。
        let stream = std::mem::ManuallyDrop::new(unsafe { IStream::from_raw(stream) });
        // SAFETY: 同上。
        unsafe { CoGetInterfaceAndReleaseStream(&*stream) }
    }
}

impl Drop for Marshaled {
    fn drop(&mut self) {
        if let Some(stream) = self.0.take() {
            let _ = Self::unmarshal::<IUnknown>(stream);
        }
    }
}

/// 已經對來源叫了 `StartOperation`：不管從哪裡離開，都配一次 `EndOperation`。
pub(super) struct Ending {
    control: Option<Marshaled>,
    done: bool,
}

impl Drop for Ending {
    fn drop(&mut self) {
        let Some(control) = self.control.take() else {
            return;
        };
        let Ok(control) = control.take::<IDataObjectAsyncCapability>() else {
            return;
        };
        let (status, effect) = match self.done {
            true => (S_OK, DROPEFFECT_COPY),
            false => (E_FAIL, DROPEFFECT_NONE),
        };
        // SAFETY: 不給 bind context。
        let _ = unsafe { control.EndOperation(status, None, effect.0) };
    }
}

/// 來源支援背景讀取時，回傳交接用的兩個介面，並告訴它開始了。
fn hand_over(data: &IDataObject) -> Option<(Marshaled, Ending)> {
    let capability: IDataObjectAsyncCapability = data.cast().ok()?;
    // SAFETY: 只查詢。
    if !unsafe { capability.GetAsyncMode() }.ok()?.as_bool() {
        return None;
    }
    let data = Marshaled::new(data).ok()?;
    let control = Marshaled::new(&capability).ok()?;
    // SAFETY: 不給 bind context。
    unsafe { capability.StartOperation(None) }.ok()?;
    let ending = Ending {
        control: Some(control),
        done: false,
    };
    Some((data, ending))
}

/// 在自己的 STA 執行緒上讀虛擬檔案。
fn read_later(
    shared: &Arc<Shared>,
    data: Marshaled,
    ending: Option<Ending>,
    items: Vec<incoming::Described>,
) -> Result<(Receiving, JoinHandle<()>), FmError> {
    let (count, bytes) = incoming::totals(&items);
    let (mut report, receiving) = Report::new(count, bytes);
    let shared = shared.clone();
    let thread = background(move || {
        let _ole = crate::com::init_ole();
        // 宣告在 `_ole` 後面：比它先丟掉，`EndOperation` 叫得到。
        let mut ending = ending;
        let result = data
            .take::<IDataObject>()
            .map_err(|e| error::from_windows(&e))
            .and_then(|data| {
                incoming::staged(&shared, |dir| {
                    incoming::write_all(&data, &items, dir, &mut report)
                })
            });
        if let Some(ending) = &mut ending {
            ending.done = result.is_ok();
        }
        drop(ending);
        report.finish(&shared, result);
    })?;
    Ok((receiving, thread))
}

/// 還不是檔案的內容。
///
/// 來源支援背景讀取：`Drop` 立刻返回。不支援（例如郵件程式）：照樣在背景執行緒讀，
/// 但 `Drop` 要等讀完才返回（返回後就不准再碰資料物件），期間畫面這條照常處理訊息。
/// 來源的某一次 `Read` 卡住時沒辦法中斷它，取消要等那一次回來才生效。
fn virtual_files(shared: &Arc<Shared>, data: &IDataObject) -> Result<Arrived, FmError> {
    let items = incoming::described(data)
        .ok_or_else(|| incoming::unreadable(fm_core::t!(win::drop::no_files)))??;
    let coming = |receiving, wait| Arrived {
        arrival: Arrival::Coming(receiving),
        wait,
    };
    if let Some((marshaled, ending)) = hand_over(data) {
        let (receiving, _) = read_later(shared, marshaled, Some(ending), items)?;
        return Ok(coming(receiving, None));
    }
    let Ok(marshaled) = Marshaled::new(data) else {
        return incoming::receive(shared, data).map(Arrived::ready);
    };
    let (receiving, thread) = read_later(shared, marshaled, None, items)?;
    Ok(coming(receiving, Some(thread)))
}

/// 貼上剪貼簿裡還不是檔案的內容：自己的 STA 執行緒，不佔著剪貼簿的佇列。
/// 有內容就先回 `Coming`（可看進度、可取消），再接著讀。
pub(super) fn paste(shared: Arc<Shared>) -> Reply<Option<Arrival>> {
    let (once, receiver) = reply::channel();
    let worker = once.clone();
    let spawned = thread::Builder::new()
        .name("fm-paste".into())
        .spawn(move || {
            let _ole = crate::com::init_ole();
            let found = clipboard::data_object().and_then(|(data, sequence)| {
                let items = incoming::described(&data).transpose()?;
                Ok(items.map(|items| (data, sequence, items)))
            });
            let (data, sequence, items) = match found {
                Ok(Some(found)) => found,
                Ok(None) => return worker.send(Ok(None)),
                Err(failure) => return worker.send(Err(failure)),
            };
            paste_from(&shared, &data, sequence, &items, |receiving| {
                worker.send(Ok(Some(Arrival::Coming(receiving))));
            });
        });
    if let Err(failure) = spawned {
        once.send(Err(error::from_io(&failure)));
    }
    receiver
}

/// 把 `data` 的虛擬檔案寫進暫存資料夾；開始讀之前先交出 `Receiving`。
pub(super) fn paste_from(
    shared: &Shared,
    data: &IDataObject,
    sequence: u32,
    items: &[incoming::Described],
    started: impl FnOnce(Receiving),
) {
    let (count, bytes) = incoming::totals(items);
    let (mut report, receiving) = Report::new(count, bytes);
    started(receiving);
    let result = incoming::staged(shared, |dir| {
        incoming::write_all(data, items, dir, &mut report)
    })
    .map(|mut found| {
        found.sequence = sequence;
        found
    });
    report.finish(shared, result);
}

/// 放下了。`keep`：檔案清單放在暫存資料夾時要另存一份。
pub(super) fn arrive(
    shared: &Arc<Shared>,
    data: &IDataObject,
    keep: bool,
) -> Result<Arrived, FmError> {
    // 兩種都有時用檔案清單：那是現成的檔案。
    let paths = incoming::dropped_paths(data);
    if paths.is_empty() {
        return virtual_files(shared, data);
    }
    if keep && incoming::temporary(&paths, &std::env::temp_dir()) {
        return keep_files(shared, paths);
    }
    incoming::receive(shared, data).map(Arrived::ready)
}

/// 等背景做完；期間照樣處理訊息，畫面會重畫、取消按得到。
pub(super) fn wait_pumping(thread: JoinHandle<()>) {
    let handle = [HANDLE(thread.as_raw_handle())];
    loop {
        // SAFETY: handle 在 thread 活著期間有效。
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&handle), u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        // 做完了，或等不了（少見的錯誤）：收工。
        if woke == WAIT_OBJECT_0 || woke.0 != WAIT_OBJECT_0.0 + 1 {
            break;
        }
        let mut message = MSG::default();
        // SAFETY: message 是本地變數。
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                // SAFETY: 放回去給外面的訊息迴圈。
                unsafe { PostQuitMessage(message.wParam.0 as i32) };
                return;
            }
            // SAFETY: 剛拿到的訊息。
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let _ = thread.join();
}
