//! `IFileOperation` 的薄包裝：一次只交一個項目，收回實際發生了什麼。
//!
//! 進度與取消走自己的 `IOperationsProgressDialog`（畫面上什麼都不顯示）；
//! `FOF_SILENT` 時 sink 的 `UpdateProgress` 不會被呼叫（實測 4）。
//! 只能在 STA 執行緒呼叫。

use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Foundation::{E_ABORT, HWND};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::PropertiesSystem::{PDOPS_CANCELLED, PDOPS_RUNNING, PDOPSTATUS};
use windows::Win32::UI::Shell::*;
use windows::core::{HRESULT, PCWSTR, Ref, implement};

use crate::error;
use crate::path::wide;

/// 進度與取消。
pub(crate) trait Control {
    fn cancelled(&self) -> &AtomicBool;
    fn progress(&self, bytes: u64, total: u64);
    fn current(&self, path: &Path);
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Verb<'a> {
    Copy {
        into: &'a Path,
        name: &'a OsStr,
    },
    Move {
        into: &'a Path,
        name: &'a OsStr,
    },
    Recycle,
    /// 永久刪除。只有 `act::purge` 用，對象限回收筒裡的項目。
    Purge,
}

#[derive(Debug, Default)]
pub(crate) struct Report {
    /// 最上層那一項現在的位置（複製、搬移的目的地；回收筒裡的實體路徑）。
    pub new: Option<PathBuf>,
    /// 成功搬走的檔案（來源、目的地）；跨磁碟搬到一半時用來復原。
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// 失敗或被略過的子項目數。
    pub failed: usize,
    /// 第一個失敗。
    pub error: Option<HRESULT>,
    /// Windows 說這一項不會進回收筒，已中止。
    pub refused: bool,
    pub cancelled: bool,
}

type Shared = Rc<RefCell<Report>>;

fn text_of(item: &IShellItem, form: SIGDN) -> Option<PathBuf> {
    // SAFETY: 成功時回傳 CoTaskMem 配置的 0 結尾字串，讀完釋放一次。
    unsafe {
        let text = item.GetDisplayName(form).ok()?;
        let path = PathBuf::from(crate::path::from_wide(text.as_wide()));
        CoTaskMemFree(Some(text.0 as _));
        Some(path)
    }
}

fn path_of(item: &Ref<IShellItem>) -> Option<PathBuf> {
    item.as_ref().and_then(|i| text_of(i, SIGDN_FILESYSPATH))
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    report: Shared,
    control: Rc<dyn Control>,
    recycling: bool,
    seen_top: RefCell<bool>,
}

impl Sink {
    /// 回錯誤會取消整批（這裡一批只有一項）。
    fn before(&self, item: &Ref<IShellItem>) -> windows::core::Result<()> {
        if self.control.cancelled().load(Ordering::Acquire) {
            return Err(COPYENGINE_E_USER_CANCELLED.into());
        }
        if let Some(path) = path_of(item) {
            self.control.current(&path);
        }
        // `current` 在暫停中會停著；按取消解除等待後，這一項不可以照做。
        if self.control.cancelled().load(Ordering::Acquire) {
            return Err(COPYENGINE_E_USER_CANCELLED.into());
        }
        Ok(())
    }

    fn after(
        &self,
        source: &Ref<IShellItem>,
        result: HRESULT,
        new: &Ref<IShellItem>,
        moving: bool,
    ) {
        let new = path_of(new);
        let mut report = self.report.borrow_mut();
        let top = !self.seen_top.replace(true);
        if result.is_err() || result == COPYENGINE_S_USER_IGNORED {
            if result != COPYENGINE_E_USER_CANCELLED {
                report.failed += 1;
                report.error.get_or_insert(result);
            }
            return;
        }
        if top {
            report.new = new;
        } else if moving
            && let (Some(from), Some(to)) = (path_of(source), new)
            && !to.is_dir()
        {
            report.moved.push((from, to));
        }
    }
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.before(&item)
    }
    fn PostMoveItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.after(&item, result, &new, true);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.before(&item)
    }
    fn PostCopyItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.after(&item, result, &new, false);
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> windows::core::Result<()> {
        // 跨磁碟搬移清來源時也會經過這裡，只有「丟掉」才要求進回收筒。
        if !self.recycling {
            return Ok(());
        }
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.report.borrow_mut().refused = true;
            return Err(E_ABORT.into());
        }
        self.before(&item)
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        if self.recycling {
            self.after(&item, result, &new, false);
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

#[implement(IOperationsProgressDialog)]
struct Silent {
    control: Rc<dyn Control>,
}

#[allow(non_snake_case)]
impl IOperationsProgressDialog_Impl for Silent_Impl {
    fn StartProgressDialog(&self, _: HWND, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn StopProgressDialog(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn SetOperation(&self, _: SPACTION) -> windows::core::Result<()> {
        Ok(())
    }
    fn SetMode(&self, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(
        &self,
        _: u64,
        _: u64,
        bytes: u64,
        total: u64,
        _: u64,
        _: u64,
    ) -> windows::core::Result<()> {
        self.control.progress(bytes, total);
        Ok(())
    }
    fn UpdateLocations(
        &self,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetMilliseconds(&self, _: *mut u64, _: *mut u64) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetOperationStatus(&self) -> windows::core::Result<PDOPSTATUS> {
        Ok(if self.control.cancelled().load(Ordering::Acquire) {
            PDOPS_CANCELLED
        } else {
            PDOPS_RUNNING
        })
    }
}

fn item(path: &Path) -> Result<IShellItem, FmError> {
    let path = wide(path);
    // SAFETY: path 以 0 結尾且在呼叫期間有效。
    unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) }
        .map_err(|e| error::from_windows(&e))
}

/// 不論哪種動作都一定帶：同名就改名（絕不覆蓋）、不帶相依資料夾、不跳視窗、不提升權限。
fn flags(verb: Verb) -> FILEOPERATION_FLAGS {
    let base = FOF_RENAMEONCOLLISION
        | FOF_NO_CONNECTED_ELEMENTS
        | FOF_SILENT
        | FOF_NOERRORUI
        | FOF_NOCONFIRMATION
        | FOF_NOCONFIRMMKDIR;
    match verb {
        // WANTNUKEWARNING：萬一判斷漏了，Windows 會先問，而不是默默永久刪除（實測 2）。
        Verb::Recycle => base | FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING,
        _ => base,
    }
}

/// `source` 與目的資料夾都要是一般寫法、且 Shell 不會改掉的路徑。
/// `verify` 在建好 Shell 項目之後、動手之前呼叫，回錯誤就不做。
pub(crate) fn perform(
    verb: Verb,
    source: &Path,
    control: Rc<dyn Control>,
    verify: &dyn Fn() -> Result<(), FmError>,
) -> Result<Report, FmError> {
    let fail = |e: windows::core::Error| error::from_windows(&e);
    let report: Shared = Rc::default();
    let sink: IFileOperationProgressSink = Sink {
        report: report.clone(),
        control: control.clone(),
        recycling: matches!(verb, Verb::Recycle),
        seen_top: RefCell::new(false),
    }
    .into();
    let dialog: IOperationsProgressDialog = Silent { control }.into();
    let source = item(source)?;
    // SAFETY: COM 由呼叫端的 STA 初始化；傳入的介面與字串在呼叫期間有效。
    let performed = unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(fail)?;
        operation.SetOperationFlags(flags(verb)).map_err(fail)?;
        operation.SetProgressDialog(&dialog).map_err(fail)?;
        match verb {
            Verb::Copy { into, name } => {
                let name = wide(name);
                operation.CopyItem(&source, &item(into)?, PCWSTR(name.as_ptr()), &sink)
            }
            Verb::Move { into, name } => {
                let name = wide(name);
                operation.MoveItem(&source, &item(into)?, PCWSTR(name.as_ptr()), &sink)
            }
            Verb::Recycle | Verb::Purge => operation.DeleteItem(&source, &sink),
        }
        .map_err(fail)?;
        verify()?;
        operation.PerformOperations()
    };
    let mut report = report.take();
    if let Err(failure) = performed {
        if failure.code() == COPYENGINE_E_USER_CANCELLED {
            report.cancelled = true;
        } else {
            report.error.get_or_insert(failure.code());
        }
    }
    Ok(report)
}

/// 整批丟回收筒時，Windows 對其中一項的回報。
pub(crate) struct Binned {
    pub source: PathBuf,
    /// 在回收筒裡的位置；沒丟成是 `None`。
    pub new: Option<PathBuf>,
}

/// 動手每一項之前的最後核對。
pub(crate) type Verify = Box<dyn Fn(&Path) -> bool>;

#[implement(IFileOperationProgressSink)]
struct BatchSink {
    done: Rc<RefCell<Vec<Binned>>>,
    control: Rc<dyn Control>,
    verify: Verify,
}

/// 一批只交一次：逐項啟動的成本比丟一個小檔本身大得多。
///
/// 任何一項不對（取消、核對不過、進不了回收筒、失敗）整批就停在那裡；
/// 呼叫端看回報與磁碟實況，剩下的逐項照舊處理。
pub(crate) fn recycle_all(
    sources: &[&Path],
    control: Rc<dyn Control>,
    verify: Verify,
) -> Result<Vec<Binned>, FmError> {
    let fail = |e: windows::core::Error| error::from_windows(&e);
    let done: Rc<RefCell<Vec<Binned>>> = Rc::default();
    let sink: IFileOperationProgressSink = BatchSink {
        done: done.clone(),
        control: control.clone(),
        verify,
    }
    .into();
    let dialog: IOperationsProgressDialog = Silent { control }.into();
    // SAFETY: COM 由呼叫端的 STA 初始化；傳入的介面在呼叫期間有效。
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(fail)?;
        operation
            .SetOperationFlags(flags(Verb::Recycle))
            .map_err(fail)?;
        operation.SetProgressDialog(&dialog).map_err(fail)?;
        for source in sources {
            operation.DeleteItem(&item(source)?, &sink).map_err(fail)?;
        }
        // 中途停下的原因不在這裡看：剩下的逐項再做一次，各自得到自己的結果。
        let _ = operation.PerformOperations();
    }
    Ok(done.take())
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for BatchSink_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> windows::core::Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            return Err(E_ABORT.into());
        }
        let Some(path) = path_of(&item) else {
            return Err(E_ABORT.into());
        };
        if !self.control.cancelled().load(Ordering::Acquire) {
            self.control.current(&path);
        }
        // `current` 在暫停中會停著；按取消解除等待後，這一項不可以照做。
        if self.control.cancelled().load(Ordering::Acquire) {
            return Err(COPYENGINE_E_USER_CANCELLED.into());
        }
        if !(self.verify)(&path) {
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        if let Some(source) = path_of(&item) {
            let new = path_of(&new).filter(|_| result.is_ok());
            self.done.borrow_mut().push(Binned { source, new });
        }
        Ok(())
    }
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// 複製引擎的錯誤碼 → 給使用者看的說明。
pub(crate) fn explain(result: Option<HRESULT>) -> FmError {
    let Some(code) = result else {
        return error::new(ErrorKind::Other, fm_core::t!(win::shell::no_reason));
    };
    let (kind, text) = match code {
        COPYENGINE_E_ACCESS_DENIED_SRC | COPYENGINE_E_ACCESS_DENIED_DEST => {
            (ErrorKind::AccessDenied, fm_core::t!(win::shell::denied))
        }
        COPYENGINE_E_ACCESSDENIED_READONLY => {
            (ErrorKind::AccessDenied, fm_core::t!(win::shell::read_only))
        }
        COPYENGINE_E_REQUIRES_ELEVATION => (
            ErrorKind::AccessDenied,
            fm_core::t!(win::shell::needs_admin),
        ),
        COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => {
            (ErrorKind::InUse, fm_core::t!(win::shell::in_use))
        }
        COPYENGINE_E_DISK_FULL | COPYENGINE_E_DISK_FULL_CLEAN => {
            (ErrorKind::NoSpace, fm_core::t!(win::shell::no_space))
        }
        COPYENGINE_E_PATH_NOT_FOUND_SRC | COPYENGINE_E_PATH_NOT_FOUND_DEST => {
            (ErrorKind::NotFound, fm_core::t!(win::error::path_not_found))
        }
        COPYENGINE_E_RECYCLE_SIZE_TOO_BIG
        | COPYENGINE_E_RECYCLE_PATH_TOO_LONG
        | COPYENGINE_E_RECYCLE_FORCE_NUKE
        | COPYENGINE_E_RECYCLE_BIN_NOT_FOUND => (
            ErrorKind::NotRecyclable,
            fm_core::t!(win::shell::not_recyclable),
        ),
        _ => return error::from_windows(&windows::core::Error::from_hresult(code)),
    };
    FmError {
        kind,
        message: fm_core::t!(win::shell::with_code(&text, code.0)),
        code: Some(code.0 as u32),
    }
}
