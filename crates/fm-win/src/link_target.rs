//! 捷徑指向哪裡。`target` 只讀捷徑檔；`find` 才照 Windows 的方式追搬走的目標。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fm_core::api::{FmError, Reply};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{IShellLinkW, SLGP_RAWPATH, SLR_NO_UI, SLR_NOUPDATE, ShellLink};
use windows::core::{Interface, PCWSTR};

use crate::path::{self, from_wide, wide};
use crate::reply::{self, Once};
use crate::{error, file_icon};

/// Windows 找搬走的目標最多花多久（毫秒）。
const SEARCH_MS: u32 = 3000;

/// 同時最多幾條在查捷徑。查不回來的執行緒收不掉，只能不再多開。
const MAX_RUNNING: usize = 8;

/// 正在查的主機與總數。
struct Limits {
    running: AtomicUsize,
    hosts: Mutex<Vec<String>>,
}

impl Limits {
    const fn new() -> Self {
        Self {
            running: AtomicUsize::new(0),
            hosts: Mutex::new(Vec::new()),
        }
    }

    /// 佔住 `path` 的主機；那台還在查就不接。本機路徑不用佔。
    fn claim(&'static self, path: &Path) -> Result<Host, FmError> {
        let Some(name) = host(path) else {
            return Ok(Host(None));
        };
        let mut hosts = lock(&self.hosts);
        if hosts.contains(&name) {
            return Err(error::busy());
        }
        hosts.push(name.clone());
        Ok(Host(Some((self, name))))
    }
}

struct Host(Option<(&'static Limits, String)>);

impl Drop for Host {
    fn drop(&mut self) {
        if let Some((limits, name)) = &self.0 {
            lock(&limits.hosts).retain(|h| h != name);
        }
    }
}

fn host(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let name = text.strip_prefix(r"\\")?.split('\\').next()?;
    (!matches!(name, "" | "?" | ".")).then(|| name.to_lowercase())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 正在查的捷徑與在等它的人。
type Flights<T> = Mutex<Vec<(PathBuf, Vec<Once<T>>)>>;

/// 一條在查的執行緒；丟掉時（查完或開不成）回覆所有在等的人。
struct Flight<T: Clone + 'static> {
    limits: &'static Limits,
    flights: &'static Flights<T>,
    file: PathBuf,
    result: Result<T, FmError>,
}

impl<T: Clone> Drop for Flight<T> {
    fn drop(&mut self) {
        let mut flights = lock(self.flights);
        let Some(at) = flights.iter().position(|(file, _)| *file == self.file) else {
            return;
        };
        let (_, waiting) = flights.swap_remove(at);
        self.limits.running.fetch_sub(1, Ordering::SeqCst);
        drop(flights);
        for once in waiting {
            once.send(self.result.clone());
        }
    }
}

/// 同一個捷徑還在查就一起等同一個答案，不另開執行緒。
fn shared<T: Clone + Send + 'static>(
    limits: &'static Limits,
    flights: &'static Flights<T>,
    file: PathBuf,
    job: impl FnOnce(&Path) -> Result<T, FmError> + Send + 'static,
) -> Reply<T> {
    let (once, receiver) = reply::channel();
    let mut running = lock(flights);
    if let Some((_, waiting)) = running.iter_mut().find(|(k, _)| *k == file) {
        waiting.push(once);
        return receiver;
    }
    let host = match limits.claim(&file) {
        Ok(host) if limits.running.load(Ordering::SeqCst) < MAX_RUNNING => host,
        _ => {
            once.send(Err(error::busy()));
            return receiver;
        }
    };
    limits.running.fetch_add(1, Ordering::SeqCst);
    running.push((file.clone(), vec![once]));
    drop(running);
    let flight = Flight {
        limits,
        flights,
        file,
        result: Err(error::busy()),
    };
    drop(reply::on_own_thread(move || {
        let _host = host;
        // 整個搬進來：只抓欄位的話，它會在外面就被丟掉。
        let mut flight = flight;
        flight.result = job(&flight.file);
        Ok(())
    }));
    receiver
}

static LIMITS: Limits = Limits::new();

pub(crate) fn target(file: PathBuf) -> Reply<Option<(PathBuf, Option<bool>)>> {
    static FLIGHTS: Flights<Option<(PathBuf, Option<bool>)>> = Mutex::new(Vec::new());
    shared(&LIMITS, &FLIGHTS, file, |file| {
        let Some(link) = load(file)? else {
            return Ok(None);
        };
        Ok(recorded(&link)?.map(|(target, attributes)| {
            // 有些程式做的捷徑沒記目標是什麼。
            let folder = (attributes != 0).then_some(attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0);
            (target, folder)
        }))
    })
}

pub(crate) fn find(file: PathBuf) -> Reply<Option<(PathBuf, bool)>> {
    static FLIGHTS: Flights<Option<(PathBuf, bool)>> = Mutex::new(Vec::new());
    shared(&LIMITS, &FLIGHTS, file, |file| {
        let Some(link) = load(file)? else {
            return Ok(None);
        };
        // 目標在別台主機上的話，同一台一次只查一個。
        let _target_host = match recorded(&link)? {
            Some((target, _)) if host(&target) != host(file) => Some(LIMITS.claim(&target)?),
            _ => None,
        };
        // 有 `SLR_NO_UI` 時高位是時間上限。沒有 `SLR_UPDATE`、也不存檔：捷徑檔不動。
        let flags = SLR_NO_UI.0 as u32 | SLR_NOUPDATE.0 as u32 | (SEARCH_MS << 16);
        // SAFETY: link 有效；不給擁有者視窗。找不到時的結果由下面看目標在不在決定。
        let _ = unsafe { link.Resolve(HWND::default(), flags) };
        Ok(recorded(&link)?.and_then(|(target, _)| {
            let found = std::fs::metadata(&target).ok()?;
            Some((target, found.is_dir()))
        }))
    })
}

/// 捷徑寫的目標與參數，給預覽看。只讀捷徑檔；要在 STA 執行緒呼叫。
pub(crate) fn written(file: &Path) -> Result<(Option<PathBuf>, String), FmError> {
    let Some(link) = load(file)? else {
        return Ok((None, String::new()));
    };
    let target = recorded(&link)?.map(|(target, _)| target);
    // 參數最長 65,535 字，超過 260 字的部分內建的內容視窗看不到，這裡要拿完整的。
    let mut buffer = vec![0u16; 65_536];
    // SAFETY: 緩衝區由綁定帶長度。
    unsafe { link.GetArguments(&mut buffer) }.map_err(|e| error::from_windows(&e))?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok((target, String::from_utf16_lossy(&buffer[..end])))
}

/// 在呼叫的這條 STA 執行緒載入捷徑。
fn load(file: &Path) -> Result<Option<IShellLinkW>, FmError> {
    let failed = |e: windows::core::Error| error::from_windows(&e);
    let Some(absolute) = path::absolute(file) else {
        return Ok(None);
    };
    let name = wide(absolute.plain());
    // SAFETY: 本執行緒是 STA；name 以 0 結尾。
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(failed)?;
        let persist: IPersistFile = shortcut.cast().map_err(failed)?;
        persist
            .Load(PCWSTR(name.as_ptr()), STGM_READ)
            .map_err(failed)?;
        Ok(Some(shortcut))
    }
}

/// 捷徑記的目標與屬性。指向「控制台」這類沒有路徑的項目回 `None`。
fn recorded(shortcut: &IShellLinkW) -> Result<Option<(PathBuf, u32)>, FmError> {
    let mut buffer = [0u16; 1024];
    let mut found = WIN32_FIND_DATAW::default();
    // SAFETY: 緩衝區由綁定帶長度，found 在呼叫期間有效。
    unsafe { shortcut.GetPath(&mut buffer, &mut found, SLGP_RAWPATH.0 as u32) }
        .map_err(|e| error::from_windows(&e))?;
    if buffer[0] == 0 {
        return Ok(None);
    }
    let target = file_icon::expanded(&from_wide(&buffer).to_string_lossy());
    Ok(Some((target, found.dwFileAttributes)))
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::IPersistStream;

    use super::*;

    /// 在自己的測試資料夾做一個指向 `target` 的捷徑。
    fn shortcut(at: &Path, target: &Path) {
        let _com = crate::com::init_sta();
        let (at, target) = (wide(at), wide(target));
        // SAFETY: 字串都以 0 結尾且活到呼叫結束。
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).unwrap();
            link.SetPath(PCWSTR(target.as_ptr())).unwrap();
            let _keep: IPersistStream = link.cast().unwrap();
            let file: IPersistFile = link.cast().unwrap();
            file.Save(PCWSTR(at.as_ptr()), true).unwrap();
        }
    }

    #[test]
    fn a_stuck_query_is_not_started_again_and_the_total_is_capped() {
        static TEST: Limits = Limits::new();
        static FLIGHTS: Flights<u32> = Mutex::new(Vec::new());
        let started: &'static AtomicUsize = Box::leak(Box::default());
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Arc::new(Mutex::new(gate));
        let ask = |file: &str| {
            let gate = gate.clone();
            shared(&TEST, &FLIGHTS, file.into(), move |_| {
                started.fetch_add(1, Ordering::SeqCst);
                let _ = lock(&gate).recv();
                Ok(7)
            })
        };
        let refused = |reply: Reply<u32>| reply.try_recv().is_ok_and(|r| r.is_err());
        let first = ask(r"\\nas\share\a.lnk");
        let again = ask(r"\\nas\share\a.lnk");
        assert!(refused(ask(r"\\NAS\share\b.lnk")), "同一台主機還在查");
        let mut others: Vec<_> = (1..MAX_RUNNING)
            .map(|i| ask(&format!(r"C:\{i}.lnk")))
            .collect();
        assert!(refused(ask(r"C:\多的.lnk")), "超過總數");
        others.extend([first, again]);
        drop(release);
        for reply in others {
            assert_eq!(reply.recv_blocking().unwrap().unwrap(), 7);
        }
        assert_eq!(started.load(Ordering::SeqCst), MAX_RUNNING);
        assert_eq!(TEST.running.load(Ordering::SeqCst), 0);
        // 查完之後同一台可以再查。
        assert_eq!(
            ask(r"\\nas\share\b.lnk").recv_blocking().unwrap().unwrap(),
            7
        );
    }

    #[test]
    fn the_whole_argument_string_is_read() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("target")
            .join("testdata")
            .join(format!("lnk-args-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.lnk");
        // 遠超過 260 字的參數要整串讀得到。刻意用無害的內容：指令工具加大量空白的捷徑會被防毒擋下。
        let arguments = format!("--note {} 最後面", "很長".repeat(2_000));
        {
            let _com = crate::com::init_sta();
            let (at, target) = (wide(&file), wide(root.join("目標.txt")));
            let text = wide(Path::new(&arguments));
            // SAFETY: 字串都以 0 結尾且活到呼叫結束。
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).unwrap();
                link.SetPath(PCWSTR(target.as_ptr())).unwrap();
                link.SetArguments(PCWSTR(text.as_ptr())).unwrap();
                let saved: IPersistFile = link.cast().unwrap();
                saved.Save(PCWSTR(at.as_ptr()), true).unwrap();
            }
        }
        let _com = crate::com::init_sta();
        let (target, read) = written(&file).unwrap();
        let target = target.unwrap().to_string_lossy().to_lowercase();
        assert!(target.ends_with("目標.txt"), "{target}");
        assert_eq!(read, arguments);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn shortcuts_are_read_and_a_moved_folder_is_found_without_rewriting_them() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("target")
            .join("testdata")
            .join(format!("lnk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("目標資料夾");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("內容.txt"), b"x").unwrap();
        let file = root.join("目標.txt");
        std::fs::write(&file, b"x").unwrap();
        let (to_folder, to_file) = (root.join("a.lnk"), root.join("b.lnk"));
        shortcut(&to_folder, &folder);
        shortcut(&to_file, &file);
        let read = |p: &Path| target(p.to_path_buf()).recv_blocking().unwrap().unwrap();
        let chase = |p: &Path| find(p.to_path_buf()).recv_blocking().unwrap().unwrap();
        assert_eq!(read(&to_folder), Some((folder.clone(), Some(true))));
        assert_eq!(read(&to_file), Some((file.clone(), Some(false))));
        assert_eq!(chase(&to_folder), Some((folder.clone(), true)));
        // 改了名：追得到，捷徑檔一個位元組都不變。
        let before = std::fs::read(&to_folder).unwrap();
        let renamed = root.join("改了名的資料夾");
        std::fs::rename(&folder, &renamed).unwrap();
        // 只讀捷徑的那一步還是原本記的位置。
        assert_eq!(read(&to_folder), Some((folder.clone(), Some(true))));
        let found = chase(&to_folder).expect("改名後追得到");
        assert!(found.1);
        assert_eq!(
            std::fs::canonicalize(found.0).unwrap(),
            std::fs::canonicalize(&renamed).unwrap()
        );
        assert_eq!(std::fs::read(&to_folder).unwrap(), before);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
