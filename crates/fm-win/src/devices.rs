//! 磁碟清單可能變了的通知：`WM_DEVICECHANGE`（隨身碟、ISO、`net use`）
//! 與 Shell 變更通知（記憶卡放入取出、用檔案總管連線的網路磁碟）。
//!
//! 只說「哪些代號變了」，不問任何磁碟，離線的網路磁碟不會被叫醒。
//! `WM_DEVICECHANGE` 只廣播給最上層視窗，所以這裡開一個看不見的最上層視窗。

use std::cell::RefCell;
use std::sync::Mutex;
use std::thread;

use async_channel::{Receiver, Sender};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    SHCNE_DRIVEADD, SHCNE_DRIVEREMOVED, SHCNE_MEDIAINSERTED, SHCNE_MEDIAREMOVED,
    SHCNRF_NewDelivery, SHCNRF_ShellLevel, SHChangeNotification_Lock, SHChangeNotification_Unlock,
    SHChangeNotifyEntry, SHChangeNotifyRegister, SHGetPathFromIDListW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_VOLUME,
    DEV_BROADCAST_HDR, DEV_BROADCAST_VOLUME, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
    RegisterClassW, WINDOW_EX_STYLE, WM_APP, WM_DEVICECHANGE, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("fm-devices");
/// Shell 通知用的訊息號碼。
const SHELL_CHANGED: u32 = WM_APP + 1;

thread_local! {
    static CHANGES: RefCell<Option<Sender<u32>>> = const { RefCell::new(None) };
}

/// 每個訂閱者的通道，給程式自己發現的變動用。
static SENDERS: Mutex<Vec<Sender<u32>>> = Mutex::new(Vec::new());

/// 不是系統通知、但清單該重列（太慢的磁碟名稱晚到了）。
pub(crate) fn poke() {
    if let Ok(mut senders) = SENDERS.lock() {
        senders.retain(|sender| !sender.is_closed());
        for sender in senders.iter() {
            // 滿了表示已經有一個在等。
            let _ = sender.try_send(0);
        }
    }
}

/// 還沒收走的通知併成一個。執行緒跟著程式活著。
pub(crate) fn watch() -> Receiver<u32> {
    let (sender, receiver) = async_channel::bounded(1);
    if let Ok(mut senders) = SENDERS.lock() {
        senders.push(sender.clone());
    }
    // 開不成就沒有通知，F5 照樣能用。
    let _ = thread::Builder::new()
        .name("fm-devices".into())
        .spawn(move || run(sender));
    receiver
}

fn notify(mask: u32) {
    CHANGES.with_borrow(|changes| {
        // 換掉還沒收走的那一個時，把它的代號併回去。
        if let Some(changes) = changes
            && let Ok(Some(old)) = changes.force_send(mask)
        {
            let _ = changes.force_send(old | mask);
        }
    });
}

/// 磁碟根目錄那一項的代號位元；看不出來就是 0。
fn pidl_mask(pidl: *const ITEMIDLIST) -> u32 {
    let mut path = [0u16; 260];
    // SAFETY: pidl 不是空的才交給系統解讀；path 夠放 MAX_PATH。
    if pidl.is_null() || !unsafe { SHGetPathFromIDListW(pidl, &mut path) }.as_bool() {
        return 0;
    }
    match u8::try_from(path[0]).map(|letter| letter.to_ascii_uppercase()) {
        Ok(letter @ b'A'..=b'Z') if path[1] == u16::from(b':') => 1 << (letter - b'A'),
        _ => 0,
    }
}

/// Shell 通知指到的磁碟。
fn shell_mask(wparam: WPARAM, lparam: LPARAM) -> u32 {
    let mut items: *mut *mut ITEMIDLIST = std::ptr::null_mut();
    let mut event = 0;
    // SAFETY: 參數就是通知訊息帶來的那兩個值；成功才讀，讀完解鎖。
    unsafe {
        let lock = SHChangeNotification_Lock(
            HANDLE(wparam.0 as *mut _),
            lparam.0 as u32,
            Some(&mut items),
            Some(&mut event),
        );
        if lock.is_invalid() {
            return 0;
        }
        let mask = if items.is_null() {
            0
        } else {
            pidl_mask(*items)
        };
        let _ = SHChangeNotification_Unlock(HANDLE(lock.0));
        mask
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_DEVICECHANGE => {
            let event = wparam.0 as u32;
            if (event == DBT_DEVICEARRIVAL || event == DBT_DEVICEREMOVECOMPLETE) && lparam.0 != 0 {
                // SAFETY: 這兩種事件的 lparam 指向以 DEV_BROADCAST_HDR 開頭的結構。
                let header = unsafe { &*(lparam.0 as *const DEV_BROADCAST_HDR) };
                if header.dbch_devicetype == DBT_DEVTYP_VOLUME {
                    // SAFETY: 類型是磁碟區時，整個結構是 DEV_BROADCAST_VOLUME。
                    let volume = unsafe { &*(lparam.0 as *const DEV_BROADCAST_VOLUME) };
                    notify(volume.dbcv_unitmask);
                }
            }
        }
        SHELL_CHANGED => notify(shell_mask(wparam, lparam)),
        _ => {}
    }
    // SAFETY: 原樣轉交給預設處理。
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn run(sender: Sender<u32>) {
    CHANGES.set(Some(sender));
    let class = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: 類別名稱是常數；重複註冊只會回錯誤，不影響後面建立視窗。
    unsafe { RegisterClassW(&class) };
    // SAFETY: 本執行緒建立、不顯示的視窗。
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
            CLASS,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    };
    let Ok(window) = created else {
        return;
    };
    let events = SHCNE_DRIVEADD | SHCNE_DRIVEREMOVED | SHCNE_MEDIAINSERTED | SHCNE_MEDIAREMOVED;
    // 空的 pidl＝整個命名空間。
    let entry = SHChangeNotifyEntry {
        pidl: std::ptr::null_mut(),
        fRecursive: true.into(),
    };
    // SAFETY: 視窗剛建立；entry 只在呼叫期間使用。註冊不成仍有 WM_DEVICECHANGE。
    unsafe {
        SHChangeNotifyRegister(
            window,
            SHCNRF_ShellLevel | SHCNRF_NewDelivery,
            events.0 as i32,
            SHELL_CHANGED,
            1,
            &entry,
        )
    };
    let mut message = MSG::default();
    // SAFETY: 本執行緒自己的訊息迴圈。
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: 剛取出的訊息。
        unsafe { DispatchMessageW(&message) };
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Shell::{SHCNF_FLUSH, SHCNF_PATHW, SHChangeNotify, SHParseDisplayName};
    use windows::Win32::UI::WindowsAndMessaging::{
        DBT_DEVNODES_CHANGED, FindWindowExW, GetWindowThreadProcessId, IsWindowVisible,
        SendMessageW,
    };

    use super::*;

    /// 這個行程自己開的通知視窗。
    fn own_window() -> HWND {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let mut after = None;
            // SAFETY: 只列舉最上層視窗。
            while let Ok(found) = unsafe { FindWindowExW(None, after, CLASS, PCWSTR::null()) } {
                let mut process = 0;
                // SAFETY: process 可寫。
                unsafe { GetWindowThreadProcessId(found, Some(&mut process)) };
                // SAFETY: 沒有參數。
                if process == unsafe { GetCurrentProcessId() } {
                    return found;
                }
                after = Some(found);
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("找不到通知視窗");
    }

    fn send(window: HWND, event: u32, data: &DEV_BROADCAST_VOLUME) {
        // SAFETY: 同一個行程的視窗；SendMessageW 回來之前 data 都有效。
        unsafe {
            SendMessageW(
                window,
                WM_DEVICECHANGE,
                Some(WPARAM(event as usize)),
                Some(LPARAM(std::ptr::from_ref(data) as isize)),
            )
        };
    }

    #[test]
    fn volume_changes_are_reported_once_until_taken() {
        let changes = watch();
        let window = own_window();
        // SAFETY: 只查詢。
        assert!(!unsafe { IsWindowVisible(window) }.as_bool());
        // 開機後系統自己可能剛好送過通知。
        while changes.try_recv().is_ok() {}
        let volume = DEV_BROADCAST_VOLUME {
            dbcv_size: size_of::<DEV_BROADCAST_VOLUME>() as u32,
            dbcv_devicetype: DBT_DEVTYP_VOLUME.0,
            dbcv_unitmask: 1 << 25,
            ..Default::default()
        };
        send(window, DBT_DEVNODES_CHANGED, &volume);
        assert!(changes.is_empty(), "與磁碟無關的變動不理");
        send(window, DBT_DEVICEARRIVAL, &volume);
        let other = DEV_BROADCAST_VOLUME {
            dbcv_unitmask: 1 << 3,
            ..volume
        };
        send(window, DBT_DEVICEREMOVECOMPLETE, &other);
        assert_eq!(changes.len(), 1, "還沒收走的只留一個");
        assert_eq!(changes.try_recv(), Ok(1 << 25 | 1 << 3), "代號併起來");
    }

    #[test]
    fn a_drive_item_is_turned_into_its_letter() {
        let _com = crate::com::init_sta();
        let mut pidl = std::ptr::null_mut();
        // SAFETY: 字串以 0 結尾；回傳的 pidl 用完釋放。
        unsafe {
            SHParseDisplayName(w!("C:\\"), None, &mut pidl, 0, None).unwrap();
        }
        assert_eq!(pidl_mask(pidl), 1 << 2);
        assert_eq!(pidl_mask(std::ptr::null()), 0);
        // SAFETY: 只釋放一次。
        unsafe { CoTaskMemFree(Some(pidl.cast_const().cast())) };
    }

    /// 實測用：送一個假的「放入媒體」廣播（系統上其他程式也會收到，只會重新整理）。
    #[test]
    #[ignore = "會廣播給整個系統"]
    fn a_shell_notice_names_the_drive() {
        let changes = watch();
        own_window();
        thread::sleep(Duration::from_millis(500));
        while changes.try_recv().is_ok() {}
        let root = w!("C:\\");
        // SAFETY: 路徑以 0 結尾，呼叫期間有效。
        unsafe {
            SHChangeNotify(
                SHCNE_MEDIAINSERTED,
                SHCNF_PATHW | SHCNF_FLUSH,
                Some(root.0.cast()),
                None,
            )
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = 0;
        while seen & (1 << 2) == 0 {
            assert!(Instant::now() < deadline, "沒收到，只有 {seen:#x}");
            seen |= changes.try_recv().unwrap_or(0);
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// 實測用：跑起來之後自己掛載、退出一個測試 ISO。
    #[test]
    #[ignore = "要在 60 秒內另外掛載再退出測試 ISO"]
    fn mounting_a_test_image_is_reported() {
        let changes = watch();
        own_window();
        for step in ["掛載", "退出"] {
            println!("等待{step}…");
            let deadline = Instant::now() + Duration::from_secs(60);
            while changes.try_recv().is_err() {
                assert!(Instant::now() < deadline, "沒有收到{step}的通知");
                thread::sleep(Duration::from_millis(50));
            }
            println!("收到{step}的通知");
            thread::sleep(Duration::from_secs(3));
            while changes.try_recv().is_ok() {}
        }
    }
}
