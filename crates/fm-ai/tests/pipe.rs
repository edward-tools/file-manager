//! 管道本身：DACL、拒絕遠端、冒名、大小與時間限制、連線數、關閉。

mod common;

use std::time::{Duration, Instant};

use common::*;
use fm_ai::wire::{self, Channel, Failure, Handle};
use fm_core::remote::{Answer, Ask, Refusal, Remote, RemoteEvent};
use fm_win::WindowsRemote;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
use windows::core::{PCWSTR, PWSTR};

/// 直接開管道（不經過用戶端程式）。
fn raw(name: &str) -> Result<Handle, windows::core::Error> {
    let path = wire::pipe_path(name);
    // SAFETY: path 以 0 結尾。
    unsafe {
        CreateFileW(
            wire::pcwstr(&path),
            0xC000_0000,
            FILE_SHARE_MODE(0),
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .map(Handle)
}

fn channel(name: &str) -> Channel<'static> {
    Channel::new(raw(name).unwrap(), None).unwrap()
}

fn answer(channel: &mut Channel) -> Answer {
    let line = channel
        .read_line(wire::ANSWER_LIMIT, Duration::from_secs(5))
        .unwrap();
    serde_json::from_slice(&line).unwrap()
}

/// 沒有安全設定、也不拒絕遠端的管道（對照組與冒名者）。
fn plain_pipe(name: &str) -> Handle {
    let path = wire::pipe_path(name);
    // SAFETY: path 以 0 結尾；沒有傳安全屬性。
    let pipe = unsafe {
        CreateNamedPipeW(
            wire::pcwstr(&path),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE,
            1,
            1024,
            1024,
            0,
            None,
        )
    };
    assert!(!pipe.is_invalid());
    Handle(pipe)
}

fn started(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    fixture.file("A/a", "a");
    fixture.allow(&["A"]);
    fixture
}

#[test]
fn only_the_current_user_is_in_the_dacl() {
    let f = started("dacl");
    let pipe = raw(&f.pipe).unwrap();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: handle 有效；descriptor 由系統配置。
    let status = unsafe {
        GetSecurityInfo(
            pipe.0,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    status.ok().unwrap();
    let sddl = |descriptor| {
        let mut text = PWSTR::null();
        // SAFETY: descriptor 有效；text 由系統配置。
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            )
            .unwrap();
            text.to_string().unwrap()
        }
    };
    // 預期值也走一次系統的轉換：內建管理員的 SID 會寫成 `LA`，兩邊要同一種寫法。
    let sid = wire::current_sid().unwrap();
    let wanted: Vec<u16> = format!("D:P(A;;FA;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut expected = PSECURITY_DESCRIPTOR::default();
    // SAFETY: 字串以 0 結尾；expected 由系統配置。
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wanted.as_ptr()),
            SDDL_REVISION_1,
            &mut expected,
            None,
        )
    }
    .unwrap();
    assert_eq!(sddl(descriptor), sddl(expected));
}

#[test]
fn remote_clients_are_rejected() {
    let f = started("remote");
    let as_remote = |name: &str| name.replace(r"\\.\", r"\\localhost\");
    // 對照組：沒有拒絕遠端的管道，走 \\localhost 開得起來。
    let control = format!("{}-control", f.pipe);
    let _pipe = plain_pipe(&control);
    raw(&as_remote(&control)).expect("對照組開不起來，這個測法無效");
    let error = raw(&as_remote(&f.pipe)).unwrap_err();
    assert_eq!(error.code(), ERROR_ACCESS_DENIED.to_hresult(), "{error}");
    raw(&f.pipe).expect("本機要開得起來");
}

#[test]
fn a_taken_name_is_not_shared() {
    let f = Fixture::new("squat");
    f.folder("A");
    let squatter = plain_pipe(&f.pipe);
    let refused = f.apply(true, &["A"]).unwrap_err();
    assert!(refused.contains("已經被使用"), "{refused}");
    drop(squatter);
    f.allow(&["A"]);
}

#[test]
fn oversized_and_unreadable_requests() {
    let f = started("sizes");
    let huge = f.list(&"x".repeat(100_000));
    assert_eq!(refusal(&huge), Refusal::BadRequest);

    let mut pipe = channel(&f.pipe);
    let line = vec![b'x'; 70 * 1024];
    // 伺服器收到上限就回話並收掉，寫到一半斷掉也算正常。
    let _ = pipe.write_line(&line, Duration::from_secs(5));
    assert_eq!(refusal(&answer(&mut pipe)), Refusal::BadRequest);

    let mut pipe = channel(&f.pipe);
    for bad in [
        &b"not json"[..],
        br#"{"cmd":"delete","path":"C:\\"}"#,
        br#"{"cmd":"list","folder":"C:\\","extra":1}"#,
        b"\xff\xfe",
    ] {
        pipe.write_line(bad, Duration::from_secs(5)).unwrap();
        assert_eq!(refusal(&answer(&mut pipe)), Refusal::BadRequest);
    }
    // 比視窗新的要求：那一個要求回請重新開啟。
    pipe.write_line(br#"{"cmd":"something_new"}"#, Duration::from_secs(5))
        .unwrap();
    let said = format!("{:?}", answer(&mut pipe));
    assert!(said.contains("請重新開啟檔案總管"), "{said}");
}

#[test]
fn a_silent_or_slow_request_is_dropped_after_ten_seconds() {
    let f = started("slow");
    let mut silent = channel(&f.pipe);
    let mut half = channel(&f.pipe);
    half.write_line(b"{", Duration::from_secs(1)).unwrap();
    let start = Instant::now();
    let closed = silent.read_line(100, Duration::from_secs(20));
    assert_eq!(closed, Err(Failure::Closed));
    let waited = start.elapsed();
    assert!(
        waited > Duration::from_secs(8) && waited < Duration::from_secs(14),
        "{waited:?}"
    );
    // 換行送到了，「{」算看不懂的要求。
    assert_eq!(refusal(&answer(&mut half)), Refusal::BadRequest);
}

#[test]
fn four_connections_at_most() {
    let f = started("four");
    let held: Vec<_> = (0..4).map(|_| raw(&f.pipe).unwrap()).collect();
    let fifth = raw(&f.pipe).unwrap_err();
    assert_eq!(fifth.code(), ERROR_PIPE_BUSY.to_hresult(), "{fifth}");
    assert_eq!(refusal(&f.ask(Ask::State)), Refusal::Busy);
    drop(held);
    items(f.list(&f.text("A")));
}

#[test]
fn turning_it_off_removes_the_pipe_and_cuts_connections() {
    let f = started("off");
    let mut client = f.client();
    items(client.ask(&Ask::List {
        folder: f.text("A"),
    }));
    let mut idle = channel(&f.pipe);
    f.apply(false, &["A"]).unwrap();
    assert_eq!(
        idle.read_line(100, Duration::from_secs(5)),
        Err(Failure::Closed)
    );
    drop(idle);
    let gone = raw(&f.pipe).unwrap_err();
    assert_eq!(gone.code(), ERROR_FILE_NOT_FOUND.to_hresult(), "{gone}");
    let answer = client.ask(&Ask::State);
    // 看這台電腦上有沒有開著 `fm.exe`，兩種原因都算對。
    let code = refusal(&answer);
    assert!(
        matches!(code, Refusal::NotRunning | Refusal::AiOff),
        "{answer:?}"
    );
    // 再打開、換白名單，原本的用戶端接得回來。
    f.allow(&["A"]);
    items(client.ask(&Ask::List {
        folder: f.text("A"),
    }));
    f.folder("B");
    f.allow(&["B"]);
    let narrowed = client.ask(&Ask::List {
        folder: f.text("A"),
    });
    assert_eq!(refusal(&narrowed), Refusal::NotAllowed);
}

#[test]
fn the_window_hears_about_clients_and_requests() {
    let f = started("events");
    let events = f.remote.events();
    let mut client = f.client();
    client.ask(&Ask::List {
        folder: f.text("A"),
    });
    client.ask(&Ask::Search {
        text: "報價單".into(),
        under: Some(r"C:\Windows".into()),
    });
    drop(client);
    let mut clients = Vec::new();
    let mut log = Vec::new();
    let start = Instant::now();
    while clients.last() != Some(&0) || log.len() < 2 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{clients:?} {log:?}"
        );
        match events.try_recv() {
            Ok(RemoteEvent::Clients(n)) => clients.push(n),
            Ok(RemoteEvent::Log(line)) => log.push((line.what, line.refused)),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    assert_eq!(clients, [1, 0]);
    assert_eq!(log[0], (format!("列出：{}", f.text("A")), None));
    assert_eq!(log[1].0, r"搜尋：報價單（C:\Windows）");
    assert_eq!(log[1].1.as_deref(), Some("不在允許的資料夾。"));
}

/// 第二個視窗（行程）：同一個管道名稱、自己的後端。
fn second_window(f: &Fixture) -> Fixture {
    let mut other = Fixture::new("second");
    other.remote = WindowsRemote::new(
        std::sync::Arc::new(fm_win::WindowsBackend::new()),
        other.search.clone(),
        Some(f.pipe.clone()),
    );
    other.pipe = f.pipe.clone();
    other
}

/// 等到管道能回 `folder` 的清單（接手需要一點時間）。
fn served(f: &Fixture, folder: &str) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if raw(&f.pipe).is_ok() && matches!(f.list(folder), Answer::Items(_)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn a_second_window_waits_quietly_and_takes_over() {
    let first = started("first-window");
    let second = second_window(&first);
    second
        .apply(true, &[])
        .expect("第一個視窗占著管道，不是錯誤");
    drop(second);
    let second = second_window(&first);
    let folder = first.text("A");
    second
        .remote
        .apply(fm_core::remote::RemoteSettings {
            enabled: true,
            folders: vec![first.path("A")],
            allow: Default::default(),
        })
        .recv_blocking()
        .unwrap()
        .unwrap();
    first.apply(false, &[]).unwrap();
    assert!(served(&second, &folder), "第一個關掉後要有人接手");
    second.apply(false, &[]).unwrap();
    assert!(raw(&first.pipe).is_err());
}

#[test]
fn the_settings_file_narrows_what_is_served_at_once() {
    use fm_core::settings::{Settings, Store};

    let f = Fixture::new("follow");
    f.folder("A");
    f.folder("B");
    let store = Store::new(f.path("config"));
    let write = |enabled: bool, folders: &[&str]| {
        let mut settings = Settings::default();
        settings.remote.enabled = enabled;
        settings.remote.folders = folders.iter().map(|n| f.path(n)).collect();
        store.save(&settings).unwrap();
    };
    write(true, &["A", "B"]);
    f.remote.follow(f.path("config"));
    f.allow(&["A", "B"]);
    items(f.list(&f.text("A")));

    // 別的視窗移除了一個資料夾：還沒有人叫這邊重新套用。
    write(true, &["B"]);
    assert_eq!(refusal(&f.list(&f.text("A"))), Refusal::NotAllowed);
    items(f.list(&f.text("B")));
    // 檔案裡多出來的不會自己放寬。
    f.folder("C");
    write(true, &["B", "C"]);
    assert_eq!(refusal(&f.list(&f.text("C"))), Refusal::NotAllowed);
    // 別的視窗關掉了。
    write(false, &["B"]);
    let line = format!(
        "{}\n",
        serde_json::to_string(&Ask::List {
            folder: f.text("B")
        })
        .unwrap()
    );
    let mut direct = channel(&f.pipe);
    direct
        .write_line(line.trim_end().as_bytes(), Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        direct.read_line(wire::ANSWER_LIMIT, Duration::from_secs(5)),
        Err(Failure::Closed),
        "不可以回任何東西"
    );
    // 讀不懂的時候照最後一次讀到的：上一次是關著。
    std::fs::write(store.file(), b"{ half").unwrap();
    let mut direct = channel(&f.pipe);
    direct
        .write_line(line.trim_end().as_bytes(), Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        direct.read_line(wire::ANSWER_LIMIT, Duration::from_secs(5)),
        Err(Failure::Closed)
    );
    // 檔案好了馬上重讀。
    write(true, &["B"]);
    items(f.list(&f.text("B")));
    // 開著的時候讀不懂，照樣提供最後看到的那些，不放寬。
    std::fs::write(store.file(), b"{ half").unwrap();
    items(f.list(&f.text("B")));
    assert_eq!(refusal(&f.list(&f.text("A"))), Refusal::NotAllowed);
}

/// 回答途中別的視窗撤掉了：回覆前再核對一次。
#[test]
fn what_is_revoked_while_answering_is_not_given() {
    use fm_core::settings::{Settings, Store};

    let f = Fixture::new("revoked");
    f.folder("A");
    f.folder("B");
    let store = Store::new(f.path("config"));
    let settings = |enabled: bool, folders: &[&str]| {
        let mut settings = Settings::default();
        settings.remote.enabled = enabled;
        settings.remote.folders = folders.iter().map(|n| f.path(n)).collect();
        settings
    };
    store.save(&settings(true, &["A", "B"])).unwrap();
    f.remote.follow(f.path("config"));
    f.allow(&["A", "B"]);
    for (after, expected) in [
        (settings(false, &["A", "B"]), Refusal::AiOff),
        (settings(true, &["B"]), Refusal::NotAllowed),
    ] {
        store.save(&settings(true, &["A", "B"])).unwrap();
        let (store, after) = (Store::new(f.path("config")), after);
        *f.app.before_open.lock().unwrap() = Some(Box::new(move || {
            store.save(&after).unwrap();
        }));
        assert_eq!(refusal(&f.open(&f.text("A"))), expected);
    }
    // 這個視窗自己撤掉的也一樣。
    store.save(&settings(true, &["A", "B"])).unwrap();
    assert!(matches!(f.open(&f.text("A")), Answer::Opened { .. }));
}

/// 接手前重讀設定：別的視窗關掉了就不接。
#[test]
fn nothing_is_taken_over_once_turned_off() {
    use fm_core::settings::{Settings, Store};

    let first = started("off-first");
    let second = second_window(&first);
    let store = Store::new(second.path("config"));
    let mut settings = Settings::default();
    settings.remote.enabled = true;
    settings.remote.folders = vec![first.path("A")];
    store.save(&settings).unwrap();
    second.remote.follow(second.path("config"));
    second
        .remote
        .apply(settings.remote.clone())
        .recv_blocking()
        .unwrap()
        .unwrap();
    // 第三個視窗把功能關掉（第二個還沒同步到，手上仍是「開著」）。
    settings.remote.enabled = false;
    store.save(&settings).unwrap();
    first.apply(false, &[]).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(raw(&first.pipe).is_err(), "不可以接手");
    // 又打開了才接。
    settings.remote.enabled = true;
    store.save(&settings).unwrap();
    assert!(served(&second, &first.text("A")));
}

/// 服務的視窗剛關、另一個還沒接手的空檔：用戶端等一下，不回錯誤。
#[test]
fn a_client_waits_through_the_handover() {
    let first = started("handover");
    let second = second_window(&first);
    second
        .remote
        .apply(fm_core::remote::RemoteSettings {
            enabled: true,
            folders: vec![first.path("A")],
            allow: Default::default(),
        })
        .recv_blocking()
        .unwrap()
        .unwrap();
    let mut client = first.client();
    client.assume_running(|| true);
    first.apply(false, &[]).unwrap();
    items(client.ask(&Ask::List {
        folder: first.text("A"),
    }));
    // 真的沒開：大約兩秒後回錯誤。
    second.apply(false, &[]).unwrap();
    let start = Instant::now();
    let answer = client.ask(&Ask::State);
    assert_eq!(refusal(&answer), Refusal::AiOff);
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(1800) && took < Duration::from_secs(5),
        "{took:?}"
    );
}

/// 比內容的工作，掛的工具名稱還是 `compare`。
#[test]
fn a_content_compare_job_is_named_after_its_tool() {
    let f = Fixture::new("compare-job");
    f.file("A/left/x.txt", "1");
    f.file("A/right/x.txt", "2");
    f.allow(&["A"]);
    for by_content in [false, true] {
        f.ask(Ask::Compare {
            first: f.text("A/left"),
            second: f.text("A/right"),
            by_content,
            offset: 0,
        });
    }
    assert_eq!(*f.app.watched.lock().unwrap(), ["compare", "compare"]);
}
