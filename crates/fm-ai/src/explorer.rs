//! 管道不存在時分辨原因：檔案總管沒開，還是開著但「AI 連線」沒打開。
//!
//! 只列出行程清單找同一個使用者的 `fm.exe`。這幾個系統函式在這裡自己宣告，
//! 不為了它多開 `windows` 套件的功能。

use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};

use crate::wire::{self, Handle};

const PROGRAM: &str = "fm.exe";
const SNAPSHOT_PROCESSES: u32 = 0x2;

/// `PROCESSENTRY32W`。
#[repr(C)]
struct Entry {
    size: u32,
    usage: u32,
    process: u32,
    default_heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    exe: [u16; 260],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> HANDLE;
    fn Process32FirstW(snapshot: HANDLE, entry: *mut Entry) -> i32;
    fn Process32NextW(snapshot: HANDLE, entry: *mut Entry) -> i32;
}

/// 目前使用者有沒有開著檔案總管。查不到一律當作沒有。
pub fn running() -> bool {
    let Ok(mine) = wire::current_sid() else {
        return false;
    };
    any_process(|id, name| {
        name.eq_ignore_ascii_case(PROGRAM) && wire::process_sid(id).is_ok_and(|sid| sid == mine)
    })
}

/// 這個行程啟動時的檔名是不是 `fm.exe`（之後改過名也還是）。
pub fn started_as_explorer(process: u32) -> bool {
    any_process(|id, name| id == process && name.eq_ignore_ascii_case(PROGRAM))
}

/// 行程清單（編號、啟動時的檔名）裡有沒有符合的。
fn any_process(found: impl Fn(u32, &str) -> bool) -> bool {
    // SAFETY: 沒有指標參數。
    let snapshot = unsafe { CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return false;
    }
    let snapshot = Handle(snapshot);
    let mut entry = Entry {
        size: size_of::<Entry>() as u32,
        usage: 0,
        process: 0,
        default_heap: 0,
        module: 0,
        threads: 0,
        parent: 0,
        priority: 0,
        flags: 0,
        exe: [0; 260],
    };
    // SAFETY: snapshot 有效；entry 可寫且 size 已填。
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while more != 0 {
        if found(entry.process, &name(&entry.exe)) {
            return true;
        }
        // SAFETY: 同上。
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    false
}

fn name(exe: &[u16]) -> String {
    let length = exe.iter().position(|&c| c == 0).unwrap_or(exe.len());
    String::from_utf16_lossy(&exe[..length])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_explorer_counts() {
        let wide = |s: &str| s.encode_utf16().chain([0, 0x41]).collect::<Vec<_>>();
        let named = |s: &str| name(&wide(s)).eq_ignore_ascii_case(PROGRAM);
        assert!(named("fm.exe"));
        assert!(named("FM.EXE"));
        assert!(!named("fm-ai.exe"));
        assert!(!named("xfm.exe"));
    }
}
