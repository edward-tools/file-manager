//! 剪貼簿：`CF_HDROP`＋`Preferred DropEffect`，跟內建檔案總管互通。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::ops::{Clip, Target};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_HDROP, OleGetClipboard};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

use super::identity;
use crate::{error, reply};

const EFFECT_COPY: u32 = 1;
const EFFECT_MOVE: u32 = 2;

#[derive(Default)]
pub(crate) struct State {
    /// 自己放進去的那一次：序號與原本的項目（含 ID）。
    own: Option<(u32, Vec<Target>)>,
    /// 上一次寫入失敗時的序號。還是這個序號＝剪貼簿裡是舊的（或半套的）內容。
    failed: Option<u32>,
}

pub(crate) type Memory = Mutex<State>;

type Task = Box<dyn FnOnce() + Send>;

/// 剪貼簿的讀、寫、清除全部在同一條執行緒照呼叫順序做：
/// 剛剪下就貼上，讀到的一定是寫完之後的內容。
#[derive(Default)]
pub(crate) struct Line {
    sender: Mutex<Option<mpsc::Sender<Task>>>,
    memory: Arc<Memory>,
}

impl Line {
    pub(crate) fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Memory) -> Result<T, FmError> + Send + 'static,
    ) -> Reply<T> {
        let (once, receiver) = reply::channel();
        let (memory, answer) = (self.memory.clone(), once.clone());
        let task: Task = Box::new(move || answer.send(job(&memory)));
        let mut sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        if sender.is_none() {
            let (send, tasks) = mpsc::channel::<Task>();
            let spawned = thread::Builder::new()
                .name("fm-clipboard".into())
                .spawn(move || tasks.into_iter().for_each(|task| task()));
            if spawned.is_ok() {
                *sender = Some(send);
            }
        }
        if sender.as_ref().is_none_or(|send| send.send(task).is_err()) {
            *sender = None;
            once.send(Err(busy()));
        }
        receiver
    }
}

fn busy() -> FmError {
    error::new(ErrorKind::Busy, fm_core::t!(win::clipboard::busy))
}

/// 只問格式在不在，不用打開剪貼簿，不會被別的程式卡住。
pub(crate) fn has_files() -> bool {
    // SAFETY: 只傳格式編號；固定的 0 結尾字串。
    unsafe {
        let described = RegisterClipboardFormatW(w!("FileGroupDescriptorW"));
        IsClipboardFormatAvailable(u32::from(CF_HDROP.0)).is_ok()
            || IsClipboardFormatAvailable(described).is_ok()
    }
}

/// 剪貼簿現在的資料物件與序號。在 `OleInitialize` 過的執行緒呼叫。
pub(super) fn data_object() -> Result<(IDataObject, u32), FmError> {
    // SAFETY: 呼叫端的執行緒已經 OleInitialize。
    let data = unsafe { OleGetClipboard() }.map_err(|e| error::from_windows(&e))?;
    // SAFETY: 沒有參數。
    Ok((data, unsafe { GetClipboardSequenceNumber() }))
}

/// 放資料需要一個擁有者視窗；只收訊息、看不到。
struct Owner(HWND);

impl Owner {
    fn new() -> Result<Self, FmError> {
        // SAFETY: 用系統內建類別建一個訊息視窗，沒有自訂的視窗程序。
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        };
        window.map(Self).map_err(|e| error::from_windows(&e))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: 本執行緒建立的視窗，只銷毀一次。
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// 開著剪貼簿的期間。
struct Open;

impl Open {
    fn new(owner: Option<HWND>) -> Result<Self, FmError> {
        for _ in 0..50 {
            // SAFETY: owner 是本執行緒的視窗或 None。
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(busy())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: 配對成功的 OpenClipboard。
        let _ = unsafe { CloseClipboard() };
    }
}

fn effect_format() -> u32 {
    // SAFETY: 固定的 0 結尾字串。
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

/// 把位元組交給剪貼簿。
fn put(format: u32, bytes: &[u8]) -> Result<(), FmError> {
    let fail = |e: windows::core::Error| error::from_windows(&e);
    // SAFETY: 配置 bytes.len() 後只寫這麼多；交給系統成功後不再碰，失敗則自己釋放。
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(fail)?;
        let target = GlobalLock(memory);
        if target.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(busy());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
        if let Err(failure) = SetClipboardData(format, Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(fail(failure));
        }
    }
    Ok(())
}

/// `DROPFILES` 後面接每個路徑（0 結尾），最後再一個 0。
pub(super) fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let header = size_of::<DROPFILES>();
    let mut bytes = vec![0u8; header];
    bytes[..4].copy_from_slice(&(header as u32).to_le_bytes());
    // fWide
    bytes[header - 4..].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        let units = path.as_os_str().encode_wide().chain(Some(0));
        bytes.extend(units.flat_map(u16::to_le_bytes));
    }
    bytes.extend([0, 0]);
    bytes
}

/// 開著剪貼簿時讀檔案清單。
fn paths() -> Result<Vec<PathBuf>, FmError> {
    // SAFETY: 剪貼簿開著；回傳的 handle 由系統持有，只在關閉前讀。
    let data =
        unsafe { GetClipboardData(u32::from(CF_HDROP.0)) }.map_err(|e| error::from_windows(&e))?;
    let drop = HDROP(data.0);
    // SAFETY: drop 是 CF_HDROP 資料；索引 -1 查數量。
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    Ok((0..count)
        .map(|index| {
            // SAFETY: 同上，先查長度再讀。
            let length = unsafe { DragQueryFileW(drop, index, None) } as usize;
            let mut buffer = vec![0u16; length + 1];
            // SAFETY: buffer 長度由切片帶入。
            let read = unsafe { DragQueryFileW(drop, index, Some(&mut buffer)) } as usize;
            PathBuf::from(OsString::from_wide(&buffer[..read]))
        })
        .collect())
}

/// 開著剪貼簿時讀「剪下還是複製」；沒有當成複製。
fn cut() -> bool {
    // SAFETY: 剪貼簿開著；讀前確認大小至少 4。
    unsafe {
        let Ok(data) = GetClipboardData(effect_format()) else {
            return false;
        };
        let memory = HGLOBAL(data.0);
        if GlobalSize(memory) < 4 {
            return false;
        }
        let value = GlobalLock(memory);
        if value.is_null() {
            return false;
        }
        let effect = value.cast::<u32>().read_unaligned();
        let _ = GlobalUnlock(memory);
        effect & EFFECT_MOVE != 0
    }
}

fn sequence() -> u32 {
    // SAFETY: 沒有參數。
    unsafe { GetClipboardSequenceNumber() }
}

pub(crate) fn read(memory: &Memory) -> Result<Option<Clip>, FmError> {
    let failed = memory.lock().unwrap_or_else(PoisonError::into_inner).failed;
    if failed == Some(sequence()) {
        return Err(error::new(
            ErrorKind::Other,
            fm_core::t!(win::clipboard::not_written),
        ));
    }
    // SAFETY: 只查詢格式。
    if unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_err() {
        return Ok(None);
    }
    let _open = Open::new(None)?;
    let (number, paths, cut) = (sequence(), paths()?, cut());
    let remembered = memory.lock().unwrap_or_else(PoisonError::into_inner);
    let own = remembered
        .own
        .as_ref()
        .filter(|(n, items)| *n == number && items.iter().map(|i| &i.path).eq(paths.iter()));
    let items = match own {
        Some((_, items)) => items.clone(),
        None => paths
            .into_iter()
            .map(|path| Target { path, id: None })
            .collect(),
    };
    Ok(Some(Clip {
        items,
        cut,
        sequence: number,
    }))
}

pub(crate) fn write(memory: &Memory, items: Vec<Target>, cut: bool) -> Result<Clip, FmError> {
    let written = place(items, cut);
    let mut state = memory.lock().unwrap_or_else(PoisonError::into_inner);
    state.failed = written.is_err().then(sequence);
    if let Ok(clip) = &written {
        state.own = Some((clip.sequence, clip.items.clone()));
    }
    written
}

fn place(items: Vec<Target>, cut: bool) -> Result<Clip, FmError> {
    if items.is_empty() {
        return Err(error::new(
            ErrorKind::Other,
            fm_core::t!(win::clipboard::nothing),
        ));
    }
    // 別的程式讀不懂 Shell 會改掉的名稱，不放進去。
    let items = items
        .into_iter()
        .map(|item| {
            Ok(Target {
                path: identity::shell_safe(&item.path)?,
                id: item.id,
            })
        })
        .collect::<Result<Vec<_>, FmError>>()?;
    let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
    let owner = Owner::new()?;
    {
        let _open = Open::new(Some(owner.0))?;
        // SAFETY: 剪貼簿開著且屬於 owner。
        unsafe { EmptyClipboard() }.map_err(|e| error::from_windows(&e))?;
        let effect = if cut { EFFECT_MOVE } else { EFFECT_COPY };
        let filled = put(u32::from(CF_HDROP.0), &drop_files(&paths))
            .and_then(|()| put(effect_format(), &effect.to_le_bytes()));
        if let Err(failure) = filled {
            // 不留半套。
            // SAFETY: 剪貼簿還開著且屬於 owner。
            let _ = unsafe { EmptyClipboard() };
            return Err(failure);
        }
    }
    // 序號在關閉之後才定下來。
    Ok(Clip {
        items,
        cut,
        sequence: sequence(),
    })
}

/// 內容還是那一次的才清掉。
pub(crate) fn clear(expected: u32) -> Result<(), FmError> {
    let owner = Owner::new()?;
    let _open = Open::new(Some(owner.0))?;
    if sequence() != expected {
        return Ok(());
    }
    // SAFETY: 剪貼簿開著，期間別人換不了內容。
    unsafe { EmptyClipboard() }.map_err(|e| error::from_windows(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_done_in_the_order_they_were_made() {
        let line = Line::default();
        let order = Arc::new(Mutex::new(Vec::new()));
        let note = |name: &'static str, wait: u64| {
            let order = order.clone();
            line.run(move |_| {
                thread::sleep(Duration::from_millis(wait));
                order.lock().unwrap().push(name);
                Ok(())
            })
        };
        let first = note("write", 200);
        let second = note("read", 0);
        second.recv_blocking().unwrap().unwrap();
        first.recv_blocking().unwrap().unwrap();
        assert_eq!(*order.lock().unwrap(), ["write", "read"]);
    }

    /// 只用不會碰到系統剪貼簿的失敗（名稱結尾是點，開剪貼簿之前就被擋下）。
    #[test]
    fn after_a_failed_write_the_old_content_is_not_handed_out() {
        let line = Line::default();
        let bad = vec![Target {
            path: PathBuf::from(r"C:\t\name."),
            id: None,
        }];
        let written = line.run(move |memory| write(memory, bad, true));
        let read = line.run(read);
        assert!(written.recv_blocking().unwrap().is_err());
        let refused = read.recv_blocking().unwrap().unwrap_err();
        assert!(refused.message.contains("舊的內容"), "{}", refused.message);
    }
}
