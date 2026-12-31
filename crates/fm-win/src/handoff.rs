//! `fm.exe --select <路徑>`：已經開著就交給最近使用的那個視窗。
//!
//! 每個視窗在自己身上掛一個屬性（名稱帶識別字，值是最後一次使用的時間），
//! 新啟動的那個找值最大的，用 `WM_COPYDATA` 把路徑送過去。
//! 收到的只會拿來「選取」：格式不對就丟掉，不開啟、不執行任何東西。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};

use async_channel::{Receiver, Sender};
use fm_ai::wire;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetPropW, GetWindowThreadProcessId, IsIconic,
    RemovePropW, SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, SetPropW,
    ShowWindowAsync, WM_COPYDATA, WM_NCDESTROY,
};
use windows::core::{BOOL, PCWSTR};

/// `COPYDATASTRUCT::dwData`：內容是要選取的完整路徑（UTF-16，沒有結尾的 0）。
const SELECT: usize = 0x464D_0001;
/// Windows 路徑最長這麼多個字元。
const LONGEST: usize = 32_767;
/// 這個子類別的編號。
const SUBCLASS: usize = 0x464D;
/// 對方多久沒回就當作沒有，自己開一個。
const WAIT_MS: u32 = 5_000;

/// 識別字：同一份設定資料夾的視窗才互相轉送，測試用的另一份不會轉到使用者開著的。
pub fn identity(config_dir: &Path) -> String {
    // 偵錯版可以另外指定，正式版不看。
    let other = std::env::var("FM_SELECT_ID")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .unwrap_or_default();
    let folder = config_dir.to_string_lossy().to_lowercase();
    // FNV-1a。
    let hash = folder.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("FileManagerFm.Select.{hash:016x}{other}")
}

/// 只收磁碟機或網路共用開頭的完整路徑。`\\?\` 開頭的改成一般寫法。
pub fn select_target(path: &Path) -> Option<PathBuf> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > LONGEST || wide.iter().any(|&c| c < 32) {
        return None;
    }
    let plain = match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(_) | Prefix::UNC(..) => path.to_path_buf(),
            Prefix::VerbatimDisk(_) => PathBuf::from(OsString::from_wide(&wide[4..])),
            // `\\?\UNC\` 換成 `\\`。
            Prefix::VerbatimUNC(..) => {
                let mut out = vec![u16::from(b'\\'); 2];
                out.extend(wide.get(8..)?);
                PathBuf::from(OsString::from_wide(&out))
            }
            Prefix::Verbatim(_) | Prefix::DeviceNS(_) => return None,
        },
        _ => return None,
    };
    plain.has_root().then_some(plain)
}

/// 掛在一個視窗上的接收端；丟掉就不再收。
pub struct Listener {
    window: isize,
    name: Vec<u16>,
    pub requests: Receiver<PathBuf>,
}

/// 子類別程序拿的資料。
struct Inbox {
    name: Vec<u16>,
    requests: Sender<PathBuf>,
}

/// 只能在建立 `window` 的執行緒呼叫。掛不上回 `None`。
pub fn listen(window: isize, identity: &str) -> Option<Listener> {
    let name = path_text(identity);
    let (sender, requests) = async_channel::bounded(8);
    let inbox = Box::into_raw(Box::new(Inbox {
        name: name.clone(),
        requests: sender,
    }));
    // SAFETY: inbox 在視窗銷毀（WM_NCDESTROY）時收回。
    let hooked = unsafe {
        SetWindowSubclass(
            HWND(window as *mut _),
            Some(receive),
            SUBCLASS,
            inbox as usize,
        )
    };
    if !hooked.as_bool() {
        // SAFETY: 沒掛上，沒有別人拿著。
        drop(unsafe { Box::from_raw(inbox) });
        return None;
    }
    let listener = Listener {
        window,
        name,
        requests,
    };
    listener.used();
    Some(listener)
}

impl Listener {
    /// 這個視窗剛被使用。
    pub fn used(&self) {
        // SAFETY: name 以 0 結尾；屬性值只是一個數字，不是真的 handle。
        let _ = unsafe {
            SetPropW(
                HWND(self.window as *mut _),
                PCWSTR(self.name.as_ptr()),
                Some(HANDLE(GetTickCount64() as usize as *mut _)),
            )
        };
    }
}

unsafe extern "system" fn receive(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if message == WM_COPYDATA {
        // SAFETY: WM_COPYDATA 的 lparam 是系統給的 COPYDATASTRUCT；data 是 `listen` 掛的。
        let (sent, inbox) = unsafe {
            (
                &*(lparam.0 as *const COPYDATASTRUCT),
                &*(data as *const Inbox),
            )
        };
        let taken = requested(sent).is_some_and(|path| inbox.requests.try_send(path).is_ok());
        return LRESULT(isize::from(taken));
    }
    if message == WM_NCDESTROY {
        // SAFETY: 視窗要沒了：拿掉子類別與屬性，收回資料，只做一次。
        unsafe {
            let inbox = Box::from_raw(data as *mut Inbox);
            let _ = RemovePropW(window, PCWSTR(inbox.name.as_ptr()));
            let _ = RemoveWindowSubclass(window, Some(receive), SUBCLASS);
        }
    }
    // SAFETY: 原樣交給原本的視窗程序。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// 格式完全對才收。
fn requested(sent: &COPYDATASTRUCT) -> Option<PathBuf> {
    let bytes = sent.cbData as usize;
    if sent.dwData != SELECT
        || sent.lpData.is_null()
        || bytes == 0
        || bytes % 2 != 0
        || bytes / 2 > LONGEST
    {
        return None;
    }
    // SAFETY: 系統把寄件端的 cbData 個位元組複製過來了。
    let raw = unsafe { std::slice::from_raw_parts(sent.lpData.cast::<u8>(), bytes) };
    let wide: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    select_target(Path::new(&OsString::from_wide(&wide)))
}

fn path_text(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Search {
    name: Vec<u16>,
    /// （最後使用時間、視窗）。
    best: Option<(usize, HWND)>,
}

unsafe extern "system" fn look(window: HWND, state: LPARAM) -> BOOL {
    // SAFETY: state 是 `forward` 傳的 Search，列舉期間有效。
    let search = unsafe { &mut *(state.0 as *mut Search) };
    // SAFETY: name 以 0 結尾。
    let used = unsafe { GetPropW(window, PCWSTR(search.name.as_ptr())) }.0 as usize;
    if used != 0 && search.best.is_none_or(|(best, _)| used > best) {
        search.best = Some((used, window));
    }
    true.into()
}

/// 把 `path` 交給已經開著的視窗。`false`：沒有可以交的，呼叫端自己開。
/// `quiet`（測試）時不把對方拉到最前面。
pub fn forward(identity: &str, path: &Path, quiet: bool) -> bool {
    let Some(path) = select_target(path) else {
        return false;
    };
    let mut search = Search {
        name: path_text(identity),
        best: None,
    };
    // SAFETY: search 活到列舉結束。
    let _ = unsafe { EnumWindows(Some(look), LPARAM((&raw mut search) as isize)) };
    let Some((_, window)) = search.best else {
        return false;
    };
    let mut process = 0;
    // SAFETY: process 可寫。
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    // 只交給同一個使用者的視窗。
    let same = wire::current_sid()
        .is_ok_and(|mine| wire::process_sid(process).is_ok_and(|theirs| theirs == mine));
    if !same {
        return false;
    }
    let text: Vec<u16> = path.as_os_str().encode_wide().collect();
    let data = COPYDATASTRUCT {
        dwData: SELECT,
        cbData: (text.len() * 2) as u32,
        lpData: text.as_ptr().cast_mut().cast(),
    };
    if !quiet {
        // 要在對方收到之前先允許。
        // SAFETY: 只傳行程編號。
        let _ = unsafe { AllowSetForegroundWindow(process) };
    }
    let mut taken = 0usize;
    // SAFETY: data 與 text 在呼叫期間有效。
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM((&raw const data) as isize),
            SMTO_ABORTIFHUNG,
            WAIT_MS,
            Some(&mut taken),
        )
    };
    if sent.0 == 0 || taken != 1 {
        return false;
    }
    if !quiet {
        // SAFETY: 視窗代號失效只會失敗。
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindowAsync(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
    true
}
