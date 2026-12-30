//! 另外啟動的引擎行程（`fm-dl.exe`、`fm-net.exe`）共用的部分：
//!
//! - 用完整路徑啟動、不經過 shell，子行程只拿到它那兩個管道控制代碼。
//! - 檔案總管不管怎麼結束，寫入端都會跟著關閉，引擎就自己收尾結束。

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{
    HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

/// 讀引擎輸出的那條執行緒要帶的東西。
pub(crate) struct Watch {
    pub pid: u32,
    /// 讀完（管道關閉）要設成 `false`。
    pub alive: Arc<AtomicBool>,
    /// 是我們要它結束的，不算意外。
    pub closing: Arc<AtomicBool>,
}

/// 一個跑著的引擎。
pub(crate) struct Child {
    input: File,
    process: OwnedHandle,
    alive: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
    /// 送給它幾個指令了。
    written: AtomicU64,
    pid: u32,
}

impl Child {
    pub fn spawn(
        program: &Path,
        state_dir: &Path,
        thread_name: &str,
        read: impl FnOnce(File, Watch) + Send + 'static,
    ) -> io::Result<Self> {
        let arguments = [OsStr::new("--state-dir"), state_dir.as_os_str()];
        let started = launch(program, &arguments, PROCESS_CREATION_FLAGS(0))?;
        let (input, output, process, pid) =
            (started.input, started.output, started.process, started.pid);
        let alive = Arc::new(AtomicBool::new(true));
        let closing = Arc::new(AtomicBool::new(false));
        let watch = Watch {
            pid,
            alive: alive.clone(),
            closing: closing.clone(),
        };
        let reader = thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || read(output, watch))?;
        Ok(Self {
            input,
            process,
            alive,
            closing,
            reader: Some(reader),
            written: AtomicU64::new(0),
            pid,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn running(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn written(&self) -> u64 {
        self.written.load(Ordering::SeqCst)
    }

    /// 送一行（含換行）。送不到就當它結束了。
    pub fn write_line(&mut self, line: &[u8]) -> bool {
        self.written.fetch_add(1, Ordering::SeqCst);
        let sent = self.input.write_all(line).is_ok();
        if !sent {
            self.alive.store(false, Ordering::SeqCst);
        }
        sent
    }

    /// 關掉它的標準輸入，等它收尾結束（最多 `wait_ms` 毫秒）。回 `false` 是時限內沒結束。
    pub fn stop(self, wait_ms: u32) -> bool {
        // 已經自己結束的不算我們要它結束的。
        if self.alive.load(Ordering::SeqCst) {
            self.closing.store(true, Ordering::SeqCst);
        }
        drop(self.input);
        let process = HANDLE(self.process.as_raw_handle());
        // SAFETY: 行程控制代碼在這個函式結束前有效。
        if unsafe { WaitForSingleObject(process, wait_ms) } != WAIT_OBJECT_0 {
            return false;
        }
        if let Some(reader) = self.reader {
            let _ = reader.join();
        }
        true
    }
}

/// 一個管道；`theirs` 那一端可以被子行程繼承，我們這端不行。
fn pipe(child_reads: bool) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    // SAFETY: 兩個輸出變數在呼叫期間有效；預設兩端都不可繼承。
    unsafe { CreatePipe(&mut read, &mut write, None, 0) }?;
    // SAFETY: 剛建立的控制代碼，只由這兩個物件擁有。
    let (read, write) = unsafe {
        (
            OwnedHandle::from_raw_handle(read.0),
            OwnedHandle::from_raw_handle(write.0),
        )
    };
    let (ours, theirs) = if child_reads {
        (write, read)
    } else {
        (read, write)
    };
    // SAFETY: theirs 是有效的控制代碼。
    unsafe {
        SetHandleInformation(
            HANDLE(theirs.as_raw_handle()),
            HANDLE_FLAG_INHERIT.0,
            HANDLE_FLAG_INHERIT,
        )
    }?;
    Ok((ours, theirs))
}

/// 加上引號的一個引數；結尾的反斜線要加倍，才不會吃掉引號。
fn quoted(argument: &OsStr) -> Vec<u16> {
    let inner: Vec<u16> = argument.encode_wide().collect();
    let slashes = inner
        .iter()
        .rev()
        .take_while(|&&c| c == u16::from(b'\\'))
        .count();
    let mut out = vec![u16::from(b'"')];
    out.extend(&inner);
    out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
    out.push(u16::from(b'"'));
    out
}

fn command_line(program: &Path, arguments: &[&OsStr]) -> Vec<u16> {
    let mut line = quoted(program.as_os_str());
    for argument in arguments {
        line.push(u16::from(b' '));
        line.extend(quoted(argument));
    }
    line.push(0);
    line
}

/// 「只繼承這幾個控制代碼」的清單。
struct HandleList {
    buffer: Vec<usize>,
}

impl HandleList {
    fn new(handles: &[HANDLE]) -> io::Result<HandleList> {
        let mut size = 0;
        // SAFETY: 第一次只問需要多大，失敗是預期的。
        let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut size) };
        let mut list = HandleList {
            buffer: vec![0; size.div_ceil(size_of::<usize>())],
        };
        // SAFETY: 緩衝區至少 size 位元組，且以指標大小對齊。
        unsafe { InitializeProcThreadAttributeList(Some(list.pointer()), 1, None, &mut size) }?;
        // SAFETY: handles 在 CreateProcessW 用完清單之前都有效（呼叫端持有）。
        unsafe {
            UpdateProcThreadAttribute(
                list.pointer(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast::<c_void>()),
                size_of_val(handles),
                None,
                None,
            )
        }?;
        Ok(list)
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_mut_ptr().cast())
    }
}

impl Drop for HandleList {
    fn drop(&mut self) {
        // SAFETY: 清單已經初始化過，只清一次。
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

pub(crate) struct Started {
    /// 寫給它的。
    pub input: File,
    /// 它寫出來的。
    pub output: File,
    pub process: OwnedHandle,
    /// 帶 `CREATE_SUSPENDED` 啟動時要叫它開始跑。
    pub thread: OwnedHandle,
    pub pid: u32,
}

/// 啟動子行程：只讓它拿到兩個管道。
pub(crate) fn launch(
    program: &Path,
    arguments: &[&OsStr],
    flags: PROCESS_CREATION_FLAGS,
) -> io::Result<Started> {
    let (input, their_input) = pipe(true)?;
    let (output, their_output) = pipe(false)?;
    let handles = [
        HANDLE(their_input.as_raw_handle()),
        HANDLE(their_output.as_raw_handle()),
    ];
    let mut list = HandleList::new(&handles)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.lpAttributeList = list.pointer();
    let application: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    // 子行程用跟這裡一樣的語言。
    let language = fm_core::i18n::screen().code();
    let mut all = arguments.to_vec();
    all.extend([OsStr::new("--lang"), OsStr::new(language)]);
    let mut line = command_line(program, &all);
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: 所有字串以 0 結尾並在呼叫期間有效；startup 帶著有效的屬性清單。
    unsafe {
        CreateProcessW(
            PCWSTR(application.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            true,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | flags,
            None,
            PCWSTR::null(),
            &startup.StartupInfo,
            &mut info,
        )
    }?;
    // SAFETY: 成功時兩個控制代碼都是我們的。
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess.0),
            OwnedHandle::from_raw_handle(info.hThread.0),
        )
    };
    Ok(Started {
        input: File::from(input),
        output: File::from(output),
        process,
        thread,
        pid: info.dwProcessId,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_survives_trailing_backslashes() {
        let text = |s: &str| String::from_utf16(&quoted(OsStr::new(s))).unwrap();
        assert_eq!(text(r"C:\a b"), r#""C:\a b""#);
        assert_eq!(text(r"C:\"), r#""C:\\""#);
    }
}
