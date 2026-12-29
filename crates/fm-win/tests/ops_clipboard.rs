//! 剪貼簿：跟內建檔案總管的格式互通。
//!
//! 會動到系統剪貼簿，平常不跑。要單獨跑（期間不要在別的地方複製東西）：
//! `cargo test -p fm-win --test ops_clipboard -- --ignored --nocapture`
//!
//! 先存下原內容、測完放回；裡面有放不回去的格式就不跑（直接失敗並說明）。

mod ops_support;

use fm_core::ops::{FileOps, Target};
use ops_support::*;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::OleGetClipboard;
use windows::Win32::UI::Shell::{
    FOF_NOERRORUI, FOF_RENAMEONCOLLISION, FOF_SILENT, FileOperation, IFileOperation, IShellItem,
    SHCreateItemFromParsingName,
};
use windows::core::PCWSTR;

const CF_TEXT: u32 = 1;
const CF_OEMTEXT: u32 = 7;
const CF_UNICODETEXT: u32 = 13;
const CF_LOCALE: u32 = 16;

/// OLE 自己的記號，沒有使用者的內容（有內容的資料物件會另外列出各個格式）。
fn ole_bookkeeping(format: u32) -> bool {
    let mut name = [0u16; 64];
    // SAFETY: 長度由切片帶入；不是註冊格式時回 0。
    let length = unsafe { GetClipboardFormatNameW(format, &mut name) };
    let name = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    name == "DataObject" || name == "Ole Private Data"
}

/// 原本的文字；剪貼簿裡有別的東西（圖片、別人剪下的檔案…）回 `None`，不去動它。
fn saved() -> Option<Option<Vec<u8>>> {
    // SAFETY: 開啟後在同一執行緒關閉；讀到的資料在關閉前複製出來。
    unsafe {
        OpenClipboard(None).ok()?;
        let mut format = 0;
        let mut only_text = true;
        let mut real = 0;
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            if ole_bookkeeping(format) {
                continue;
            }
            real += 1;
            let text = [CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE].contains(&format);
            if !text {
                eprintln!("剪貼簿裡有放不回去的格式 {format}");
            }
            only_text &= text;
        }
        eprintln!(
            "剪貼簿格式數：{}（其中有內容的 {real}）",
            CountClipboardFormats()
        );
        let empty = real == 0;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|data| {
            let memory = HGLOBAL(data.0);
            let size = GlobalSize(memory);
            let source = GlobalLock(memory);
            if source.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(source.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        });
        CloseClipboard().ok()?;
        (empty || only_text && text.is_some()).then_some(text)
    }
}

fn restore(text: Option<Vec<u8>>) {
    // SAFETY: 開啟、清空、放回、關閉；配置多少寫多少。
    unsafe {
        OpenClipboard(Some(
            windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow(),
        ))
        .unwrap();
        let _ = EmptyClipboard();
        if let Some(bytes) = text {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let target = GlobalLock(memory);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(memory);
            let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0)));
        }
        CloseClipboard().unwrap();
    }
}

/// 測完（含中途失敗）放回原內容。
struct PutBack(Option<Vec<u8>>);

impl Drop for PutBack {
    fn drop(&mut self) {
        restore(self.0.take());
    }
}

/// 讓 Windows 自己拿剪貼簿的內容去複製（內建檔案總管貼上走的就是 Shell 的這份資料物件）。
fn paste_with_the_shell(into: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = into.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: 本執行緒先初始化 COM；字串以 0 結尾。
    unsafe {
        let data = OleGetClipboard().unwrap();
        let folder: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).unwrap();
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).unwrap();
        operation
            .SetOperationFlags(FOF_SILENT | FOF_NOERRORUI | FOF_RENAMEONCOLLISION)
            .unwrap();
        operation.CopyItems(&data, &folder).unwrap();
        operation.PerformOperations().unwrap();
    }
}

#[test]
#[ignore = "會動到系統剪貼簿，要單獨指定才跑"]
fn clipboard_round_trip() {
    let original = saved().expect("剪貼簿裡有放不回去的內容，沒有跑。先複製一段純文字再試。");
    let _put_back = PutBack(original);
    // SAFETY: 這個測試執行緒自己初始化。
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let sandbox = Sandbox::new("clip");
    let first = sandbox.file("中文 😀.txt", "1");
    let second = sandbox.folder("資料夾");
    let items = targets(&[&first, &second]);
    let ops = &sandbox.ops;
    let read = || ops.clipboard().recv_blocking().unwrap().unwrap();

    for cut in [false, true] {
        let set = ops
            .set_clipboard(items.clone(), cut)
            .recv_blocking()
            .unwrap()
            .unwrap();
        let got = read().unwrap();
        assert_eq!(got, set);
        assert_eq!((got.cut, &got.items), (cut, &items), "自己放的要帶 ID");
        let pasted = sandbox.folder(if cut { "pasted-cut" } else { "pasted" });
        paste_with_the_shell(&pasted);
        assert_eq!(ops_support::read(&pasted.join("中文 😀.txt")), "1");
        assert!(pasted.join("資料夾").is_dir());
    }

    // 別的程式放的（沒有記下 ID）：另一個實例讀。
    let other = fm_win::WindowsFileOps::new(sandbox.dir.join(".other"));
    let foreign = other.clipboard().recv_blocking().unwrap().unwrap().unwrap();
    assert!(foreign.cut);
    assert!(foreign.items.iter().all(|i: &Target| i.id.is_none()));

    // 剪下 B 之後不等回覆就讀：讀到的一定是 B，不是先前的 A。
    let a = ops.set_clipboard(items[..1].to_vec(), true);
    let b = ops.set_clipboard(items[1..].to_vec(), true);
    let got = ops.clipboard();
    a.recv_blocking().unwrap().unwrap();
    b.recv_blocking().unwrap().unwrap();
    let got = got.recv_blocking().unwrap().unwrap().unwrap();
    assert_eq!(got.items, items[1..]);

    // 寫入失敗：不可以把舊內容交出去。
    let bad = vec![Target {
        path: sandbox.dir.join("name."),
        id: None,
    }];
    let failed = ops.set_clipboard(bad, true);
    let after = ops.clipboard();
    assert!(failed.recv_blocking().unwrap().is_err());
    assert!(after.recv_blocking().unwrap().is_err());
    ops.set_clipboard(items.clone(), true)
        .recv_blocking()
        .unwrap()
        .unwrap();
    let foreign = other.clipboard().recv_blocking().unwrap().unwrap().unwrap();

    // 序號不對就不清。
    ops.clear_clipboard(foreign.sequence.wrapping_sub(1))
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(read().is_some());
    ops.clear_clipboard(foreign.sequence)
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(read().is_none());
}
