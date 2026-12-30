//! 管道用戶端。連上後先確認對方行程是同一個使用者，才送要求。

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use fm_core::remote::{Answer, Ask, Refusal};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE, OPEN_EXISTING, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};

use crate::explorer;
use crate::wire::{self, Channel, Failure, Handle};

/// 伺服器自己 10 秒逾時，這裡多等一點讓它回得了話。
const ANSWER_WAIT: Duration = Duration::from_secs(13);
/// 會開工作的要求：伺服器最多三十秒回話。
const JOB_ANSWER_WAIT: Duration = Duration::from_secs(33);
/// 服務管道的視窗剛關、另一個還沒接手的空檔：檔案總管開著時再找這麼久。
const HANDOVER_WAIT: Duration = Duration::from_secs(2);
const HANDOVER_POLL: Duration = Duration::from_millis(100);
const NO_ANSWER: &str =
    "檔案總管沒有回覆，不確定這件事有沒有做。請先看目的地的內容，再決定要不要重做。";
/// 四個連線都滿時最多再等幾次。
const BUSY_TRIES: u32 = 3;
const BUSY_WAIT_MS: u32 = 1000;

// 訊息是給使用者的事實說明（原因＋使用者可以做什麼），不寫成對 AI 的命令。
const NOT_RUNNING: &str =
    "檔案總管沒有開。使用者打開檔案總管、確認「AI 連線」是開啟的之後才能查詢。";
const AI_OFF: &str = "檔案總管開著，但「AI 連線」沒有打開。使用者按工具列的「AI 連線」按鈕、選「開啟」並加入允許的資料夾之後才能查詢。";
const UNTRUSTED_PROGRAM: &str = "管道另一端不是跟 fm-ai 放在一起的 fm.exe，沒有送出任何要求。";
const UPDATED: &str = "檔案總管已經更新，請使用者把檔案總管關掉再打開。沒有送出任何要求。";
/// 下面這幾句接在原因後面。
const NEXT_NOT_ALLOWED: &str = "（不存在的路徑也是這個回覆。）使用者可以在檔案總管切到那個資料夾，按工具列的「AI 連線」按鈕，再按「加入目前資料夾」。";
const NEXT_BUSY: &str = "使用者可以稍等幾秒後讓它再試一次。";
const NEXT_BAD_REQUEST: &str = "使用者可以換一個說法，讓要找的內容更明確。";
const NEXT_FAILED: &str = "使用者可以看一下檔案總管（例如有沒有開著對話框或正在輸入）後再試。";

/// 一條用完可以接著用的連線；斷了下次自動重連。
pub struct Client {
    name: String,
    channel: Option<Channel<'static>>,
    /// 檔案總管有沒有開著；測試可以換掉。
    running: fn() -> bool,
}

fn failed(message: impl Into<String>) -> Answer {
    Answer::Error {
        code: Refusal::Failed,
        message: message.into(),
    }
}

impl Client {
    /// `None` 用正式名稱。
    pub fn new(name: Option<String>) -> Result<Self, String> {
        let name = match name {
            Some(name) if wire::is_pipe_name(&name) => name,
            Some(name) => return Err(format!("不是本機管道名稱：{name}")),
            None => wire::pipe_name().map_err(|e| format!("查不到目前使用者：{e:?}"))?,
        };
        Ok(Self {
            name,
            channel: None,
            running: explorer::running,
        })
    }

    /// 測試用：當作檔案總管開著（或沒開）。
    #[doc(hidden)]
    pub fn assume_running(&mut self, running: fn() -> bool) {
        self.running = running;
    }

    pub fn ask(&mut self, ask: &Ask) -> Answer {
        let Ok(request) = serde_json::to_vec(ask) else {
            return failed("要求無法編碼。");
        };
        if request.len() >= wire::REQUEST_LIMIT {
            return explain(Answer::Error {
                code: Refusal::BadRequest,
                message: "要求太大（超過 64 KB）。".into(),
            });
        }
        let answer = self.send(&request, ask);
        // 那兩句建議是給查詢用的，接在解壓、壓縮失敗後面沒有意義。
        match answer {
            Answer::Error {
                code: Refusal::Failed | Refusal::BadRequest,
                ..
            } if ask.takes_long() => answer,
            other => explain(other),
        }
    }

    fn send(&mut self, request: &[u8], ask: &Ask) -> Answer {
        let wait = if ask.takes_long() {
            JOB_ANSWER_WAIT
        } else {
            ANSWER_WAIT
        };
        let repeatable = ask.harmless_to_repeat();
        // 會改東西的不能重送，所以不沿用舊連線（它可能已經被伺服器收掉）。
        if !repeatable {
            self.channel = None;
        }
        // 沿用的連線可能已經被伺服器收掉：重連一次再送。
        if let Some(channel) = self.channel.as_mut() {
            match exchange(channel, request, wait) {
                Ok(answer) => return answer,
                Err(_) => self.channel = None,
            }
        }
        let mut channel = match connect(&self.name, self.running) {
            Ok(channel) => channel,
            Err(answer) => return answer,
        };
        match exchange(&mut channel, request, wait) {
            Ok(answer) => {
                self.channel = Some(channel);
                answer
            }
            Err(_) if !repeatable => failed(NO_ANSWER),
            Err(Failure::TimedOut) => failed("檔案總管超過時間沒有回應。"),
            Err(_) => failed("跟檔案總管的連線中斷了（功能可能剛關掉）。"),
        }
    }
}

/// 連檔案總管之前就失敗（例如管道名稱不對）也用同一種格式回答。
pub fn unavailable(message: String) -> Answer {
    explain(failed(message))
}

/// 每一種錯誤都補上「使用者可以做什麼」。管道不存在的兩種訊息本身就寫了。
fn explain(answer: Answer) -> Answer {
    let Answer::Error { code, message } = answer else {
        return answer;
    };
    // 系統給的原因不一定有句號。
    let stop = if message.ends_with(['。', '）']) {
        ""
    } else {
        "。"
    };
    let next = match code {
        // 這一則已經寫了使用者要做什麼。
        _ if message == UPDATED => "",
        // 開關或連線限制的拒絕本身就寫了要改哪裡；接上「加入資料夾」會指錯方向。
        Refusal::NotAllowed if message.ends_with("不要重試。") => "",
        Refusal::NotAllowed => NEXT_NOT_ALLOWED,
        Refusal::Busy => NEXT_BUSY,
        Refusal::BadRequest => NEXT_BAD_REQUEST,
        Refusal::Failed => NEXT_FAILED,
        Refusal::NotRunning | Refusal::AiOff => "",
    };
    Answer::Error {
        code,
        message: format!("{message}{stop}{next}"),
    }
}

/// 管道不存在的兩種原因。
fn absent(explorer_running: bool) -> Answer {
    let (code, message) = if explorer_running {
        (Refusal::AiOff, AI_OFF)
    } else {
        (Refusal::NotRunning, NOT_RUNNING)
    };
    Answer::Error {
        code,
        message: message.into(),
    }
}

fn exchange(channel: &mut Channel, request: &[u8], wait: Duration) -> Result<Answer, Failure> {
    channel.write_line(request, wire::TIMEOUT)?;
    let line = channel.read_line(wire::ANSWER_LIMIT, wait)?;
    Ok(serde_json::from_slice(&line).unwrap_or_else(|_| failed("看不懂檔案總管的回覆。")))
}

#[allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則
fn connect(name: &str, running: fn() -> bool) -> Result<Channel<'static>, Answer> {
    let path = wire::pipe_path(name);
    let mut tries = 0;
    let started = Instant::now();
    let pipe = loop {
        // SAFETY: path 以 0 結尾。SECURITY_IDENTIFICATION 讓對方不能冒用我的身分。
        let opened = unsafe {
            CreateFileW(
                wire::pcwstr(&path),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match opened {
            Ok(handle) => break Handle(handle),
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() && tries < BUSY_TRIES => {
                tries += 1;
                // SAFETY: path 以 0 結尾。
                let _ = unsafe { WaitNamedPipeW(wire::pcwstr(&path), BUSY_WAIT_MS) };
            }
            Err(e)
                if e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                    && started.elapsed() < HANDOVER_WAIT
                    && running() =>
            {
                thread::sleep(HANDOVER_POLL);
            }
            Err(e) => return Err(refused(&e, running)),
        }
    };
    // 正式版還要核對對方的程式。測試的伺服器開在測試行程裡。
    let me = (!cfg!(debug_assertions)).then(std::env::current_exe);
    let me = me.transpose().map_err(|_| failed(UNTRUSTED_PROGRAM))?;
    verify_server(&pipe, me.as_deref())?;
    Channel::new(pipe, None).map_err(|_| failed("無法建立連線。"))
}

fn refused(error: &windows::core::Error, running: fn() -> bool) -> Answer {
    let code = error.code();
    if code == ERROR_FILE_NOT_FOUND.to_hresult() {
        absent(running())
    } else if code == ERROR_PIPE_BUSY.to_hresult() {
        Answer::Error {
            code: Refusal::Busy,
            message: "同時連線已達上限，請稍後再試。".into(),
        }
    } else if code == ERROR_ACCESS_DENIED.to_hresult() {
        failed("沒有權限連到這個管道。")
    } else {
        failed(format!("連不上檔案總管（0x{:08X}）。", code.0))
    }
}

/// 有人先用同樣的名稱開了假的管道時，不把要求交給他。
/// `me` 有給時，對方要是跟它放在一起的 `fm.exe`。
#[allow(clippy::result_large_err)]
fn verify_server(pipe: &Handle, me: Option<&Path>) -> Result<(), Answer> {
    let untrusted = || failed("管道另一端不是目前使用者的程式，沒有送出任何要求。");
    let mut server = 0;
    // SAFETY: pipe 有效；server 可寫。
    unsafe { GetNamedPipeServerProcessId(pipe.0, &mut server) }.map_err(|_| untrusted())?;
    let theirs = wire::process_sid(server).map_err(|_| untrusted())?;
    let mine = wire::current_sid().map_err(|_| untrusted())?;
    if theirs != mine {
        return Err(untrusted());
    }
    if let Some(me) = me {
        let program = wire::process_path(server).map_err(|_| untrusted())?;
        if !same_file(&program, &me.with_file_name("fm.exe")) {
            return Err(failed(if moved_by_update(server, &program) {
                UPDATED
            } else {
                UNTRUSTED_PROGRAM
            }));
        }
    }
    Ok(())
}

/// 升級時開著的 `fm.exe` 會被安裝程式改名移走：行程清單裡還是啟動時的名字，
/// 現在的檔名卻不是了。只用來換訊息，照樣不送要求。
fn moved_by_update(server: u32, program: &Path) -> bool {
    !program
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("fm.exe"))
        && explorer::started_as_explorer(server)
}

/// 兩個寫法指到同一個檔案（短檔名、大小寫、連結都算）。
fn same_file(a: &Path, b: &Path) -> bool {
    matches!(
        (std::fs::canonicalize(a), std::fs::canonicalize(b)),
        (Ok(a), Ok(b)) if a == b
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_very_same_program_file_counts() {
        let mine = std::env::current_exe().unwrap();
        let image = wire::process_path(std::process::id()).unwrap();
        assert!(same_file(&image, &mine));
        assert!(!same_file(&image, &mine.with_file_name("fm.exe.not-there")));
        assert!(!same_file(&image, Path::new(r"C:\Windows\notepad.exe")));
    }

    const FAKE_PIPE: &str = "FM_AI_FAKE_PIPE";

    /// 扮另一個行程裡的檔案總管：開一條管道，等人把它停掉。下面的測試才會跑它。
    #[test]
    #[ignore]
    fn fake_explorer() {
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};

        let Ok(name) = std::env::var(FAKE_PIPE) else {
            return;
        };
        let path = wire::pipe_path(&name);
        // SAFETY: path 以 0 結尾。
        let pipe = unsafe {
            CreateNamedPipeW(
                wire::pcwstr(&path),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        assert!(!pipe.is_invalid());
        thread::sleep(Duration::from_secs(60));
    }

    /// 真的連上另一個行程開的管道：放在一起的 `fm.exe` 收；升級把它改名移走後講要重開；
    /// 別的資料夾的 `fm.exe` 照舊不認。
    #[test]
    fn an_explorer_moved_by_an_update_is_told_apart_from_a_stranger() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata")
            .join(format!("fm-ai-moved-{}", std::process::id()));
        let [install, elsewhere] = ["install", "elsewhere"].map(|name| base.join(name));
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let start = |folder: &Path| {
            let program = folder.join("fm.exe");
            std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            let name = format!(
                "{}FileManagerFm.test.{}.{}",
                wire::PIPE_PREFIX,
                std::process::id(),
                folder.file_name().unwrap().to_string_lossy()
            );
            let child = std::process::Command::new(&program)
                .args(["--exact", "client::tests::fake_explorer", "--ignored"])
                .env(FAKE_PIPE, &name)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            (child, name)
        };
        let answer = |name: &str| {
            let until = Instant::now() + Duration::from_secs(10);
            let pipe = loop {
                let path = wire::pipe_path(name);
                // SAFETY: path 以 0 結尾。
                let opened = unsafe {
                    CreateFileW(
                        wire::pcwstr(&path),
                        GENERIC_READ.0 | GENERIC_WRITE.0,
                        FILE_SHARE_MODE(0),
                        None,
                        OPEN_EXISTING,
                        SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                        None,
                    )
                };
                match opened {
                    Ok(handle) => break Handle(handle),
                    Err(e) => assert!(Instant::now() < until, "{e}"),
                }
                thread::sleep(Duration::from_millis(50));
            };
            match verify_server(&pipe, Some(&install.join("fm-ai.exe"))) {
                Ok(()) => None,
                Err(Answer::Error { message, .. }) => Some(message),
                Err(other) => panic!("{other:?}"),
            }
        };

        let (mut old, name) = start(&install);
        let running = answer(&name);
        let _ = old.kill();
        let _ = old.wait();

        let (mut old, name) = start(&install);
        thread::sleep(Duration::from_millis(500));
        std::fs::rename(install.join("fm.exe"), install.join("1a2b.rbf")).unwrap();
        std::fs::write(install.join("fm.exe"), b"new version").unwrap();
        let moved = answer(&name);
        let _ = old.kill();
        let _ = old.wait();

        let (mut stranger, name) = start(&elsewhere);
        let other = answer(&name);
        let _ = stranger.kill();
        let _ = stranger.wait();

        std::fs::remove_dir_all(base).unwrap();
        assert_eq!(running, None);
        assert_eq!(moved.as_deref(), Some(UPDATED));
        assert_eq!(other.as_deref(), Some(UNTRUSTED_PROGRAM));
    }

    #[test]
    fn the_three_reasons_are_told_apart() {
        let code = |answer: &Answer| match answer {
            Answer::Error { code, .. } => *code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(&absent(false)), Refusal::NotRunning);
        assert_eq!(code(&absent(true)), Refusal::AiOff);
        let denied = explain(Answer::Error {
            code: Refusal::NotAllowed,
            message: "不在允許的資料夾。".into(),
        });
        assert_eq!(code(&denied), Refusal::NotAllowed);
        assert!(matches!(denied, Answer::Error { message, .. } if message.contains("使用者可以")));
        let bare = unavailable("連不上".into());
        assert!(
            matches!(bare, Answer::Error { message, .. } if message.starts_with("連不上。使用者"))
        );
    }
}
