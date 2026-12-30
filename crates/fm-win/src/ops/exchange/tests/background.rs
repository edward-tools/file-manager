//! 大的、慢的內容在背景讀：放下很快就回去，來源刪掉也拿得到完整內容。
//!
//! 資料物件是自己做的。虛擬檔案那一個放在另一條 STA 執行緒上（等於別的程式），
//! 畫面這條拿到的是跨執行緒的代理，跟真的拖放一樣。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io::Read as _;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::external::Receiving;
use windows::Win32::Foundation::{S_FALSE, S_OK};
use windows::Win32::System::Com::{
    IAdviseSink, IBindCtx, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, ISequentialStream_Impl,
    IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STREAM_SEEK, TYMED_ISTREAM,
};
use windows::Win32::UI::Shell::{IDataObjectAsyncCapability, IDataObjectAsyncCapability_Impl};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
use windows::core::{BOOL, HRESULT};

use super::*;
use crate::ops::arrive::{self, Marshaled};

const SIZE: u64 = 200 * 1024 * 1024;

/// 第 `at` 個位元組應該是什麼。
fn pattern(at: u64) -> u8 {
    (at / 4096 % 251) as u8
}

/// 一次給一塊、每塊停一下的串流。
#[implement(IStream)]
struct Slow {
    at: Cell<u64>,
    pause: Duration,
}

impl ISequentialStream_Impl for Slow_Impl {
    fn Read(&self, into: *mut c_void, wanted: u32, read: *mut u32) -> HRESULT {
        thread::sleep(self.pause);
        let at = self.at.get();
        let length = u64::from(wanted).min(SIZE - at) as usize;
        // SAFETY: 呼叫端給的緩衝區至少 wanted 那麼大。
        let into = unsafe { std::slice::from_raw_parts_mut(into.cast::<u8>(), length) };
        for (i, byte) in into.iter_mut().enumerate() {
            *byte = pattern(at + i as u64);
        }
        self.at.set(at + length as u64);
        if !read.is_null() {
            // SAFETY: 呼叫端的指標。
            unsafe { *read = length as u32 };
        }
        S_OK
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Slow_Impl {
    fn Seek(&self, _: i64, _: STREAM_SEEK, _: *mut u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(
        &self,
        _: Ref<IStream>,
        _: u64,
        _: *mut u64,
        _: *mut u64,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Stat(&self, _: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

/// 來源那邊看到的事。
#[derive(Default)]
pub(super) struct Seen {
    pub(super) started: AtomicBool,
    pub(super) ended: AtomicBool,
    pub(super) status: AtomicI32,
    effect: AtomicU32,
}

/// 支援背景讀取的郵件附件：一個 200 MB 的檔。
#[implement(IDataObject, IDataObjectAsyncCapability)]
struct Big {
    group: Vec<u8>,
    pause: Duration,
    asynchronous: bool,
    seen: Arc<Seen>,
}

impl IDataObject_Impl for Big_Impl {
    fn GetData(&self, asked: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        // SAFETY: 呼叫端給的有效指標。
        let asked = unsafe { &*asked };
        if asked.cfFormat == format(w!("FileGroupDescriptorW")) {
            return Ok(global(&self.group));
        }
        if asked.cfFormat != format(w!("FileContents")) {
            return Err(E_FAIL.into());
        }
        let stream: IStream = Slow {
            at: Cell::new(0),
            pause: self.pause,
        }
        .into();
        let mut medium = STGMEDIUM {
            tymed: TYMED_ISTREAM.0 as u32,
            ..Default::default()
        };
        medium.u.pstm = ManuallyDrop::new(Some(stream));
        Ok(medium)
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, asked: *const FORMATETC) -> HRESULT {
        // SAFETY: 呼叫端給的有效指標。
        let asked = unsafe { &*asked };
        match asked.cfFormat == format(w!("FileGroupDescriptorW")) {
            true => S_OK,
            false => S_FALSE,
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(
        &self,
        _: *const FORMATETC,
        _: *const STGMEDIUM,
        _: BOOL,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(E_NOTIMPL.into())
    }
}

impl IDataObjectAsyncCapability_Impl for Big_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetAsyncMode(&self) -> windows::core::Result<BOOL> {
        Ok(self.asynchronous.into())
    }
    fn StartOperation(&self, _: Ref<IBindCtx>) -> windows::core::Result<()> {
        self.seen.started.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn InOperation(&self) -> windows::core::Result<BOOL> {
        Ok(self.seen.started.load(Ordering::SeqCst).into())
    }
    fn EndOperation(
        &self,
        status: HRESULT,
        _: Ref<IBindCtx>,
        effect: u32,
    ) -> windows::core::Result<()> {
        self.seen.status.store(status.0, Ordering::SeqCst);
        self.seen.effect.store(effect, Ordering::SeqCst);
        self.seen.ended.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// 另一條 STA 執行緒上的來源；丟掉時收工。
pub(super) struct Program {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Program {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 回傳的資料物件是跨執行緒的代理。
pub(super) fn elsewhere(pause: Duration) -> (Program, IDataObject, Arc<Seen>) {
    source(pause, true)
}

/// `asynchronous`：來源支不支援背景讀取。
pub(super) fn source(pause: Duration, asynchronous: bool) -> (Program, IDataObject, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let stop = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    let (theirs, stopping) = (seen.clone(), stop.clone());
    let thread = thread::spawn(move || {
        let _ole = crate::com::init_ole().unwrap();
        let mut group = 1u32.to_le_bytes().to_vec();
        let mut record = vec![0u8; 592];
        record[..4].copy_from_slice(&0x40u32.to_le_bytes());
        record[68..72].copy_from_slice(&(SIZE as u32).to_le_bytes());
        let units: Vec<u8> = "大附件.bin"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        record[72..72 + units.len()].copy_from_slice(&units);
        group.extend(record);
        let data: IDataObject = Big {
            group,
            pause,
            asynchronous,
            seen: theirs,
        }
        .into();
        send.send(Marshaled::new(&data).unwrap()).unwrap();
        while !stopping.load(Ordering::SeqCst) {
            let mut message = MSG::default();
            // SAFETY: message 是本地變數。
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: 剛拿到的訊息。
                unsafe { DispatchMessageW(&message) };
            }
            thread::sleep(Duration::from_millis(1));
        }
    });
    let data = receive.recv().unwrap().take().unwrap();
    let program = Program {
        stop,
        thread: Some(thread),
    };
    (program, data, seen)
}

/// 放下的內容原封不動留著。
#[derive(Default)]
struct Keeper(RefCell<Option<Arrival>>);

impl DropSink for Keeper {
    fn over(&self, _: &Offer, _: i32, _: i32, _: Keys) -> Effect {
        Effect::Copy
    }
    fn leave(&self) {}
    fn dropped(
        &self,
        _: &Offer,
        _: i32,
        _: i32,
        _: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect {
        *self.0.borrow_mut() = Some(content.unwrap());
        Effect::Copy
    }
}

/// 放下一次；回傳拿到的東西與 `Drop` 花了多久。
fn let_go(ops: &WindowsFileOps, data: &IDataObject) -> (Receiving, Duration) {
    let sink = Rc::new(Keeper::default());
    let target: IDropTarget = Target::new(ops.shared.clone(), HWND::default(), sink.clone()).into();
    let at = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(1);
    let (mut over, mut done) = (DROPEFFECT_COPY, DROPEFFECT_COPY);
    // SAFETY: 指標都是本地變數。
    unsafe { target.DragEnter(data, keys, at, &mut over) }.unwrap();
    let began = Instant::now();
    // SAFETY: 同上。
    unsafe { target.Drop(data, keys, at, &mut done) }.unwrap();
    let took = began.elapsed();
    assert_eq!(done, DROPEFFECT_COPY);
    let arrival = sink.0.borrow_mut().take().unwrap();
    let Arrival::Coming(receiving) = arrival else {
        panic!("應該在背景讀");
    };
    (receiving, took)
}

/// 整個檔案都在、內容對。
fn whole(path: &Path) {
    let mut file = fs::File::open(path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), SIZE);
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut at = 0u64;
    loop {
        let read = file.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        for i in (0..read).step_by(1021) {
            assert_eq!(buffer[i], pattern(at + i as u64), "位置 {}", at + i as u64);
        }
        at += read as u64;
    }
}

pub(super) fn wait_for(what: impl Fn() -> bool) {
    let began = Instant::now();
    while !what() {
        assert!(began.elapsed() < Duration::from_secs(30), "等太久");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_big_slow_attachment_is_read_off_the_ui_thread() {
    let _ole = ole();
    let config = scratch("async");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    // 800 塊、每塊 5 毫秒：當場讀的話至少 4 秒。
    let (_program, data, seen) = elsewhere(Duration::from_millis(5));
    let (receiving, took) = let_go(&ops, &data);
    println!("虛擬檔案 200 MB：Drop 返回花了 {:?}", took);
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(seen.started.load(Ordering::SeqCst));
    assert!(!seen.ended.load(Ordering::SeqCst), "返回時還在讀");
    drop(data);
    let got = arrived(Arrival::Coming(receiving)).unwrap();
    whole(&got.paths[0]);
    wait_for(|| seen.ended.load(Ordering::SeqCst));
    assert_eq!(seen.status.load(Ordering::SeqCst), S_OK.0);
    assert_eq!(seen.effect.load(Ordering::SeqCst), DROPEFFECT_COPY.0);
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());
}

#[test]
fn cancelling_a_background_read_leaves_nothing() {
    let _ole = ole();
    let config = scratch("cancel");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let (_program, data, seen) = elsewhere(Duration::from_millis(20));
    let (receiving, _) = let_go(&ops, &data);
    // 等寫到一半。
    let writing = loop {
        match receiving.steps.recv_blocking().unwrap() {
            Step::Progress(p) if p.bytes_done > 0 => break p.current,
            Step::Progress(_) => {}
            Step::Done(_) => panic!("不該這麼快做完"),
        }
    };
    assert!(writing.exists());
    receiving.cancel.store(true, Ordering::SeqCst);
    wait_for(|| seen.ended.load(Ordering::SeqCst));
    assert_ne!(seen.status.load(Ordering::SeqCst), S_OK.0);
    wait_for(|| !writing.parent().unwrap().exists());
}

#[test]
fn a_big_temp_file_survives_the_source_deleting_it_right_after_the_drop() {
    let _ole = ole();
    let config = scratch("delete");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let source = scratch("big");
    let file = source.path().join("大檔.bin");
    let mut chunk = vec![0u8; 4096];
    let mut out = std::io::BufWriter::new(fs::File::create(&file).unwrap());
    for at in (0..SIZE).step_by(chunk.len()) {
        chunk.fill(pattern(at));
        std::io::Write::write_all(&mut out, &chunk).unwrap();
    }
    drop(out);
    let mut mark = file.clone().into_os_string();
    mark.push(":Zone.Identifier");
    fs::write(&mark, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let data = data_object(std::slice::from_ref(&file)).unwrap();
    let (receiving, took) = let_go(&ops, &data);
    println!("暫存資料夾 200 MB：Drop 返回花了 {:?}", took);
    assert!(took < Duration::from_secs(1), "{took:?}");
    // 來源放下後立刻連資料夾一起刪掉。
    source.close().expect("開著的檔案不可以擋住來源刪除");
    assert!(!file.exists());
    let got = arrived(Arrival::Coming(receiving)).unwrap();
    whole(&got.paths[0]);
    let mut kept = got.paths[0].clone().into_os_string();
    kept.push(":Zone.Identifier");
    assert!(fs::read_to_string(kept).unwrap().contains("ZoneId=3"));
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());
}

/// 檔案開不完時：抄完 `Drop` 才回去。
#[test]
fn without_enough_handles_the_drop_waits_for_the_copy() {
    let _ole = ole();
    let config = scratch("handles");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let source = scratch("many");
    let folder = source.path().join("夾");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("一.txt"), b"1").unwrap();
    fs::write(folder.join("二.txt"), b"22").unwrap();
    let data = data_object(std::slice::from_ref(&folder)).unwrap();
    arrive::NO_MORE_HANDLES.set(true);
    let (receiving, _) = let_go(&ops, &data);
    arrive::NO_MORE_HANDLES.set(false);
    source.close().unwrap();
    // 不用等：結果已經在裡面了。
    let got = loop {
        match receiving.steps.try_recv().expect("返回時就做完了") {
            Step::Progress(_) => {}
            Step::Done(result) => break result.unwrap(),
        }
    };
    assert_eq!(fs::read(got.paths[0].join("二.txt")).unwrap(), b"22");
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());
}

/// 量很多小檔時 `Drop` 要多久（每個檔要當場開好）。`--ignored --nocapture` 手動跑。
#[test]
#[ignore = "量測用"]
fn ten_thousand_temp_files_drop_time() {
    let _ole = ole();
    let config = scratch("tenk");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let source = scratch("tenk-source");
    let folder = source.path().join("夾");
    fs::create_dir(&folder).unwrap();
    for i in 0..10_000 {
        fs::write(folder.join(format!("{i}.txt")), b"x").unwrap();
    }
    let data = data_object(std::slice::from_ref(&folder)).unwrap();
    let (receiving, took) = let_go(&ops, &data);
    println!("暫存資料夾 1 萬個檔：Drop 返回花了 {took:?}");
    let got = arrived(Arrival::Coming(receiving)).unwrap();
    incoming::discard(&ops.shared, got.staging.as_deref().unwrap());
}
