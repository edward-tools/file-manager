//! 打開網頁預覽不可以有任何對外的名稱查詢：看瀏覽器自己的網路紀錄。
//! （Windows 的名稱快取看不到它，瀏覽器用自己的解析器。）
//! 這支只有一個測試：要先設環境變數，瀏覽器才會寫紀錄。

mod preview_samples;

use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::api::{Backend, DocumentRequest};
use fm_win::WindowsBackend;
use preview_samples as samples;

#[test]
fn a_web_page_asks_no_name_server() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("preview-dns");
    std::fs::create_dir_all(&folder).unwrap();
    let log = folder.join("net.json");
    let _ = std::fs::remove_file(&log);
    // SAFETY: 這個執行檔只有這一個測試，這時候還沒有別的執行緒。
    unsafe {
        std::env::set_var(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            format!("--log-net-log=\"{}\"", log.display()),
        );
    }
    let names = r#"<link rel="dns-prefetch" href="//fm-preview-a.test">
<link rel="preconnect" href="http://fm-preview-b.test"><img src="http://fm-preview-c.test/x.png">
<a href="http://fm-preview-d.test/" ping="http://fm-preview-d.test/p">連結</a>
<iframe src="http://fm-preview-e.test/"></iframe><img src="\\fm-preview-f.test\share\y.png">"#;
    samples::write_html(
        &folder,
        "網頁.html",
        samples::html("utf-8", names).as_bytes(),
    );
    let backend = WindowsBackend::new()
        .preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")))
        .preview_data(Some(folder.clone()));
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    // 第一次啟動瀏覽器在忙碌的機器上偶爾超過時限：再試兩次。
    let mut tries = 0;
    loop {
        let reply = backend.document(&folder.join("網頁.html"), request);
        match reply.recv_blocking().unwrap() {
            Ok(_) => break,
            Err(error) if tries == 2 => panic!("{error:?}"),
            Err(_) => tries += 1,
        }
    }
    std::thread::sleep(Duration::from_secs(1));

    // 第一行是常數表，之後一行一筆事件（行程結束得早，檔尾可能不完整）。
    let text = std::fs::read_to_string(&log).unwrap_or_else(|error| {
        panic!(
            "瀏覽器要寫得出紀錄（{error}）：{}。以系統管理員身分跑時 WebView2 不理環境變數，\
             要在 HKLM 原則裡給 fm.exe 同樣的參數。",
            log.display()
        )
    });
    let head = text.lines().next().unwrap().trim_end_matches(',');
    let head: serde_json::Value = serde_json::from_str(&format!("{head}}}")).unwrap();
    let types = head["constants"]["logEventTypes"].as_object().unwrap();
    let name = |id: u64| {
        let found = types.iter().find(|(_, v)| v.as_u64() == Some(id));
        found.map_or("", |(name, _)| name.as_str())
    };
    let seen: Vec<&str> = text
        .lines()
        .skip(1)
        .filter_map(|l| l.rsplit_once(r#""type":"#))
        .filter_map(|(_, l)| l.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .map(name)
        .collect();
    assert!(!seen.is_empty(), "紀錄裡沒有事件");
    let queries: Vec<&&str> = seen
        .iter()
        .filter(|n| n.starts_with("DNS_TRANSACTION") || n.contains("SYSTEM_TASK"))
        .collect();
    assert!(queries.is_empty(), "發出了名稱查詢：{queries:?}");
}
