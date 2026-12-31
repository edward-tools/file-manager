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

use fm_core::api::{Bitmap, ErrorKind, FmError, IconKey, Reply};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW,
};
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
use crate::{bitmap, error, far, icons, link, reply, thumbnail};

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
            custom_index(&folder)?;
            let index = icons::custom_folder(&folder)?;
            icons::draw_index(index, pixels).map(Step::Done)
        });
        self.queues.run(own, once, work);
        receiver
    }
}

/// 自訂圖示寫在別台電腦上的資料夾不向系統問。
fn custom_index(folder: &Path) -> Result<(), FmError> {
    if far::folder_reaches(folder, far::server_of(folder).as_deref()) {
        return Err(unsupported(fm_core::t!(win::icon::no_own)));
    }
    far::touch(folder);
    Ok(())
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
    /// 指到別台電腦：不去讀，用這個類型的圖示。
    Far(IconKey),
}

struct Plan {
    source: Source,
    /// 拿不到時用這個副檔名的通用圖示。
    extension: String,
    /// 左下角畫捷徑小箭頭。
    arrow: bool,
    /// 這個檔案所在的伺服器：指到同一台的照舊讀。
    home: Option<String>,
}

impl Plan {
    /// 圖示來源在伺服器上時，回那個路徑。不碰硬碟或網路。
    fn server(&self) -> Option<&Path> {
        match &self.source {
            Source::Item(file) | Source::Resource(file, _) => {
                Some(file.as_path()).filter(|f| path::server_key(f).is_network())
            }
            Source::Virtual(_) | Source::Generic | Source::Far(_) => None,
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
    let home = far::server_of(file);
    let (source, arrow) = match extension.as_str() {
        "lnk" => (shortcut_source(&absolute.plain(), home.as_deref())?, true),
        "url" => (url_source(&absolute.verbatim(), home.as_deref())?, true),
        _ => (Source::Item(absolute.plain()), false),
    };
    Ok(Plan {
        source,
        extension,
        arrow,
        home,
    })
}

fn text_of(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// 換掉 `%名稱%`；查不到的原樣留著。
pub(crate) fn expand(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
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

/// 打開捷徑檔。`Load` 只讀檔，不呼叫 `Resolve`。
fn loaded(file: &Path) -> Result<IShellLinkW, FmError> {
    let failed = |e: windows::core::Error| error::from_windows(&e);
    let name = wide(file);
    // SAFETY: 本執行緒是 STA；name 以 0 結尾。
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_ALL).map_err(failed)?;
        let persist: IPersistFile = shortcut.cast().map_err(failed)?;
        persist
            .Load(PCWSTR(name.as_ptr()), STGM_READ)
            .map_err(failed)?;
        Ok(shortcut)
    }
}

/// 捷徑檔裡寫的目標（沒有一般路徑是 `None`）與它的屬性。
fn recorded_target(shortcut: &IShellLinkW) -> (Option<PathBuf>, u32) {
    let mut buffer = [0u16; 1024];
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: 緩衝區由綁定帶長度。
    let found = unsafe { shortcut.GetPath(&mut buffer, &mut data, SLGP_RAWPATH.0 as u32) };
    let target = (found.is_ok() && buffer[0] != 0).then(|| far::written(&text_of(&buffer)));
    (target, data.dwFileAttributes)
}

/// 讀捷徑檔裡記的圖示位置或目標。
fn shortcut_source(file: &Path, home: Option<&str>) -> Result<Source, FmError> {
    let shortcut = loaded(file)?;
    // 捷徑記的目標與它是不是資料夾；只讀檔裡寫的。
    let (target, attributes) = recorded_target(&shortcut);
    // SAFETY: 本執行緒是 STA；緩衝區由綁定帶長度。
    unsafe {
        let mut buffer = [0u16; 1024];
        let kind = || match &target {
            Some(_) if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 => IconKey::Folder,
            Some(target) => IconKey::Extension(extension_of(target)),
            None => IconKey::Extension("lnk".into()),
        };
        let mut index = 0;
        if shortcut.GetIconLocation(&mut buffer, &mut index).is_ok() && buffer[0] != 0 {
            let icon = far::written(&text_of(&buffer));
            return Ok(match far::allowed(&icon, home) {
                true => Source::Resource(icon, index),
                false => Source::Far(kind()),
            });
        }
        if let Some(target) = target.clone() {
            if !far::allowed(&target, home) {
                return Ok(Source::Far(kind()));
            }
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
            Ok(name) if !reaches_out(&name) => Source::Virtual(list),
            _ => Source::Generic,
        })
    }
}

/// 沒有路徑的目標裡，「網路」底下的項目與網址型的問圖示可能連出去。
fn reaches_out(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains(r"\\")
        || name.contains("://")
        || name.contains("{f02c1a0d-be21-4350-88b0-7367fc96ef3c}")
}

/// 資料夾捷徑的 `target.lnk` 是不是指到不該讀的地方。系統會跟著目標走，
/// 所以查不出目標（打不開、只有 PIDL、又指到另一個捷徑）也當成是。
pub(crate) fn shortcut_reaches(file: &Path, home: Option<&str>) -> bool {
    let target = loaded(file).ok().and_then(|s| recorded_target(&s).0);
    let plain = target.is_some_and(|t| extension_of(&t) != "lnk" && far::allowed(&t, home));
    !plain || matches!(shortcut_source(file, home), Err(_) | Ok(Source::Far(_)))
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
            let value = value.trim().trim_matches('"').trim();
            file = Some(value.to_owned()).filter(|v| !v.is_empty() && !v.contains("://"));
        } else if key.trim().eq_ignore_ascii_case("IconIndex") {
            index = value.trim().parse().unwrap_or(0);
        }
    }
    file.map(|file| (file, index))
}

pub(crate) fn decoded(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(rest) => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn url_source(file: &Path, home: Option<&str>) -> Result<Source, FmError> {
    let mut bytes = Vec::new();
    link::open(file)?
        .take(URL_LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|e| error::from_io(&e))?;
    Ok(match url_icon(&decoded(&bytes)) {
        Some((icon, index)) => {
            let icon = far::written(&icon);
            match far::allowed(&icon, home) {
                true => Source::Resource(icon, index),
                false => Source::Far(IconKey::Extension("url".into())),
            }
        }
        None => Source::Generic,
    })
}

fn extracted(file: &Path, index: i32, pixels: u32) -> Result<Bitmap, FmError> {
    far::touch(file);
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

fn item_icon(target: &Path, home: Option<&str>, pixels: u32) -> Result<Bitmap, FmError> {
    far::touch(target);
    let stat = thumbnail::stat(target)?;
    if stat.cloud_only {
        return Err(error::new(
            ErrorKind::CloudOnly,
            fm_core::t!(win::icon::target_cloud_only),
        ));
    }
    // 系統會照檔案內容（`.url`、`.msc`、資料夾的 `desktop.ini`）再去讀別的位置。
    if far::item_reaches(target, stat.directory, home) {
        return Err(unsupported(fm_core::t!(win::icon::no_own)));
    }
    let index = icons::file_info(&wide(target), FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX)?;
    icons::draw_index(index, pixels)
}

fn draw(plan: &Plan, pixels: u32) -> Result<Bitmap, FmError> {
    let found = match &plan.source {
        Source::Item(target) => item_icon(target, plan.home.as_deref(), pixels),
        Source::Resource(file, index) => extracted(file, *index, pixels),
        Source::Virtual(list) => icons::file_info_of(
            PCWSTR(list.0.cast_const().cast()),
            FILE_ATTRIBUTE_NORMAL,
            SHGFI_SYSICONINDEX | SHGFI_PIDL,
        )
        .and_then(|index| icons::draw_index(index, pixels)),
        Source::Generic | Source::Far(_) => Err(unsupported(fm_core::t!(win::icon::no_own))),
    };
    // 目標不見了、圖示檔不見了：用通用圖示，不去找。
    let mut icon = match found {
        Ok(icon) => icon,
        Err(_) => {
            let key = match &plan.source {
                Source::Far(key) => key.clone(),
                Source::Item(target) if plan.arrow => IconKey::Extension(extension_of(target)),
                _ => IconKey::Extension(plan.extension.clone()),
            };
            icons::load(&key, pixels)?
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
            home: None,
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

    use std::fs;
    use std::sync::atomic::AtomicUsize;

    use windows::Win32::UI::Shell::IShellLinkW as Link;

    /// 在自己的測試資料夾做捷徑：目標，加上（可有可無的）圖示位置。
    fn save_shortcut(at: &Path, target: &str, icon: Option<&str>) {
        let at = wide(at);
        let target = wide(Path::new(target));
        // SAFETY: 字串都以 0 結尾且活到呼叫結束。
        unsafe {
            let link: Link = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).unwrap();
            link.SetPath(PCWSTR(target.as_ptr())).unwrap();
            if let Some(icon) = icon {
                let icon = wide(Path::new(icon));
                link.SetIconLocation(PCWSTR(icon.as_ptr()), 0).unwrap();
            }
            let file: IPersistFile = link.cast().unwrap();
            file.Save(PCWSTR(at.as_ptr()), true).unwrap();
        }
    }

    fn folder_for(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"..\..\target\testdata")
            .join(format!("far-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::canonicalize(&folder)
            .map(|f| path::absolute(&f).unwrap().plain())
            .unwrap()
    }

    #[test]
    fn a_folder_shortcut_whose_target_is_not_a_plain_local_path_gets_no_icon() {
        let _com = crate::com::init_sta();
        let folder = folder_for("folder-target");
        let windows = std::env::var("SystemRoot").unwrap();
        let ask = |name: &str, target: &str| {
            let file = folder.join(name);
            save_shortcut(&file, target, None);
            shortcut_reaches(&file, None)
        };
        assert!(!ask("plain.lnk", &windows), "一般本機資料夾照舊");
        assert!(ask("far.lnk", r"\\127.0.0.1\fm-far-share\x"));
        // 指到另一個捷徑（內容不是真的捷徑，系統才不會在存檔時換成它的目標）。
        fs::write(folder.join("later.lnk"), b"x").unwrap();
        assert!(ask(
            "chain.lnk",
            &folder.join("later.lnk").to_string_lossy()
        ));
        // 本機（虛擬資料夾）：只有 PIDL、沒有路徑。
        let pidl = folder.join("pidl.lnk");
        let computer = wide(Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        let (name, at) = (computer.as_ptr(), wide(&pidl));
        // SAFETY: 字串以 0 結尾；清單由 Pidl 釋放。
        unsafe {
            let mut list = std::ptr::null_mut();
            windows::Win32::UI::Shell::SHParseDisplayName(PCWSTR(name), None, &mut list, 0, None)
                .unwrap();
            let list = Pidl(list);
            let link: Link = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).unwrap();
            link.SetIDList(list.0).unwrap();
            let file: IPersistFile = link.cast().unwrap();
            file.Save(PCWSTR(at.as_ptr()), true).unwrap();
        }
        assert!(shortcut_reaches(&pidl, None));
        assert!(shortcut_reaches(&folder.join("missing.lnk"), None));
        let _ = fs::remove_dir_all(&folder);
    }

    /// 捷徑裡記的位置帶引號、前面有空白，一樣認得出是別台電腦。
    #[test]
    fn a_quoted_or_padded_place_in_a_shortcut_is_still_elsewhere() {
        let _com = crate::com::init_sta();
        let folder = folder_for("quoted");
        let windows = std::env::var("SystemRoot").unwrap();
        let notepad = format!(r"{windows}\notepad.exe");
        for (name, icon) in [
            ("quoted.lnk", r#""\\127.0.0.1\fm-far-share\a.ico""#),
            ("padded.lnk", r"  \\127.0.0.1\fm-far-share\a.ico"),
        ] {
            let file = folder.join(name);
            save_shortcut(&file, &notepad, Some(icon));
            let source = shortcut_source(&file, None).unwrap();
            assert!(matches!(source, Source::Far(_)), "{name}");
        }
        let _ = fs::remove_dir_all(&folder);
    }

    fn touched(marker: &str) -> Vec<String> {
        let all = far::TOUCHED.lock().unwrap();
        all.iter().filter(|p| p.contains(marker)).cloned().collect()
    }

    fn icon_of(file: &Path) -> Bitmap {
        draw(&plan(file).unwrap(), 32).unwrap()
    }

    /// 只瀏覽：捷徑、`.url`、`.msc`、自訂資料夾圖示寫著別台電腦時，一次都不交給系統讀。
    #[test]
    fn browsing_never_reads_what_is_on_another_computer() {
        let _com = crate::com::init_sta();
        let folder = folder_for("browse");
        let far_file = r"\\127.0.0.1\fm-far-share\app.exe";
        let far_icon = r"\\127.0.0.1\fm-far-share\app.ico";
        let windows = std::env::var("SystemRoot").unwrap();
        let notepad = format!(r"{windows}\notepad.exe");

        save_shortcut(&folder.join("icon.lnk"), &notepad, Some(far_icon));
        save_shortcut(&folder.join("target.lnk"), far_file, None);
        for (name, icon) in [
            ("unc", far_icon),
            ("web", "file://127.0.0.1/fm-far-share/a.ico"),
        ] {
            let text =
                format!("[InternetShortcut]\r\nURL=https://example.com\r\nIconFile={icon}\r\n");
            fs::write(folder.join(format!("{name}.url")), text).unwrap();
        }
        let msc =
            format!("<?xml version=\"1.0\"?>\r\n<X><Icon Index=\"0\" File=\"{far_icon}\"/></X>");
        fs::write(folder.join("a.msc"), msc).unwrap();
        // 指到本機資料夾的捷徑，那個資料夾的圖示寫在別台。
        let custom = folder.join("custom");
        fs::create_dir(&custom).unwrap();
        let ini = format!("[.ShellClassInfo]\r\nIconResource={far_icon},0\r\n");
        fs::write(custom.join("desktop.ini"), ini).unwrap();
        save_shortcut(&folder.join("folder.lnk"), &custom.to_string_lossy(), None);

        for name in [
            "icon.lnk",
            "target.lnk",
            "unc.url",
            "web.url",
            "a.msc",
            "folder.lnk",
        ] {
            assert_eq!(icon_of(&folder.join(name)).width, 32, "{name}");
        }
        assert!(custom_index(&custom).is_err());
        assert_eq!(touched("fm-far-share"), Vec::<String>::new());
        // 同一台伺服器上的捷徑照舊。
        let same = shortcut_source(&folder.join("target.lnk"), Some("127.0.0.1")).unwrap();
        assert!(matches!(same, Source::Item(_)));
        // 一般捷徑照舊讀它寫的圖示。
        let marker = format!("near-{}.lnk", std::process::id());
        let ico = format!(r"{windows}\System32\shell32.dll");
        save_shortcut(&folder.join(&marker), &notepad, Some(&ico));
        let near = plan(&folder.join(&marker)).unwrap();
        assert!(matches!(near.source, Source::Resource(..)));
        let _ = fs::remove_dir_all(&folder);
    }

    /// 本機假伺服器：只數連線、一律回找不到，不要求登入。
    fn listener() -> (u16, Arc<AtomicUsize>) {
        use std::io::Write;
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for mut peer in socket.incoming().flatten() {
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = peer.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = peer.read(&mut [0; 4096]);
                let _ = peer.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        (port, count)
    }

    /// 實機確認用（要 Windows 的 WebClient 服務在跑）：`\\127.0.0.1@埠` 的存取會變成
    /// 對本機假伺服器的 HTTP 連線，數得出有沒有嘗試。
    #[test]
    #[ignore = "手動：要先讓 WebClient 服務跑起來"]
    fn on_this_machine_browsing_makes_no_connection() {
        let _com = crate::com::init_sta();
        let folder = folder_for("webdav");
        let windows = std::env::var("SystemRoot").unwrap();
        let notepad = format!(r"{windows}\notepad.exe");
        // `make` 準備好檔案、回傳要量的動作。
        let measure = |label: &str, make: &dyn Fn(&str) -> Box<dyn Fn()>| {
            let (port, count) = listener();
            let act = make(&format!(r"\\127.0.0.1@{port}\DavWWWRoot"));
            std::thread::sleep(Duration::from_secs(1));
            let before = count.load(Ordering::SeqCst);
            act();
            std::thread::sleep(Duration::from_secs(2));
            let made = count.load(Ordering::SeqCst) - before;
            println!("{label}: 準備時 {before}，動作時 {made}");
            made
        };
        let lnk = |name: &str, host: &str, far_target: bool| {
            let file = folder.join(name);
            match far_target {
                true => save_shortcut(&file, &format!(r"{host}\a\app.exe"), None),
                false => save_shortcut(&file, &notepad, Some(&format!(r"{host}\a\app.ico"))),
            }
            file
        };
        let custom = |name: &str, host: &str| {
            let custom = folder.join(name);
            fs::create_dir(&custom).unwrap();
            let ini = format!("[.ShellClassInfo]\r\nIconResource={host}\\a\\i.ico,0\r\n");
            fs::write(custom.join("desktop.ini"), ini).unwrap();
            let mut rights = fs::metadata(&custom).unwrap().permissions();
            rights.set_readonly(true);
            fs::set_permissions(&custom, rights).unwrap();
            custom
        };

        let control = measure("對照：直接讀", &|host| {
            let path = format!(r"{host}\a\x.ico");
            Box::new(move || {
                let _ = fs::metadata(&path);
            })
        });
        measure("對照：舊做法取捷徑圖示", &|host| {
            let path = PathBuf::from(format!(r"{host}\a\old.ico"));
            Box::new(move || {
                let _ = extracted(&path, 0, 32);
            })
        });
        measure("對照：舊做法取資料夾圖示", &|host| {
            let folder = custom("old-folder", host);
            Box::new(move || {
                let _ = icons::custom_folder(&folder).and_then(|i| icons::draw_index(i, 32));
            })
        });
        let mut new = Vec::new();
        for (name, far_target) in [("icon.lnk", false), ("target.lnk", true)] {
            new.push(measure(name, &|host| {
                let file = lnk(name, host, far_target);
                Box::new(move || {
                    icon_of(&file);
                })
            }));
        }
        new.push(measure("icon.url", &|host| {
            let file = folder.join("icon.url");
            let text = format!("[InternetShortcut]\r\nIconFile={host}\\a\\u.ico\r\n");
            fs::write(&file, text).unwrap();
            Box::new(move || {
                icon_of(&file);
            })
        }));
        new.push(measure("desktop.ini", &|host| {
            let folder = custom("new-folder", host);
            Box::new(move || {
                let _ = custom_index(&folder);
            })
        }));
        // 只靠捷徑檔本身的兩步：讀檔、縮圖被拒絕。
        new.push(measure("IShellLinkW::Load", &|host| {
            let file = lnk("load.lnk", host, true);
            Box::new(move || {
                let _ = shortcut_source(&file, None);
            })
        }));
        new.push(measure("捷徑的縮圖", &|host| {
            let file = lnk("thumb.lnk", host, false);
            Box::new(move || {
                let _ = thumbnail::load(&file, 96, false);
            })
        }));
        for name in ["a.library-ms", "a.searchConnector-ms"] {
            measure(name, &|host| {
                let file = folder.join(name);
                let text = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<libraryDescription xmlns=\"http://schemas.microsoft.com/windows/2009/library\"><iconReference>{host}\\a\\l.ico,0</iconReference></libraryDescription>"
                );
                fs::write(&file, text).unwrap();
                Box::new(move || {
                    let _ = thumbnail::load(&file, 96, false);
                })
            });
        }
        assert!(control > 0, "對照組沒有連線，這樣量不出來");
        println!("新做法：{new:?}");
        assert!(new.iter().all(|&made| made == 0), "{new:?}");
    }
}
