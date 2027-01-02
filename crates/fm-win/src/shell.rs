//! `fm_core::shell::Shell`：右鍵選單裡交給 Windows 做的事。
//!
//! 路徑一律當參數傳：終端機用參數陣列與起始資料夾，其他用 PIDL 或 Shell 項目。
//! 會產生檔案的兩項（捷徑、傳送到）在 `ops`。

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Receiver;
use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::shell::{HashEvent, Holder, SendTarget, Shell};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IDataObject};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, DesktopWallpaper, FOLDERID_SendTo, IDesktopWallpaper, ILFree, IShellItem,
    IShellItemArray, KF_FLAG_DEFAULT, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
    SEE_MASK_IDLIST, SEE_MASK_NOASYNC, SHCreateItemFromParsingName,
    SHCreateShellItemArrayFromIDLists, SHCreateThreadRef, SHELLEXECUTEINFOW, SHGetKnownFolderPath,
    SHMultiFileProperties, SHOP_FILEPATH, SHObjectProperties, SHOpenWithDialog, SHParseDisplayName,
    SHSetThreadRef, SIGDN_NORMALDISPLAY, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumThreadWindows, IsWindowVisible, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SW_SHOWNORMAL,
    TranslateMessage,
};
use windows::core::{BOOL, IUnknown, PCWSTR, w};

use crate::path::{self, wide};
use crate::{companion, error, hash, holders, ops, reply};

/// Windows 層的 `Shell`。
pub struct WindowsShell {
    /// 另開視窗時接在後面的參數（設定資料夾等）。
    window_args: Vec<OsString>,
    sending: PendingPaths,
    checking_holders: PendingPaths,
}

impl WindowsShell {
    pub fn new(window_args: Vec<OsString>) -> Self {
        Self {
            window_args,
            sending: PendingPaths::default(),
            checking_holders: PendingPaths::default(),
        }
    }

    fn send_to_with(
        &self,
        target: PathBuf,
        job: impl FnOnce(&Path) -> Result<(), FmError> + Send + 'static,
    ) -> Reply<()> {
        let Some(pending) = self.sending.start(target) else {
            return already_running(fm_core::t!(win::shell::target_busy));
        };
        with_ole(move || job(pending.path()))
    }
}

#[derive(Default)]
struct PendingPaths(Arc<Mutex<HashSet<PathBuf>>>);

impl PendingPaths {
    fn start(&self, path: PathBuf) -> Option<PendingPath> {
        let mut paths = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !paths.insert(path.clone()) {
            return None;
        }
        Some(PendingPath {
            paths: Arc::clone(&self.0),
            path,
        })
    }
}

pub(crate) struct PendingPath {
    paths: Arc<Mutex<HashSet<PathBuf>>>,
    path: PathBuf,
}

impl PendingPath {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PendingPath {
    fn drop(&mut self) {
        self.paths
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path);
    }
}

fn already_running<T>(message: &str) -> Reply<T> {
    let (once, receiver) = reply::channel();
    once.send(Err(error::new(ErrorKind::Busy, message)));
    receiver
}

fn unsupported(text: &str) -> FmError {
    error::new(ErrorKind::Unsupported, text)
}

/// 給 Shell 的一般寫法。名稱結尾有空白或點的，Shell 會指到別的檔案，一律不做。
pub(crate) fn plain(file: &Path) -> Result<PathBuf, FmError> {
    let absolute =
        path::absolute(file).ok_or_else(|| unsupported(fm_core::t!(win::unsupported_path)))?;
    if absolute.shell_would_rename() {
        return Err(unsupported(fm_core::t!(win::shell::trailing_space)));
    }
    // 先確認存在，不存在就不要讓 Shell 去猜別的名稱。
    std::fs::symlink_metadata(absolute.verbatim()).map_err(|e| error::from_io(&e))?;
    Ok(absolute.plain())
}

pub(crate) struct IdList(pub(crate) *mut ITEMIDLIST);

impl Drop for IdList {
    fn drop(&mut self) {
        // SAFETY: SHParseDisplayName 配置的清單，只釋放一次。
        unsafe { ILFree(Some(self.0)) };
    }
}

pub(crate) fn id_list(file: &Path) -> Result<IdList, FmError> {
    let name = wide(plain(file)?);
    let mut list = IdList(std::ptr::null_mut());
    // SAFETY: name 以 0 結尾；list.0 接收新配置的清單。
    unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut list.0, 0, None) }
        .map_err(|e| error::from_windows(&e))?;
    Ok(list)
}

/// 好幾個項目合成一個 Shell 的資料物件（傳送到、多選的內容）。
pub(crate) fn data_object(items: &[PathBuf]) -> Result<IDataObject, FmError> {
    let lists: Vec<IdList> = items.iter().map(|p| id_list(p)).collect::<Result<_, _>>()?;
    let pointers: Vec<*const ITEMIDLIST> = lists.iter().map(|l| l.0.cast_const()).collect();
    // SAFETY: pointers 指到的清單活到這個函式結束；陣列會自己複製。
    unsafe {
        let array: IShellItemArray =
            SHCreateShellItemArrayFromIDLists(&pointers).map_err(|e| error::from_windows(&e))?;
        array
            .BindToHandler(None, &BHID_DataObject)
            .map_err(|e| error::from_windows(&e))
    }
}

/// 在自己的 STA 執行緒做，做完先回覆，再幫它開的視窗與背景工作跑訊息迴圈。
pub(crate) fn with_messages<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, FmError> + Send + 'static,
) -> Reply<T> {
    on_shell_thread(job, || Ok(crate::com::init_sta()))
}

/// 同上，另外啟動 OLE（拖放目標要用）。
fn with_ole<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, FmError> + Send + 'static,
) -> Reply<T> {
    on_shell_thread(job, || {
        crate::com::init_ole().map_err(|e| error::from_windows(&e))
    })
}

fn on_shell_thread<T: Send + 'static, G: 'static>(
    job: impl FnOnce() -> Result<T, FmError> + Send + 'static,
    init: fn() -> Result<G, FmError>,
) -> Reply<T> {
    let (once, receiver) = reply::channel();
    let worker = once.clone();
    let spawned = thread::Builder::new()
        .name("fm-shell".into())
        .spawn(move || match init() {
            Ok(_com) => shell_thread(job, worker),
            Err(error) => {
                drop(job);
                worker.send(Err(error));
            }
        });
    if let Err(error) = spawned {
        once.send(Err(error::from_io(&error)));
    }
    receiver
}

fn shell_thread<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, FmError>,
    worker: reply::Once<T>,
) {
    // 別的元件可能在別的執行緒放掉參照，計數放在堆積、用原子操作讀。
    let count = Box::new(AtomicI32::new(0));
    let mut holder: Option<IUnknown> = None;
    // SAFETY: count 要活到所有參照歸還（下面等到了才丟掉）。
    let _ = unsafe { SHCreateThreadRef(count.as_ptr(), &mut holder) };
    if let Some(holder) = &holder {
        // SAFETY: 本執行緒自己的參照。
        let _ = unsafe { SHSetThreadRef(holder) };
    }
    let result = job();
    let failed = result.is_err();
    worker.send(result);
    let held = || count.load(Ordering::SeqCst) > 1;
    if failed {
        // 沒有要留著的視窗，但交出去的參照一樣要等回來。
        pump_while(held);
    } else {
        pump(held);
    }
    // SAFETY: 清掉參照再放掉。
    let _ = unsafe { SHSetThreadRef(None::<&IUnknown>) };
    drop(holder);
}

fn has_visible_window() -> bool {
    unsafe extern "system" fn seen(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: found 是下面那個 bool 的位址，列舉期間有效。
        unsafe {
            if IsWindowVisible(window).as_bool() {
                *(found.0 as *mut bool) = true;
                return false.into();
            }
        }
        true.into()
    }
    let mut found = false;
    // SAFETY: 列舉本執行緒的視窗，callback 只寫 found。
    let _ = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(seen),
            LPARAM(&raw mut found as isize),
        )
    };
    found
}

/// 跑到沒有人需要這條執行緒為止。
fn pump(held: impl Fn() -> bool) {
    // 視窗可能晚一點才出現。
    let at_least = Instant::now() + Duration::from_secs(2);
    pump_while(|| Instant::now() < at_least || held() || has_visible_window());
}

fn pump_while(needed: impl Fn() -> bool) {
    while needed() {
        // SAFETY: 沒有要等的物件，只等訊息。
        unsafe {
            MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// 要啟動的程式與參數。
#[derive(Debug, PartialEq)]
struct Launch {
    program: PathBuf,
    args: Vec<OsString>,
}

/// Windows Terminal 把 `;` 當成指令分隔，參數裡的要寫成 `\;`。
fn wt_escaped(text: &std::ffi::OsStr) -> OsString {
    let mut out = Vec::new();
    for c in text.encode_wide() {
        if c == u16::from(b';') {
            out.push(u16::from(b'\\'));
        }
        out.push(c);
    }
    OsString::from_wide(&out)
}

fn wt_launch(wt: PathBuf, folder: &Path) -> Launch {
    Launch {
        program: wt,
        args: vec!["-d".into(), wt_escaped(folder.as_os_str())],
    }
}

/// Windows Terminal 的執行別名；沒裝是 `None`。
fn windows_terminal() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let alias = local.map(|l| l.join(r"Microsoft\WindowsApps"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    alias
        .into_iter()
        .chain(std::env::split_paths(&path).filter(|p| p.is_absolute()))
        .map(|folder| folder.join("wt.exe"))
        // 執行別名是特殊的重新分析點，不能跟過去看。
        .find(|file| std::fs::symlink_metadata(file).is_ok())
}

fn powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// `ShellExecuteExW` 要的內容。
struct Execute<'a> {
    verb: PCWSTR,
    file: Option<&'a Path>,
    list: Option<&'a IdList>,
    parameters: Option<PCWSTR>,
    directory: Option<&'a Path>,
}

fn execute(what: &Execute) -> Result<(), FmError> {
    let file = what.file.map(wide);
    let directory = what.directory.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: what.verb,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if let Some(list) = what.list {
        info.fMask |= SEE_MASK_IDLIST;
        info.lpIDList = list.0.cast();
    }
    if let Some(file) = &file {
        info.lpFile = PCWSTR(file.as_ptr());
    }
    if let Some(parameters) = what.parameters {
        info.lpParameters = parameters;
    }
    if let Some(directory) = &directory {
        info.lpDirectory = PCWSTR(directory.as_ptr());
    }
    // SAFETY: info 指到的字串與清單在呼叫期間有效。
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| error::from_windows(&e))
}

fn terminal(folder: &Path) -> Result<(), FmError> {
    terminal_with(folder, windows_terminal(), powershell_terminal)
}

fn terminal_with(
    folder: &Path,
    wt: Option<PathBuf>,
    fallback: impl FnOnce(&Path) -> Result<(), FmError>,
) -> Result<(), FmError> {
    let folder = plain(folder)?;
    if let Some(wt) = wt {
        let launch = wt_launch(wt, &folder);
        if Command::new(launch.program)
            .args(launch.args)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
    }
    fallback(&folder)
}

fn powershell_terminal(folder: &Path) -> Result<(), FmError> {
    // PowerShell 只靠起始資料夾，路徑完全不進命令列。
    execute(&Execute {
        verb: w!("open"),
        file: Some(&powershell()),
        list: None,
        parameters: Some(w!("-NoExit")),
        directory: Some(folder),
    })
}

/// Windows 內建的 OpenSSH 用戶端。用完整路徑，不靠 `PATH`。
fn ssh(args: &[OsString]) -> Result<(), FmError> {
    ssh_with(
        system32(r"OpenSSH\ssh.exe"),
        args,
        windows_terminal(),
        crate::custom::run_ssh_in_console,
    )
}

fn ssh_with(
    program: PathBuf,
    args: &[OsString],
    wt: Option<PathBuf>,
    fallback: impl FnOnce(&Path, &[OsString]) -> Result<(), FmError>,
) -> Result<(), FmError> {
    if !program.is_file() {
        return Err(unsupported(fm_core::t!(win::ssh_missing)));
    }
    if let Some(wt) = wt {
        let launch = wt_ssh(wt, &program, args);
        if Command::new(launch.program)
            .args(launch.args)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
    }
    fallback(&program, args)
}

fn wt_ssh(wt: PathBuf, ssh: &Path, args: &[OsString]) -> Launch {
    let mut all = vec![OsString::from("new-tab"), wt_escaped(ssh.as_os_str())];
    all.extend(args.iter().map(|a| wt_escaped(a)));
    Launch {
        program: wt,
        args: all,
    }
}

fn new_window(
    folder: &Path,
    extra: &[OsString],
    beside: Option<(f32, f32)>,
) -> Result<(), FmError> {
    let folder = plain(folder)?;
    let me = std::env::current_exe().map_err(|e| error::from_io(&e))?;
    let mut command = Command::new(me);
    if let Some((x, y)) = beside {
        command.arg("--beside").arg(format!("{x},{y}"));
    }
    command
        .args(extra)
        .arg("--new-window")
        .arg(folder)
        .spawn()
        .map(drop)
        .map_err(|e| error::from_io(&e))
}

fn open_with(file: &Path) -> Result<(), FmError> {
    let name = wide(plain(file)?);
    let info = OPENASINFO {
        pcszFile: PCWSTR(name.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
    };
    // SAFETY: name 以 0 結尾且活到呼叫結束。
    unsafe { SHOpenWithDialog(None, &info) }.map_err(|e| error::from_windows(&e))
}

fn is_batch(file: &Path) -> bool {
    file.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

/// 批次檔交給 `cmd.exe` 的參數。Windows 自己的 `runas` 是 `cmd /C "%1" %*`，
/// 路徑裡的 `&` 會切開、變成執行別的命令，括號會失敗。
///
/// `cmd` 的命令列連引號裡的 `%名稱%` 都會展開：每個 `%` 寫到引號外面並加 `^`，
/// 兩個 `%` 之間湊不出變數名稱，`^` 之後才被拿掉。
fn batch_parameters(file: &Path) -> OsString {
    let mut path = Vec::new();
    for c in file.as_os_str().encode_wide() {
        if c == u16::from(b'%') {
            path.extend("\"^%\"".encode_utf16());
        } else {
            path.push(c);
        }
    }
    let mut out: Vec<u16> = "/d /s /c \"\"".encode_utf16().collect();
    out.extend(path);
    out.extend("\"\"".encode_utf16());
    OsString::from_wide(&out)
}

/// 跟著 Windows 的 `runas`：使用者同意之後才會執行。
fn run_as_admin(file: &Path) -> Result<(), FmError> {
    if is_batch(file) {
        let file = plain(file)?;
        let mut parameters: Vec<u16> = batch_parameters(&file).encode_wide().collect();
        parameters.push(0);
        return execute(&Execute {
            verb: w!("runas"),
            file: Some(&system32("cmd.exe")),
            list: None,
            parameters: Some(PCWSTR(parameters.as_ptr())),
            directory: file.parent(),
        });
    }
    let list = id_list(file)?;
    let folder = plain(file)?.parent().map(Path::to_path_buf);
    execute(&Execute {
        verb: w!("runas"),
        file: None,
        list: Some(&list),
        parameters: None,
        directory: folder.as_deref(),
    })
}

fn properties(items: &[PathBuf]) -> Result<(), FmError> {
    match items {
        [] => Err(unsupported(fm_core::t!(win::shell::no_items))),
        [one] => {
            let name = wide(plain(one)?);
            // SAFETY: name 以 0 結尾且活到呼叫結束。
            let shown = unsafe {
                SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(name.as_ptr()), PCWSTR::null())
            };
            if shown.as_bool() {
                Ok(())
            } else {
                Err(error::new(
                    ErrorKind::Other,
                    fm_core::t!(win::shell::no_properties),
                ))
            }
        }
        _ => {
            let data = data_object(items)?;
            // SAFETY: data 在呼叫期間有效，視窗自己持有參照。
            unsafe { SHMultiFileProperties(&data, 0) }.map_err(|e| error::from_windows(&e))
        }
    }
}

fn known_folder_send_to() -> Result<PathBuf, FmError> {
    // SAFETY: 成功時回傳 CoTaskMem 配置的 0 結尾字串，讀完釋放一次。
    unsafe {
        let text = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None)
            .map_err(|e| error::from_windows(&e))?;
        let folder = PathBuf::from(path::from_wide(text.as_wide()));
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        Ok(folder)
    }
}

/// 畫面上的名稱照 Windows 顯示的（含翻成中文的系統項目）。
fn display_name(file: &Path) -> Option<String> {
    let name = wide(file);
    // SAFETY: name 以 0 結尾；回傳的字串讀完釋放一次。
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let text = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let shown = path::from_wide(text.as_wide())
            .to_string_lossy()
            .into_owned();
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        Some(shown)
    }
}

const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;

/// 只讀「傳送到」資料夾。
pub(crate) fn targets_in(folder: &Path) -> Result<Vec<SendTarget>, FmError> {
    use std::os::windows::fs::MetadataExt;
    let mut found = Vec::new();
    for item in std::fs::read_dir(folder).map_err(|e| error::from_io(&e))? {
        let Ok(item) = item else { continue };
        let hidden = item
            .metadata()
            .is_ok_and(|m| m.file_attributes() & HIDDEN_OR_SYSTEM != 0);
        if hidden {
            continue;
        }
        let file = item.path();
        let name = display_name(&file)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                file.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        found.push(SendTarget { name, path: file });
    }
    found.sort_by_key(|t| t.name.to_lowercase());
    Ok(found)
}

fn wallpaper(image: &Path) -> Result<(), FmError> {
    let name = wide(plain(image)?);
    // SAFETY: STA 執行緒上建立；name 以 0 結尾。
    unsafe {
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
            .map_err(|e| error::from_windows(&e))?;
        desktop
            .SetWallpaper(PCWSTR::null(), PCWSTR(name.as_ptr()))
            .map_err(|e| error::from_windows(&e))
    }
}

impl Shell for WindowsShell {
    fn open_terminal(&self, folder: &Path) -> Reply<()> {
        let folder = folder.to_path_buf();
        with_messages(move || terminal(&folder))
    }

    fn open_ssh(&self, args: Vec<OsString>) -> Reply<()> {
        with_messages(move || ssh(&args))
    }

    fn open_window(&self, folder: &Path, beside: Option<(f32, f32)>) -> Reply<()> {
        let (folder, extra) = (folder.to_path_buf(), self.window_args.clone());
        reply::on_own_thread(move || new_window(&folder, &extra, beside))
    }

    fn open_with(&self, file: &Path) -> Reply<()> {
        let file = file.to_path_buf();
        with_messages(move || open_with(&file))
    }

    fn run_custom(&self, program: &Path, args: &[OsString], folder: Option<&Path>) -> Reply<()> {
        let (program, args) = (program.to_path_buf(), args.to_vec());
        let folder = folder.map(Path::to_path_buf);
        reply::on_own_thread(move || crate::custom::run(&program, &args, folder.as_deref()))
    }

    fn run_as_admin(&self, file: &Path) -> Reply<()> {
        let file = file.to_path_buf();
        with_messages(move || run_as_admin(&file))
    }

    fn properties(&self, items: Vec<PathBuf>) -> Reply<()> {
        with_messages(move || properties(&items))
    }

    fn create_shortcuts(&self, items: Vec<PathBuf>) -> Reply<Vec<PathBuf>> {
        reply::on_own_thread(move || ops::create_shortcuts(&items))
    }

    fn send_to_targets(&self) -> Reply<Vec<SendTarget>> {
        reply::on_own_thread(|| targets_in(&known_folder_send_to()?))
    }

    fn send_to(&self, target: &SendTarget, items: Vec<PathBuf>) -> Reply<()> {
        self.send_to_with(target.path.clone(), move |target| {
            ops::send_to(target, &items)
        })
    }

    fn set_wallpaper(&self, image: &Path) -> Reply<()> {
        let image = image.to_path_buf();
        reply::on_own_thread(move || wallpaper(&image))
    }

    fn hash(&self, file: &Path) -> Receiver<HashEvent> {
        hash::start(file.to_path_buf())
    }

    fn task_manager(&self) -> Reply<Option<PathBuf>> {
        reply::on_own_thread(|| Ok(companion::task_manager()))
    }

    fn show_in_task_manager(&self, tm: &Path, pid: u32, created: u64) -> Reply<()> {
        let tm = tm.to_path_buf();
        reply::on_own_thread(move || companion::select_process(&tm, pid, created))
    }

    fn holders(&self, file: &Path) -> Reply<Vec<Holder>> {
        let Some(pending) = self.checking_holders.start(file.to_path_buf()) else {
            return already_running(fm_core::t!(win::shell::still_checking));
        };
        holders::start(pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
    use windows::Win32::UI::Shell::{BHID_SFUIObject, SHGetThreadRef};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};
    use windows::core::Interface;

    #[test]
    fn failed_ole_initialization_skips_the_job() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

        let reply = on_shell_thread(
            || panic!("沒有 OLE 就不可以執行工作"),
            || {
                // SAFETY: 只初始化這條測試執行緒，下面配對清理。
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.unwrap();
                let result = crate::com::init_ole();
                // SAFETY: 配對上面的 MTA 初始化。
                unsafe { windows::Win32::System::Com::CoUninitialize() };
                result.map_err(|error| error::from_windows(&error))
            },
        );
        let result: Result<(), _> = reply.recv_blocking().unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn a_slow_send_does_not_start_another_job_for_the_same_target() {
        let shell = WindowsShell::new(Vec::new());
        let (started, running) = std::sync::mpsc::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        let target = PathBuf::from("slow-target");
        let first = shell.send_to_with(target.clone(), move |_| {
            started.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(())
        });
        running.recv_timeout(Duration::from_secs(5)).unwrap();
        let repeat = shell.send_to_with(target.clone(), |_| panic!("同一目標不可以重複傳送"));
        let other = shell.send_to_with("other-target".into(), |_| Ok(()));
        assert!(other.recv_blocking().unwrap().is_ok());
        let error = repeat.recv_blocking().unwrap().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Busy);
        assert!(error.message.contains("還在處理"));
        finish.send(()).unwrap();
        assert!(first.recv_blocking().unwrap().is_ok());
        let again = shell.send_to_with(target, |_| Ok(()));
        assert!(again.recv_blocking().unwrap().is_ok());
    }

    #[test]
    fn a_holder_query_stays_pending_until_the_worker_exits() {
        let shell = WindowsShell::new(Vec::new());
        let file = PathBuf::from("still-checking.txt");
        let busy = shell.checking_holders.start(file.clone()).unwrap();
        let reply = shell.holders(&file);
        assert_eq!(
            reply.recv_blocking().unwrap().unwrap_err().kind,
            ErrorKind::Busy
        );
        drop(busy);
        assert!(shell.checking_holders.start(file).is_some());
    }

    #[test]
    fn terminal_arguments_keep_the_path_whole() {
        let folder = Path::new(r"D:\a b;c & d'e\中文;");
        let launch = wt_launch("wt.exe".into(), folder);
        assert_eq!(launch.args[0], "-d");
        assert_eq!(launch.args[1], r"D:\a b\;c & d'e\中文\;");
        assert_eq!(launch.args.len(), 2);
    }

    #[test]
    fn ssh_arguments_survive_windows_terminal_and_the_command_line() {
        let args: Vec<OsString> = ["-l", "a;b", "--", "h", "cd 'x;y' 2>/dev/null; exec sh"]
            .iter()
            .map(Into::into)
            .collect();
        let launch = wt_ssh("wt.exe".into(), Path::new(r"C:\W\ssh.exe"), &args);
        assert_eq!(launch.args[..2], ["new-tab", r"C:\W\ssh.exe"]);
        assert_eq!(
            launch.args[2..],
            ["-l", r"a\;b", "--", "h", r"cd 'x\;y' 2>/dev/null\; exec sh"]
        );
    }

    #[test]
    fn a_computer_without_ssh_is_told_where_to_get_it() {
        let missing = std::env::temp_dir().join("fm-no-such-ssh").join("ssh.exe");
        let error = ssh_with(missing, &[], None, |_, _| panic!("不該啟動")).unwrap_err();
        assert!(error.message.contains("OpenSSH"), "{}", error.message);
    }

    /// 用真的 `ssh -G`（只印設定、不連線）確認參數讀成什麼。
    #[test]
    fn the_real_ssh_reads_the_account_and_host_as_meant() {
        let program = system32(r"OpenSSH\ssh.exe");
        if !program.is_file() {
            return;
        }
        let out = Command::new(program)
            .args(["-G", "-F", "NUL", "-p", "2222", "-l", "a b", "-t", "--"])
            .args([
                "example.invalid",
                "cd '/x' 2>/dev/null; exec ${SHELL:-sh} -l",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        for line in ["user a b", "hostname example.invalid", "port 2222"] {
            assert!(text.lines().any(|l| l == line), "{line}\n{text}");
        }
    }

    #[test]
    fn batch_files_reach_cmd_as_one_path() {
        assert_eq!(
            batch_parameters(Path::new(r"D:\a&b (1)\t.bat")),
            r#"/d /s /c ""D:\a&b (1)\t.bat"""#
        );
        for yes in ["a.bat", "a.CMD"] {
            assert!(is_batch(Path::new(yes)));
        }
        assert!(!is_batch(Path::new("a.exe")));
    }

    /// 同一組參數、不提權實際跑一次：要跑到的是那一個檔，不是別的。
    #[test]
    fn batch_files_in_odd_folders_really_run() {
        use std::os::windows::process::CommandExt;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..\\..\\target\\testdata\\batch")
            .join(std::process::id().to_string());
        let root = std::path::absolute(root).unwrap();
        let odd = [
            "plain",
            "a&ver",
            "tool(1)",
            "中文 a;b & c'd",
            "100%",
            "50% off %FM_BATCH% x",
            "%FM_BATCH%",
            "a^b!c",
            "a=b,c",
        ];
        let mut failed = Vec::new();
        for name in odd {
            let folder = root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for extension in ["bat", "cmd"] {
                let file = folder.join(format!("t.{extension}"));
                std::fs::write(&file, "@echo off\r\n> \"%~dp0ran.txt\" echo ok\r\n").unwrap();
                let _ = std::fs::remove_file(folder.join("ran.txt"));
                let out = Command::new(system32("cmd.exe"))
                    .raw_arg(batch_parameters(&file))
                    .env("FM_BATCH", "expanded")
                    .current_dir(&root)
                    .output()
                    .unwrap();
                if !out.status.success() || !folder.join("ran.txt").is_file() {
                    failed.push(format!(
                        "{name} {extension}: {} {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_failed_job_still_waits_for_its_thread_reference() {
        let (give, held) = std::sync::mpsc::channel();
        let (once, receiver) = reply::channel::<()>();
        let thread = thread::spawn(move || {
            let job = move || {
                // SAFETY: 本執行緒剛設好的參照。
                let held = unsafe { SHGetThreadRef() }.unwrap();
                give.send(held.into_raw() as usize).unwrap();
                Err(unsupported("做不到"))
            };
            shell_thread(job, once);
        });
        assert!(receiver.recv_blocking().unwrap().is_err(), "結果先回來");
        let held = held.recv().unwrap();
        thread::sleep(Duration::from_millis(500));
        assert!(!thread.is_finished(), "還有人拿著參照，執行緒不可以結束");
        // SAFETY: 上面 into_raw 交出來的那一份，放掉一次。
        drop(unsafe { IUnknown::from_raw(held as *mut _) });
        thread.join().unwrap();
    }

    #[test]
    fn send_to_runs_with_ole_started() {
        let folder = std::env::temp_dir();
        // 沒有 `OleInitialize` 的執行緒登記拖放目標會失敗。
        with_ole(move || {
            let failed = |e: windows::core::Error| error::from_windows(&e);
            let name = wide(&folder);
            // SAFETY: STA 執行緒上的 COM 物件；視窗只在本函式使用。
            unsafe {
                let item: IShellItem =
                    SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).map_err(failed)?;
                let target: IDropTarget =
                    item.BindToHandler(None, &BHID_SFUIObject).map_err(failed)?;
                let window = CreateWindowExW(
                    Default::default(),
                    w!("STATIC"),
                    w!(""),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
                .map_err(failed)?;
                let registered = RegisterDragDrop(window, &target).map_err(failed);
                if registered.is_ok() {
                    let _ = RevokeDragDrop(window);
                }
                let _ = DestroyWindow(window);
                registered
            }
        })
        .recv_blocking()
        .unwrap()
        .unwrap();
    }

    #[test]
    fn a_broken_terminal_falls_back_to_powershell() {
        let folder = std::env::temp_dir();
        let missing = folder.join("fm-no-such-terminal").join("wt.exe");
        let mut used = None;
        terminal_with(&folder, Some(missing), |folder| {
            used = Some(folder.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert!(used.is_some());
    }

    #[test]
    fn names_the_shell_would_change_are_refused() {
        for bad in [r"C:\x ", r"C:\a.\b", r"\\.\PhysicalDrive0"] {
            assert!(plain(Path::new(bad)).is_err(), "{bad}");
        }
        assert!(plain(Path::new(r"C:\沒有這個檔案-fm")).is_err());
    }
}
