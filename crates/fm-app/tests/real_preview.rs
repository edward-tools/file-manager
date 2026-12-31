//! 真的畫面接真的後端，在 50 個混合檔案上一路往下按再關掉預覽，
//! 不可以卡住，也不可以留下預覽用的工作行程或 WebView2。

mod preview_samples;

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use fm_app::main_view::PreviewBody;
use fm_app::{Main, Options, ThemeChoice};
use fm_core::api::Location;
use fm_core::pane::LoadState;
use fm_win::WindowsBackend;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, VisualTestContext};
use preview_samples as samples;

/// 這個測試開出來的行程：它的子孫，加上命令列帶著測試資料夾的（父行程已經結束的也算）。
fn leftovers(marker: &Path) -> Vec<String> {
    let output = listing(marker, "Get-Mine").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    lines(&output.stdout)
}

fn lines(output: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(output)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// 在另一個行程裡一直看，直到看到預覽的子行程（最多 10 秒）。
/// 預覽做完工作行程就結束，慢的機器上「睡一下再查一次」查到時可能已經沒了。
/// 回來時它已經開始看。
fn watch(marker: &Path) -> Child {
    let mut child = listing(
        marker,
        "Write-Output 'ready'; $end = (Get-Date).AddSeconds(10)
do { $found = @(Get-Mine); if ($found.Count) { break }; Start-Sleep -Milliseconds 20 } while ((Get-Date) -lt $end)
$found",
    )
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let mut ready = [0u8; 16];
    let out = child.stdout.as_mut().unwrap();
    let mut seen = 0;
    while !ready[..seen].contains(&b'\n') {
        let read = out.read(&mut ready[seen..seen + 1]).unwrap();
        assert!(read == 1, "沒有開始看");
        seen += 1;
    }
    child
}

/// 看到了什麼；等的時候畫面照跑。
fn seen(mut child: Child, mut pump: impl FnMut()) -> Vec<String> {
    while child.try_wait().unwrap().is_none() {
        pump();
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    lines(&output.stdout)
}

fn listing(marker: &Path, then: &str) -> Command {
    let script = format!(
        r#"function Get-Mine {{
$all = Get-CimInstance Win32_Process
$mine = @({own}); do {{ $n = $mine.Count
  $mine += @($all | Where-Object {{ $mine -contains $_.ParentProcessId -and $mine -notcontains $_.ProcessId -and $_.ProcessId -ne $PID }} | ForEach-Object ProcessId)
}} while ($mine.Count -ne $n)
$all | Where-Object {{ $_.ProcessId -ne {own} -and $_.ProcessId -ne $PID -and $_.ParentProcessId -ne $PID -and
  ($_.Name -in 'fm.exe','msedgewebview2.exe') -and
  ($mine -contains $_.ProcessId -or ($_.CommandLine -and $_.CommandLine.Contains('{marker}'))) }} |
  ForEach-Object {{ "$($_.ProcessId) $($_.Name)" }}
}}
{then}"#,
        own = std::process::id(),
        marker = marker.display(),
    );
    let mut command = Command::new("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    command
}

fn nothing_left(root: &Path) {
    let closed = Instant::now();
    loop {
        let left = leftovers(root);
        if left.is_empty() {
            return;
        }
        assert!(
            closed.elapsed() < Duration::from_secs(10),
            "還在跑：{left:?}"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

#[gpui_kit::test]
fn fifty_mixed_files_then_close_leaves_nothing_running(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("preview-fifty");
    let folder = root.join("files");
    let config = root.join("config");
    std::fs::create_dir_all(&folder).unwrap();
    let kinds: [(&str, Vec<u8>); 10] = [
        ("html", samples::html("utf-8", "").into_bytes()),
        ("pdf", samples::pdf()),
        ("docx", samples::docx()),
        ("xlsx", samples::xlsx()),
        ("pptx", samples::pptx()),
        ("xls", samples::xls()),
        ("md", "# 標題\n內文\n".into()),
        ("csv", "甲,乙\n1,2\n".into()),
        ("txt", "文字\n".into()),
        ("png", samples::png()),
    ];
    for n in 0..50 {
        let (extension, data) = &kinds[n % 10];
        std::fs::write(folder.join(format!("{n:02}.{extension}")), data).unwrap();
    }

    let options = Options {
        ops: None,
        exchange: None,
        backend: Arc::new(
            WindowsBackend::new()
                .preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")))
                .preview_data(Some(config.clone())),
        ),
        config_dir: Some(config.clone()),
        start: Some(Location::Folder(folder.clone())),
        theme: ThemeChoice::Light,
        bench: false,
        shell: None,
        shell_menu: None,
        tools: None,
        secondary: false,
        search: None,
        sizes: None,
        remote: None,
        downloads: None,
        servers: None,
        archives: None,
        discs: None,
    };
    cx.executor().allow_parking();
    cx.update(fm_app::init);
    let mut main = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|cx| Main::new(options, window, cx));
        main = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let main = main.unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let frame = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        cx.run_until_parked();
    };
    let wait = |cx: &mut VisualTestContext, what: &str, done: &dyn Fn(&Main) -> bool| {
        let start = Instant::now();
        loop {
            // 清單分批讀用的是測試時鐘，要自己往前撥。
            cx.executor().advance_clock(Duration::from_millis(10));
            frame(cx);
            if main.read_with(cx, |m, _| done(m)) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "等不到{what}：{}",
                main.read_with(cx, |m, _| format!(
                    "{} {}",
                    m.ws.pane().listing.len(),
                    matches!(m.ws.pane().state, LoadState::Done)
                ))
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut cx, "清單", &|m| {
        matches!(m.ws.pane().state, LoadState::Done) && m.ws.pane().listing.len() == 50
    });

    // 第一個是網頁：真的畫得出來（而且 WebView2 有跑過）。
    cx.simulate_keystrokes("down home space");
    wait(&mut cx, "網頁", &|m| {
        m.preview
            .as_ref()
            .is_some_and(|p| matches!(p.body, PreviewBody::Page(_)))
    });

    // 一路往下按：有的按很快（上一個還沒做完就換掉），有的停一下讓它開始做。
    let started = Instant::now();
    for n in 1..50 {
        cx.simulate_keystrokes("down");
        frame(&mut cx);
        thread::sleep(Duration::from_millis(if n % 7 == 0 { 250 } else { 20 }));
    }
    let spent = started.elapsed();
    println!("按完 49 次：{spent:?}");
    // 按鍵本身不等預覽：停頓加起來約 2.6 秒。
    assert!(spent < Duration::from_secs(15), "{spent:?}");
    // 最後一個（圖片）要出得來，沒有被前面的排隊擋住。
    let last = Instant::now();
    wait(&mut cx, "最後一個", &|m| {
        m.preview
            .as_ref()
            .is_some_and(|p| matches!(p.body, PreviewBody::Image(_)))
    });
    println!("最後一個出現：{:?}", last.elapsed());

    // 按了之後要看得到預覽的子行程。它不到一秒就做完，查詢慢的機器可能剛好錯過，
    // 這時預覽一定已經出來了；重開一次再查。
    let seen_after = |cx: &mut VisualTestContext, keys: &str, again: &str| {
        for turn in 0..4 {
            let watching = watch(&root);
            cx.simulate_keystrokes(if turn == 0 { keys } else { again });
            frame(cx);
            thread::sleep(Duration::from_millis(600));
            let running = seen(watching, || frame(cx)).len();
            if running > 0 {
                return running;
            }
            wait(cx, "錯過的那次預覽", &|m| {
                m.preview
                    .as_ref()
                    .is_some_and(|p| matches!(p.body, PreviewBody::Page(_)))
            });
        }
        panic!("四次都沒看到預覽的子行程");
    };

    // 停在網頁上，做到一半就關掉。
    // 對照：這時候數得到，之後的「沒有」才算數。
    let running = seen_after(&mut cx, "home", "down home");
    println!("預覽中的子行程：{running}");
    cx.simulate_keystrokes("space");
    frame(&mut cx);
    assert!(main.read_with(&cx, |m, _| !m.preview_open && m.preview.is_none()));
    nothing_left(&root);

    // 網頁畫到一半直接關視窗。
    seen_after(&mut cx, "space", "space space");
    cx.update(|window, _| window.remove_window());
    drop(main);
    cx.run_until_parked();
    nothing_left(&root);
}
