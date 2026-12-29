//! 整顆磁碟的監看。執行緒只收通知、解析、送出，才跟得上大量變動。

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use windows::Win32::Foundation::{ERROR_NOTIFY_ENUM_DIR, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_NOTIFY_CHANGE_ATTRIBUTES,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

use crate::watch::{Handle, open_directory};

/// 本機磁碟沒有 64 KB 的限制；大一點才不會在大量變動時溢位。
const BUFFER_WORDS: usize = 256 * 1024;

// SAFETY: 核心物件的 handle 可以跨執行緒使用。
unsafe impl Send for Handle {}
// SAFETY: 同上；事件的設定與等待本來就是給多執行緒用的。
unsafe impl Sync for Handle {}

/// 相對於根的路徑（WTF-8、`\` 分隔）。
#[derive(Debug, PartialEq, Eq, Clone, Hash)]
pub(super) enum Change {
    /// 新增、刪除或內容改了：去看它現在的樣子。
    Touched(Vec<u8>),
    Renamed {
        from: Vec<u8>,
        to: Vec<u8>,
    },
}

pub(super) enum Signal {
    Changes(Vec<Change>),
    /// 變化太多有漏，要整顆重掃。
    Overflow,
    /// 監看中斷，不會再有通知。
    Broken,
}

pub(super) struct Monitor {
    stop: Arc<Handle>,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: 事件仍然有效。
        let _ = unsafe { SetEvent(self.stop.0) };
    }
}

fn event(manual: bool) -> Option<Handle> {
    // SAFETY: 初始未觸發、不具名的事件。
    unsafe { CreateEventW(None, manual, false, PCWSTR::null()) }
        .ok()
        .map(Handle)
}

/// 回傳時第一次讀取已經送出，之後的變化都收得到。開不起來回 `None`。
pub(super) fn start(root: &Path, sink: impl Fn(Signal) + Send + 'static) -> Option<Monitor> {
    let directory = open_directory(root)?;
    let stop = Arc::new(event(true)?);
    let stopped = stop.clone();
    let (armed, ready) = mpsc::channel();
    thread::Builder::new()
        .name("fm-monitor".into())
        .spawn(move || run(&directory, &stopped, &armed, &sink))
        .ok()?;
    ready.recv().ok()?.then_some(Monitor { stop })
}

fn issue(directory: &Handle, buffer: &mut [u32], overlapped: &mut OVERLAPPED) -> bool {
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE;
    // SAFETY: buffer（DWORD 對齊）與 overlapped 在這次讀取結束前不會被釋放
    // （`run` 離開前一定先取消並等它完成）。
    unsafe {
        ReadDirectoryChangesW(
            directory.0,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 4) as u32,
            true,
            filter,
            None,
            Some(overlapped),
            None,
        )
    }
    .is_ok()
}

fn run(directory: &Handle, stop: &Handle, armed: &mpsc::Sender<bool>, sink: &impl Fn(Signal)) {
    let Some(done) = event(false) else {
        let _ = armed.send(false);
        return;
    };
    let mut buffer = vec![0u32; BUFFER_WORDS];
    let mut overlapped = Box::new(OVERLAPPED {
        hEvent: done.0,
        ..Default::default()
    });
    let mut active = issue(directory, &mut buffer, &mut overlapped);
    let _ = armed.send(active);
    while active {
        // SAFETY: 兩個事件都有效。
        let woke = unsafe { WaitForMultipleObjects(&[done.0, stop.0], false, INFINITE) };
        if woke != WAIT_OBJECT_0 {
            break;
        }
        let mut bytes = 0u32;
        // SAFETY: overlapped 是剛完成的這一次讀取。
        let result = unsafe { GetOverlappedResult(directory.0, &*overlapped, &mut bytes, false) };
        active = false;
        match result {
            Ok(()) if bytes > 0 => {
                let changes = parse(&buffer, bytes as usize);
                active = issue(directory, &mut buffer, &mut overlapped);
                sink(Signal::Changes(changes));
            }
            Err(failure) if failure.code() != ERROR_NOTIFY_ENUM_DIR.to_hresult() => break,
            _ => {
                active = issue(directory, &mut buffer, &mut overlapped);
                sink(Signal::Overflow);
            }
        }
        if !active {
            break;
        }
    }
    // SAFETY: 事件有效；只是查詢是否被要求停止。
    let asked = unsafe { WaitForMultipleObjects(&[stop.0], false, 0) } == WAIT_OBJECT_0;
    if active {
        let mut bytes = 0u32;
        // SAFETY: 取消並等它結束，緩衝區才能釋放。
        unsafe {
            let _ = CancelIoEx(directory.0, Some(&*overlapped));
            let _ = GetOverlappedResult(directory.0, &*overlapped, &mut bytes, true);
        }
    }
    if !asked {
        sink(Signal::Broken);
    }
}

/// `FILE_NOTIFY_INFORMATION` 鏈：下一筆偏移、動作、名稱位元組數、名稱。
fn parse(buffer: &[u32], bytes: usize) -> Vec<Change> {
    let words = &buffer[..bytes.div_ceil(4).min(buffer.len())];
    let mut changes = Vec::new();
    let mut renaming: Option<Vec<u8>> = None;
    let mut at = 0;
    while let Some([next, action, length, rest @ ..]) = words.get(at..) {
        let units: Vec<u16> = rest
            .iter()
            .flat_map(|w| [*w as u16, (*w >> 16) as u16])
            .take(*length as usize / 2)
            .collect();
        let name = OsString::from_wide(&units).into_encoded_bytes();
        match windows::Win32::Storage::FileSystem::FILE_ACTION(*action) {
            FILE_ACTION_RENAMED_OLD_NAME => renaming = Some(name),
            FILE_ACTION_RENAMED_NEW_NAME => changes.push(match renaming.take() {
                Some(from) => Change::Renamed { from, to: name },
                None => Change::Touched(name),
            }),
            _ => changes.push(Change::Touched(name)),
        }
        if *next == 0 {
            break;
        }
        at += *next as usize / 4;
    }
    changes.extend(renaming.map(Change::Touched));
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(out: &mut Vec<u32>, action: u32, name: &str, last: bool) {
        let units: Vec<u16> = name.encode_utf16().collect();
        let words = 3 + units.len().div_ceil(2);
        out.push(if last { 0 } else { words as u32 * 4 });
        out.push(action);
        out.push(units.len() as u32 * 2);
        for pair in units.chunks(2) {
            out.push(u32::from(pair[0]) | u32::from(*pair.get(1).unwrap_or(&0)) << 16);
        }
    }

    #[test]
    fn rename_pairs_become_one_change() {
        let mut buffer = Vec::new();
        record(&mut buffer, FILE_ACTION_RENAMED_OLD_NAME.0, "a\\舊", false);
        record(
            &mut buffer,
            FILE_ACTION_RENAMED_NEW_NAME.0,
            "a\\新名",
            false,
        );
        record(&mut buffer, 1, "x", true);
        let changes = parse(&buffer, buffer.len() * 4);
        let renamed = Change::Renamed {
            from: "a\\舊".into(),
            to: "a\\新名".into(),
        };
        assert_eq!(changes, [renamed, Change::Touched("x".into())]);
    }
}
