//! 工作行程本體：單一 STA 執行緒持有選單物件，問答走標準輸入輸出（一行一個 JSON）。
//!
//! 外掛當掉就是這個行程結束；外掛卡住由另一邊的時限處理。

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuFailure, MenuQuery, ShellEntries, ShellItem};
use windows::Win32::Foundation::{
    HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HWND, LPARAM, POINT, SetHandleInformation,
};
use windows::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, IContextMenu};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, EnumWindows, GetForegroundWindow, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, SW_SHOWNORMAL, SetForegroundWindow, TranslateMessage,
    WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{BOOL, HSTRING, PCSTR, PCWSTR, w};

use super::classic::{self, Classic};
use super::modern::Modern;
use super::{FromWorker, ToWorker};
use crate::ops::identity::{self, Stamp};
use crate::path::wide;

/// 沒有新的要求、也沒有開著的視窗，這麼久就結束（放掉外掛開著的檔案與記憶體）。
const IDLE_EXIT: Duration = Duration::from_secs(60);
/// 同一份選單最多沿用這麼久（外掛的項目會跟著狀態變）。
const CACHE_AGE: Duration = Duration::from_secs(60);
/// 執行完之後至少留著這麼久，讓外掛的背景工作做完。
const LINGER: Duration = Duration::from_secs(30);

/// 給一個選取建處理常式。測試換成自己做的假選單。
pub type Provider = Box<dyn Fn(&MenuQuery) -> Result<IContextMenu, String>>;

/// `fm.exe --shell-menu-worker`。
pub(crate) fn run() -> i32 {
    run_with(Box::new(classic::shell_menu), true)
}

/// `modern` 為真時另外列新式（`IExplorerCommand`）項目。
pub fn run_with(provider: Provider, modern: bool) -> i32 {
    // 外掛開的子行程不可以繼承我們的管道。
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: 取自己的標準控制代碼；沒有的就略過。
        unsafe {
            if let Ok(handle) = GetStdHandle(which)
                && !handle.is_invalid()
                && !handle.0.is_null()
            {
                let _ =
                    SetHandleInformation(HANDLE(handle.0), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
            }
        }
    }
    // 不佔住任何使用者的資料夾。
    if let Some(root) = std::env::var_os("SystemRoot") {
        let _ = std::env::set_current_dir(root);
    }
    let Ok(_ole) = crate::com::init_ole() else {
        return 3;
    };
    let (send, commands) = mpsc::channel::<ToWorker>();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(command) = serde_json::from_str(&line) else {
                break;
            };
            if send.send(command).is_err() {
                return;
            }
        }
        // 檔案總管不在了（或不要我們了）。主執行緒可能卡在外掛裡，不等它。
        thread::sleep(Duration::from_secs(2));
        std::process::exit(0);
    });
    let mut worker = Worker {
        provider,
        modern,
        cache: None,
        menus: 0,
    };
    let mut last = Instant::now();
    loop {
        pump(Duration::from_millis(20));
        match commands.try_recv() {
            Ok(ToWorker::Query {
                seq,
                query,
                keep_ours,
            }) => {
                let result = worker.query(query, keep_ours);
                say(&FromWorker::Entries { seq, result });
                last = Instant::now();
            }
            Ok(ToWorker::Invoke {
                token,
                id,
                center,
                cursor,
                owner,
            }) => {
                worker.invoke(token, id, center, cursor, owner);
                return 0;
            }
            Ok(ToWorker::Release) => worker.cache = None,
            Err(TryRecvError::Empty) if last.elapsed() < IDLE_EXIT => {}
            Err(_) => break,
        }
    }
    0
}

fn say(message: &FromWorker) {
    let Ok(mut line) = serde_json::to_vec(message) else {
        return;
    };
    // 前面多一個換行：外掛印到一半的東西不會黏在我們這行前面。
    line.insert(0, b'\n');
    line.push(b'\n');
    let mut out = io::stdout().lock();
    let _ = out.write_all(&line).and_then(|()| out.flush());
}

/// 等訊息（最多 `wait`）並處理：STA 上的物件靠它運作。
pub(crate) fn pump(wait: Duration) {
    // SAFETY: 沒有要等的物件，只等訊息。
    unsafe {
        MsgWaitForMultipleObjectsEx(
            None,
            wait.as_millis() as u32,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// 建選單那一刻每個項目（或空白處的資料夾）的樣子。
type Seen = Vec<(PathBuf, Option<Stamp>)>;

fn look(query: &MenuQuery) -> Seen {
    let paths: Vec<&PathBuf> = if query.items.is_empty() {
        query.folder.iter().collect()
    } else {
        query.items.iter().collect()
    };
    paths
        .into_iter()
        .map(|p| (p.clone(), identity::stamp(p).ok()))
        .collect()
}

/// 還是不是同一批項目。`unchanged` 時連大小與時間也要一樣（沿用清單用）。
fn same(before: &Seen, now: &Seen, unchanged: bool) -> bool {
    before.len() == now.len()
        && before.iter().zip(now).all(|((a, old), (b, new))| {
            a == b
                && match (old, new) {
                    (Some(old), Some(new)) => {
                        old.same_item(new)
                            && (!unchanged
                                || (old.size == new.size && old.modified == new.modified))
                    }
                    _ => false,
                }
        })
}

struct Cached {
    query: MenuQuery,
    keep_ours: bool,
    seen: Seen,
    made: Instant,
    classic: Classic,
    modern: Modern,
    entries: ShellEntries,
}

struct Worker {
    provider: Provider,
    modern: bool,
    cache: Option<Cached>,
    menus: u64,
}

/// 新式項目的編號從這裡開始，跟傳統的分開。
const MODERN_FIRST: u32 = 0x1_0000;

impl Worker {
    fn query(&mut self, query: MenuQuery, keep_ours: bool) -> Result<ShellEntries, String> {
        let seen = look(&query);
        if let Some(cached) = &self.cache
            && cached.query == query
            && cached.keep_ours == keep_ours
            && cached.made.elapsed() < CACHE_AGE
            && same(&cached.seen, &seen, true)
        {
            return Ok(cached.entries.clone());
        }
        self.cache = None;
        let menu = (self.provider)(&query)?;
        let classic = Classic::build(menu, query.extended)?;
        let (mut items, unreadable) = classic.read(keep_ours);
        if !keep_ours && let Some(label) = classic::send_to_label(&query.items) {
            items.retain(|i| !(i.children.is_some() && i.verb.is_empty() && i.text == label));
            items = classic::tidy(items);
        }
        let modern = if self.modern {
            Modern::find(&query, MODERN_FIRST, &items)
        } else {
            Modern::default()
        };
        if !modern.items.is_empty() {
            if !items.is_empty() {
                items.push(ShellItem {
                    separator: true,
                    ..Default::default()
                });
            }
            items.extend(modern.items.iter().cloned());
        }
        self.menus += 1;
        let entries = ShellEntries {
            token: self.menus,
            items,
            unreadable,
        };
        self.cache = Some(Cached {
            query,
            keep_ours,
            seen,
            made: Instant::now(),
            classic,
            modern,
            entries: entries.clone(),
        });
        Ok(entries)
    }

    /// 執行一項，之後陪到它開的視窗都關掉。
    fn invoke(
        &mut self,
        token: u64,
        id: u32,
        center: (i32, i32),
        cursor: (i32, i32),
        owner: isize,
    ) {
        let Some(cached) = self
            .cache
            .as_ref()
            .filter(|c| c.entries.token == token && same(&c.seen, &look(&c.query), false))
        else {
            say(&FromWorker::Invoked {
                result: Err(MenuFailure::Changed),
            });
            return;
        };
        // 別的元件握著參照時不結束（跟 Windows 的做法一樣）。
        let thread_ref = ThreadRef::new();
        let proxy = proxy_window(center);
        let result = if id >= MODERN_FIRST {
            cached.modern.invoke(id - MODERN_FIRST)
        } else {
            invoke_classic(
                &cached.classic.menu,
                id,
                proxy,
                cached.query.folder.as_deref(),
                cursor,
            )
        };
        say(&FromWorker::Invoked {
            result: result.map_err(MenuFailure::Failed),
        });
        let started = Instant::now();
        let mut returned = owner == 0;
        loop {
            pump(Duration::from_millis(100));
            // SAFETY: 只是查詢與切換前景視窗。
            unsafe {
                // 沒有程式出來接手：把前景還給檔案總管。
                if !returned && started.elapsed() > Duration::from_secs(3) {
                    returned = true;
                    let original = HWND(owner as *mut _);
                    if GetForegroundWindow() == proxy && IsWindow(Some(original)).as_bool() {
                        let _ = SetForegroundWindow(original);
                    }
                }
            }
            if started.elapsed() > LINGER && !thread_ref.held() && !has_window(proxy) {
                break;
            }
        }
    }
}

/// 外掛的視窗要有個上層，但不能掛在另一個行程的視窗上（它卡住會連檔案總管一起卡）：
/// 在檔案總管視窗中央放一個看不見的視窗當上層，順便拿到前景。
fn proxy_window(center: (i32, i32)) -> HWND {
    // SAFETY: 內建的視窗類別，沒有大小、沒有內容。
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            // i18n-ok: 下一步手改
            &HSTRING::from(fm_core::t!(win::menu::proxy_title)),
            WS_POPUP | WS_VISIBLE,
            center.0,
            center.1,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap_or_default();
        if !window.is_invalid() {
            let _ = SetForegroundWindow(window);
        }
        window
    }
}

fn has_window(except: HWND) -> bool {
    struct Search {
        except: HWND,
        process: u32,
        found: bool,
    }
    unsafe extern "system" fn seen(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: search 是下面那個結構的位址，列舉期間有效。
        unsafe {
            let search = &mut *(search.0 as *mut Search);
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            if process == search.process
                && window != search.except
                && IsWindowVisible(window).as_bool()
            {
                search.found = true;
                return false.into();
            }
        }
        true.into()
    }
    // SAFETY: 列舉頂層視窗，callback 只寫 search。
    unsafe {
        let mut search = Search {
            except,
            process: GetCurrentProcessId(),
            found: false,
        };
        let _ = EnumWindows(Some(seen), LPARAM((&raw mut search) as isize));
        search.found
    }
}

/// 傳統項目：同一份選單物件與命令編號。
fn invoke_classic(
    menu: &IContextMenu,
    offset: u32,
    window: HWND,
    folder: Option<&std::path::Path>,
    cursor: (i32, i32),
) -> Result<(), String> {
    const CMIC_UNICODE: u32 = 0x4000;
    const CMIC_PTINVOKE: u32 = 0x2000_0000;
    const CMIC_NOASYNC: u32 = 0x100;
    let directory = folder.map(wide);
    // 舊外掛只看 ANSI 的那一欄；轉不成 ASCII 的就不給，免得指到別的地方。
    let narrow = folder
        .and_then(|f| f.to_str())
        .filter(|f| f.is_ascii())
        .and_then(|f| std::ffi::CString::new(f).ok());
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: CMIC_UNICODE | CMIC_PTINVOKE | CMIC_NOASYNC,
        hwnd: window,
        lpVerb: PCSTR(offset as usize as *const u8),
        lpDirectory: narrow
            .as_ref()
            .map_or(PCSTR::null(), |n| PCSTR(n.as_ptr().cast())),
        nShow: SW_SHOWNORMAL.0,
        lpVerbW: classic::resource(offset),
        lpDirectoryW: directory
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        ptInvoke: POINT {
            x: cursor.0,
            y: cursor.1,
        },
        ..Default::default()
    };
    // SAFETY: info 指到的字串在呼叫期間有效；EX 結構的開頭就是基本結構。
    let done = unsafe { menu.InvokeCommand((&raw const info).cast::<CMINVOKECOMMANDINFO>()) };
    match done {
        Ok(()) => Ok(()),
        // 使用者按了取消。
        Err(e) if e.code().0 as u32 == 0x8007_04C7 => Ok(()),
        Err(e) => Err(fm_core::t!(win::menu::program_error(e.message()))),
    }
}

/// `SHCreateThreadRef`／`SHSetThreadRef`：背景工作靠它要求「先別結束」。
struct ThreadRef {
    count: Box<std::sync::atomic::AtomicI32>,
    holder: Option<windows::core::IUnknown>,
}

impl ThreadRef {
    fn new() -> ThreadRef {
        use windows::Win32::UI::Shell::{SHCreateThreadRef, SHSetThreadRef};
        let count = Box::new(std::sync::atomic::AtomicI32::new(0));
        let mut holder = None;
        // SAFETY: count 活到這個行程結束前（下面與結構一起丟）。
        unsafe {
            let _ = SHCreateThreadRef(count.as_ptr(), &mut holder);
            if let Some(holder) = &holder {
                let _ = SHSetThreadRef(holder);
            }
        }
        ThreadRef { count, holder }
    }

    fn held(&self) -> bool {
        self.holder.is_some() && self.count.load(std::sync::atomic::Ordering::SeqCst) > 1
    }
}
