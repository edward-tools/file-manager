//! 程式與捷徑自己的圖示（`.exe`、`.lnk`、`.ico`、`.url`…）。
//!
//! 捷徑只讀它檔案裡記的內容，不解析也不修復目標（不跳視窗、不去網路上找）。
//! 圖示來源在網路上時，改排到那台伺服器的佇列並限時，卡住不影響別的工作。
//! 只在雲端的檔案不為了圖示下載。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fm_core::api::{Bitmap, ErrorKind, FmError, Reply};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::Win32::UI::Controls::IImageList;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IDO_SHGIOI_LINK, ILFree, IShellLinkW, SHDefExtractIconW, SHGFI_PIDL, SHGFI_SYSICONINDEX,
    SHGetIconOverlayIndexW, SHGetImageList, SHGetNameFromIDList, SIGDN_DESKTOPABSOLUTEPARSING,
    SLGP_RAWPATH, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{Interface, PCWSTR};

use crate::path::{self, wide};
use crate::reply::Once;
use crate::sched::{Job, Key, Priority, Scheduler, Verdict};
use crate::{bitmap, error, icons, link, reply, thumbnail};

/// `.url` 只讀這麼多。
const URL_LIMIT: u64 = 64 * 1024;

/// 逾時的位置隔這麼久才再試。
const COOLDOWN: Duration = Duration::from_secs(60);

/// 排在哪個佇列、逾時後記住哪個位置。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    /// 一個磁碟或一台伺服器一組執行緒。
    queue: String,
    /// 網路與可卸除磁碟記整個磁碟或伺服器；固定硬碟只記那一個檔案。
    cool: String,
}

/// 不碰硬碟或網路。
fn spot(file: &Path) -> Spot {
    let server = match path::server_key(file) {
        Key::Server(name) => Some(format!(r"\\{name}")),
        _ => None,
    };
    let whole = |name: String| Spot {
        queue: name.clone(),
        cool: name,
    };
    if let Some(server) = server {
        return whole(server);
    }
    match path::absolute(file) {
        Some(path::Absolute::Drive { letter, .. }) => {
            let drive = format!("{}:", (letter as char).to_ascii_lowercase());
            if path::drive_type(letter) == DRIVE_FIXED {
                Spot {
                    queue: drive,
                    cool: file.to_string_lossy().to_lowercase(),
                }
            } else {
                whole(drive)
            }
        }
        _ => whole(String::new()),
    }
}

/// 一步的結果：畫好了，或圖示來源在別的位置，換到那邊的佇列繼續。
enum Step {
    Done(Bitmap),
    Elsewhere(Spot, Work),
}

type Work = Box<dyn FnOnce() -> Result<Step, FmError> + Send>;

/// 會碰磁碟的圖示：低優先、有逾時；結果不在這一層快取。
pub(crate) struct FileIcons {
    queues: Queues,
}

#[derive(Clone)]
struct Queues {
    scheduler: Arc<Scheduler>,
    timeout: Duration,
    cooldown: Duration,
    gave_up: Arc<Mutex<HashMap<String, Instant>>>,
}

impl FileIcons {
    pub(crate) fn new(scheduler: Arc<Scheduler>, timeout: Duration) -> Self {
        Self {
            queues: Queues {
                scheduler,
                timeout,
                cooldown: COOLDOWN,
                gave_up: Arc::default(),
            },
        }
    }

    /// 檔案自己的圖示。
    pub(crate) fn file(&self, file: PathBuf, pixels: u32) -> Reply<Bitmap> {
        let (once, receiver) = reply::channel();
        let own = spot(&file);
        let here = own.queue.clone();
        let work: Work = Box::new(move || {
            let plan = plan(&file)?;
            match plan.server().map(spot) {
                // 目標在別台伺服器：換到它的佇列，這裡的名額馬上讓出來。
                Some(there) if there.queue != here => Ok(Step::Elsewhere(
                    there,
                    Box::new(move || draw(&plan, pixels).map(Step::Done)),
                )),
                _ => draw(&plan, pixels).map(Step::Done),
            }
        });
        self.queues.run(own, once, work);
        receiver
    }

    /// 自訂了圖示的資料夾。
    pub(crate) fn folder(&self, folder: PathBuf, pixels: u32) -> Reply<Bitmap> {
        let (once, receiver) = reply::channel();
        let own = spot(&folder);
        let work: Work = Box::new(move || {
            let index = icons::custom_folder(&folder)?;
            icons::draw_index(index, pixels).map(Step::Done)
        });
        self.queues.run(own, once, work);
        receiver
    }
}

impl Queues {
    fn cooling(&self, spot: &Spot) -> bool {
        let mut gave_up = self.gave_up.lock().unwrap_or_else(PoisonError::into_inner);
        gave_up.retain(|_, at| at.elapsed() < self.cooldown);
        gave_up.contains_key(&spot.cool)
    }

    fn run(&self, spot: Spot, once: Once<Bitmap>, work: Work) {
        if self.cooling(&spot) {
            once.send(Err(error::timed_out()));
            return;
        }
        let key = Key::Icons(spot.queue.clone());
        let watcher = once.clone();
        let queues = self.clone();
        let job = Job {
            run: Box::new(move |verdict| {
                if verdict == Verdict::Busy {
                    once.send(Err(error::busy()));
                    return;
                }
                // 排隊時同一個位置剛逾時：不再試。
                if queues.cooling(&spot) {
                    once.send(Err(error::timed_out()));
                    return;
                }
                let done = Arc::new(AtomicBool::new(false));
                let (returned, late) = (done.clone(), once.clone());
                let gave_up = queues.gave_up.clone();
                let cool = spot.cool.clone();
                queues.scheduler.deadlines.after(queues.timeout, move || {
                    if !returned.load(Ordering::SeqCst) {
                        gave_up
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(cool, Instant::now());
                        late.send(Err(error::timed_out()));
                    }
                });
                quiet_errors();
                let result = work();
                done.store(true, Ordering::SeqCst);
                match result {
                    Ok(Step::Done(bitmap)) => once.send(Ok(bitmap)),
                    Ok(Step::Elsewhere(there, next)) => queues.run(there, once, next),
                    Err(failed) => once.send(Err(failed)),
                }
            }),
            cancelled: Box::new(move || watcher.finished()),
        };
        self.scheduler.submit(&key, Priority::Low, job);
    }
}

/// 抽取磁碟沒放片子之類的情況直接失敗，不讓系統跳視窗。
fn quiet_errors() {
    // SAFETY: 只改這條執行緒的錯誤模式。
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
}

struct Pidl(*mut ITEMIDLIST);

// SAFETY: 項目清單只是一塊配置出來的記憶體，換執行緒使用與釋放都可以。
unsafe impl Send for Pidl {}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: Shell 配置給呼叫端的，只釋放一次。
        unsafe { ILFree(Some(self.0)) };
    }
}

enum Source {
    /// 向 Shell 問這個檔案或資料夾的圖示。
    Item(PathBuf),
    /// 某個檔案裡的第幾個圖示。
    Resource(PathBuf, i32),
    /// 控制台項目、市集程式這類沒有路徑的目標。
    Virtual(Pidl),
    Generic,
}

struct Plan {
    source: Source,
    /// 拿不到時用這個副檔名的通用圖示。
    extension: String,
    /// 左下角畫捷徑小箭頭。
    arrow: bool,
}

impl Plan {
    /// 圖示來源在伺服器上時，回那個路徑。不碰硬碟或網路。
    fn server(&self) -> Option<&Path> {
        match &self.source {
            Source::Item(file) | Source::Resource(file, _) => {
                Some(file.as_path()).filter(|f| path::server_key(f).is_network())
            }
            Source::Virtual(_) | Source::Generic => None,
        }
    }
}

fn extension_of(file: &Path) -> String {
    file.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn unsupported(text: &str) -> FmError {
    error::new(ErrorKind::Unsupported, text)
}

fn plan(file: &Path) -> Result<Plan, FmError> {
    let absolute =
        path::absolute(file).ok_or_else(|| unsupported(fm_core::t!(win::unsupported_path)))?;
    if absolute.shell_would_rename() {
        return Err(unsupported(fm_core::t!(win::trailing_space)));
    }
    let stat = thumbnail::stat(file)?;
    if stat.directory {
        return Err(unsupported(fm_core::t!(win::icon::folder)));
    }
    if stat.cloud_only {
        return Err(error::new(
            ErrorKind::CloudOnly,
            fm_core::t!(win::icon::cloud_only),
        ));
    }
    link::refuse(&absolute.verbatim())?;
    let extension = extension_of(file);
    let (source, arrow) = match extension.as_str() {
        "lnk" => (shortcut_source(&absolute.plain())?, true),
        "url" => (url_source(&absolute.verbatim())?, true),
        _ => (Source::Item(absolute.plain()), false),
    };
    Ok(Plan {
        source,
        extension,
        arrow,
    })
}

fn text_of(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// 換掉 `%名稱%`；查不到的原樣留著。
fn expand(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            break;
        };
        out.push_str(&rest[..start]);
        match lookup(&after[..end]) {
            Some(value) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn expanded(text: &str) -> PathBuf {
    PathBuf::from(expand(text, |name| std::env::var(name).ok()))
}

/// 讀捷徑檔裡記的圖示位置或目標。`Load` 只讀檔，不呼叫 `Resolve`。
fn shortcut_source(file: &Path) -> Result<Source, FmError> {
    let failed = |e: windows::core::Error| error::from_windows(&e);
    let name = wide(file);
    // SAFETY: 本執行緒是 STA；name 以 0 結尾；緩衝區由綁定帶長度。
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(failed)?;
        let persist: IPersistFile = shortcut.cast().map_err(failed)?;
        persist
            .Load(PCWSTR(name.as_ptr()), STGM_READ)
            .map_err(failed)?;
        let mut buffer = [0u16; 1024];
        let mut index = 0;
        if shortcut.GetIconLocation(&mut buffer, &mut index).is_ok() && buffer[0] != 0 {
            return Ok(Source::Resource(expanded(&text_of(&buffer)), index));
        }
        buffer.fill(0);
        let found = shortcut.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
        if found.is_ok() && buffer[0] != 0 {
            let target = expanded(&text_of(&buffer));
            // 捷徑指到捷徑：不追下去。
            return Ok(if extension_of(&target) == "lnk" {
                Source::Generic
            } else {
                Source::Item(target)
            });
        }
        let Ok(list) = shortcut.GetIDList() else {
            return Ok(Source::Generic);
        };
        if list.is_null() {
            return Ok(Source::Generic);
        }
        let list = Pidl(list);
        // 伺服器本身這種目標沒有路徑，問它的圖示可能連網：用通用的。
        let parsing = SHGetNameFromIDList(list.0, SIGDN_DESKTOPABSOLUTEPARSING).map(|text| {
            let name = text.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(text.0.cast_const().cast()));
            name
        });
        Ok(match parsing {
            Ok(name) if !name.starts_with(r"\\") => Source::Virtual(list),
            _ => Source::Generic,
        })
    }
}

/// `.url` 裡的 `IconFile`／`IconIndex`。網址上的圖示不抓。
fn url_icon(text: &str) -> Option<(String, i32)> {
    let mut file = None;
    let mut index = 0;
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[InternetShortcut]");
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("IconFile") {
            file = Some(value.trim().to_owned()).filter(|v| !v.is_empty() && !v.contains("://"));
        } else if key.trim().eq_ignore_ascii_case("IconIndex") {
            index = value.trim().parse().unwrap_or(0);
        }
    }
    file.map(|file| (file, index))
}

fn url_source(file: &Path) -> Result<Source, FmError> {
    let mut bytes = Vec::new();
    link::open(file)?
        .take(URL_LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|e| error::from_io(&e))?;
    let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(rest) => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(&bytes).into_owned(),
    };
    Ok(match url_icon(&text) {
        Some((icon, index)) => Source::Resource(expanded(&icon), index),
        None => Source::Generic,
    })
}

fn extracted(file: &Path, index: i32, pixels: u32) -> Result<Bitmap, FmError> {
    let name = wide(file);
    let mut large = HICON::default();
    // SAFETY: name 以 0 結尾；large 可寫，拿到的圖示交給 OwnedIcon 釋放。
    unsafe {
        SHDefExtractIconW(
            PCWSTR(name.as_ptr()),
            index,
            0,
            Some(&mut large),
            None,
            pixels,
        )
    }
    .ok()
    .map_err(|e| error::from_windows(&e))?;
    if large.is_invalid() {
        return Err(unsupported(fm_core::t!(win::icon::none_in_file)));
    }
    let large = icons::OwnedIcon(large);
    bitmap::from_icon(large.0, pixels)
}

fn item_icon(target: &Path, pixels: u32) -> Result<Bitmap, FmError> {
    let stat = thumbnail::stat(target)?;
    if stat.cloud_only {
        return Err(error::new(
            ErrorKind::CloudOnly,
            fm_core::t!(win::icon::target_cloud_only),
        ));
    }
    let index = icons::file_info(&wide(target), FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX)?;
    icons::draw_index(index, pixels)
}

fn draw(plan: &Plan, pixels: u32) -> Result<Bitmap, FmError> {
    let found = match &plan.source {
        Source::Item(target) => item_icon(target, pixels),
        Source::Resource(file, index) => extracted(file, *index, pixels),
        Source::Virtual(list) => icons::file_info_of(
            PCWSTR(list.0.cast_const().cast()),
            FILE_ATTRIBUTE_NORMAL,
            SHGFI_SYSICONINDEX | SHGFI_PIDL,
        )
        .and_then(|index| icons::draw_index(index, pixels)),
        Source::Generic => Err(unsupported(fm_core::t!(win::icon::no_own))),
    };
    // 目標不見了、圖示檔不見了：用通用圖示，不去找。
    let mut icon = match found {
        Ok(icon) => icon,
        Err(_) => {
            let extension = match &plan.source {
                Source::Item(target) if plan.arrow => extension_of(target),
                _ => plan.extension.clone(),
            };
            icons::load(&fm_core::api::IconKey::Extension(extension), pixels)?
        }
    };
    if plan.arrow
        && let Some(arrow) = link_arrow(pixels)
    {
        icon = over(&icon, &arrow);
    }
    Ok(icon)
}

/// 系統的捷徑小箭頭，畫成跟圖示一樣大。
fn link_arrow(pixels: u32) -> Option<Bitmap> {
    // SAFETY: 傳空路徑加 IDO_SHGIOI_LINK 是查捷徑覆疊編號的寫法。
    let overlay = unsafe { SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32) };
    if overlay < 0 {
        return None;
    }
    let list = icons::list_for(pixels);
    // SAFETY: 取系統圖示清單的 COM 介面，本執行緒已初始化 COM。
    let images: IImageList = unsafe { SHGetImageList(list as i32) }.ok()?;
    // SAFETY: overlay 是系統給的覆疊編號。
    let index = unsafe { images.GetOverlayImage(overlay) }.ok()?;
    icons::from_list(list, index, pixels).ok()
}

/// 把 `top` 疊到 `base` 上（兩張都是同尺寸、預乘透明度）。尺寸不同就維持原樣。
fn over(base: &Bitmap, top: &Bitmap) -> Bitmap {
    if base.bgra.len() != top.bgra.len() {
        return base.clone();
    }
    let data: Vec<u8> = base
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(top.bgra.as_chunks::<4>().0)
        .flat_map(|(under, above)| {
            let keep = 255 - u32::from(above[3]);
            std::array::from_fn::<u8, 4, _>(|i| {
                (u32::from(above[i]) + (u32::from(under[i]) * keep + 127) / 255).min(255) as u8
            })
        })
        .collect();
    Bitmap {
        width: base.width,
        height: base.height,
        bgra: data.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_names_are_replaced_and_unknown_ones_kept() {
        let lookup = |name: &str| (name == "windir").then(|| r"C:\Windows".to_owned());
        assert_eq!(expand(r"%windir%\a.dll", lookup), r"C:\Windows\a.dll");
        assert_eq!(expand(r"%nope%\%windir%", lookup), r"%nope%\C:\Windows");
        assert_eq!(expand("100%", lookup), "100%");
    }

    #[test]
    fn url_files_only_use_local_icon_files() {
        let text = "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=C:\\a.ico\r\nIconIndex=2\r\n";
        assert_eq!(url_icon(text), Some((r"C:\a.ico".into(), 2)));
        let web = "[InternetShortcut]\nIconFile=https://example.com/favicon.ico\n";
        assert_eq!(url_icon(web), None);
        assert_eq!(url_icon("[Other]\nIconFile=C:\\a.ico\n"), None);
    }

    #[test]
    fn the_arrow_goes_on_top_and_clear_pixels_keep_the_icon() {
        let base = Bitmap {
            width: 2,
            height: 1,
            bgra: vec![10, 20, 30, 255, 10, 20, 30, 255].into(),
        };
        let top = Bitmap {
            width: 2,
            height: 1,
            bgra: vec![0, 0, 0, 0, 200, 200, 200, 255].into(),
        };
        assert_eq!(
            *over(&base, &top).bgra,
            [10, 20, 30, 255, 200, 200, 200, 255]
        );
    }

    #[test]
    fn a_target_on_a_server_is_queued_there() {
        let plan = |source| Plan {
            source,
            extension: "lnk".into(),
            arrow: true,
        };
        let far = plan(Source::Item(r"\\nas\share\app.exe".into()));
        assert_eq!(far.server().map(spot).unwrap().queue, r"\\nas");
        let near = plan(Source::Resource(r"C:\app.exe".into(), 0));
        assert_eq!(near.server(), None);
    }

    fn queues(timeout: Duration) -> Queues {
        let mut queues = FileIcons::new(Arc::new(Scheduler::new(timeout)), timeout).queues;
        queues.cooldown = Duration::from_secs(600);
        queues
    }

    fn picture() -> Result<Step, FmError> {
        Ok(Step::Done(Bitmap {
            width: 1,
            height: 1,
            bgra: vec![0; 4].into(),
        }))
    }

    fn drive(cool: &str) -> Spot {
        Spot {
            queue: "c:".into(),
            cool: cool.into(),
        }
    }

    #[test]
    fn one_stuck_icon_does_not_hold_up_the_others_and_is_not_retried() {
        let queues = queues(Duration::from_millis(200));
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let ask = |spot: Spot, work: Work| {
            let (once, receiver) = reply::channel();
            queues.run(spot, once, work);
            receiver
        };
        let first = ask(
            drive("a.exe"),
            Box::new(move || {
                let _ = stuck.recv();
                picture()
            }),
        );
        // 同一個磁碟的其他檔案、別的磁碟都照常。
        for i in 0..20 {
            let other = ask(drive(&format!("{i}.exe")), Box::new(picture));
            assert!(other.recv_blocking().unwrap().is_ok());
        }
        assert!(first.recv_blocking().unwrap().is_err());
        let ran = Arc::new(AtomicBool::new(false));
        let seen = ran.clone();
        let again = ask(
            drive("a.exe"),
            Box::new(move || {
                seen.store(true, Ordering::SeqCst);
                picture()
            }),
        );
        assert!(again.recv_blocking().unwrap().is_err());
        assert!(!ran.load(Ordering::SeqCst));
        drop(release);
    }

    #[test]
    fn fixed_disks_remember_the_file_and_servers_the_whole_server() {
        assert_eq!(spot(Path::new(r"\\NAS\share\a.exe")).cool, r"\\nas");
        let windows = std::env::var("SystemDrive").unwrap().to_lowercase();
        let own = spot(Path::new(&format!(r"{windows}\a.exe")));
        assert_eq!(own.queue, windows);
        assert_eq!(own.cool, format!(r"{windows}\a.exe"));
    }
}
