//! 啟動使用者的自訂指令。直接 `CreateProcessW`，不經過 Shell 的解讀。
//! Windows 傳給程式的是一整行：
//! - 程式：照 C 執行階段（`CommandLineToArgvW`）的規則跳脫。
//! - `.ps1`：`-NoProfile -File 腳本 參數…`，同一套跳脫；有裝 PowerShell 7 就用它，
//!   沒有才用內建的。不改執行原則；選到的那一個原則是 `Restricted` 時加 `-NoExit`，讓 PowerShell 自己的訊息留在視窗上。
//! - `.bat`、`.cmd`：一定經過 `cmd`，照 Rust 標準函式庫的 `make_bat_command_line`
//!   （`library/std/src/sys/args/windows.rs`，MIT／Apache-2.0）跳脫。
//!
//! 一律用一般權限：檔案總管自己是系統管理員身分時，改讓桌面（`explorer.exe`）當上層
//! 行程，程式拿到的是它的權限。做不到就不啟動。

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use fm_core::api::{ErrorKind, FmError};
use fm_core::custom::Kind;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    CREATE_DEFAULT_ERROR_MODE, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CreateProcessW,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, STARTUPINFOEXW, UpdateProcThreadAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
use windows::core::{PCWSTR, PWSTR};

use crate::error;

/// Windows 一行命令最多這麼多字（含結尾）。
const LINE_LIMIT: usize = 32_767;
/// `cmd.exe` 自己的上限。
const BATCH_LIMIT: usize = 8_191;

/// 交給 `CreateProcessW` 的程式與整行命令（以 0 結尾）。
struct Launch {
    application: PathBuf,
    line: Vec<u16>,
}

/// 為什麼不啟動。
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// 批次檔收不到含換行的參數：`cmd` 在那裡就截斷了。
    LineBreak,
    TooLong,
}

/// 一個參數，照 C 執行階段的規則加引號：引號前面的反斜線加倍再加一個，結尾的加倍。
fn quote(argument: &OsStr, line: &mut Vec<u16>) {
    const SLASH: u16 = b'\\' as u16;
    const QUOTE: u16 = b'"' as u16;
    line.push(QUOTE);
    let mut slashes = 0;
    for unit in argument.encode_wide() {
        if unit == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes + 1));
        }
        slashes = if unit == SLASH { slashes + 1 } else { 0 };
        line.push(unit);
    }
    line.extend(std::iter::repeat_n(SLASH, slashes));
    line.push(QUOTE);
}

fn command_line(program: &Path, arguments: &[OsString]) -> Vec<u16> {
    // 程式名稱的規則不同（沒有跳脫），路徑裡也不會有引號。
    let mut line = vec![u16::from(b'"')];
    line.extend(program.as_os_str().encode_wide());
    line.push(u16::from(b'"'));
    for argument in arguments {
        line.push(u16::from(b' '));
        quote(argument, &mut line);
    }
    line.push(0);
    line
}

/// 批次檔的一個參數，同 `std` 的 `append_bat_arg`。
fn quote_batch(argument: &OsStr, line: &mut Vec<u16>) {
    const SLASH: u16 = b'\\' as u16;
    const QUOTE: u16 = b'"' as u16;
    const PERCENT: u16 = b'%' as u16;
    // 這些 ASCII 符號（與英數）以外的一律加引號；空的、結尾反斜線的也加。
    const PLAIN: &str = r"#$*+-./:?@\_";
    let text = argument.to_string_lossy();
    let quoted = text.is_empty()
        || text.ends_with('\\')
        || text.chars().any(|c| match c.is_ascii() {
            true => !(c.is_ascii_alphanumeric() || PLAIN.contains(c)),
            false => c.is_control(),
        });
    if quoted {
        line.push(QUOTE);
    }
    let mut slashes = 0;
    for unit in argument.encode_wide() {
        if unit == SLASH {
            slashes += 1;
        } else {
            if unit == QUOTE {
                // 引號前的反斜線加倍，引號寫兩次。
                line.extend(std::iter::repeat_n(SLASH, slashes));
                line.push(QUOTE);
            } else if unit == PERCENT {
                // `%%cd:~,%`：`%cd:~,%` 展開成空字串，`%名稱%` 就不會被當成變數。
                line.extend("%%cd:~,".encode_utf16());
            }
            slashes = 0;
        }
        line.push(unit);
    }
    if quoted {
        line.extend(std::iter::repeat_n(SLASH, slashes));
        line.push(QUOTE);
    }
}

fn batch_line(script: &Path, arguments: &[OsString]) -> Result<Vec<u16>, Refused> {
    batch_line_then(script, arguments, "")
}

/// `then` 接在程式與參數後面，交給 `cmd` 解讀。
fn batch_line_then(script: &Path, arguments: &[OsString], then: &str) -> Result<Vec<u16>, Refused> {
    let mut line: Vec<u16> = "cmd.exe /e:ON /v:OFF /d /c \"\"".encode_utf16().collect();
    // 腳本路徑一定包引號；裡面的 `%` 用同一招（`std` 沒處理腳本路徑的 `%`）。
    for unit in script.as_os_str().encode_wide() {
        if unit == u16::from(b'%') {
            line.extend("%%cd:~,".encode_utf16());
        }
        line.push(unit);
    }
    line.push(u16::from(b'"'));
    for argument in arguments {
        let bytes = argument.as_encoded_bytes();
        if bytes.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
            return Err(Refused::LineBreak);
        }
        line.push(u16::from(b' '));
        quote_batch(argument, &mut line);
    }
    line.extend(then.encode_utf16());
    line.extend([u16::from(b'"'), 0]);
    Ok(line)
}

fn system32(file: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(file)
}

/// `.ps1` 用這個直譯器跑。
fn script_launch(
    interpreter: PathBuf,
    script: &Path,
    arguments: &[OsString],
    keep_open: bool,
) -> Launch {
    let mut all = vec![OsString::from("-NoProfile")];
    if keep_open {
        all.push("-NoExit".into());
    }
    all.push("-File".into());
    all.push(script.into());
    all.extend_from_slice(arguments);
    Launch {
        line: command_line(&interpreter, &all),
        application: interpreter,
    }
}

/// PowerShell 7 的固定安裝位置。不從 `PATH` 找，免得跑到別人放的同名程式。
fn powershell_7() -> PathBuf {
    let root = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    PathBuf::from(root).join(r"PowerShell\7\pwsh.exe")
}

/// 有裝 PowerShell 7 就用它，沒有才用內建的。
fn powershell_for_scripts() -> PathBuf {
    let seven = powershell_7();
    match seven.is_file() {
        true => seven,
        false => system32(r"WindowsPowerShell\v1.0\powershell.exe"),
    }
}

/// 目前生效的執行原則是不是 `Restricted`（任何腳本都跑不了）。只查詢，不改。
fn scripts_blocked(interpreter: &Path) -> bool {
    let found = Command::new(interpreter)
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg("Get-ExecutionPolicy")
        // 從另一版 PowerShell 開起來的話，繼承到的模組路徑會讓它讀不到指令。
        .env_remove("PSModulePath")
        .creation_flags(CREATE_NO_WINDOW.0)
        .output();
    found.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "Restricted")
}

fn launch(kind: Kind, program: &Path, arguments: &[OsString]) -> Result<Launch, Refused> {
    let (launch, limit) = match kind {
        Kind::Program => (
            Launch {
                application: program.into(),
                line: command_line(program, arguments),
            },
            LINE_LIMIT,
        ),
        Kind::Batch => (
            Launch {
                application: system32("cmd.exe"),
                line: batch_line(program, arguments)?,
            },
            BATCH_LIMIT,
        ),
        Kind::Script => {
            let interpreter = powershell_for_scripts();
            let keep_open = scripts_blocked(&interpreter);
            let launch = script_launch(interpreter, program, arguments, keep_open);
            (launch, LINE_LIMIT)
        }
    };
    match launch.line.len() > limit {
        true => Err(Refused::TooLong),
        false => Ok(launch),
    }
}

fn elevated() -> io::Result<bool> {
    let mut token = HANDLE::default();
    // SAFETY: 目前行程的代碼不用關；token 是可寫的變數。
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    // SAFETY: 成功時控制代碼是我們的。
    let _owned = unsafe { OwnedHandle::from_raw_handle(token.0) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: 緩衝區大小照傳。
    unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        )
    }?;
    Ok(elevation.TokenIsElevated != 0)
}

/// 桌面那個 `explorer.exe`，可以拿來當上層行程。
fn desktop_process() -> io::Result<OwnedHandle> {
    let mut id = 0;
    // SAFETY: 沒有桌面時回空視窗，下面的編號就是 0。
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut id)) };
    if id == 0 {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    // SAFETY: 只要「建立子行程」的權限。
    let process = unsafe { OpenProcess(PROCESS_CREATE_PROCESS, false, id) }?;
    // SAFETY: 成功時控制代碼是我們的。
    Ok(unsafe { OwnedHandle::from_raw_handle(process.0) })
}

/// 只有一項「上層行程」的屬性清單。
struct Parent {
    buffer: Vec<usize>,
    handle: HANDLE,
    _process: OwnedHandle,
}

impl Parent {
    fn new(process: OwnedHandle) -> io::Result<Box<Parent>> {
        use std::os::windows::io::AsRawHandle;
        let mut size = 0;
        // SAFETY: 第一次只問需要多大，失敗是預期的。
        let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut size) };
        let mut parent = Box::new(Parent {
            buffer: vec![0; size.div_ceil(size_of::<usize>())],
            handle: HANDLE(process.as_raw_handle()),
            _process: process,
        });
        let list = parent.list();
        // SAFETY: 緩衝區至少 size 位元組，且以指標大小對齊。
        unsafe { InitializeProcThreadAttributeList(Some(list), 1, None, &mut size) }?;
        // SAFETY: handle 欄位在 Box 裡位置固定，活到清單刪掉為止。
        unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                Some((&raw const parent.handle).cast::<c_void>()),
                size_of::<HANDLE>(),
                None,
                None,
            )
        }?;
        Ok(parent)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_mut_ptr().cast())
    }
}

impl Drop for Parent {
    fn drop(&mut self) {
        let list = self.list();
        // SAFETY: 清單已經初始化過，只清一次。
        unsafe { DeleteProcThreadAttributeList(list) };
    }
}

/// 一般權限與降回一般權限都走這裡，命令列是同一行。
fn start(
    launch: &Launch,
    folder: Option<&Path>,
    as_desktop: bool,
    console: PROCESS_CREATION_FLAGS,
) -> io::Result<()> {
    let application = launch.application.as_os_str();
    let application: Vec<u16> = application.encode_wide().chain([0]).collect();
    let directory: Option<Vec<u16>> =
        folder.map(|f| f.as_os_str().encode_wide().chain([0]).collect());
    // `CreateProcessW` 可以改寫這塊緩衝區。
    let mut line = launch.line.clone();
    let mut parent = match as_desktop {
        true => Some(Parent::new(desktop_process()?)?),
        false => None,
    };
    let mut startup = STARTUPINFOEXW::default();
    let mut flags = console | CREATE_DEFAULT_ERROR_MODE;
    startup.StartupInfo.cb = size_of_val(&startup.StartupInfo) as u32;
    if let Some(parent) = &mut parent {
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = parent.list();
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: 字串都以 0 結尾並在呼叫期間有效；不讓子行程繼承任何控制代碼。
    unsafe {
        CreateProcessW(
            PCWSTR(application.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            directory
                .as_ref()
                .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &startup.StartupInfo,
            &mut info,
        )
    }?;
    // SAFETY: 成功時兩個控制代碼都是我們的；不等它。
    unsafe {
        drop(OwnedHandle::from_raw_handle(info.hProcess.0));
        drop(OwnedHandle::from_raw_handle(info.hThread.0));
    }
    Ok(())
}

/// `ssh` 自己連不上、登入失敗時結束碼是 255：視窗停住讓人看訊息。其他照樣關掉。
fn pause_line(program: &Path, arguments: &[OsString]) -> Result<Vec<u16>, Refused> {
    batch_line_then(program, arguments, " & if errorlevel 255 pause")
}

/// 在新的命令列視窗跑 `ssh`（沒有 Windows 終端機時）。
pub(crate) fn run_ssh_in_console(program: &Path, arguments: &[OsString]) -> Result<(), FmError> {
    let line = pause_line(program, arguments)
        .map_err(|_| error::new(ErrorKind::Other, fm_core::t!(win::error::command_too_long)))?;
    let launch = Launch {
        application: system32("cmd.exe"),
        line,
    };
    start(&launch, None, false, CREATE_NEW_CONSOLE).map_err(|e| error::from_io(&e))
}

pub(crate) fn run(
    program: &Path,
    arguments: &[OsString],
    folder: Option<&Path>,
) -> Result<(), FmError> {
    // 設定檔可以手改：啟動前再看一次。
    let Ok(kind) = fm_core::custom::kind(&program.to_string_lossy()) else {
        return Err(error::from_io(&io::Error::from(
            io::ErrorKind::InvalidInput,
        )));
    };
    if matches!(std::fs::metadata(program), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        let path = program.display();
        let text = fm_core::t!(win::error::program_missing(&path));
        return Err(error::new(ErrorKind::NotFound, text));
    }
    let launch = launch(kind, program, arguments).map_err(|why| {
        let text = match why {
            Refused::LineBreak => fm_core::t!(win::error::batch_line_break),
            Refused::TooLong => fm_core::t!(win::error::command_too_long),
        };
        error::new(ErrorKind::Other, text)
    })?;
    elevated()
        .and_then(|elevated| start(&launch, folder, elevated, CREATE_NEW_CONSOLE))
        .map_err(|e| error::from_io(&e))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// 印參數的小程式：第一個參數是輸出檔，其餘一行一個寫進去。
    /// 視窗子系統：測試時不會在螢幕上閃出主控台。
    const PRINTER: &str = r#"
#![windows_subsystem = "windows"]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap());
    let mut text = String::new();
    for arg in args {
        text.push_str(arg.to_str().unwrap());
        text.push('\n');
    }
    let folder = std::env::current_dir().unwrap();
    text.push_str(folder.to_str().unwrap());
    let done = out.with_extension("tmp");
    std::fs::write(&done, text).unwrap();
    std::fs::rename(done, out).unwrap();
}
"#;

    fn printer(folder: &Path) -> std::path::PathBuf {
        let source = folder.join("printer.rs");
        std::fs::write(&source, PRINTER).unwrap();
        // 檔名有空白與中文：程式路徑本身也要對。
        let exe = folder.join("印 參數.exe");
        let status = std::process::Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap();
        assert!(status.success());
        exe
    }

    fn read(out: &Path) -> String {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(text) = std::fs::read_to_string(out) {
                return text;
            }
            assert!(Instant::now() < until, "程式沒有寫出參數");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 沒有 Windows 終端機時的那一行：`cmd` 傳給程式的參數原樣。視窗不開出來。
    #[test]
    fn the_console_line_passes_ssh_arguments_through() {
        let temp = tempfile::tempdir().unwrap();
        let program = printer(temp.path());
        let out = temp.path().join("got.txt");
        let args: Vec<OsString> = [
            r"C:\keys\我的 key & it's;100% %PATH%",
            r#"帳號 "a" ^|<>"#,
            r"sh -c 'cd '\''/a b/中文 it;s & x'\'' 2>/dev/null; exec ${SHELL:-sh} -l'",
            "--",
        ]
        .iter()
        .map(Into::into)
        .collect();
        let mut all = vec![OsString::from(&out)];
        all.extend(args.clone());
        let line = pause_line(&program, &all).unwrap();
        assert!(hidden(&line).wait().unwrap().success());
        let text = read(&out);
        let got: Vec<&str> = text.lines().take(args.len()).collect();
        assert_eq!(
            got,
            args.iter().map(|a| a.to_str().unwrap()).collect::<Vec<_>>()
        );
    }

    /// 同一行在看不到的主控台跑；輸入接著管子，`pause` 才會真的等。
    fn hidden(line: &[u16]) -> std::process::Child {
        use std::os::windows::process::CommandExt;
        let line = String::from_utf16(&line[..line.len() - 1]).unwrap();
        std::process::Command::new(system32("cmd.exe"))
            .raw_arg(line.strip_prefix("cmd.exe ").unwrap())
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    /// 真的 `ssh.exe`：連不上（255）時停住，正常結束就關。
    #[test]
    fn the_console_stays_only_when_ssh_itself_failed() {
        let ssh = system32(r"OpenSSH\ssh.exe");
        if !ssh.is_file() {
            return;
        }
        let run = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(Into::into).collect();
            hidden(&pause_line(&ssh, &args).unwrap())
        };
        assert!(run(&["-V"]).wait().unwrap().success());
        let mut failed = run(&[
            "-F",
            "NUL",
            "-o",
            "BatchMode=yes",
            "-p",
            "1",
            "--",
            "127.0.0.1",
        ]);
        std::thread::sleep(Duration::from_secs(10));
        let still = failed.try_wait().unwrap();
        let _ = failed.kill();
        let _ = failed.wait();
        assert_eq!(still, None, "失敗的訊息要留在視窗上");
    }

    /// 檔名常見的刁鑽字，加上引號、反斜線。
    const GIVEN: [&str; 12] = [
        r"C:\a b\c & d.txt",
        "100% %PATH% !x!",
        "a^b|c<d>e(f)",
        r#"引號"旁"的"#,
        r#"反斜線\"引號"#,
        r#"兩個\\"引號"#,
        r"結尾反斜線\",
        r"有 空白 的結尾\\",
        "中文 😀.txt",
        "",
        "-x --y=1 /z",
        "'單引號' `tick` $env:x ; &&",
    ];

    /// 名稱裡有 `%PATH%`、`&`、空白的資料夾。
    fn awkward(temp: &Path) -> PathBuf {
        let folder = temp.join("目前 的 %PATH% & 資料夾");
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn lines(text: &str) -> Vec<&str> {
        text.split('\n').map(|l| l.trim_end_matches('\r')).collect()
    }

    /// 一般啟動與降回一般權限各一次。
    fn ways() -> impl Iterator<Item = bool> {
        let desktop = desktop_process().is_ok();
        [false, true].into_iter().filter(move |&d| !d || desktop)
    }

    #[test]
    fn every_argument_arrives_exactly_as_given() {
        let temp = tempfile::tempdir().unwrap();
        let exe = printer(temp.path());
        let folder = awkward(temp.path());
        for as_desktop in ways() {
            let out = temp.path().join(format!("out-{as_desktop}.txt"));
            let mut arguments = vec![out.clone().into_os_string()];
            arguments.extend(GIVEN.iter().map(OsString::from));
            let launch = launch(Kind::Program, &exe, &arguments).unwrap();
            start(&launch, Some(&folder), as_desktop, CREATE_NO_WINDOW).unwrap();
            let text = read(&out);
            let mut got = lines(&text);
            let started_in = got.pop().unwrap();
            assert_eq!(got, GIVEN, "as_desktop={as_desktop}");
            assert!(started_in.ends_with("& 資料夾"), "{started_in}");
        }
    }

    /// `%~1` 直接寫進檔案，再用 `%*` 轉給印參數的程式。
    const BATCH: &str = "@echo off\r
chcp 65001 >nul\r
setlocal DisableDelayedExpansion\r
\"%~dp0..\\印 參數.exe\" %*\r
set \"out=%~1.bat.txt\"\r
shift\r
set n=0\r
:next\r
set \"x=%~1\"\r
setlocal EnableDelayedExpansion\r
>>\"!out!.tmp\" echo(!x!\r
endlocal\r
shift\r
set /a n+=1\r
if %n% lss 12 goto next\r
ren \"%out%.tmp\" \"*.\"\r
";

    #[test]
    fn a_batch_file_receives_every_argument() {
        let temp = tempfile::tempdir().unwrap();
        printer(temp.path());
        let folder = awkward(temp.path());
        let script = folder.join("收 %PATH% & 下.bat");
        std::fs::write(&script, BATCH).unwrap();
        // `%~1` 只去掉外層引號：引號與它前面、結尾的反斜線是加倍後的樣子。
        // 檔名不會有引號，其他都是原樣。
        let mut seen = GIVEN.map(str::to_owned);
        seen[3] = r#"引號""旁""的"#.into();
        seen[4] = r#"反斜線\\""引號"#.into();
        seen[5] = r#"兩個\\\\""引號"#.into();
        seen[6] = r"結尾反斜線\\".into();
        seen[7] = r"有 空白 的結尾\\\\".into();
        for as_desktop in ways() {
            let out = temp.path().join(format!("out-{as_desktop}.txt"));
            let mut arguments = vec![out.clone().into_os_string()];
            arguments.extend(GIVEN.iter().map(OsString::from));
            let launch = launch(Kind::Batch, &script, &arguments).unwrap();
            start(&launch, Some(&folder), as_desktop, CREATE_NO_WINDOW).unwrap();
            // 批次檔轉給程式的：一字不差。
            let text = read(&out);
            let mut forwarded = lines(&text);
            forwarded.pop();
            assert_eq!(forwarded, GIVEN, "as_desktop={as_desktop}");
            // 批次檔自己用 `%~1` 看到的。
            let echoed = PathBuf::from(format!("{}.bat.txt", out.display()));
            let tmp = PathBuf::from(format!("{}.tmp", echoed.display()));
            let until = Instant::now() + Duration::from_secs(20);
            let done = loop {
                // `ren` 的結果：`….bat.txt.tmp` 去掉最後一段。
                if !tmp.exists()
                    && let Ok(text) = std::fs::read_to_string(&echoed)
                {
                    break text;
                }
                assert!(Instant::now() < until, "批次檔沒有寫完");
                std::thread::sleep(Duration::from_millis(20));
            };
            let mut got = lines(&done);
            got.pop();
            assert_eq!(got, seen, "as_desktop={as_desktop}");
        }
    }

    const SCRIPT: &str = "$out = $args[0]\r
$rest = @($args | Select-Object -Skip 1)\r
[IO.File]::WriteAllText(\"$out.tmp\", ($rest -join \"`n\"))\r
[IO.File]::Move(\"$out.tmp\", $out)\r
";

    /// 走程式真正會走的那條路（挑直譯器、查執行原則）。內建版在預設的 `Restricted`
    /// 之下跑不了腳本，測試不繞過，所以沒裝 PowerShell 7 就不跑。
    #[test]
    fn a_powershell_script_receives_every_argument() {
        if !powershell_7().is_file() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let folder = awkward(temp.path());
        let script = folder.join("收 %PATH% & 下.ps1");
        std::fs::write(&script, SCRIPT).unwrap();
        for as_desktop in ways() {
            let out = temp.path().join(format!("out-{as_desktop}.txt"));
            let mut arguments = vec![out.clone().into_os_string()];
            arguments.extend(GIVEN.iter().map(OsString::from));
            let launch = launch(Kind::Script, &script, &arguments).unwrap();
            assert_eq!(launch.application, powershell_7());
            start(&launch, Some(&folder), as_desktop, CREATE_NO_WINDOW).unwrap();
            assert_eq!(lines(&read(&out)), GIVEN, "as_desktop={as_desktop}");
        }
    }

    #[test]
    fn scripts_go_to_powershell_without_changing_its_policy() {
        let script = Path::new(r"C:\a b\x.ps1");
        let file = [OsString::from(r"C:\d\e.txt")];
        let found = launch(Kind::Script, script, &file).unwrap();
        match powershell_7().is_file() {
            true => assert!(found.application.ends_with(r"PowerShell\7\pwsh.exe")),
            false => assert!(found.application.ends_with(r"v1.0\powershell.exe")),
        }
        let line = String::from_utf16_lossy(&found.line).to_lowercase();
        assert!(
            line.contains(r#""-file" "c:\a b\x.ps1" "c:\d\e.txt""#),
            "{line}"
        );
        assert!(!line.contains("executionpolicy"), "{line}");
    }

    #[test]
    fn a_missing_program_or_script_is_named() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["不在.exe", "不在.bat", "不在.ps1"] {
            let gone = temp.path().join(name);
            let why = run(&gone, &[], Some(temp.path())).unwrap_err();
            assert!(
                why.message.contains(&gone.display().to_string()),
                "{}",
                why.message
            );
        }
    }

    #[test]
    fn what_cannot_be_passed_safely_is_not_run() {
        let temp = tempfile::tempdir().unwrap();
        let batch = temp.path().join("a.bat");
        std::fs::write(&batch, "@echo x > ran.txt").unwrap();
        let broken = [OsString::from("a\nb")];
        assert_eq!(
            launch(Kind::Batch, &batch, &broken).err(),
            Some(Refused::LineBreak)
        );
        assert!(run(&batch, &broken, Some(temp.path())).is_err());
        assert!(!temp.path().join("ran.txt").exists());
        let long = [OsString::from("x".repeat(9_000))];
        assert_eq!(
            launch(Kind::Batch, &batch, &long).err(),
            Some(Refused::TooLong)
        );
        let longer = [OsString::from("x".repeat(40_000))];
        assert!(run(Path::new(r"C:\Windows\System32\whoami.exe"), &longer, None).is_err());
        assert!(run(Path::new(r"C:\Windows\System32\cmd.exe"), &[], None).is_err());
    }
}
