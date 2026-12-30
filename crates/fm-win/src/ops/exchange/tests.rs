//! 拖放的資料只用自己做的資料物件與自己建的測試資料夾；不碰使用者的剪貼簿。

use std::fs;

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, S_FALSE, S_OK};
use windows::Win32::System::Com::{IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows::Win32::System::Ole::DROPEFFECT_LINK;
use windows::Win32::UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName};
use windows::core::{BOOL, HRESULT, HSTRING};

use tempfile::TempDir;

use super::*;
use crate::ops::WindowsFileOps;
use fm_core::api::FmError;
use fm_core::external::{Arrival, Incoming, Step};

mod arrivals;
mod background;

/// 系統畫拖曳小圖的 `IDropTargetHelper` 整個行程共用一份狀態，幾條 STA 同時用會放掉
/// 別人的資料物件，整個測試行程跟著當掉。正式程式只有畫面那一條用；測試預設平行跑，
/// 所以會拖放的測試要排隊。
fn turn() -> std::sync::MutexGuard<'static, ()> {
    // 測試行程當掉時不要在使用者桌面跳錯誤視窗（只影響這個行程）。
    // SAFETY: 只傳旗標。
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 放下前要拿的 OLE：排到了才啟動，收掉了才讓下一個。
fn ole() -> (crate::com::Ole, std::sync::MutexGuard<'static, ()>) {
    let turn = turn();
    (crate::com::init_ole().unwrap(), turn)
}

/// 一個自己的測試資料夾。
fn scratch(name: &str) -> TempDir {
    tempfile::Builder::new()
        .prefix(&format!("fm-exchange-{name}-"))
        .tempdir()
        .unwrap()
}

fn format(name: windows::core::PCWSTR) -> u16 {
    // SAFETY: 固定的 0 結尾字串。
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

/// 郵件程式那種資料物件：同一種格式依 `lindex` 給不同的內容（系統內建的那種做不到）。
#[implement(IDataObject)]
struct Mail {
    group: Vec<u8>,
    contents: Vec<Option<Vec<u8>>>,
}

fn global(bytes: &[u8]) -> STGMEDIUM {
    // SAFETY: 配置多少寫多少；交出去之後由拿的人釋放。
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).unwrap();
        let at = GlobalLock(memory);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        medium.u.hGlobal = memory;
        medium
    }
}

impl Mail_Impl {
    fn find(&self, asked: *const FORMATETC) -> Option<&[u8]> {
        // SAFETY: 呼叫端給的有效指標。
        let asked = unsafe { &*asked };
        if asked.cfFormat == format(w!("FileGroupDescriptorW")) {
            Some(&self.group)
        } else if asked.cfFormat == format(w!("FileContents")) {
            self.contents.get(asked.lindex as usize)?.as_deref()
        } else {
            None
        }
    }
}

impl IDataObject_Impl for Mail_Impl {
    fn GetData(&self, asked: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        self.find(asked).map(global).ok_or_else(|| E_FAIL.into())
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, asked: *const FORMATETC) -> HRESULT {
        match self.find(asked) {
            Some(_) => S_OK,
            None => S_FALSE,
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

/// 像郵件附件那樣的資料物件：清單加上每一項的內容（`None`：拿不到）。
fn attachments(files: &[(&str, Option<&[u8]>)]) -> IDataObject {
    let mut group = (files.len() as u32).to_le_bytes().to_vec();
    for (name, contents) in files {
        let mut record = vec![0u8; 592];
        record[..4].copy_from_slice(&0x40u32.to_le_bytes());
        let size = contents.map_or(3, <[u8]>::len) as u32;
        record[68..72].copy_from_slice(&size.to_le_bytes());
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        record[72..72 + units.len()].copy_from_slice(&units);
        group.extend(record);
    }
    let contents = files.iter().map(|(_, c)| c.map(<[u8]>::to_vec)).collect();
    Mail { group, contents }.into()
}

#[test]
fn what_we_drag_out_is_a_plain_file_list_that_suggests_copying() {
    let _ole = ole();
    let folder = scratch("out");
    let paths = vec![
        folder.path().join("甲.txt"),
        folder.path().join("乙 丙.txt"),
    ];
    let data = data_object(&paths).unwrap();
    assert_eq!(incoming::dropped_paths(&data), paths);
    let preferred = FORMATETC {
        cfFormat: format(w!("Preferred DropEffect")),
        ptd: std::ptr::null_mut(),
        dwAspect: 1,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: 只查詢。
    assert!(unsafe { data.QueryGetData(&preferred) }.is_ok());
}

/// 拿內建檔案總管的資料夾放置目標問：一般拖是複製、按 Shift 是搬移。只停在上面，不放下。
#[test]
fn explorer_copies_by_default_and_moves_with_shift() {
    let _ole = ole();
    let from = scratch("from");
    let into = scratch("into");
    let file = from.path().join("檔.txt");
    fs::write(&file, b"abc").unwrap();
    let data = data_object(std::slice::from_ref(&file)).unwrap();
    // SAFETY: 路徑字串在呼叫期間有效；本執行緒是 STA。
    let target: IDropTarget = unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(into.path().as_os_str()), None).unwrap();
        item.BindToHandler(None, &BHID_SFUIObject).unwrap()
    };
    let allowed = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    let ask = |keys: u32| {
        let mut effect = allowed;
        let at = POINTL { x: 0, y: 0 };
        // SAFETY: 指標都是本地變數。
        unsafe {
            target
                .DragEnter(&data, MODIFIERKEYS_FLAGS(1 | keys), at, &mut effect)
                .unwrap();
            target.DragLeave().unwrap();
        }
        effect
    };
    assert_eq!(ask(0), DROPEFFECT_COPY);
    assert_eq!(ask(MK_SHIFT), DROPEFFECT_MOVE);
    assert!(file.exists());
}

#[test]
fn attachments_are_written_and_given_back() {
    let _ole = ole();
    let config = scratch("journal");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let data = attachments(&[("信件.txt", Some(b"hello")), ("信件.txt", Some(b"again"))]);
    let got = incoming::receive(&ops.shared, &data).unwrap();
    let staging = got.staging.clone().unwrap();
    assert_eq!(
        got.paths,
        [staging.join("信件.txt"), staging.join("信件 (2).txt")]
    );
    assert_eq!(fs::read(&got.paths[0]).unwrap(), b"hello");
    assert_eq!(fs::read(&got.paths[1]).unwrap(), b"again");
    incoming::discard(&ops.shared, &staging);
    assert!(!staging.exists());
}

#[test]
fn a_failure_half_way_leaves_nothing() {
    let _ole = ole();
    let config = scratch("half");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let name = format!("half-{}.bin", fm_archive::staging::token());
    let data = attachments(&[(name.as_str(), Some(b"first")), ("拿不到.bin", None)]);
    assert!(incoming::receive(&ops.shared, &data).is_err());
    let left = fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .any(|entry| entry.path().join(&name).exists());
    assert!(!left, "寫好的第一個也要清掉");
}

#[test]
fn a_file_list_in_the_temp_folder_is_kept_before_the_source_deletes_it() {
    let _ole = ole();
    let config = scratch("keep");
    let source = scratch("source");
    fs::create_dir(source.path().join("夾")).unwrap();
    fs::write(source.path().join("夾").join("a.txt"), b"abc").unwrap();
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let data = data_object(&[source.path().join("夾")]).unwrap();
    let got = arrived(arrive::arrive(&ops.shared, &data, true).unwrap().arrival).unwrap();
    let staging = got.staging.clone().unwrap();
    assert_eq!(fs::read(got.paths[0].join("a.txt")).unwrap(), b"abc");
    incoming::discard(&ops.shared, &staging);
    assert!(!staging.exists());
}

/// 等背景讀完。
fn arrived(arrival: Arrival) -> Result<Incoming, FmError> {
    match arrival {
        Arrival::Ready(incoming) => Ok(incoming),
        Arrival::Coming(receiving) => loop {
            match receiving.steps.recv_blocking().expect("一定有結果") {
                Step::Progress(_) => {}
                Step::Done(result) => break result,
            }
        },
    }
}

/// 記下畫面被問到什麼；照 Shift 決定。
#[derive(Default)]
struct Sink(std::cell::RefCell<Vec<(Offer, Vec<PathBuf>)>>);

impl DropSink for Sink {
    fn over(&self, _: &Offer, _: i32, _: i32, keys: Keys) -> Effect {
        match keys.shift {
            true => Effect::Move,
            false => Effect::Copy,
        }
    }
    fn leave(&self) {}
    fn dropped(
        &self,
        offer: &Offer,
        x: i32,
        y: i32,
        keys: Keys,
        content: Result<Arrival, fm_core::api::FmError>,
    ) -> Effect {
        let paths = arrived(content.unwrap()).unwrap().paths;
        self.0.borrow_mut().push((offer.clone(), paths));
        self.over(offer, x, y, keys)
    }
}

/// 一律回 `Take`（資源回收筒那一格）。
#[derive(Default)]
struct Taker(std::cell::RefCell<Vec<Vec<PathBuf>>>);

impl DropSink for Taker {
    fn over(&self, _: &Offer, _: i32, _: i32, _: Keys) -> Effect {
        Effect::Take
    }
    fn leave(&self) {}
    fn dropped(
        &self,
        _: &Offer,
        _: i32,
        _: i32,
        _: Keys,
        content: Result<Arrival, fm_core::api::FmError>,
    ) -> Effect {
        let paths = arrived(content.unwrap()).unwrap().paths;
        self.0.borrow_mut().push(paths);
        Effect::Take
    }
}

/// 拿走原檔的地方：來源只准複製就不收；收下時用原來的檔案（暫存資料夾裡的
/// 也不另存），並回「沒做」，來源不會再刪一次。
#[test]
fn taking_needs_a_source_that_allows_moving_and_uses_the_originals() {
    let _ole = ole();
    let config = scratch("take");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let sink = Rc::new(Taker::default());
    let target: IDropTarget = Target::new(ops.shared.clone(), HWND::default(), sink.clone()).into();
    let temporary = scratch("take-source");
    let inside = temporary.path().join("暫存.txt");
    fs::write(&inside, b"t").unwrap();
    let data = data_object(std::slice::from_ref(&inside)).unwrap();
    let drop = |allowed: DROPEFFECT| {
        let at = POINTL { x: 0, y: 0 };
        let keys = MODIFIERKEYS_FLAGS(1);
        let (mut over, mut done) = (allowed, allowed);
        // SAFETY: 指標都是本地變數。
        unsafe {
            target.DragEnter(&data, keys, at, &mut over).unwrap();
            target.Drop(&data, keys, at, &mut done).unwrap();
        }
        (over, done)
    };
    assert_eq!(drop(DROPEFFECT_COPY), (DROPEFFECT_NONE, DROPEFFECT_NONE));
    assert!(sink.0.borrow().is_empty());
    let both = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
    assert_eq!(drop(both), (DROPEFFECT_MOVE, DROPEFFECT_NONE));
    assert_eq!(sink.0.borrow()[0], std::slice::from_ref(&inside));
    assert!(inside.exists(), "放置目標自己不動檔案");
}

/// 整個放置目標：複製回「複製」，搬移回「沒做」（由我們自己搬，來源不可以再刪）。
#[test]
fn the_drop_target_answers_copy_but_never_move() {
    let _ole = ole();
    let config = scratch("target");
    let ops = WindowsFileOps::new(config.path().to_path_buf());
    let sink = Rc::new(Sink::default());
    let target: IDropTarget = Target::new(ops.shared.clone(), HWND::default(), sink.clone()).into();
    // 不在暫存資料夾裡的路徑（只是名稱，不需要存在）。
    let file = PathBuf::from(r"C:\fm-測試\來源.txt");
    let data = data_object(std::slice::from_ref(&file)).unwrap();
    let allowed = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
    let drop = |data: &IDataObject, keys: u32| {
        let at = POINTL { x: 0, y: 0 };
        let keys = MODIFIERKEYS_FLAGS(1 | keys);
        let (mut over, mut done) = (allowed, allowed);
        // SAFETY: 指標都是本地變數。
        unsafe {
            target.DragEnter(data, keys, at, &mut over).unwrap();
            target.Drop(data, keys, at, &mut done).unwrap();
        }
        (over, done)
    };
    assert_eq!(drop(&data, 0), (DROPEFFECT_COPY, DROPEFFECT_COPY));
    assert_eq!(drop(&data, MK_SHIFT), (DROPEFFECT_MOVE, DROPEFFECT_NONE));
    // 暫存資料夾裡的來源：預設另存一份再複製；按 Shift 照樣是搬移，直接用原來的檔案。
    let temporary = scratch("shift");
    let inside = temporary.path().join("暫存.txt");
    fs::write(&inside, b"t").unwrap();
    let inside_data = data_object(std::slice::from_ref(&inside)).unwrap();
    assert_eq!(drop(&inside_data, 0), (DROPEFFECT_COPY, DROPEFFECT_COPY));
    assert_eq!(
        drop(&inside_data, MK_SHIFT),
        (DROPEFFECT_MOVE, DROPEFFECT_NONE)
    );
    {
        let seen = sink.0.borrow();
        assert!(!seen[2].0.copy_only && !seen[3].0.copy_only);
        assert_ne!(seen[2].1[0], inside);
        // 按 Shift 也先另存一份；原檔等放好了才由引擎刪。
        assert_ne!(seen[3].1[0], inside);
        assert!(inside.exists());
        incoming::discard(&ops.shared, seen[2].1[0].parent().unwrap());
        incoming::discard(&ops.shared, seen[3].1[0].parent().unwrap());
    }
    let mail = attachments(&[("附件.txt", Some(b"x"))]);
    assert_eq!(drop(&mail, 0).1, DROPEFFECT_COPY);
    let seen = sink.0.borrow();
    assert_eq!(seen[4].0.count, 1);
    assert!(seen[4].0.copy_only && seen[4].0.paths.is_empty());
    assert_eq!(fs::read(&seen[4].1[0]).unwrap(), b"x");
    incoming::discard(&ops.shared, seen[4].1[0].parent().unwrap());
}
